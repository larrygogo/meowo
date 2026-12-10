//! Kimi 对话界面宿主：拉起 `kimi web --port 0 --json`，经官方 KAP 1.0.0（HTTP REST + WebSocket）
//! 管理单会话的完整生命周期。
//!
//! 为什么从 `kimi acp` 切到 KAP：
//! - `kimi acp` 不暴露 `steer` 且在回合运行中对 `session/prompt` 返回 -32600，导致对话界面只能排队；
//! - KAP 原生支持回合中 `POST /api/v1/sessions/{id}/steer` 直接插话、独立 `plan_mode` 切换、结构化
//!   审批/提问、错误直报（不必读 `wire.jsonl` 猜静默失败）以及 `title/generate`。
//! - 延续「一会话一进程」：多账号（`KIMI_CODE_HOME`）、中转（`KIMI_MODEL_*`）、代理与每会话独立的
//!   Meowo MCP scoped token（`MEOWO_PTY_TOKEN`）全部天然隔离。

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use meowo_protocol::broker::{ApprovalDecision, ApprovalRequest};
use meowo_protocol::journal::JournalTurnState;
use serde_json::{json, Map, Value};

use super::failure::{self, Kind};
use super::kimi_journal::KimiJournal;
use super::ws_client::{self, WsReader, WsWriter};

/// 启动 `kimi web --port 0 --json` 等待首行就绪 JSON 的上限（冷启动通常 ~1.2s，含 MCP 初始化放宽至 60s）。
const STARTUP_TIMEOUT: Duration = Duration::from_secs(60);
/// 常规 REST 调用超时。
const HTTP_TIMEOUT: Duration = Duration::from_secs(60);
/// 优雅关停超时：超时直接走进程树清理，不拖慢退出。
const SHUTDOWN_TIMEOUT: Duration = Duration::from_millis(1500);
/// 权限卡、提问卡不设等待上限，与 Claude / Codex / ACP 宿主口径一致（decisions D9）。
const NO_DEADLINE: Duration = Duration::MAX;
/// stderr 环形缓冲上限。
const STDERR_TAIL_BYTES: usize = 4096;
/// 提问卡前缀（与 `acp/session.rs`、`codex.rs` 保持一致）。
const QUESTION_PREFIX: &str = "chat-q-";
/// KAP 业务错误码：会话不存在 / 被另一进程占用。
const KAP_SESSION_NOT_FOUND: i64 = 40401;
const KAP_SESSION_OCCUPIED: i64 = 40931;

/// KAP 本地服务连接信息（取自 `kimi web --port 0 --json` 首行 stdout）。
#[derive(Clone)]
struct KapEndpoint {
    origin: String,
    ws_url: String,
    token: String,
}

/// 同步 HTTP 客户端：专连本机 `127.0.0.1`，绝不走系统代理。
#[derive(Clone)]
struct KapHttp {
    agent: ureq::Agent,
    origin: String,
    token: String,
}

#[derive(Debug)]
struct KapError {
    code: Option<i64>,
    http_status: Option<u16>,
    message: String,
}

impl KapError {
    fn plain(msg: impl Into<String>) -> Self {
        Self { code: None, http_status: None, message: msg.into() }
    }

    fn kind(&self) -> Kind {
        if matches!(self.http_status, Some(401 | 403)) {
            return Kind::Auth;
        }
        failure::classify(&self.message)
    }

    fn user_message(&self) -> String {
        if self.code == Some(KAP_SESSION_OCCUPIED) {
            return "这条 Kimi 会话正被另一个窗口（如 Kimi Desktop 或终端）占用，请先关闭那边再试".into();
        }
        self.message.clone()
    }
}

impl std::fmt::Display for KapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.user_message())
    }
}

impl KapHttp {
    fn new(ep: &KapEndpoint) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(5))
            .timeout(HTTP_TIMEOUT)
            .build();
        Self { agent, origin: ep.origin.clone(), token: ep.token.clone() }
    }

    fn get(&self, path: &str) -> Result<Value, KapError> {
        let url = format!("{}{path}", self.origin);
        let req = self.agent.get(&url).set("Authorization", &format!("Bearer {}", self.token));
        self.finish(req.call())
    }

    fn post(&self, path: &str, body: &Value) -> Result<Value, KapError> {
        let url = format!("{}{path}", self.origin);
        let req = self
            .agent
            .post(&url)
            .set("Authorization", &format!("Bearer {}", self.token))
            .set("Content-Type", "application/json");
        self.finish(req.send_json(body.clone()))
    }

    fn patch(&self, path: &str, body: &Value) -> Result<Value, KapError> {
        let url = format!("{}{path}", self.origin);
        let req = self
            .agent
            .request("PATCH", &url)
            .set("Authorization", &format!("Bearer {}", self.token))
            .set("Content-Type", "application/json");
        self.finish(req.send_json(body.clone()))
    }

    fn shutdown_best_effort(&self) {
        let short = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_millis(500))
            .timeout(SHUTDOWN_TIMEOUT)
            .build();
        let url = format!("{}/api/v1/shutdown", self.origin);
        let _ = short
            .post(&url)
            .set("Authorization", &format!("Bearer {}", self.token))
            .call();
    }

    fn finish(&self, res: Result<ureq::Response, ureq::Error>) -> Result<Value, KapError> {
        match res {
            Ok(resp) => {
                let status = resp.status();
                let body: Value = resp
                    .into_json()
                    .map_err(|e| KapError { code: None, http_status: Some(status), message: format!("解析 KAP 响应失败：{e}") })?;
                unwrap_envelope(body, status)
            }
            Err(ureq::Error::Status(status, resp)) => {
                if let Ok(body) = resp.into_json::<Value>() {
                    return unwrap_envelope(body, status);
                }
                Err(KapError { code: None, http_status: Some(status), message: format!("KAP 请求失败（HTTP {status}）") })
            }
            Err(ureq::Error::Transport(e)) => Err(KapError::plain(format!("无法连接 Kimi 本地服务：{e}"))),
        }
    }
}

fn unwrap_envelope(body: Value, status: u16) -> Result<Value, KapError> {
    let code = body["code"].as_i64();
    if code == Some(0) {
        return Ok(body["data"].clone());
    }
    let msg = body["msg"].as_str().unwrap_or("Kimi 请求失败").trim();
    let detail = body["details"]
        .as_array()
        .and_then(|arr| arr.first())
        .and_then(|d| d["message"].as_str())
        .filter(|m| !m.is_empty());
    let message = match detail {
        Some(d) if !msg.contains(d) => format!("{msg}（{d}）"),
        _ => msg.to_string(),
    };
    Err(KapError { code, http_status: Some(status), message })
}

/// 子进程 stderr 末尾环形缓冲。
#[derive(Clone, Default)]
struct StderrTail {
    buf: Arc<Mutex<VecDeque<u8>>>,
    ended: Arc<AtomicBool>,
}

impl StderrTail {
    fn follow(mut reader: impl Read + Send + 'static) -> Self {
        let tail = Self::default();
        let sink = tail.clone();
        let spawned = std::thread::Builder::new().name("kimi-kap-stderr".into()).spawn(move || {
            let mut chunk = [0u8; 1024];
            loop {
                match reader.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => sink.push(&chunk[..n]),
                }
            }
            sink.ended.store(true, Ordering::Release);
        });
        if spawned.is_err() {
            tail.ended.store(true, Ordering::Release);
        }
        tail
    }

    fn push(&self, bytes: &[u8]) {
        if let Ok(mut buf) = self.buf.lock() {
            buf.extend(bytes);
            let over = buf.len().saturating_sub(STDERR_TAIL_BYTES);
            buf.drain(..over);
        }
    }

    fn settled_text(&self, wait: Duration) -> String {
        let until = Instant::now() + wait;
        while !self.ended.load(Ordering::Acquire) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        let bytes: Vec<u8> = self.buf.lock().map(|b| b.iter().copied().collect()).unwrap_or_default();
        crate::redact::redact(String::from_utf8_lossy(&bytes).trim_start_matches('\u{FFFD}').trim())
    }
}

/// 内存中跟踪的 Kimi 主 agent 设置与状态（来自 WS `agent` 帧与 `/profile` 回包）。
#[derive(Debug, Default, Clone)]
struct AgentState {
    status: String,
    model: Option<String>,
    thinking: Option<String>,
    permission_mode: Option<String>,
    plan_mode: bool,
    profile_revision: Option<i64>,
}

impl AgentState {
    /// 按 KAP `profile_revision` 单调递增应用设置字段，避免 HTTP 响应与 WS 帧乱序覆盖。
    fn apply(&mut self, obj: &Value) {
        if let Some(status) = obj["status"].as_str() {
            self.status = status.to_string();
        }
        let rev = obj["profile_revision"].as_i64();
        let accept_settings = match (self.profile_revision, rev) {
            (Some(cur), Some(next)) => next >= cur,
            _ => true,
        };
        if accept_settings {
            if let Some(next) = rev {
                self.profile_revision = Some(next);
            }
            if let Some(m) = obj["model"].as_str().filter(|s| !s.is_empty()) {
                self.model = Some(m.to_string());
            }
            if let Some(t) = obj["thinking"].as_str().filter(|s| !s.is_empty()) {
                self.thinking = Some(t.to_string());
            }
            if let Some(p) = obj["permission_mode"].as_str().filter(|s| !s.is_empty()) {
                self.permission_mode = Some(p.to_string());
            }
            if let Some(plan) = obj["plan_mode"].as_bool() {
                self.plan_mode = plan;
            }
        }
    }
}

struct KimiKapSession {
    child: Mutex<Child>,
    pid: u32,
    http: KapHttp,
    ws_writer: WsWriter,
    kap_session_id: String,
    broker: crate::pty::PtyBroker,
    app: tauri::AppHandle,
    stderr: StderrTail,
    stopping: AtomicBool,
    mcp_token: Option<String>,
    /// 本会话可用的模型目录原包（WS `agent` 更新当前值时复用）。
    models_raw: Mutex<Value>,
    /// 技能名 → 路径（斜杠命令激活技能用）。
    skills: Mutex<HashMap<String, String>>,
    agent: Mutex<AgentState>,
    journal: Mutex<KimiJournal>,
    /// KAP `interaction_id` → Meowo 审批表 `request_id`（避免重复挂卡，且 `ended` 时精确撤卡）。
    open_interactions: Mutex<HashMap<String, String>>,
    prompt_seq: AtomicU64,
    titled: super::title::TitleGate,
}

impl KimiKapSession {
    fn is_busy(&self) -> bool {
        let j_busy = self.journal.lock().is_ok_and(|j| j.is_running());
        let a_busy = self.agent.lock().is_ok_and(|a| a.status == "running");
        j_busy || a_busy
    }

    fn cancel_open_cards(&self) {
        let ids: Vec<String> = self
            .open_interactions
            .lock()
            .map(|mut m| m.drain().map(|(_, rid)| rid).collect())
            .unwrap_or_default();
        for rid in ids {
            self.broker.cancel_external_approval(&rid);
        }
    }
}

fn sessions() -> &'static Mutex<HashMap<i64, Arc<KimiKapSession>>> {
    static S: OnceLock<Mutex<HashMap<i64, Arc<KimiKapSession>>>> = OnceLock::new();
    S.get_or_init(Mutex::default)
}

fn get(session_id: i64) -> Option<Arc<KimiKapSession>> {
    sessions().lock().ok()?.get(&session_id).cloned()
}

/// 已启动、尚未挂上会话表的 `kimi web --port 0 --json` 子进程。
struct Launched {
    child: Child,
    pid: u32,
    endpoint: KapEndpoint,
    http: KapHttp,
    stderr: StderrTail,
    mcp_token: Option<String>,
    broker: crate::pty::PtyBroker,
}

impl Launched {
    fn kill(&mut self) {
        self.http.shutdown_best_effort();
        crate::proc::kill_descendants(self.pid);
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(token) = self.mcp_token.take() {
            self.broker.revoke_chat_token(&token);
        }
    }

    fn abort_msg(&mut self, what: &str, err: &KapError) -> String {
        self.kill();
        let tail = self.stderr.settled_text(Duration::from_millis(400));
        if tail.is_empty() {
            format!("Kimi {what}：{err}")
        } else {
            format!("Kimi {what}：{err}\n{}", tail_chars(&tail, 400))
        }
    }
}

fn tail_chars(text: &str, n: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    chars[chars.len().saturating_sub(n)..].iter().collect()
}

fn issue_mcp_token(broker: &crate::pty::PtyBroker, owner: Option<i64>) -> Option<(String, String)> {
    let owner = owner
        .unwrap_or_else(|| i64::MIN / 2 - i64::from(std::process::id()) - (crate::now_ms() & 0xFFFF_FFFF));
    crate::redact::issue_chat_token(broker, owner)
}

/// 启动 `kimi web --port 0 --json` 并等待首行 stdout JSON。
fn launch(
    broker: &crate::pty::PtyBroker,
    exe: &str,
    cwd: &str,
    env: &[(String, String)],
    owner: Option<i64>,
) -> Result<Launched, String> {
    let mut cmd = Command::new(exe);
    cmd.args(["web", "--port", "0", "--json"])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::clean_env::strip_inherited_agent_env_cmd(&mut cmd, true);
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.env("KIMI_CODE_NO_AUTO_UPDATE", "1");
    // 托管终端的 hook 端点不给对话进程；权限与状态全部走 KAP 协议。
    cmd.env_remove(meowo_reporter::hook_http::ENV_PORT)
        .env_remove(meowo_reporter::hook_http::ENV_TOKEN)
        .env(meowo_agent::acp::CHAT_HOST_ENV, "1");
    let mcp_token = issue_mcp_token(broker, owner);
    match &mcp_token {
        Some((endpoint, token)) => {
            cmd.env("MEOWO_PTY_ENDPOINT", endpoint)
                .env("MEOWO_PTY_TOKEN", token)
                .env("MEOWO_PTY_PROTOCOL", meowo_protocol::broker::CURRENT_PROTOCOL_VERSION.to_string());
        }
        None => {
            cmd.env_remove("MEOWO_PTY_ENDPOINT").env_remove("MEOWO_PTY_TOKEN");
        }
    }
    let revoke = || {
        if let Some((_, token)) = &mcp_token {
            broker.revoke_chat_token(token);
        }
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            revoke();
            return Err(format!("启动 {exe} web 失败：{e}"));
        }
    };
    let pid = child.id();
    crate::chat_orphans::bind_to_app(&child);
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        let _ = child.kill();
        revoke();
        return Err("拿不到 Kimi 服务的标准输出".into());
    };
    let stderr_tail = StderrTail::follow(stderr);

    // 读线程读取第一行就绪 JSON，之后持续排空 stdout 防止管道写满阻塞子进程。
    let (tx, rx) = std::sync::mpsc::channel::<Result<String, String>>();
    let _ = std::thread::Builder::new().name("kimi-kap-stdout".into()).spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut first = String::new();
        match reader.read_line(&mut first) {
            Ok(0) => {
                let _ = tx.send(Err("Kimi 服务启动后立刻退出".into()));
                return;
            }
            Ok(_) => {
                let _ = tx.send(Ok(first));
            }
            Err(e) => {
                let _ = tx.send(Err(format!("读取 Kimi 服务启动信息失败：{e}")));
                return;
            }
        }
        let mut sink = [0u8; 1024];
        while matches!(reader.read(&mut sink), Ok(n) if n > 0) {}
    });

    let line = match rx.recv_timeout(STARTUP_TIMEOUT) {
        Ok(Ok(line)) => line,
        Ok(Err(msg)) => {
            let _ = child.kill();
            let _ = child.wait();
            revoke();
            let tail = stderr_tail.settled_text(Duration::from_millis(400));
            return Err(if tail.is_empty() { msg } else { format!("{msg}\n{}", tail_chars(&tail, 400)) });
        }
        Err(_) => {
            crate::proc::kill_descendants(pid);
            let _ = child.kill();
            let _ = child.wait();
            revoke();
            let tail = stderr_tail.settled_text(Duration::from_millis(400));
            return Err(if tail.is_empty() {
                "等待 Kimi 本地服务启动超时".into()
            } else {
                format!("等待 Kimi 本地服务启动超时\n{}", tail_chars(&tail, 400))
            });
        }
    };

    let endpoint = parse_ready_line(&line).inspect_err(|_| {
        crate::proc::kill_descendants(pid);
        let _ = child.kill();
        let _ = child.wait();
        revoke();
    })?;
    let http = KapHttp::new(&endpoint);
    Ok(Launched {
        child,
        pid,
        endpoint,
        http,
        stderr: stderr_tail,
        mcp_token: mcp_token.map(|(_, t)| t),
        broker: broker.clone(),
    })
}

fn parse_ready_line(line: &str) -> Result<KapEndpoint, String> {
    let v: Value = serde_json::from_str(line.trim()).map_err(|e| format!("Kimi 服务就绪输出格式异常：{e}"))?;
    let origin = v["origin"].as_str().filter(|s| !s.is_empty()).ok_or("Kimi 服务缺少 origin")?;
    let ws_url = v["ws_url"].as_str().filter(|s| !s.is_empty()).ok_or("Kimi 服务缺少 ws_url")?;
    let token = v["token"].as_str().filter(|s| !s.is_empty()).ok_or("Kimi 服务缺少 token")?;
    Ok(KapEndpoint { origin: origin.into(), ws_url: ws_url.into(), token: token.into() })
}

/// 启动选择 → KAP `agent_config` 对象。空时返回 None。
fn selections_to_agent_config(selections: &HashMap<String, String>) -> Option<Value> {
    let mut cfg = Map::new();
    if let Some(perm) = selections.get("permission").filter(|p| matches!(p.as_str(), "manual" | "yolo" | "auto")) {
        cfg.insert("permission_mode".into(), json!(perm));
    }
    if let Some(work) = selections.get("work") {
        if work == "plan" {
            cfg.insert("plan_mode".into(), json!(true));
        } else if work == "default" {
            cfg.insert("plan_mode".into(), json!(false));
        }
    }
    if let Some(model) = selections.get("model").filter(|m| !m.trim().is_empty()) {
        cfg.insert("model".into(), json!(model));
    }
    if let Some(effort) = selections.get("effort").filter(|e| !e.trim().is_empty()) {
        cfg.insert("thinking".into(), json!(effort));
    }
    (!cfg.is_empty()).then_some(Value::Object(cfg))
}

/// 创建会话请求体。若为虚拟工作区（存在附加目录），先在 KAP 上创建/补齐对应 workspace 的 `additional_dirs`。
fn build_create_session_body(http: &KapHttp, cwd: &str, selections: &HashMap<String, String>) -> Value {
    let mut body = Map::new();
    let extra_dirs: Vec<String> = crate::workspace::grant_dirs(Some(cwd))
        .into_iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    if !extra_dirs.is_empty() {
        if let Some(wid) = ensure_workspace_with_dirs(http, cwd, &extra_dirs) {
            body.insert("workspace_id".into(), json!(wid));
        } else {
            body.insert("workspace_root".into(), json!(cwd));
        }
    } else {
        body.insert("workspace_root".into(), json!(cwd));
    }
    if let Some(cfg) = selections_to_agent_config(selections) {
        body.insert("agent_config".into(), cfg);
    }
    Value::Object(body)
}

fn norm_path(p: &str) -> String {
    let s = p.replace('\\', "/").trim_end_matches('/').to_string();
    if cfg!(windows) { s.to_ascii_lowercase() } else { s }
}

fn ensure_workspace_with_dirs(http: &KapHttp, cwd: &str, extra_dirs: &[String]) -> Option<String> {
    let want = norm_path(cwd);
    if let Ok(list) = http.get("/api/v1/workspaces") {
        if let Some(items) = list["items"].as_array() {
            if let Some(found) = items.iter().find(|w| w["root"].as_str().is_some_and(|r| norm_path(r) == want)) {
                if let Some(id) = found["id"].as_str() {
                    let _ = http.patch(&format!("/api/v1/workspaces/{id}"), &json!({"additional_dirs": extra_dirs}));
                    return Some(id.to_string());
                }
            }
        }
    }
    let created = http
        .post("/api/v1/workspaces", &json!({"root": cwd, "additional_dirs": extra_dirs}))
        .ok()?;
    created["id"].as_str().map(str::to_string)
}

/// 挂上会话表、建立 WS 订阅、拉取模型与技能目录，并启动 WS 后台读线程。
fn register(
    app: &tauri::AppHandle,
    broker: &crate::pty::PtyBroker,
    mut launched: Launched,
    sid: i64,
    kap_id: String,
    titled: bool,
) -> Result<(), String> {
    let (ws_reader, ws_writer) =
        ws_client::connect(&launched.endpoint.ws_url, &launched.endpoint.token, Duration::from_secs(10)).map_err(|e| {
            launched.kill();
            format!("连接 Kimi 事件流失败：{e}")
        })?;
    let sub = json!({
        "type": "subscribe",
        "request_id": format!("sub-{sid}"),
        "session_id": kap_id,
        "agent_ids": ["main"],
    });
    if let Err(e) = ws_writer.send_text(&sub.to_string()) {
        ws_writer.close();
        launched.kill();
        return Err(format!("订阅 Kimi 会话事件失败：{e}"));
    }

    let Launched { child, pid, http, stderr, mcp_token, .. } = launched;
    if let Some(token) = &mcp_token {
        broker.rebind_chat_token(token, sid);
    }
    super::commands::forget(sid);
    super::options::forget(sid);

    let models_raw = http.get("/api/v1/models").unwrap_or(Value::Null);
    if let Some(opts) = super::options::kap_models(&models_raw, None, None) {
        super::options::set(sid, opts);
    }
    let skills_raw = http
        .get(&format!("/api/v1/sessions/{kap_id}/skills"))
        .unwrap_or(Value::Null);
    super::commands::set(sid, super::commands::kap_skills(&skills_raw));
    let skill_paths = super::commands::kap_skill_paths(&skills_raw);

    let session = Arc::new(KimiKapSession {
        child: Mutex::new(child),
        pid,
        http,
        ws_writer,
        kap_session_id: kap_id,
        broker: broker.clone(),
        app: app.clone(),
        stderr,
        stopping: AtomicBool::new(false),
        mcp_token,
        models_raw: Mutex::new(models_raw),
        skills: Mutex::new(skill_paths),
        agent: Mutex::default(),
        journal: Mutex::new(KimiJournal::new()),
        open_interactions: Mutex::default(),
        prompt_seq: AtomicU64::new(0),
        titled: super::title::TitleGate::new(titled),
    });

    if let Ok(mut table) = sessions().lock() {
        table.insert(sid, session.clone());
        super::adapter::bind(sid, super::adapter::Kind::KimiKap);
    }
    spawn_ws_loop(app.clone(), sid, session, ws_reader);
    crate::watch::emit_board_changed(app, "kimi-kap-start");
    Ok(())
}

/// 新建 Kimi KAP 对话会话。
pub(crate) fn start(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    exe: &str,
    cwd: &str,
    env: &[(String, String)],
    selections: &HashMap<String, String>,
) -> Result<i64, String> {
    let mut launched = launch(&broker, exe, cwd, env, None)?;
    let body = build_create_session_body(&launched.http, cwd, selections);
    let created = match launched.http.post("/api/v1/sessions", &body) {
        Ok(v) => v,
        Err(e) => return Err(launched.abort_msg("建会话失败", &e)),
    };
    let Some(kap_id) = created["id"].as_str().filter(|s| !s.is_empty()).map(str::to_string) else {
        launched.kill();
        return Err("Kimi 建会话没有返回会话 id".into());
    };
    let sid = match super::session::create_row("kimi", cwd, &kap_id, launched.pid, env) {
        Ok(sid) => sid,
        Err(e) => {
            launched.kill();
            return Err(e);
        }
    };
    crate::journal::mark_native(sid);
    register(&app, &broker, launched, sid, kap_id, false)?;
    Ok(sid)
}

/// 重新打开已结束的 Kimi 对话会话，沿用原会话行 `sid`。
#[allow(clippy::too_many_arguments)]
pub(crate) fn reopen(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    sid: i64,
    exe: &str,
    prior_id: &str,
    cwd: &str,
    env: &[(String, String)],
    selections: &HashMap<String, String>,
) -> Result<(), String> {
    if get(sid).is_some() {
        return Err("这条对话还开着".into());
    }
    let fail = |kind: Kind, msg: String| -> String {
        failure::report(sid, kind, msg.clone(), None);
        msg
    };
    let mut launched = launch(&broker, exe, cwd, env, Some(sid)).map_err(|m| fail(Kind::Other, m))?;
    let (kap_id, rebound) = match launched.http.get(&format!("/api/v1/sessions/{prior_id}")) {
        Ok(_) => (prior_id.to_string(), false),
        Err(e) if e.code == Some(KAP_SESSION_NOT_FOUND) && !exchanged_turns(sid) => {
            let body = build_create_session_body(&launched.http, cwd, selections);
            match launched.http.post("/api/v1/sessions", &body) {
                Ok(v) => match v["id"].as_str().filter(|s| !s.is_empty()) {
                    Some(id) => (id.to_string(), true),
                    None => {
                        launched.kill();
                        return Err(fail(Kind::Other, "Kimi 建会话没有返回会话 id".into()));
                    }
                },
                Err(e2) => {
                    let kind = e2.kind();
                    return Err(fail(kind, launched.abort_msg("建会话失败", &e2)));
                }
            }
        }
        Err(e) => {
            let kind = e.kind();
            return Err(fail(kind, launched.abort_msg("会话没能恢复", &e)));
        }
    };
    if !rebound {
        if let Some(cfg) = selections_to_agent_config(selections) {
            if let Err(e) = launched.http.post(&format!("/api/v1/sessions/{kap_id}/profile"), &json!({"agent_config": cfg})) {
                let kind = e.kind();
                return Err(fail(kind, launched.abort_msg("同步会话设置失败", &e)));
            }
        }
    }
    let row = if rebound { super::rebind_row(sid, &kap_id) } else { Ok(()) }
        .and_then(|_| super::revive_row(sid, launched.pid));
    if let Err(e) = row {
        launched.kill();
        return Err(fail(Kind::Other, format!("会话没能恢复：{e}")));
    }
    failure::clear(sid);
    let titled = super::title::agent_has_title("kimi", cwd, &kap_id) || !super::title::still_provisional(sid);
    register(&app, &broker, launched, sid, kap_id, titled).map_err(|m| fail(Kind::Other, m))
}

fn exchanged_turns(sid: i64) -> bool {
    crate::open_store(&crate::db_path())
        .ok()
        .and_then(|store| store.session_header(sid).ok())
        .is_none_or(|h| h.last_user_text.is_some() || h.last_ai_text.is_some())
}

/// 分叉会话：`POST /api/v1/sessions/{from_id}:fork`。
pub(crate) fn fork(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    exe: &str,
    cwd: &str,
    env: &[(String, String)],
    selections: &HashMap<String, String>,
    from_id: &str,
) -> Result<i64, String> {
    let mut launched = launch(&broker, exe, cwd, env, None)?;
    let forked = match launched.http.post(&format!("/api/v1/sessions/{from_id}:fork"), &json!({})) {
        Ok(v) => v,
        Err(e) => return Err(launched.abort_msg("分叉对话失败", &e)),
    };
    let Some(new_id) = forked["id"].as_str().filter(|s| !s.is_empty()).map(str::to_string) else {
        launched.kill();
        return Err("Kimi 分叉对话没有返回新会话 id".into());
    };
    if let Some(cfg) = selections_to_agent_config(selections) {
        let _ = launched
            .http
            .post(&format!("/api/v1/sessions/{new_id}/profile"), &json!({"agent_config": cfg}));
    }
    let sid = match super::session::create_row("kimi", cwd, &new_id, launched.pid, env) {
        Ok(sid) => sid,
        Err(e) => {
            launched.kill();
            return Err(e);
        }
    };
    register(&app, &broker, launched, sid, new_id, false)?;
    Ok(sid)
}

/// 会话进行中实时切权限档 / 计划模式 / 模型 / 思考档。
pub(crate) fn apply_profile(
    session_id: i64,
    permission: Option<&str>,
    plan: Option<bool>,
    model: Option<&str>,
    effort: Option<&str>,
) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    let mut cfg = Map::new();
    if let Some(p) = permission.filter(|p| matches!(*p, "manual" | "yolo" | "auto")) {
        cfg.insert("permission_mode".into(), json!(p));
    }
    if let Some(plan) = plan {
        cfg.insert("plan_mode".into(), json!(plan));
    }
    if let Some(m) = model.filter(|m| !m.trim().is_empty()) {
        cfg.insert("model".into(), json!(m));
    }
    if let Some(e) = effort.filter(|e| !e.trim().is_empty()) {
        cfg.insert("thinking".into(), json!(e));
    }
    if cfg.is_empty() {
        return Ok(());
    }
    let data = session
        .http
        .post(&format!("/api/v1/sessions/{}/profile", session.kap_session_id), &json!({"agent_config": cfg}))
        .map_err(|e| format!("Kimi 切换设置失败：{e}"))?;
    if data["agent"].is_object() {
        sync_agent_state(session_id, &session, &data["agent"]);
    }
    Ok(())
}

/// 底栏读取：返回 Kimi 报回的当前权限档与计划模式。
pub(crate) fn reported_modes(session_id: i64) -> Vec<(String, String)> {
    let Some(session) = get(session_id) else { return Vec::new() };
    let Ok(agent) = session.agent.lock() else { return Vec::new() };
    let mut out = Vec::new();
    if let Some(perm) = agent.permission_mode.as_ref() {
        out.push(("permission".into(), perm.clone()));
    }
    out.push(("work".into(), if agent.plan_mode { "plan".into() } else { "default".into() }));
    out
}

/// 发一句话：空闲时走 `/prompts`，回合进行中直接走 `/steer`（不排队真插话）。
pub(crate) fn prompt(app: tauri::AppHandle, session_id: i64, text: String) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    // 先把旧会话的 CLI 历史导入一次，避免新消息占掉日志。
    crate::chat::ensure_journal_for(session_id);
    sync_stored_options(&session, session_id);

    // 识别斜杠命令（/compact、/undo、/skill）：KAP 将它们暴露为独立端点。
    if let Some(handled) = try_slash_command(&app, &session, session_id, &text)? {
        if handled {
            return Ok(());
        }
    }

    let busy = session.is_busy();
    let seq = session.prompt_seq.fetch_add(1, Ordering::Relaxed) + 1;
    let prompt_id = format!("meowo-{}-{seq}", crate::now_ms());

    if let Ok(store) = crate::open_store(&crate::db_path()) {
        let now = crate::now_ms();
        let _ = store.on_user_prompt(session_id, &text, now);
        let _ = store.set_last_user_text(session_id, &text, now);
        let _ = store.set_session_status(session_id, meowo_store::SessionStatus::Running, now);
    }
    if let Ok(mut j) = session.journal.lock() {
        let outs = j.on_local_prompt(&prompt_id, &text);
        drop(j);
        crate::journal::write_outs(&app, session_id, outs);
    }
    crate::watch::emit_board_changed(&app, "kimi-kap-prompt");
    request_title(&app, session_id, &session, &text);

    // 异步投递 REST 请求，让 UI 立刻返回；若竞态导致 `/prompts` 进了排队，再紧跟 `/prompts:steer` 立刻插进当前回合。
    let s = session.clone();
    let app_bg = app.clone();
    std::thread::Builder::new()
        .name("kimi-kap-send".into())
        .spawn(move || {
            let payload = json!({
                "prompt_id": prompt_id,
                "content": [{"type": "text", "text": text}],
            });
            let path = if busy {
                format!("/api/v1/sessions/{}/steer", s.kap_session_id)
            } else {
                format!("/api/v1/sessions/{}/prompts", s.kap_session_id)
            };
            match s.http.post(&path, &payload) {
                Ok(resp) => {
                    if !busy && resp["status"].as_str() == Some("queued") {
                        let _ = s.http.post(
                            &format!("/api/v1/sessions/{}/prompts:steer", s.kap_session_id),
                            &json!({"prompt_ids": [prompt_id]}),
                        );
                    }
                }
                Err(e) => {
                    failure::report(session_id, e.kind(), format!("Kimi 发送失败：{e}"), None);
                    crate::watch::emit_board_changed(&app_bg, "kimi-kap-send-err");
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// 每次发消息前核对存档里的模型、思考档、权限、计划开关，有差异就同步给 KAP。
fn sync_stored_options(session: &KimiKapSession, sid: i64) {
    let stored = crate::session_settings::stored_selections_of(sid);
    let cur = session.agent.lock().map(|a| a.clone()).unwrap_or_default();
    let mut patch = Map::new();
    if let Some(m) = stored.get("model").filter(|m| !m.is_empty() && cur.model.as_deref() != Some(m.as_str())) {
        patch.insert("model".into(), json!(m));
    }
    if let Some(e) = stored.get("effort").filter(|e| !e.is_empty() && cur.thinking.as_deref() != Some(e.as_str())) {
        patch.insert("thinking".into(), json!(e));
    }
    if let Some(p) = stored
        .get("permission")
        .filter(|p| matches!(p.as_str(), "manual" | "yolo" | "auto") && cur.permission_mode.as_deref() != Some(p.as_str()))
    {
        patch.insert("permission_mode".into(), json!(p));
    }
    if let Some(w) = stored.get("work") {
        let want_plan = w == "plan";
        if (w == "plan" || w == "default") && cur.plan_mode != want_plan {
            patch.insert("plan_mode".into(), json!(want_plan));
        }
    }
    if !patch.is_empty() {
        if let Ok(data) = session
            .http
            .post(&format!("/api/v1/sessions/{}/profile", session.kap_session_id), &json!({"agent_config": patch}))
        {
            if data["agent"].is_object() {
                sync_agent_state(sid, session, &data["agent"]);
            }
        }
    }
}

/// 斜杠命令路由：命中并已处理返回 `Ok(true)`，交给普通发送返回 `Ok(false)`。
fn try_slash_command(
    app: &tauri::AppHandle,
    session: &Arc<KimiKapSession>,
    sid: i64,
    raw: &str,
) -> Result<Option<bool>, String> {
    let trimmed = raw.trim();
    let Some(rest) = trimmed.strip_prefix('/') else {
        return Ok(None);
    };
    let (cmd, args) = match rest.split_once(char::is_whitespace) {
        Some((c, a)) => (c, a.trim()),
        None => (rest, ""),
    };
    let lower = cmd.to_ascii_lowercase();
    if lower == "compact" {
        let mut body = Map::new();
        if !args.is_empty() {
            body.insert("instruction".into(), json!(args));
        }
        session
            .http
            .post(&format!("/api/v1/sessions/{}:compact", session.kap_session_id), &Value::Object(body))
            .map_err(|e| format!("Kimi 压缩上下文失败：{e}"))?;
        return Ok(Some(true));
    }
    if lower == "undo" {
        let turn_id = resolve_last_turn_id(session)?;
        session
            .http
            .post(&format!("/api/v1/sessions/{}:undo", session.kap_session_id), &json!({"turn_id": turn_id}))
            .map_err(|e| format!("Kimi 撤回失败：{e}"))?;
        crate::journal::put_now(
            app,
            sid,
            format!("kap:undo-{}", crate::now_ms()),
            None,
            meowo_protocol::journal::JournalBody::Status {
                text: "已撤回上一轮对话".into(),
                label: Some("撤回".into()),
                presentation: "notice".into(),
            },
        );
        return Ok(Some(true));
    }
    let skill_hit = session
        .skills
        .lock()
        .ok()
        .and_then(|map| map.keys().find(|k| k.eq_ignore_ascii_case(cmd)).cloned());
    if let Some(skill_name) = skill_hit {
        let mut body = Map::new();
        if !args.is_empty() {
            body.insert("args".into(), json!(args));
        }
        let encoded = percent_encoding::utf8_percent_encode(&skill_name, percent_encoding::NON_ALPHANUMERIC).to_string();
        session
            .http
            .post(
                &format!("/api/v1/sessions/{}/skills/{encoded}:activate", session.kap_session_id),
                &Value::Object(body),
            )
            .map_err(|e| format!("激活技能 /{skill_name} 失败：{e}"))?;
        return Ok(Some(true));
    }
    Ok(Some(false))
}

fn resolve_last_turn_id(session: &KimiKapSession) -> Result<String, String> {
    if let Ok(j) = session.journal.lock() {
        if let Some(id) = j.active_turn_id() {
            return Ok(id.to_string());
        }
    }
    let data = session
        .http
        .get(&format!("/api/v1/sessions/{}/agents/main/turns?page_size=5", session.kap_session_id))
        .map_err(|e| format!("查询最近回合失败：{e}"))?;
    data["turns"]
        .as_array()
        .and_then(|arr| arr.last())
        .and_then(|t| t["turn_id"].as_str())
        .map(str::to_string)
        .ok_or_else(|| "当前没有可撤回的回合".into())
}

/// 中断当前回合：`POST /api/v1/sessions/{id}:cancel`。
pub(crate) fn cancel(session_id: i64) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    session.cancel_open_cards();
    session
        .http
        .post(&format!("/api/v1/sessions/{}:cancel", session.kap_session_id), &json!({"include_background": true}))
        .map_err(|e| format!("中断 Kimi 回合失败：{e}"))?;
    Ok(())
}

/// 停止 Kimi 对话进程并收尾会话行。
pub(crate) fn stop(session_id: i64) -> Result<(), String> {
    let Some(session) = sessions().lock().ok().and_then(|mut t| t.remove(&session_id)) else {
        return Ok(());
    };
    super::adapter::unbind(session_id, super::adapter::Kind::KimiKap);
    session.stopping.store(true, Ordering::Release);
    session.cancel_open_cards();
    session.ws_writer.close();
    session.http.shutdown_best_effort();
    crate::proc::kill_descendants(session.pid);
    if let Ok(mut child) = session.child.lock() {
        let _ = child.kill();
        let _ = child.wait();
    }
    if let Some(token) = &session.mcp_token {
        session.broker.revoke_chat_token(token);
    }
    super::commands::forget(session_id);
    super::options::forget(session_id);
    if let Ok(mut j) = session.journal.lock() {
        let outs = j.on_closed(crate::now_ms(), JournalTurnState::Interrupted);
        drop(j);
        crate::journal::write_outs(&session.app, session_id, outs);
    }
    if let Ok(store) = crate::open_store(&crate::db_path()) {
        let _ = store.end_session(session_id, crate::now_ms());
    }
    crate::watch::emit_board_changed(&session.app, "kimi-kap-stop");
    Ok(())
}

/// 首句发出后调用 KAP 原生 `POST /api/v1/sessions/{id}/title/generate` 起标题。
fn request_title(app: &tauri::AppHandle, sid: i64, session: &Arc<KimiKapSession>, text: &str) {
    if !session.titled.begin() {
        return;
    }
    if super::title::description(None, text).is_none() {
        session.titled.skip();
        return;
    }
    let (app, s) = (app.clone(), session.clone());
    let spawned = std::thread::Builder::new().name("kimi-kap-title".into()).spawn(move || {
        // 稍微等首句落盘再触发生成，避免会话尚无首条记录时被拒。
        std::thread::sleep(Duration::from_millis(800));
        let path = format!("/api/v1/sessions/{}/title/generate", s.kap_session_id);
        match s.http.post(&path, &json!({})) {
            Ok(data) => {
                let raw = data["title"].as_str().or_else(|| data["session"]["title"].as_str()).unwrap_or("");
                match super::title::clean(raw) {
                    Some(title) => super::title::adopt(&app, sid, &title),
                    None => s.titled.failed(),
                }
            }
            Err(_) => s.titled.failed(),
        }
    });
    if spawned.is_err() {
        session.titled.failed();
    }
}

/// WS 事件主循环：接收全部实时帧并分派给 journal / 状态 / 交互卡。
fn spawn_ws_loop(app: tauri::AppHandle, sid: i64, session: Arc<KimiKapSession>, mut reader: WsReader) {
    let _ = std::thread::Builder::new().name("kimi-kap-ws".into()).spawn(move || {
        while let Ok(Some(text)) = reader.read_text() {
            if let Ok(frame) = serde_json::from_str::<Value>(&text) {
                on_ws_frame(&app, sid, &session, &frame);
            }
        }
        on_ws_closed(&app, sid, &session);
    });
}

fn on_ws_frame(app: &tauri::AppHandle, sid: i64, session: &Arc<KimiKapSession>, frame: &Value) {
    let kind = frame["type"].as_str().unwrap_or("");
    match kind {
        "ping" => {
            let _ = session.ws_writer.send_text(r#"{"type":"pong"}"#);
        }
        "agent" => {
            sync_agent_state(sid, session, frame);
        }
        "context" => {
            sync_context(sid, session, frame);
        }
        "todo" => {
            sync_todos(sid, frame);
        }
        "interaction" => {
            on_interaction(app, sid, session, frame);
        }
        "turn.started" | "turn.ended" | "turn.updated" | "item.started" | "item.updated" | "item.ended"
        | "item.delta" | "notice" => {
            let at = crate::now_ms();
            let (outs, err_msg, reply) = match session.journal.lock() {
                Ok(mut j) => {
                    let (outs, err) = j.on_frame(frame, at);
                    let reply = j.last_reply().to_string();
                    (outs, err, reply)
                }
                Err(_) => return,
            };
            if !outs.is_empty() {
                crate::journal::write_outs(app, sid, outs);
            }
            if kind == "turn.started" {
                if let Ok(store) = crate::open_store(&crate::db_path()) {
                    let _ = store.set_session_status(sid, meowo_store::SessionStatus::Running, at);
                }
                crate::watch::emit_board_changed(app, "kimi-kap-turn-start");
            } else if kind == "turn.ended" {
                if let Some(msg) = err_msg {
                    failure::report(sid, failure::classify(&msg), format!("Kimi 这一轮出错：{msg}"), Some(msg));
                }
                let more_turns = frame["turn"]["continuation"].as_str() == Some("turn");
                if !more_turns {
                    if let Ok(store) = crate::open_store(&crate::db_path()) {
                        let last = (!reply.trim().is_empty()).then_some(reply.as_str());
                        let _ = store.finish_turn(sid, last, at);
                    }
                    crate::watch::emit_board_changed(app, "kimi-kap-turn-done");
                }
            }
        }
        _ => {}
    }
}

fn on_ws_closed(app: &tauri::AppHandle, sid: i64, session: &Arc<KimiKapSession>) {
    let was_stopping = session.stopping.load(Ordering::Acquire);
    let removed = sessions().lock().ok().and_then(|mut t| {
        t.get(&sid).is_some_and(|cur| Arc::ptr_eq(cur, session)).then(|| t.remove(&sid)).flatten()
    });
    if removed.is_none() {
        return;
    }
    super::adapter::unbind(sid, super::adapter::Kind::KimiKap);
    session.cancel_open_cards();
    if let Some(token) = &session.mcp_token {
        session.broker.revoke_chat_token(token);
    }
    super::commands::forget(sid);
    super::options::forget(sid);

    let turn_state = if was_stopping { JournalTurnState::Interrupted } else { JournalTurnState::Failed };
    if let Ok(mut j) = session.journal.lock() {
        let outs = j.on_closed(crate::now_ms(), turn_state);
        drop(j);
        crate::journal::write_outs(app, sid, outs);
    }
    if !was_stopping {
        let tail = session.stderr.settled_text(Duration::from_millis(400));
        let detail = (!tail.is_empty()).then_some(tail);
        failure::report(sid, Kind::Other, "Kimi 本地服务意外退出", detail);
    }
    if let Ok(store) = crate::open_store(&crate::db_path()) {
        let _ = store.end_session(sid, crate::now_ms());
    }
    crate::watch::emit_board_changed(app, "kimi-kap-closed");
}

fn sync_agent_state(sid: i64, session: &KimiKapSession, frame: &Value) {
    let snapshot = match session.agent.lock() {
        Ok(mut state) => {
            state.apply(frame);
            state.clone()
        }
        Err(_) => return,
    };
    if let Ok(raw) = session.models_raw.lock() {
        if let Some(opts) = super::options::kap_models(&raw, snapshot.model.as_deref(), snapshot.thinking.as_deref()) {
            super::options::set(sid, opts);
        }
    }
    if let Ok(store) = crate::open_store(&crate::db_path()) {
        if let Some(model) = snapshot.model.as_deref() {
            let _ = store.set_session_context(&session.kap_session_id, None, None, Some(model), crate::now_ms());
        }
        if let Some(effort) = snapshot.thinking.as_deref() {
            let _ = store.set_session_effort(&session.kap_session_id, Some(effort));
        }
    }
}

fn sync_context(sid: i64, session: &KimiKapSession, frame: &Value) {
    let used = frame["context_tokens"].as_i64();
    let max = frame["max_context_tokens"].as_i64().filter(|&n| n > 0);
    let pct = match (used, max) {
        (Some(u), Some(m)) => Some(((u.saturating_mul(100)) / m).clamp(0, 100)),
        _ => None,
    };
    let model = session.agent.lock().ok().and_then(|a| a.model.clone());
    if let Ok(store) = crate::open_store(&crate::db_path()) {
        let _ = store.set_session_context(&session.kap_session_id, pct, max, model.as_deref(), crate::now_ms());
    }
    let _ = sid;
}

fn sync_todos(sid: i64, frame: &Value) {
    let Some(items) = frame["items"].as_array() else { return };
    let todos: Vec<meowo_store::TodoInput> = items
        .iter()
        .filter_map(|item| {
            let content = item["title"].as_str()?.trim().to_string();
            if content.is_empty() {
                return None;
            }
            let status = match item["status"].as_str() {
                Some("done" | "completed") => meowo_store::TodoStatus::Completed,
                Some("in_progress") => meowo_store::TodoStatus::InProgress,
                _ => meowo_store::TodoStatus::Pending,
            };
            Some(meowo_store::TodoInput { content, status })
        })
        .collect();
    if let Ok(store) = crate::open_store(&crate::db_path()) {
        let _ = store.sync_todos(sid, &todos, crate::now_ms());
    }
}

// ---- 审批卡与提问卡（KAP interactions） ----

fn on_interaction(app: &tauri::AppHandle, sid: i64, session: &Arc<KimiKapSession>, frame: &Value) {
    let Some(iid) = frame["interaction_id"].as_str().filter(|s| !s.is_empty()).map(str::to_string) else {
        return;
    };
    let status = frame["status"].as_str().unwrap_or("");
    if status == "ended" {
        if let Some(rid) = session.open_interactions.lock().ok().and_then(|mut m| m.remove(&iid)) {
            session.broker.cancel_external_approval(&rid);
        }
        return;
    }
    if status != "pending" {
        return;
    }
    let kind = frame["kind"].as_str().unwrap_or("");
    let request = frame["request"].clone();
    match kind {
        "approval" => {
            let (card, subject) = build_approval_card(sid, &iid, &request);
            if !claim_interaction(session, &iid, &card.request_id) {
                return;
            }
            let (app, s) = (app.clone(), session.clone());
            let _ = std::thread::Builder::new().name("kimi-kap-approval".into()).spawn(move || {
                let decision = super::requests::hold(&app, &s.broker, &card, subject, NO_DEADLINE);
                if let Ok(mut map) = s.open_interactions.lock() {
                    map.remove(&iid);
                }
                let body = approval_reply(&decision);
                let _ = s.http.post(&format!("/api/v1/sessions/{}/interactions/{iid}", s.kap_session_id), &body);
            });
        }
        "question" => {
            let Some((card, meta)) = build_question_card(sid, &iid, &request) else { return };
            if !claim_interaction(session, &iid, &card.request_id) {
                return;
            }
            let (app, s) = (app.clone(), session.clone());
            let _ = std::thread::Builder::new().name("kimi-kap-question".into()).spawn(move || {
                let decision = super::requests::hold(&app, &s.broker, &card, super::requests::Subject::Tool, NO_DEADLINE);
                if let Ok(mut map) = s.open_interactions.lock() {
                    map.remove(&iid);
                }
                let body = question_reply(&decision, &meta);
                let _ = s.http.post(&format!("/api/v1/sessions/{}/interactions/{iid}", s.kap_session_id), &body);
            });
        }
        _ => {}
    }
}

fn claim_interaction(session: &KimiKapSession, iid: &str, request_id: &str) -> bool {
    let Ok(mut map) = session.open_interactions.lock() else { return false };
    if map.contains_key(iid) {
        return false;
    }
    map.insert(iid.to_string(), request_id.to_string());
    true
}

fn build_approval_card(sid: i64, iid: &str, request: &Value) -> (ApprovalRequest, super::requests::Subject) {
    let tool_name = request["tool_name"].as_str().filter(|s| !s.is_empty()).unwrap_or("tool").to_string();
    let action = request["action"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let display = &request["tool_input_display"];
    let input = match display {
        Value::Null => "{}".to_string(),
        Value::String(s) => json!({"detail": s}).to_string(),
        other => other.to_string(),
    };
    // 计划审批（ExitPlanMode / PlanReview）：提取计划正文走计划审阅卡。
    let subject = if tool_name.eq_ignore_ascii_case("exitplanmode") || tool_name.to_ascii_lowercase().contains("plan") {
        let plan_text = display
            .as_str()
            .or_else(|| display["plan"].as_str())
            .or_else(|| display["content"].as_str())
            .or(action.as_deref())
            .unwrap_or("")
            .to_string();
        if plan_text.is_empty() {
            super::requests::Subject::Tool
        } else {
            super::requests::Subject::Plan(plan_text)
        }
    } else {
        super::requests::Subject::Tool
    };
    let card = ApprovalRequest {
        session_id: sid,
        request_id: format!("{}{sid}-{iid}-{}", super::REQUEST_PREFIX, crate::now_ms()),
        provider: "kimi".into(),
        tool_name,
        description: action,
        input,
        permission_suggestions: Vec::new(),
        pre_tool_use: false,
    };
    (card, subject)
}

pub(crate) fn approval_reply(decision: &ApprovalDecision) -> Value {
    match decision {
        ApprovalDecision::Allow | ApprovalDecision::Answer(_) => {
            json!({"kind": "approval", "decision": "approved"})
        }
        ApprovalDecision::AllowWithPermissions(_) => {
            json!({"kind": "approval", "decision": "approved", "scope": "session"})
        }
        ApprovalDecision::Deny => {
            json!({"kind": "approval", "decision": "rejected"})
        }
        ApprovalDecision::DenyWith(feedback) => {
            json!({"kind": "approval", "decision": "rejected", "feedback": feedback})
        }
        ApprovalDecision::Pass => {
            json!({"kind": "approval", "decision": "cancelled"})
        }
    }
}

struct QuestionMeta {
    /// Meowo 提问表单回传的键（问题原文）。
    key: String,
    /// KAP 问题 id（如 `"q_0"`）。
    id: String,
    multi_select: bool,
    /// `(option_id, label)`
    options: Vec<(String, String)>,
}

fn build_question_card(sid: i64, iid: &str, request: &Value) -> Option<(ApprovalRequest, Vec<QuestionMeta>)> {
    let mut metas = Vec::new();
    let mut questions = Vec::new();
    for q in request["questions"].as_array()? {
        let Some(id) = q["id"].as_str().filter(|s| !s.is_empty()) else { continue };
        let header = q["header"].as_str().unwrap_or_default();
        let Some(text) = q["question"].as_str().filter(|s| !s.trim().is_empty()) else { continue };
        let mut key = text.to_string();
        let mut n = 2;
        while metas.iter().any(|m: &QuestionMeta| m.key == key) {
            key = format!("{text}（{n}）");
            n += 1;
        }
        let multi = q["multi_select"].as_bool().unwrap_or(false);
        let mut opt_pairs = Vec::new();
        let mut opt_cards = Vec::new();
        for o in q["options"].as_array().into_iter().flatten() {
            let (Some(oid), Some(label)) = (o["id"].as_str(), o["label"].as_str()) else { continue };
            opt_pairs.push((oid.to_string(), label.to_string()));
            opt_cards.push(json!({"label": label, "description": o["description"].as_str().unwrap_or_default()}));
        }
        questions.push(json!({
            "question": key,
            "header": header,
            "options": opt_cards,
            "multiSelect": multi,
        }));
        metas.push(QuestionMeta { key, id: id.to_string(), multi_select: multi, options: opt_pairs });
    }
    if questions.is_empty() {
        return None;
    }
    let card = ApprovalRequest {
        session_id: sid,
        request_id: format!("{QUESTION_PREFIX}{sid}-{iid}-{}", crate::now_ms()),
        provider: "kimi".into(),
        tool_name: "AskUserQuestion".into(),
        description: None,
        input: serde_json::to_string_pretty(&json!({"questions": questions})).unwrap_or_else(|_| "{}".into()),
        permission_suggestions: Vec::new(),
        pre_tool_use: true,
    };
    Some((card, metas))
}

fn question_reply(decision: &ApprovalDecision, metas: &[QuestionMeta]) -> Value {
    let ApprovalDecision::Answer(given) = decision else {
        return json!({"kind": "question", "dismissed": true});
    };
    let mut answers = Map::new();
    for m in metas {
        let Some(raw) = given.get(&m.key).and_then(Value::as_str).map(str::trim) else {
            answers.insert(m.id.clone(), json!({"kind": "skipped"}));
            continue;
        };
        if raw.is_empty() {
            answers.insert(m.id.clone(), json!({"kind": "skipped"}));
            continue;
        }
        if m.multi_select {
            // 前端多选题以 `, ` 连接各选项 label。
            let mut matched_ids = Vec::new();
            let mut extras = Vec::new();
            for part in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                if let Some((oid, _)) = m.options.iter().find(|(_, label)| label == part) {
                    matched_ids.push(oid.clone());
                } else {
                    extras.push(part.to_string());
                }
            }
            let entry = match (matched_ids.is_empty(), extras.is_empty()) {
                (false, true) => json!({"kind": "multi", "option_ids": matched_ids}),
                (false, false) => json!({"kind": "multi_with_other", "option_ids": matched_ids, "other_text": extras.join(", ")}),
                (true, false) => json!({"kind": "other", "text": extras.join(", ")}),
                (true, true) => json!({"kind": "skipped"}),
            };
            answers.insert(m.id.clone(), entry);
        } else if let Some((oid, _)) = m.options.iter().find(|(_, label)| label == raw) {
            answers.insert(m.id.clone(), json!({"kind": "single", "option_id": oid}));
        } else {
            answers.insert(m.id.clone(), json!({"kind": "other", "text": raw}));
        }
    }
    json!({"kind": "question", "answers": answers})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_reply_maps_all_decisions() {
        assert_eq!(approval_reply(&ApprovalDecision::Allow), json!({"kind": "approval", "decision": "approved"}));
        assert_eq!(
            approval_reply(&ApprovalDecision::AllowWithPermissions(vec![])),
            json!({"kind": "approval", "decision": "approved", "scope": "session"})
        );
        assert_eq!(approval_reply(&ApprovalDecision::Deny), json!({"kind": "approval", "decision": "rejected"}));
        assert_eq!(
            approval_reply(&ApprovalDecision::DenyWith("换个写法".into())),
            json!({"kind": "approval", "decision": "rejected", "feedback": "换个写法"})
        );
        assert_eq!(approval_reply(&ApprovalDecision::Pass), json!({"kind": "approval", "decision": "cancelled"}));
    }

    #[test]
    fn question_reply_maps_single_multi_other_and_dismissed() {
        let req = json!({
            "questions": [
                {"id": "q_0", "question": "选哪个？", "multi_select": false, "options": [{"id": "o1", "label": "甲"}, {"id": "o2", "label": "乙"}]},
                {"id": "q_1", "question": "多选？", "multi_select": true, "options": [{"id": "m1", "label": "A"}, {"id": "m2", "label": "B"}]},
                {"id": "q_2", "question": "自定义？", "multi_select": false, "options": [{"id": "c1", "label": "默认"}, {"id": "c2", "label": "跳过"}]}
            ]
        });
        let (_card, metas) = build_question_card(1, "i1", &req).unwrap();
        let mut ans = Map::new();
        ans.insert("选哪个？".into(), json!("乙"));
        ans.insert("多选？".into(), json!("A, 自定义补充"));
        ans.insert("自定义？".into(), json!("自己写的"));
        let reply = question_reply(&ApprovalDecision::Answer(ans), &metas);
        assert_eq!(reply["answers"]["q_0"], json!({"kind": "single", "option_id": "o2"}));
        assert_eq!(reply["answers"]["q_1"], json!({"kind": "multi_with_other", "option_ids": ["m1"], "other_text": "自定义补充"}));
        assert_eq!(reply["answers"]["q_2"], json!({"kind": "other", "text": "自己写的"}));
        assert_eq!(question_reply(&ApprovalDecision::Pass, &metas), json!({"kind": "question", "dismissed": true}));
    }

    #[test]
    fn agent_state_respects_monotonic_profile_revision() {
        let mut state = AgentState::default();
        state.apply(&json!({"status": "running", "model": "k3", "permission_mode": "yolo", "plan_mode": true, "profile_revision": 200}));
        assert_eq!(state.model.as_deref(), Some("k3"));
        assert!(state.plan_mode);
        // 旧 revision 的设置不覆盖新值，但 status 仍更新。
        state.apply(&json!({"status": "idle", "model": "k2", "plan_mode": false, "profile_revision": 100}));
        assert_eq!(state.status, "idle");
        assert_eq!(state.model.as_deref(), Some("k3"));
        assert!(state.plan_mode);
    }

    #[test]
    fn envelope_maps_occupied_error_to_readable_chinese() {
        let err = unwrap_envelope(json!({"code": 40931, "msg": "session locked by another process"}), 409).unwrap_err();
        assert_eq!(err.code, Some(40931));
        assert!(err.user_message().contains("另一个窗口"));
    }

    /// 真机端到端探针：在隔离临时 `KIMI_CODE_HOME`（仅复制凭据与 config.toml，不污染真实会话目录）
    /// 下拉起真实 `kimi web --port 0 --json`，用本模块的 `ws_client` + `KapHttp` + `KimiJournal`
    /// 实测建会话、WS 订阅、切 plan_mode、首轮发长任务、回合中直接 `/steer` 插话并验证模型收到插话。
    /// 手动运行：`cargo test -p meowo-app --lib real_kimi_kap_live_steer -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_kimi_kap_live_steer() {
        let inst = meowo_agent::installation(meowo_agent::id::KIMI).expect("本机未安装 kimi");
        let exe = inst.launch_argv().into_iter().next().expect("缺少 kimi 可执行文件");
        let real_home = inst.data_dir.clone();
        let tmp = tempfile::tempdir().unwrap();
        let tmp_home = tmp.path().join("kimi-home");
        let work_dir = tmp.path().join("work");
        std::fs::create_dir_all(tmp_home.join("credentials")).unwrap();
        std::fs::create_dir_all(&work_dir).unwrap();
        let _ = std::fs::copy(real_home.join("config.toml"), tmp_home.join("config.toml"));
        let _ = std::fs::copy(
            real_home.join("credentials").join("kimi-code.json"),
            tmp_home.join("credentials").join("kimi-code.json"),
        );

        let broker = crate::pty::PtyBroker::new().unwrap();
        let env = vec![("KIMI_CODE_HOME".into(), tmp_home.to_string_lossy().into_owned())];
        let mut launched = launch(&broker, &exe, &work_dir.to_string_lossy(), &env, None).expect("启动 kimi web 失败");
        // 优先挑官方 managed:kimi-code 模型，避免本机默认中转不可达。
        let models = launched.http.get("/api/v1/models").unwrap_or(Value::Null);
        let official_model = models["items"]
            .as_array()
            .and_then(|arr| {
                arr.iter()
                    .find(|m| m["provider"].as_str().is_some_and(|p| p.starts_with("managed:")))
                    .and_then(|m| m["model"].as_str())
                    .map(str::to_string)
            });
        eprintln!("[probe] chosen_model={official_model:?}");
        let mut cfg = json!({"permission_mode": "auto", "plan_mode": false});
        if let Some(m) = official_model {
            cfg["model"] = json!(m);
        }
        let created = launched
            .http
            .post(
                "/api/v1/sessions",
                &json!({"workspace_root": work_dir.to_string_lossy(), "agent_config": cfg}),
            )
            .expect("建会话失败");
        let kap_id = created["id"].as_str().expect("缺少 session id").to_string();
        eprintln!("[probe] session={kap_id}");

        let (mut reader, writer) =
            ws_client::connect(&launched.endpoint.ws_url, &launched.endpoint.token, Duration::from_secs(10))
                .expect("WS 连接失败");
        writer
            .send_text(&json!({"type": "subscribe", "request_id": "s1", "session_id": kap_id, "agent_ids": ["main"]}).to_string())
            .expect("发送 subscribe 失败");

        // 实时切换 plan_mode，确认 /profile 生效
        let prof = launched
            .http
            .post(&format!("/api/v1/sessions/{kap_id}/profile"), &json!({"agent_config": {"plan_mode": true}}))
            .expect("切 plan_mode 失败");
        assert_eq!(prof["agent"]["plan_mode"], true);
        let prof2 = launched
            .http
            .post(&format!("/api/v1/sessions/{kap_id}/profile"), &json!({"agent_config": {"plan_mode": false}}))
            .expect("关 plan_mode 失败");
        assert_eq!(prof2["agent"]["plan_mode"], false);

        // 发起第一轮（故意用工具命令 sleep 几秒，确保有稳定窗口做回合中 steer）
        let p1 = launched
            .http
            .post(
                &format!("/api/v1/sessions/{kap_id}/prompts"),
                &json!({"prompt_id": "p1", "content": [{"type": "text", "text": "Run a shell command that sleeps 4 seconds (`ping -n 5 127.0.0.1 >nul` on Windows or `sleep 4` on Unix), then say DONE."}]}),
            )
            .expect("发首句失败");
        eprintln!("[probe] prompt1={p1}");

        let mut journal = KimiJournal::new();
        let mut steered = false;
        let mut saw_steer_echo = false;
        let mut turn_ended = false;
        let deadline = Instant::now() + Duration::from_secs(60);
        let http_clone = launched.http.clone();
        let kap_id_clone = kap_id.clone();

        while Instant::now() < deadline {
            let Ok(Some(raw)) = reader.read_text() else { break };
            let Ok(frame) = serde_json::from_str::<Value>(&raw) else { continue };
            let kind = frame["type"].as_str().unwrap_or("");
            if kind != "item.delta" {
                eprintln!("[probe] WS {kind}: {}", raw.chars().take(240).collect::<String>());
            }
            if kind == "ping" {
                let _ = writer.send_text(r#"{"type":"pong"}"#);
                continue;
            }
            if kind == "interaction" && frame["status"] == "pending" {
                if let Some(iid) = frame["interaction_id"].as_str() {
                    let _ = http_clone.post(
                        &format!("/api/v1/sessions/{kap_id_clone}/interactions/{iid}"),
                        &json!({"kind": "approval", "decision": "approved"}),
                    );
                }
                continue;
            }
            let (outs, err) = journal.on_frame(&frame, crate::now_ms());
            assert!(err.is_none(), "回合意外报错：{err:?}");
            if kind == "item.started" && frame["item"]["type"] == "tool_call" && !steered {
                steered = true;
                eprintln!("[probe] tool started, sending mid-turn /steer ...");
                let st = http_clone
                    .post(
                        &format!("/api/v1/sessions/{kap_id_clone}/steer"),
                        &json!({"prompt_id": "p2", "content": [{"type": "text", "text": "Also include the exact word STEER_OK in your final reply."}]}),
                    )
                    .expect("回合中 /steer 失败");
                eprintln!("[probe] steer_resp={st}");
                assert_eq!(st["status"], "running", "预期 /steer 立刻返回 status=running（不排队），实际：{st}");
            }
            if (kind == "item.started" || kind == "item.ended")
                && frame["item"]["type"] == "user_message"
                && frame["item"]["prompt_ids"]
                    .as_array()
                    .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some("p2")))
            {
                saw_steer_echo = true;
                eprintln!("[probe] saw steer user_message echo (placement={:?})!", frame["item"]["placement"].as_str());
            }
            if !outs.is_empty() && kind == "turn.ended" {
                let cont = frame["turn"]["continuation"].as_str();
                eprintln!("[probe] turn.ended continuation={cont:?} reply={:?}", journal.last_reply());
                // `/steer` 会在下一个安全边界收掉前一个 turn（continuation="turn"）并立刻开续接 turn。
                if cont != Some("turn") {
                    turn_ended = true;
                    break;
                }
            }
        }

        writer.close();
        launched.kill();
        assert!(steered, "未触发回合中 steer 窗口");
        assert!(saw_steer_echo, "WS 未收到 placement=steer 的插话条目");
        assert!(turn_ended, "回合未在超时内正常结束");
        assert!(
            journal.last_reply().contains("STEER_OK"),
            "模型最终回复应包含插话要求的 STEER_OK，实际：{:?}",
            journal.last_reply()
        );
    }
}

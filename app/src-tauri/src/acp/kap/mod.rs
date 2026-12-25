//! Kimi KAP 1.0.0 对话界面薄宿主：管理 `kimi web --port 0 --json` 进程、WS 事件循环与 Meowo 状态同步。
//!
//! 协议客户端在 [`client`]、交互卡映射在 [`interactions`]、事件流翻译在 [`journal`]、
//! 公共进程外壳在 [`crate::acp::runtime`]，每层单向依赖、各自可独立单测。

pub(crate) mod client;
pub(crate) mod interactions;
pub(crate) mod journal;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use meowo_protocol::journal::JournalTurnState;
use serde_json::{json, Map, Value};

use crate::acp::adapter::PromptInput;
use crate::acp::failure::{self, Kind};
use crate::acp::unapplied::{self, Setting};
use crate::acp::runtime::{
    configure_chat_cmd, exchanged_turns, issue_mcp_token, tail_chars, StderrTail, NO_DEADLINE,
};
use crate::acp::ws_client::{self, WsReader, WsWriter};

use self::client::{
    build_create_session_body, parse_ready_line, selections_to_agent_config, KapEndpoint, KapError, KapHttp,
    CODE_SESSION_NOT_FOUND, CODE_SESSION_OCCUPIED,
};
use self::interactions::{approval_reply, build_approval_card, build_question_card, question_reply};
use self::journal::KimiJournal;

/// 启动 `kimi web --port 0 --json` 等待首行就绪 JSON 的上限。
const STARTUP_TIMEOUT: Duration = Duration::from_secs(60);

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
    cleanup_done: Mutex<bool>,
    mcp_token: Option<String>,
    models_raw: Mutex<Value>,
    skills: Mutex<HashMap<String, String>>,
    agent: Mutex<AgentState>,
    journal: Mutex<KimiJournal>,
    open_interactions: Mutex<HashMap<String, String>>,
    prompt_seq: AtomicU64,
    /// 等原生线程回显的、带有前文的那一句。
    context_prompt: Mutex<Option<String>>,
    titled: crate::acp::title::TitleGate,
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

fn launch(
    broker: &crate::pty::PtyBroker,
    exe: &str,
    cwd: &str,
    env: &[(String, String)],
    owner: Option<i64>,
) -> Result<Launched, String> {
    let mcp_token = issue_mcp_token(broker, owner);
    let mut cmd = Command::new(exe);
    cmd.args(["web", "--port", "0", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    configure_chat_cmd(&mut cmd, cwd, env, mcp_token.as_ref());
    cmd.env("KIMI_CODE_NO_AUTO_UPDATE", "1");
    let revoke = || {
        if let Some((_, token)) = &mcp_token {
            broker.revoke_chat_token(token);
        }
    };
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
    let stderr_tail = StderrTail::follow(stderr, "kimi-kap-stderr");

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
    let http = KapHttp::new(&endpoint, env);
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
    crate::acp::commands::forget(sid);
    crate::acp::options::forget(sid);

    let mut models_raw = http.get("/api/v1/models").unwrap_or(Value::Null);
    if let Some(model) = &http.env_model {
        client::restore_env_model(&mut models_raw, model);
    }
    if let Some(opts) = crate::acp::options::kap_models(&models_raw, None, None) {
        crate::acp::options::set(sid, opts);
    }
    let skills_raw = http
        .get(&format!("/api/v1/sessions/{kap_id}/skills"))
        .unwrap_or(Value::Null);
    crate::acp::commands::set(sid, crate::acp::commands::kap_skills(&skills_raw));
    let skill_paths = crate::acp::commands::kap_skill_paths(&skills_raw);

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
        cleanup_done: Mutex::new(false),
        mcp_token,
        models_raw: Mutex::new(models_raw),
        skills: Mutex::new(skill_paths),
        agent: Mutex::default(),
        journal: Mutex::new(KimiJournal::new()),
        open_interactions: Mutex::default(),
        prompt_seq: AtomicU64::new(0),
        context_prompt: Mutex::new(None),
        titled: crate::acp::title::TitleGate::new(titled),
    });

    if let Ok(mut table) = sessions().lock() {
        table.insert(sid, session.clone());
        crate::acp::adapter::bind(sid, crate::acp::adapter::Kind::KimiKap);
    }
    spawn_ws_loop(app.clone(), sid, session, ws_reader);
    crate::watch::emit_board_changed(app, "kimi-kap-start");
    Ok(())
}

pub(crate) fn start(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    exe: &str,
    cwd: &str,
    env: &[(String, String)],
    selections: &HashMap<String, String>,
    adopt: Option<&crate::acp::adapter::Adopt>,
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
    let sid = match crate::acp::session::claim_row("kimi", cwd, &kap_id, launched.pid, env, adopt, None) {
        Ok(sid) => sid,
        Err(e) => {
            launched.kill();
            return Err(e);
        }
    };
    crate::journal::mark_native(sid);
    register(&app, &broker, launched, sid, kap_id, crate::acp::title::kept(sid, adopt))?;
    Ok(sid)
}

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
        Err(e) if e.code == Some(CODE_SESSION_NOT_FOUND) && !exchanged_turns(sid) => {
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
        if let Some(cfg) = selections_to_agent_config(selections, launched.http.env_model.as_ref()) {
            if let Err(e) = launched
                .http
                .post(&format!("/api/v1/sessions/{kap_id}/profile"), &json!({"agent_config": cfg}))
            {
                let kind = e.kind();
                return Err(fail(kind, launched.abort_msg("同步会话设置失败", &e)));
            }
        }
    }
    let row = if rebound { crate::acp::rebind_row(sid, &kap_id) } else { Ok(()) }
        .and_then(|_| crate::acp::revive_row(sid, launched.pid));
    if let Err(e) = row {
        launched.kill();
        return Err(fail(Kind::Other, format!("会话没能恢复：{e}")));
    }
    failure::clear(sid);
    let titled = crate::acp::title::agent_has_title("kimi", cwd, &kap_id) || !crate::acp::title::still_provisional(sid);
    register(&app, &broker, launched, sid, kap_id, titled).map_err(|m| fail(Kind::Other, m))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn fork(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    exe: &str,
    cwd: &str,
    env: &[(String, String)],
    selections: &HashMap<String, String>,
    from_id: &str,
    turn_index: Option<u32>,
) -> Result<i64, String> {
    let mut launched = launch(&broker, exe, cwd, env, None)?;
    let mut body = Map::new();
    if let Some(idx) = turn_index {
        body.insert("turn_index".into(), json!(idx));
    }
    let forked = match launched
        .http
        .post(&format!("/api/v1/sessions/{from_id}:fork"), &Value::Object(body))
    {
        Ok(v) => v,
        Err(e) => return Err(launched.abort_msg("分叉对话失败", &e)),
    };
    let Some(new_id) = forked["id"].as_str().filter(|s| !s.is_empty()).map(str::to_string) else {
        launched.kill();
        return Err("Kimi 分叉对话没有返回新会话 id".into());
    };
    if let Some(cfg) = selections_to_agent_config(selections, launched.http.env_model.as_ref()) {
        let _ = launched
            .http
            .post(&format!("/api/v1/sessions/{new_id}/profile"), &json!({"agent_config": cfg}));
    }
    let sid = match crate::acp::session::create_row("kimi", cwd, &new_id, launched.pid, env) {
        Ok(sid) => sid,
        Err(e) => {
            launched.kill();
            return Err(e);
        }
    };
    register(&app, &broker, launched, sid, new_id, false)?;
    Ok(sid)
}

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
        cfg.insert("model".into(), json!(client::kap_model_id(m, session.http.env_model.as_ref())));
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

/// 发一句话（支持原生图片附件上传与回合中 `/steer` 直接插话）。
pub(crate) fn prompt(app: tauri::AppHandle, session_id: i64, input: PromptInput) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    crate::chat::ensure_journal_for(session_id);
    sync_stored_options(&session, session_id)?;

    if input.attachments.is_empty() {
        if let Some(true) = try_slash_command(&app, &session, session_id, &input.text)? {
            return Ok(());
        }
    }

    let display_text = input.to_plain_text();
    if display_text.trim().is_empty() {
        return Ok(());
    }
    let busy = session.is_busy();
    let seq = session.prompt_seq.fetch_add(1, Ordering::Relaxed) + 1;
    let prompt_id = format!("meowo-{}-{seq}", crate::now_ms());
    if input.context.is_some() {
        if let Ok(mut pending) = session.context_prompt.lock() {
            *pending = Some(prompt_id.clone());
        }
    }

    if let Ok(store) = crate::open_store(&crate::db_path()) {
        let now = crate::now_ms();
        let _ = store.on_user_prompt(session_id, &display_text, now);
        let _ = store.set_last_user_text(session_id, &display_text, now);
        let _ = store.set_session_status(session_id, meowo_store::SessionStatus::Running, now);
    }
    if let Ok(mut j) = session.journal.lock() {
        let outs = j.on_local_prompt(&prompt_id, &display_text);
        drop(j);
        crate::journal::write_outs(&app, session_id, outs);
    }
    crate::watch::emit_board_changed(&app, "kimi-kap-prompt");
    request_title(&app, session_id, &session, &display_text);

    let s = session.clone();
    let app_bg = app.clone();
    std::thread::Builder::new()
        .name("kimi-kap-send".into())
        .spawn(move || {
            let content = build_kap_content(&s.http, &input);
            let payload = json!({ "prompt_id": prompt_id, "content": content });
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
                    // 回合没起来（且发送前不在跑）：把乐观写入的 Running 退回等待，避免会话永久卡在运行中。
                    let alive = !s.stopping.load(Ordering::Acquire)
                        && get(session_id).is_some_and(|cur| Arc::ptr_eq(&cur, &s));
                    if !busy && !s.is_busy() && alive {
                        if let Ok(store) = crate::open_store(&crate::db_path()) {
                            let _ = store.set_session_status(
                                session_id,
                                meowo_store::SessionStatus::Waiting,
                                crate::now_ms(),
                            );
                        }
                    }
                    let kind = if e.code == Some(CODE_SESSION_OCCUPIED) { Kind::Other } else { e.kind() };
                    failure::report(session_id, kind, format!("Kimi 发送失败：{e}"), None);
                    crate::watch::emit_board_changed(&app_bg, "kimi-kap-send-err");
                }
            }
        })
        .map_err(|e| {
            if !busy {
                if let Ok(store) = crate::open_store(&crate::db_path()) {
                    let _ = store.set_session_status(
                        session_id,
                        meowo_store::SessionStatus::Waiting,
                        crate::now_ms(),
                    );
                }
            }
            e.to_string()
        })?;
    Ok(())
}

/// 将 `PromptInput` 组装为 KAP `content[]`：图片附件经 `POST /api/v1/files` 原生上传为 `image_url`（file_id），
/// 上传失败或非图片文件回退为路径文本，保证零丢失。
fn build_kap_content(http: &KapHttp, input: &PromptInput) -> Vec<Value> {
    let mut parts = Vec::new();
    let mut extra_paths = Vec::new();
    for path_str in &input.attachments {
        let path = Path::new(path_str);
        if let Some(mime) = crate::acp::adapter::image_mime(path) {
            match http.upload_file(path, mime) {
                Ok(file_id) => {
                    parts.push(json!({"type": "image_url", "file_id": file_id}));
                    continue;
                }
                Err(e) => {
                    eprintln!("[kap] 上传图片附件失败，回退为路径文本：{e}");
                }
            }
        }
        extra_paths.push(path_str.as_str());
    }
    let text = input.wire_text(extra_paths);
    if !text.is_empty() {
        parts.insert(0, json!({"type": "text", "text": text}));
    }
    parts
}

/// 中断/失败后继续上一回合（`POST /api/v1/sessions/{id}:continue`）。
pub(crate) fn continue_turn(app: tauri::AppHandle, session_id: i64) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    failure::clear(session_id);
    session
        .http
        .post(&format!("/api/v1/sessions/{}:continue", session.kap_session_id), &json!({}))
        .map_err(|e| format!("Kimi 继续回合失败：{e}"))?;
    if let Ok(store) = crate::open_store(&crate::db_path()) {
        let _ = store.set_session_status(session_id, meowo_store::SessionStatus::Running, crate::now_ms());
    }
    crate::watch::emit_board_changed(&app, "kimi-kap-continue");
    Ok(())
}

/// 撤回指定回合或最近一回合（`POST /api/v1/sessions/{id}:undo`）。
pub(crate) fn undo_turn(app: tauri::AppHandle, session_id: i64, turn_id: Option<&str>) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    let tid = match turn_id.filter(|s| !s.is_empty()) {
        Some(id) => id.to_string(),
        None => resolve_last_turn_id(&session)?,
    };
    session
        .http
        .post(&format!("/api/v1/sessions/{}:undo", session.kap_session_id), &json!({"turn_id": tid}))
        .map_err(|e| format!("Kimi 撤回失败：{e}"))?;
    crate::journal::put_now(
        &app,
        session_id,
        format!("kap:undo-{}", crate::now_ms()),
        None,
        meowo_protocol::journal::JournalBody::Status {
            text: "已撤回上一轮对话".into(),
            label: Some("撤回".into()),
            presentation: "notice".into(),
        },
    );
    Ok(())
}

/// 接管被另一个 Kimi 窗口占用的会话（`POST /api/v1/sessions/{id}:takeover`）。
pub(crate) fn takeover(session_id: i64) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    session
        .http
        .post(&format!("/api/v1/sessions/{}:takeover", session.kap_session_id), &json!({}))
        .map_err(|e| format!("Kimi 接管会话失败：{e}"))?;
    failure::clear(session_id);
    Ok(())
}

/// 发消息前把存档里选的模型、思考档、权限、计划写给 Kimi。没写进去时按 [`crate::acp::unapplied`] 的规则
/// 决定这句话还发不发；以前这里把错误吞掉，消息会照旧交给原来的模型。
fn sync_stored_options(session: &KimiKapSession, sid: i64) -> Result<(), String> {
    let stored = crate::session_settings::stored_selections_of(sid);
    let cur = session.agent.lock().map(|a| a.clone()).unwrap_or_default();
    let mut patch = Map::new();
    if let Some(m) = stored.get("model").filter(|m| !m.is_empty() && cur.model.as_deref() != Some(m.as_str())) {
        patch.insert("model".into(), json!(client::kap_model_id(m, session.http.env_model.as_ref())));
    }
    let effort = crate::acp::options::turn_effort(
        sid,
        stored.get("model").map(String::as_str).or(cur.model.as_deref()),
        stored.get("effort").map(String::as_str),
    );
    if let Some(e) = effort.filter(|e| !e.is_empty() && cur.thinking.as_deref() != Some(e.as_str())) {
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
    let Some(setting) = patched_setting(&patch) else { return Ok(()) };
    match session
        .http
        .post(&format!("/api/v1/sessions/{}/profile", session.kap_session_id), &json!({"agent_config": patch}))
    {
        Ok(data) => {
            if data["agent"].is_object() {
                sync_agent_state(sid, session, &data["agent"]);
            }
            if setting == Setting::Model && !session.agent.lock().is_ok_and(|a| a.model.as_ref() == stored.get("model")) {
                return Err(unapplied::refusal(setting, ""));
            }
            Ok(())
        }
        Err(e) if setting.holds_message() => {
            // 超时后 Kimi 仍可能完成设置。用户改回旧值时也要重写，不能依赖请求前的缓存。
            if let Ok(mut state) = session.agent.lock() {
                if patch.contains_key("model") { state.model = None; }
                if patch.contains_key("permission_mode") { state.permission_mode = None; }
            }
            Err(unapplied::refusal(setting, &e.to_string()))
        }
        Err(e) => {
            unapplied::report_effort(sid, "Kimi", &e.to_string());
            Ok(())
        }
    }
}

/// 几项设置合成一个请求，被拒时一项都没生效：按其中最要紧的一项决定。
fn patched_setting(patch: &Map<String, Value>) -> Option<Setting> {
    if patch.contains_key("model") {
        Some(Setting::Model)
    } else if patch.contains_key("permission_mode") || patch.contains_key("plan_mode") {
        Some(Setting::Mode)
    } else {
        (!patch.is_empty()).then_some(Setting::Effort)
    }
}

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
        undo_turn(app.clone(), sid, None)?;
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

pub(crate) fn cancel(session_id: i64) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    session.cancel_open_cards();
    session
        .http
        .post(&format!("/api/v1/sessions/{}:cancel", session.kap_session_id), &json!({"include_background": true}))
        .map_err(|e| format!("中断 Kimi 回合失败：{e}"))?;
    Ok(())
}

pub(crate) fn stop(session_id: i64) -> Result<(), String> {
    let Some(session) = get(session_id) else {
        return Ok(());
    };
    teardown(&session.app, session_id, &session, true);
    Ok(())
}

fn request_title(app: &tauri::AppHandle, sid: i64, session: &Arc<KimiKapSession>, text: &str) {
    if !session.titled.begin() {
        return;
    }
    if crate::acp::title::description(None, text).is_none() {
        session.titled.skip();
        return;
    }
    let (app, s) = (app.clone(), session.clone());
    let spawned = std::thread::Builder::new().name("kimi-kap-title".into()).spawn(move || {
        std::thread::sleep(Duration::from_millis(800));
        let path = format!("/api/v1/sessions/{}/title/generate", s.kap_session_id);
        match s.http.post(&path, &json!({})) {
            Ok(data) => {
                let raw = data["title"].as_str().or_else(|| data["session"]["title"].as_str()).unwrap_or("");
                match crate::acp::title::clean(raw) {
                    Some(title) => crate::acp::title::adopt(&app, sid, &title),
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
        "agent" => sync_agent_state(sid, session, frame),
        "context" => sync_context(session, frame),
        "todo" => sync_todos(sid, frame),
        "interaction" => on_interaction(app, sid, session, frame),
        "turn.started" | "turn.ended" | "turn.updated" | "item.started" | "item.updated" | "item.ended"
        | "item.delta" | "notice" | "task" => {
            let at = crate::now_ms();
            // 只认原生 user_message 的回显，不以本地乐观写入或排队成功为准。
            if matches!(kind, "item.started" | "item.ended") && frame["item"]["type"] == "user_message" {
                let accepted = session.context_prompt.lock().is_ok_and(|mut pending| {
                    pending.take_if(|id| frame["item"]["prompt_ids"].as_array().is_some_and(|ids| ids.iter().any(|p| p == id.as_str()))).is_some()
                });
                if accepted {
                    super::handoff_context::recorded(sid, &session.kap_session_id);
                }
            }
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
            if surface_journal_error(sid, kind, err_msg) && kind != "turn.ended" {
                crate::watch::emit_board_changed(app, "kimi-kap-notice-err");
            }
            if kind == "turn.started" {
                if let Ok(store) = crate::open_store(&crate::db_path()) {
                    let _ = store.set_session_status(sid, meowo_store::SessionStatus::Running, at);
                }
                crate::watch::emit_board_changed(app, "kimi-kap-turn-start");
            } else if kind == "turn.ended" {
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

/// 将 `KimiJournal::on_frame` 返回的错误原话上报到会话失败条（包含非 `turn.ended` 的 `notice` 错误帧）。
fn surface_journal_error(sid: i64, kind: &str, err_msg: Option<String>) -> bool {
    let Some(msg) = err_msg else {
        return false;
    };
    let summary = if kind == "turn.ended" {
        format!("Kimi 这一轮出错：{msg}")
    } else {
        format!("Kimi 提示错误：{msg}")
    };
    failure::report(sid, failure::classify(&msg), summary, Some(msg));
    true
}

fn on_ws_closed(app: &tauri::AppHandle, sid: i64, session: &Arc<KimiKapSession>) {
    teardown(app, sid, session, false);
}

fn teardown(app: &tauri::AppHandle, sid: i64, session: &Arc<KimiKapSession>, from_stop: bool) {
    if from_stop {
        session.stopping.store(true, Ordering::Release);
    }
    let mut done = session.cleanup_done.lock().unwrap_or_else(|e| e.into_inner());
    if *done {
        return;
    }
    // 只有当前仍登记在会话表里的这一代实例才收尾，避免旧连接回调误伤已重开的同 sid 新会话。
    let is_current = sessions()
        .lock()
        .ok()
        .is_some_and(|t| t.get(&sid).is_some_and(|cur| Arc::ptr_eq(cur, session)));
    if !is_current {
        *done = true;
        return;
    }
    let was_stopping = from_stop || session.stopping.load(Ordering::Acquire);
    session.cancel_open_cards();
    session.ws_writer.close();
    if from_stop {
        session.http.shutdown_best_effort();
    }
    // 无论主动停止还是 WS 意外断开，都必须清理子进程树并 wait() 回收，避免孤儿进程占会话锁或留僵尸。
    crate::proc::kill_descendants(session.pid);
    if let Ok(mut child) = session.child.lock() {
        let _ = child.kill();
        let _ = child.wait();
    }
    if let Some(token) = &session.mcp_token {
        session.broker.revoke_chat_token(token);
    }
    crate::acp::commands::forget(sid);
    crate::acp::options::forget(sid);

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
    // 先完成子进程回收与 store.end_session，再移出会话表并解绑适配器，
    // 避免 stop() 或 is_active 刚变假时 reopen / continue_in_terminal 抢跑。
    if let Ok(mut t) = sessions().lock() {
        if t.get(&sid).is_some_and(|cur| Arc::ptr_eq(cur, session)) {
            t.remove(&sid);
            crate::acp::adapter::unbind(sid, crate::acp::adapter::Kind::KimiKap);
        }
    }
    *done = true;
    drop(done);
    crate::watch::emit_board_changed(app, if from_stop { "kimi-kap-stop" } else { "kimi-kap-closed" });
}

fn sync_agent_state(sid: i64, session: &KimiKapSession, frame: &Value) {
    let snapshot = match session.agent.lock() {
        Ok(mut state) => {
            state.apply(frame);
            if state.model.as_deref() == Some(client::ENV_ALIAS) {
                if let Some(model) = &session.http.env_model {
                    state.model = Some(model.id.clone());
                }
            }
            state.clone()
        }
        Err(_) => return,
    };
    if let Ok(raw) = session.models_raw.lock() {
        if let Some(opts) = crate::acp::options::kap_models(&raw, snapshot.model.as_deref(), snapshot.thinking.as_deref()) {
            crate::acp::options::set(sid, opts);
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

fn sync_context(session: &KimiKapSession, frame: &Value) {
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
                let decision = crate::acp::requests::hold(&app, &s.broker, &card, subject, NO_DEADLINE);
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
                let decision = crate::acp::requests::hold(
                    &app,
                    &s.broker,
                    &card,
                    crate::acp::requests::Subject::Tool,
                    NO_DEADLINE,
                );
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn agent_state_respects_monotonic_profile_revision() {
        let mut state = AgentState::default();
        state.apply(&json!({"status": "running", "model": "k3", "permission_mode": "yolo", "plan_mode": true, "profile_revision": 200}));
        assert_eq!(state.model.as_deref(), Some("k3"));
        assert!(state.plan_mode);
        state.apply(&json!({"status": "idle", "model": "k2", "plan_mode": false, "profile_revision": 100}));
        assert_eq!(state.status, "idle");
        assert_eq!(state.model.as_deref(), Some("k3"));
        assert!(state.plan_mode);
    }

    #[test]
    fn rejected_patch_is_judged_by_its_most_important_setting() {
        let of = |v: Value| patched_setting(v.as_object().unwrap());
        assert_eq!(of(json!({"thinking": "high", "model": "k3"})), Some(Setting::Model));
        assert_eq!(of(json!({"thinking": "high", "permission_mode": "manual"})), Some(Setting::Mode));
        assert_eq!(of(json!({"plan_mode": true})), Some(Setting::Mode));
        assert_eq!(of(json!({"thinking": "high"})), Some(Setting::Effort));
        assert_eq!(of(json!({})), None);
    }

    #[test]
    fn notice_error_frame_surfaces_to_session_failure() {
        let sid = -9_420_008;
        failure::clear(sid);
        let mut j = KimiJournal::new();
        let frame = json!({
            "type": "notice",
            "level": "error",
            "code": "auth.expired",
            "title": "凭据失效",
            "detail": "401 Unauthorized",
            "event_created_at": "2026-12-13T00:00:00Z"
        });
        let (_, err) = j.on_frame(&frame, 100);
        assert!(surface_journal_error(sid, "notice", err));
        let got = failure::current(sid).expect("error notice 应上报到 failure");
        assert_eq!(got.kind, "auth");
        assert!(got.message.contains("401 Unauthorized"));
        failure::clear(sid);
    }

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
        let models = launched.http.get("/api/v1/models").unwrap_or(Value::Null);
        let official_model = models["items"]
            .as_array()
            .and_then(|arr| {
                arr.iter()
                    .find(|m| m["provider"].as_str().is_some_and(|p| p.starts_with("managed:")))
                    .and_then(|m| m["model"].as_str())
                    .map(str::to_string)
            });
        let mut cfg = json!({"permission_mode": "auto", "plan_mode": false});
        if let Some(m) = official_model {
            cfg["model"] = json!(m);
        }
        let created = launched
            .http
            .post("/api/v1/sessions", &json!({"workspace_root": work_dir.to_string_lossy(), "agent_config": cfg}))
            .expect("建会话失败");
        let kap_id = created["id"].as_str().expect("缺少 session id").to_string();

        let (mut reader, writer) =
            ws_client::connect(&launched.endpoint.ws_url, &launched.endpoint.token, Duration::from_secs(10))
                .expect("WS 连接失败");
        writer
            .send_text(&json!({"type": "subscribe", "request_id": "s1", "session_id": kap_id, "agent_ids": ["main"]}).to_string())
            .expect("发送 subscribe 失败");

        let _ = launched
            .http
            .post(
                &format!("/api/v1/sessions/{kap_id}/prompts"),
                &json!({"prompt_id": "p1", "content": [{"type": "text", "text": "Run a shell command that sleeps 4 seconds (`sleep 4`), then say DONE."}]}),
            )
            .expect("发首句失败");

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
            if kind == "ping" {
                let _ = writer.send_text(r#"{"type":"pong"}"#);
                continue;
            }
            let (outs, err) = journal.on_frame(&frame, crate::now_ms());
            assert!(err.is_none(), "回合意外报错：{err:?}");
            if kind == "item.started" && frame["item"]["type"] == "tool_call" && !steered {
                steered = true;
                let st = http_clone
                    .post(
                        &format!("/api/v1/sessions/{kap_id_clone}/steer"),
                        &json!({"prompt_id": "p2", "content": [{"type": "text", "text": "Also include the exact word STEER_OK in your final reply."}]}),
                    )
                    .expect("回合中 /steer 失败");
                assert_eq!(st["status"], "running");
            }
            if (kind == "item.started" || kind == "item.ended")
                && frame["item"]["type"] == "user_message"
                && frame["item"]["prompt_ids"]
                    .as_array()
                    .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some("p2")))
            {
                saw_steer_echo = true;
            }
            if !outs.is_empty() && kind == "turn.ended" && frame["turn"]["continuation"].as_str() != Some("turn") {
                turn_ended = true;
                break;
            }
        }
        writer.close();
        launched.kill();
        assert!(steered && saw_steer_echo && turn_ended && journal.last_reply().contains("STEER_OK"));
    }
}

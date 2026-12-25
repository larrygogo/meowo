//! OpenCode 原生 HTTP + SSE 对话界面宿主：拉起 `opencode serve --hostname 127.0.0.1 --port 0`，
//! 经 OpenCode 原生 OpenAPI 3.1.0 服务管理单会话。
//!
//! 为什么从 `opencode acp` 切到原生 HTTP + SSE：
//! - `POST /session/{id}/prompt_async` 支持回合进行中直接发消息；
//! - 原生支持 `question.asked` / `/question/{id}/reply`，不再被迫设 `OPENCODE_ENABLE_QUESTION_TOOL=false`；
//! - 原生支持图片多模态 `file` part、`/revert`（带文件快照回滚）、`/todo` 与热切 `build`/`plan` agent。

pub(crate) mod client;
pub(crate) mod interactions;
pub(crate) mod journal;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use meowo_agent::acp::AcpTier;
use meowo_protocol::journal::JournalTurnState;
use serde_json::{json, Map, Value};

use crate::acp::adapter::PromptInput;
use crate::acp::failure::{self, Kind};
use crate::acp::runtime::{
    configure_chat_cmd, exchanged_turns, issue_mcp_token, tail_chars, StderrTail, NO_DEADLINE,
};
use crate::acp::sse_client::SseReader;

use self::client::{
    build_parts, default_model_from_providers, parse_commands, parse_models, split_model_id, OpencodeHttp,
};
use self::interactions::{build_permission_card, build_question_card, permission_reply, question_reply};
use self::journal::OpencodeJournal;

const STARTUP_TIMEOUT: Duration = Duration::from_secs(60);

struct OpencodeSession {
    child: Mutex<Child>,
    pid: u32,
    http: OpencodeHttp,
    oc_session_id: String,
    broker: crate::pty::PtyBroker,
    app: tauri::AppHandle,
    stderr: StderrTail,
    stopping: AtomicBool,
    cleanup_done: Mutex<bool>,
    auto_allow: bool,
    mcp_token: Option<String>,
    /// 服务端上报的默认模型（`"provider/model"`），供未手动选模型时 `/compact` 调 `/summarize` 使用。
    default_model: Option<String>,
    /// 当前选中的 agent（`build` / `plan`）。
    agent_name: Mutex<String>,
    journal: Mutex<OpencodeJournal>,
    /// OpenCode permission/question `requestID` → Meowo 审批表 `request_id`。
    open_interactions: Mutex<HashMap<String, String>>,
    msg_seq: AtomicU64,
}

impl OpencodeSession {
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

    fn next_message_id(&self) -> String {
        let seq = self.msg_seq.fetch_add(1, Ordering::Relaxed) + 1;
        ascending_message_id(crate::now_ms(), seq)
    }
}

/// 按 OpenCode 原生 `Identifier.ascending("message")` 格式生成消息 id：
/// `msg_` + `(毫秒时间戳 × 0x1000 + 计数)` 低 48 位的 12 位小写 hex + 14 位 base62 随机串。
/// 会话内消息按 id 字典序排序，未左移的时间戳会排在 OpenCode 生成的助手回复之前，打乱多轮顺序。
fn ascending_message_id(ts_ms: i64, seq: u64) -> String {
    const BASE62: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let counter = ((seq.saturating_sub(1)) % 0x0FFF) + 1;
    let now = (ts_ms.max(0) as u64).wrapping_mul(0x1000).wrapping_add(counter) & 0xFFFF_FFFF_FFFF;
    let mut rnd = [0u8; 14];
    if getrandom::fill(&mut rnd).is_err() {
        for (i, b) in rnd.iter_mut().enumerate() {
            *b = ((seq.wrapping_add(i as u64)) & 0xFF) as u8;
        }
    }
    let tail: String = rnd.iter().map(|b| BASE62[(*b as usize) % 62] as char).collect();
    format!("msg_{now:012x}{tail}")
}

fn sessions() -> &'static Mutex<HashMap<i64, Arc<OpencodeSession>>> {
    static S: OnceLock<Mutex<HashMap<i64, Arc<OpencodeSession>>>> = OnceLock::new();
    S.get_or_init(Mutex::default)
}

fn get(session_id: i64) -> Option<Arc<OpencodeSession>> {
    sessions().lock().ok()?.get(&session_id).cloned()
}

struct Launched {
    child: Child,
    pid: u32,
    http: OpencodeHttp,
    stderr: StderrTail,
    mcp_token: Option<String>,
    broker: crate::pty::PtyBroker,
}

impl Launched {
    fn kill(&mut self) {
        self.http.dispose_best_effort();
        crate::proc::kill_descendants(self.pid);
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(token) = self.mcp_token.take() {
            self.broker.revoke_chat_token(&token);
        }
    }
}

fn random_password() -> Result<String, String> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn launch(
    broker: &crate::pty::PtyBroker,
    exe: &str,
    cwd: &str,
    env: &[(String, String)],
    owner: Option<i64>,
) -> Result<Launched, String> {
    let password = random_password()?;
    let mcp_token = issue_mcp_token(broker, owner);
    let mut cmd = Command::new(exe);
    cmd.args(["serve", "--hostname", "127.0.0.1", "--port", "0"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    configure_chat_cmd(&mut cmd, cwd, env, mcp_token.as_ref());
    // 透传 Meowo MCP 内联配置与虚拟工作区放行规则（与 ACP 宿主一致）。
    let mut grant_env = crate::browser_agent::launch_env("opencode", env);
    let _ = crate::lead_runtime::workspace_grant("opencode", env, Some(cwd), &mut grant_env);
    for (k, v) in &grant_env {
        cmd.env(k, v);
    }
    cmd.env("OPENCODE_SERVER_PASSWORD", &password);

    let revoke = || {
        if let Some((_, token)) = &mcp_token {
            broker.revoke_chat_token(token);
        }
    };
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            revoke();
            return Err(format!("启动 {exe} serve 失败：{e}"));
        }
    };
    let pid = child.id();
    crate::chat_orphans::bind_to_app(&child);
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        let _ = child.kill();
        revoke();
        return Err("拿不到 OpenCode 服务的标准输出".into());
    };
    let stderr_tail = StderrTail::follow(stderr, "opencode-http-stderr");

    let (tx, rx) = std::sync::mpsc::channel::<Result<String, String>>();
    let _ = std::thread::Builder::new().name("opencode-http-stdout".into()).spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let mut sent = false;
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => {
                    if !sent {
                        let _ = tx.send(Err("OpenCode 服务启动后立刻退出".into()));
                    }
                    break;
                }
                Ok(_) => {
                    if !sent {
                        if let Some(origin) = extract_origin(&line) {
                            let _ = tx.send(Ok(origin));
                            sent = true;
                        }
                    }
                }
                Err(e) => {
                    if !sent {
                        let _ = tx.send(Err(format!("读取 OpenCode 服务输出失败：{e}")));
                    }
                    break;
                }
            }
            if sent {
                let mut sink = [0u8; 1024];
                while matches!(reader.read(&mut sink), Ok(n) if n > 0) {}
                break;
            }
        }
    });

    let origin = match rx.recv_timeout(STARTUP_TIMEOUT) {
        Ok(Ok(url)) => url,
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
            return Err("等待 OpenCode 本地服务启动超时".into());
        }
    };

    let http = OpencodeHttp::new(origin, &password);
    Ok(Launched {
        child,
        pid,
        http,
        stderr: stderr_tail,
        mcp_token: mcp_token.map(|(_, t)| t),
        broker: broker.clone(),
    })
}

fn extract_origin(line: &str) -> Option<String> {
    const PREFIX: &str = "http://127.0.0.1:";
    let start = line.find(PREFIX)?;
    let port: String = line[start + PREFIX.len()..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    (!port.is_empty()).then(|| format!("{PREFIX}{port}"))
}

fn register(
    app: &tauri::AppHandle,
    broker: &crate::pty::PtyBroker,
    mut launched: Launched,
    sid: i64,
    oc_id: String,
    agent_name: String,
    auto_allow: bool,
) -> Result<(), String> {
    let sse_url = format!("{}/event", launched.http.origin);
    let sse = SseReader::connect(&sse_url, Some(&launched.http.auth_header), Duration::from_secs(10)).map_err(|e| {
        launched.kill();
        format!("连接 OpenCode 事件流失败：{e}")
    })?;

    let Launched { child, pid, http, stderr, mcp_token, .. } = launched;
    if let Some(token) = &mcp_token {
        broker.rebind_chat_token(token, sid);
    }
    crate::acp::commands::forget(sid);
    crate::acp::options::forget(sid);

    let providers = http.get("/config/providers").unwrap_or(Value::Null);
    let config_model = http
        .get("/config")
        .ok()
        .and_then(|c| c["model"].as_str().map(str::to_string))
        .filter(|m| split_model_id(m).is_some());
    let default_model = config_model.or_else(|| default_model_from_providers(&providers));
    if let Some(opts) = parse_models(&providers, default_model.as_deref(), None) {
        crate::acp::options::set(sid, opts);
    }
    let cmds = http.get("/command").unwrap_or(Value::Null);
    let skills = http.get("/skill").unwrap_or(Value::Null);
    crate::acp::commands::set(sid, parse_commands(&cmds, &skills));

    let session = Arc::new(OpencodeSession {
        child: Mutex::new(child),
        pid,
        http,
        oc_session_id: oc_id,
        broker: broker.clone(),
        app: app.clone(),
        stderr,
        stopping: AtomicBool::new(false),
        cleanup_done: Mutex::new(false),
        auto_allow,
        mcp_token,
        default_model,
        agent_name: Mutex::new(agent_name),
        journal: Mutex::new(OpencodeJournal::new()),
        open_interactions: Mutex::default(),
        msg_seq: AtomicU64::new(0),
    });

    if let Ok(mut table) = sessions().lock() {
        table.insert(sid, session.clone());
        crate::acp::adapter::bind(sid, crate::acp::adapter::Kind::OpencodeHttp);
    }
    spawn_sse_loop(app.clone(), sid, session, sse);
    crate::watch::emit_board_changed(app, "opencode-http-start");
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn start(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    exe: &str,
    cwd: &str,
    env: &[(String, String)],
    tier: Option<AcpTier>,
    selections: &HashMap<String, String>,
    adopt: Option<&crate::acp::adapter::Adopt>,
) -> Result<i64, String> {
    let mut launched = launch(&broker, exe, cwd, env, None)?;
    let created = match launched.http.post("/session", Some(&json!({}))) {
        Ok(v) => v,
        Err(e) => {
            launched.kill();
            return Err(format!("OpenCode 建会话失败：{e}"));
        }
    };
    let Some(oc_id) = created["id"].as_str().filter(|s| !s.is_empty()).map(str::to_string) else {
        launched.kill();
        return Err("OpenCode 建会话没有返回会话 id".into());
    };
    let sid = match crate::acp::session::claim_row("opencode", cwd, &oc_id, launched.pid, env, adopt, None) {
        Ok(sid) => sid,
        Err(e) => {
            launched.kill();
            return Err(e);
        }
    };
    crate::journal::mark_native(sid);
    let agent = selections.get("agent").cloned().unwrap_or_else(|| "build".into());
    register(&app, &broker, launched, sid, oc_id, agent, tier == Some(AcpTier::FullAccess))?;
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
    tier: Option<AcpTier>,
    selections: &HashMap<String, String>,
) -> Result<(), String> {
    if get(sid).is_some() {
        return Err("这条对话还开着".into());
    }
    let fail = |msg: String| -> String {
        failure::report(sid, failure::classify(&msg), msg.clone(), None);
        msg
    };
    let mut launched = launch(&broker, exe, cwd, env, Some(sid)).map_err(&fail)?;
    let (oc_id, rebound) = match launched.http.get(&format!("/session/{prior_id}")) {
        Ok(_) => (prior_id.to_string(), false),
        Err(_) if !exchanged_turns(sid) => match launched.http.post("/session", Some(&json!({}))) {
            Ok(v) => match v["id"].as_str().filter(|s| !s.is_empty()) {
                Some(id) => (id.to_string(), true),
                None => {
                    launched.kill();
                    return Err(fail("OpenCode 建会话没有返回会话 id".into()));
                }
            },
            Err(e) => {
                launched.kill();
                return Err(fail(format!("OpenCode 建会话失败：{e}")));
            }
        },
        Err(e) => {
            launched.kill();
            return Err(fail(format!("OpenCode 会话没能恢复：{e}")));
        }
    };
    let row = if rebound { crate::acp::rebind_row(sid, &oc_id) } else { Ok(()) }
        .and_then(|_| crate::acp::revive_row(sid, launched.pid));
    if let Err(e) = row {
        launched.kill();
        return Err(fail(format!("会话没能恢复：{e}")));
    }
    failure::clear(sid);
    let agent = selections.get("agent").cloned().unwrap_or_else(|| "build".into());
    register(&app, &broker, launched, sid, oc_id, agent, tier == Some(AcpTier::FullAccess)).map_err(fail)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn fork(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    exe: &str,
    cwd: &str,
    env: &[(String, String)],
    tier: Option<AcpTier>,
    selections: &HashMap<String, String>,
    from_id: &str,
) -> Result<i64, String> {
    let mut launched = launch(&broker, exe, cwd, env, None)?;
    let forked = match launched.http.post(&format!("/session/{from_id}/fork"), Some(&json!({}))) {
        Ok(v) => v,
        Err(e) => {
            launched.kill();
            return Err(format!("OpenCode 分叉对话失败：{e}"));
        }
    };
    let Some(new_id) = forked["id"].as_str().filter(|s| !s.is_empty()).map(str::to_string) else {
        launched.kill();
        return Err("OpenCode 分叉对话没有返回新会话 id".into());
    };
    let sid = match crate::acp::session::create_row("opencode", cwd, &new_id, launched.pid, env) {
        Ok(sid) => sid,
        Err(e) => {
            launched.kill();
            return Err(e);
        }
    };
    let agent = selections.get("agent").cloned().unwrap_or_else(|| "build".into());
    register(&app, &broker, launched, sid, new_id, agent, tier == Some(AcpTier::FullAccess))?;
    Ok(sid)
}

pub(crate) fn set_agent(session_id: i64, agent: &str) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    if let Ok(mut slot) = session.agent_name.lock() {
        *slot = agent.to_string();
    }
    Ok(())
}

pub(crate) fn reported_modes(session_id: i64) -> Vec<(String, String)> {
    let Some(session) = get(session_id) else { return Vec::new() };
    let Ok(agent) = session.agent_name.lock() else { return Vec::new() };
    vec![("agent".into(), agent.clone())]
}

/// 发一句话：经 `POST /session/{id}/prompt_async` 直接送达（支持回合中直发与原生图片附件）。
pub(crate) fn prompt(app: tauri::AppHandle, session_id: i64, input: PromptInput) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    crate::chat::ensure_journal_for(session_id);

    if input.attachments.is_empty() {
        if let Some(true) = try_slash_command(&app, &session, session_id, &input.text)? {
            return Ok(());
        }
    }

    let display_text = input.to_plain_text();
    if display_text.trim().is_empty() {
        return Ok(());
    }
    let busy = session.journal.lock().is_ok_and(|j| j.is_running());
    let msg_id = session.next_message_id();
    if let Ok(store) = crate::open_store(&crate::db_path()) {
        let now = crate::now_ms();
        let _ = store.on_user_prompt(session_id, &display_text, now);
        let _ = store.set_last_user_text(session_id, &display_text, now);
        let _ = store.set_session_status(session_id, meowo_store::SessionStatus::Running, now);
    }
    if let Ok(mut j) = session.journal.lock() {
        let outs = j.on_local_prompt(&msg_id, &display_text);
        drop(j);
        crate::journal::write_outs(&app, session_id, outs);
    }
    crate::watch::emit_board_changed(&app, "opencode-http-prompt");

    let stored = crate::session_settings::stored_selections_of(session_id);
    let agent = stored
        .get("agent")
        .cloned()
        .or_else(|| session.agent_name.lock().ok().map(|a| a.clone()))
        .unwrap_or_else(|| "build".into());
    let model_val = stored.get("model").and_then(|m| split_model_id(m));
    let variant = crate::acp::options::turn_effort(
        session_id,
        stored.get("model").map(String::as_str),
        stored.get("effort").map(String::as_str).filter(|e| !e.is_empty()),
    );

    let s = session.clone();
    let app_bg = app.clone();
    std::thread::Builder::new()
        .name("opencode-http-send".into())
        .spawn(move || {
            let parts = build_parts(&input);
            let mut body = Map::new();
            body.insert("messageID".into(), json!(msg_id));
            body.insert("agent".into(), json!(agent));
            if let Some(m) = model_val {
                body.insert("model".into(), m);
            }
            if let Some(v) = variant {
                body.insert("variant".into(), json!(v));
            }
            body.insert("parts".into(), Value::Array(parts));
            let path = format!("/session/{}/prompt_async", s.oc_session_id);
            if let Err(e) = s.http.post(&path, Some(&Value::Object(body))) {
                let still_busy = s.journal.lock().is_ok_and(|j| j.is_running());
                let alive = !s.stopping.load(Ordering::Acquire)
                    && get(session_id).is_some_and(|cur| Arc::ptr_eq(&cur, &s));
                // 回合没起来：把乐观写入的 Running 退回等待，避免会话永久卡在运行中。
                if !busy && !still_busy && alive {
                    if let Ok(store) = crate::open_store(&crate::db_path()) {
                        let _ = store.set_session_status(
                            session_id,
                            meowo_store::SessionStatus::Waiting,
                            crate::now_ms(),
                        );
                    }
                }
                failure::report(session_id, failure::classify(&e), format!("OpenCode 发送失败：{e}"), None);
                crate::watch::emit_board_changed(&app_bg, "opencode-http-send-err");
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

/// 撤回上一轮（`POST /session/{id}/revert`，OpenCode 会同步还原工作区文件快照）。
pub(crate) fn undo_turn(app: tauri::AppHandle, session_id: i64, message_id: Option<&str>) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    let target = match message_id.filter(|s| !s.is_empty()) {
        Some(id) => id.to_string(),
        None => session
            .journal
            .lock()
            .ok()
            .and_then(|j| j.last_user_message_id().map(str::to_string))
            .ok_or("当前没有可撤回的回合")?,
    };
    session
        .http
        .post(&format!("/session/{}/revert", session.oc_session_id), Some(&json!({"messageID": target})))
        .map_err(|e| format!("OpenCode 撤回失败：{e}"))?;
    crate::journal::put_now(
        &app,
        session_id,
        format!("oc:undo-{}", crate::now_ms()),
        None,
        meowo_protocol::journal::JournalBody::Status {
            text: "已撤回上一轮对话与改动".into(),
            label: Some("撤回".into()),
            presentation: "notice".into(),
        },
    );
    Ok(())
}

fn resolve_compact_model(
    stored: &HashMap<String, String>,
    options: Option<&meowo_protocol::ipc::ChatOptionsDto>,
    default_model: Option<&str>,
) -> Option<Value> {
    let candidates = [
        stored.get("model").map(String::as_str),
        options.and_then(|o| o.model.as_deref()),
        default_model,
        options.and_then(|o| o.models.first().map(|m| m.id.as_str())),
    ];
    candidates.into_iter().flatten().find_map(split_model_id)
}

fn is_registered_server_command(cmds: &[meowo_protocol::ipc::ChatCommandDto], cmd: &str) -> bool {
    let lower = cmd.to_ascii_lowercase();
    if matches!(lower.as_str(), "clear" | "compact" | "undo") {
        return false;
    }
    cmds.iter().any(|c| c.name.eq_ignore_ascii_case(cmd))
}

fn dispatch_server_slash(
    http: &OpencodeHttp,
    oc_session_id: &str,
    cmds: &[meowo_protocol::ipc::ChatCommandDto],
    compact_model: Option<Value>,
    cmd: &str,
    args: &str,
) -> Result<bool, String> {
    if cmd.eq_ignore_ascii_case("compact") {
        let model = compact_model.ok_or_else(|| "当前没有可用模型，无法压缩上下文".to_string())?;
        http.post(&format!("/session/{oc_session_id}/summarize"), Some(&model))
            .map_err(|e| format!("OpenCode 压缩上下文失败：{e}"))?;
        return Ok(true);
    }
    if !is_registered_server_command(cmds, cmd) {
        return Ok(false);
    }
    let body = json!({"command": cmd, "arguments": args});
    // 已注册的斜杠命令失败或超时必须返回错误，不能回退到 prompt_async 导致同一条命令执行两次。
    http.post(&format!("/session/{oc_session_id}/command"), Some(&body))
        .map_err(|e| format!("执行 OpenCode 命令 /{cmd} 失败：{e}"))?;
    Ok(true)
}

fn try_slash_command(
    app: &tauri::AppHandle,
    session: &Arc<OpencodeSession>,
    sid: i64,
    raw: &str,
) -> Result<Option<bool>, String> {
    let trimmed = raw.trim();
    let Some(rest) = trimmed.strip_prefix('/') else { return Ok(None) };
    let (cmd, args) = match rest.split_once(char::is_whitespace) {
        Some((c, a)) => (c, a.trim()),
        None => (rest, ""),
    };
    if cmd.eq_ignore_ascii_case("undo") {
        undo_turn(app.clone(), sid, None)?;
        return Ok(Some(true));
    }
    let stored = crate::session_settings::stored_selections_of(sid);
    let opts = crate::acp::options::get(sid);
    let compact_model = resolve_compact_model(&stored, opts.as_ref(), session.default_model.as_deref());
    let cmds = crate::acp::commands::get(sid).unwrap_or_default();
    let handled = dispatch_server_slash(&session.http, &session.oc_session_id, &cmds, compact_model, cmd, args)?;
    Ok(Some(handled))
}

pub(crate) fn cancel(session_id: i64) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    session.cancel_open_cards();
    session
        .http
        .post(&format!("/session/{}/abort", session.oc_session_id), None)
        .map_err(|e| format!("中断 OpenCode 回合失败：{e}"))?;
    Ok(())
}

pub(crate) fn stop(session_id: i64) -> Result<(), String> {
    let Some(session) = get(session_id) else {
        return Ok(());
    };
    teardown(&session.app, session_id, &session, true);
    Ok(())
}

fn spawn_sse_loop(app: tauri::AppHandle, sid: i64, session: Arc<OpencodeSession>, mut reader: SseReader) {
    let _ = std::thread::Builder::new().name("opencode-http-sse".into()).spawn(move || {
        while let Some(raw) = reader.next_data() {
            if let Ok(ev) = serde_json::from_str::<Value>(&raw) {
                on_sse_event(&app, sid, &session, &ev);
            }
        }
        on_sse_closed(&app, sid, &session);
    });
}

fn event_session_id(ev: &Value) -> Option<&str> {
    let p = &ev["properties"];
    p["sessionID"]
        .as_str()
        .or_else(|| p["info"]["sessionID"].as_str())
        .or_else(|| p["info"]["id"].as_str())
        .or_else(|| p["part"]["sessionID"].as_str())
}

fn on_sse_event(app: &tauri::AppHandle, sid: i64, session: &Arc<OpencodeSession>, ev: &Value) {
    if let Some(ev_sid) = event_session_id(ev) {
        if ev_sid != session.oc_session_id {
            return;
        }
    }
    let kind = ev["type"].as_str().unwrap_or("");
    let props = &ev["properties"];
    match kind {
        "session.updated" => {
            if let Some(title) = props["info"]["title"].as_str().and_then(crate::acp::title::clean) {
                if !title.starts_with("New session - ") {
                    crate::acp::title::adopt(app, sid, &title);
                }
            }
        }
        "todo.updated" => sync_todos(sid, props),
        "permission.asked" => on_permission_asked(app, sid, session, props),
        "permission.replied" => cancel_card(session, props["requestID"].as_str()),
        "question.asked" => on_question_asked(app, sid, session, props),
        "question.replied" | "question.rejected" => cancel_card(session, props["requestID"].as_str()),
        "session.status" | "session.idle" | "session.error" | "message.updated" | "message.part.updated"
        | "message.part.delta" => {
            let at = crate::now_ms();
            let (outs, ended, err_msg, reply, running) = match session.journal.lock() {
                Ok(mut j) => {
                    let (outs, ended, err) = j.on_event(ev, at);
                    (outs, ended, err, j.last_reply().to_string(), j.is_running())
                }
                Err(_) => return,
            };
            if !outs.is_empty() {
                crate::journal::write_outs(app, sid, outs);
            }
            if running && kind == "session.status" {
                if let Ok(store) = crate::open_store(&crate::db_path()) {
                    let _ = store.set_session_status(sid, meowo_store::SessionStatus::Running, at);
                }
                crate::watch::emit_board_changed(app, "opencode-http-busy");
            }
            if let Some(msg) = err_msg {
                failure::report(sid, failure::classify(&msg), format!("OpenCode 这一轮出错：{msg}"), Some(msg));
                if !ended {
                    if let Ok(store) = crate::open_store(&crate::db_path()) {
                        let _ = store.set_session_status(sid, meowo_store::SessionStatus::Waiting, at);
                    }
                    crate::watch::emit_board_changed(app, "opencode-http-err");
                }
            }
            if ended {
                if let Ok(store) = crate::open_store(&crate::db_path()) {
                    let last = (!reply.trim().is_empty()).then_some(reply.as_str());
                    let _ = store.finish_turn(sid, last, at);
                }
                crate::watch::emit_board_changed(app, "opencode-http-idle");
            }
        }
        _ => {}
    }
}

fn on_sse_closed(app: &tauri::AppHandle, sid: i64, session: &Arc<OpencodeSession>) {
    teardown(app, sid, session, false);
}

fn teardown(app: &tauri::AppHandle, sid: i64, session: &Arc<OpencodeSession>, from_stop: bool) {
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
    if from_stop {
        session.http.dispose_best_effort();
    }
    // 无论主动停止还是 SSE 意外断开，都必须清理子进程树并 wait() 回收，避免孤儿进程占锁或留僵尸。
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
        failure::report(sid, Kind::Other, "OpenCode 本地服务意外退出", detail);
    }
    if let Ok(store) = crate::open_store(&crate::db_path()) {
        let _ = store.end_session(sid, crate::now_ms());
    }
    // 先完成子进程回收与 store.end_session，再移出会话表并解绑适配器，
    // 避免 stop() 或 is_active 刚变假时 reopen / continue_in_terminal 抢跑。
    if let Ok(mut t) = sessions().lock() {
        if t.get(&sid).is_some_and(|cur| Arc::ptr_eq(cur, session)) {
            t.remove(&sid);
            crate::acp::adapter::unbind(sid, crate::acp::adapter::Kind::OpencodeHttp);
        }
    }
    *done = true;
    drop(done);
    crate::watch::emit_board_changed(app, if from_stop { "opencode-http-stop" } else { "opencode-http-closed" });
}

fn sync_todos(sid: i64, props: &Value) {
    let Some(items) = props["todos"].as_array() else { return };
    let todos: Vec<meowo_store::TodoInput> = items
        .iter()
        .filter_map(|item| {
            let content = item["content"].as_str()?.trim().to_string();
            if content.is_empty() {
                return None;
            }
            let status = match item["status"].as_str() {
                Some("completed") => meowo_store::TodoStatus::Completed,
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

fn cancel_card(session: &OpencodeSession, req_id: Option<&str>) {
    let Some(id) = req_id else { return };
    if let Some(rid) = session.open_interactions.lock().ok().and_then(|mut m| m.remove(id)) {
        session.broker.cancel_external_approval(&rid);
    }
}

fn on_permission_asked(app: &tauri::AppHandle, sid: i64, session: &Arc<OpencodeSession>, props: &Value) {
    let Some((req_id, card, subject)) = build_permission_card(sid, props) else { return };
    if session.auto_allow {
        let _ = session
            .http
            .post(&format!("/permission/{req_id}/reply"), Some(&json!({"reply": "once"})));
        return;
    }
    if !claim_interaction(session, &req_id, &card.request_id) {
        return;
    }
    let (app, s) = (app.clone(), session.clone());
    let _ = std::thread::Builder::new().name("opencode-perm".into()).spawn(move || {
        let decision = crate::acp::requests::hold(&app, &s.broker, &card, subject, NO_DEADLINE);
        if let Ok(mut map) = s.open_interactions.lock() {
            map.remove(&req_id);
        }
        let body = permission_reply(&decision);
        let _ = s.http.post(&format!("/permission/{req_id}/reply"), Some(&body));
    });
}

fn on_question_asked(app: &tauri::AppHandle, sid: i64, session: &Arc<OpencodeSession>, props: &Value) {
    let Some((req_id, card, keys)) = build_question_card(sid, props) else { return };
    if !claim_interaction(session, &req_id, &card.request_id) {
        return;
    }
    let (app, s) = (app.clone(), session.clone());
    let _ = std::thread::Builder::new().name("opencode-question".into()).spawn(move || {
        let decision = crate::acp::requests::hold(
            &app,
            &s.broker,
            &card,
            crate::acp::requests::Subject::Tool,
            NO_DEADLINE,
        );
        if let Ok(mut map) = s.open_interactions.lock() {
            map.remove(&req_id);
        }
        match question_reply(&decision, &keys) {
            Some(body) => {
                let _ = s.http.post(&format!("/question/{req_id}/reply"), Some(&body));
            }
            None => {
                let _ = s.http.post(&format!("/question/{req_id}/reject"), None);
            }
        }
    });
}

fn claim_interaction(session: &OpencodeSession, req_id: &str, card_id: &str) -> bool {
    let Ok(mut map) = session.open_interactions.lock() else { return false };
    if map.contains_key(req_id) {
        return false;
    }
    map.insert(req_id.to_string(), card_id.to_string());
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_loopback_origin_from_serve_stdout() {
        assert_eq!(
            extract_origin("opencode server listening on http://127.0.0.1:55822\n").as_deref(),
            Some("http://127.0.0.1:55822")
        );
        assert_eq!(extract_origin("starting..."), None);
    }

    #[test]
    fn ascending_message_id_sorts_after_opencode_native_ids() {
        let t0: i64 = 1_770_000_000_000;
        let user1 = ascending_message_id(t0, 1);
        // 模拟 OpenCode 原生 Identifier.ascending("message") 生成的第一轮助手回复 id。
        let native_now = ((t0 + 500) as u64).wrapping_mul(0x1000).wrapping_add(1) & 0xFFFF_FFFF_FFFF;
        let assistant1 = format!("msg_{native_now:012x}00000000000000");
        let user2 = ascending_message_id(t0 + 1000, 2);
        let user2_same_ms = ascending_message_id(t0 + 1000, 3);

        assert!(user1.starts_with("msg_"));
        assert_eq!(user1.len(), 30);
        assert!(user1 < assistant1, "{user1} 应排在第一轮助手回复 {assistant1} 之前");
        assert!(assistant1 < user2, "第二轮用户消息 {user2} 必须排在第一轮助手回复 {assistant1} 之后");
        assert!(user2 < user2_same_ms, "同毫秒内应按计数递增: {user2} < {user2_same_ms}");
    }

    #[test]
    fn compact_resolves_default_model_and_failed_slash_command_does_not_fall_through() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use meowo_protocol::ipc::{ChatCommandDto, ChatModelDto, ChatOptionsDto};

        // 1. 未显式选模型时，/compact 应从 options / default_model 回退解析模型。
        let empty = HashMap::new();
        let opts = ChatOptionsDto {
            models: vec![ChatModelDto { id: "openai/gpt-5".into(), label: "GPT-5".into(), efforts: vec![], default_effort: None }],
            model: Some("anthropic/claude-sonnet-4".into()),
            ..Default::default()
        };
        assert_eq!(
            resolve_compact_model(&empty, Some(&opts), None),
            Some(json!({"providerID": "anthropic", "modelID": "claude-sonnet-4"}))
        );
        assert_eq!(
            resolve_compact_model(&empty, None, Some("openai/gpt-5")),
            Some(json!({"providerID": "openai", "modelID": "gpt-5"}))
        );

        // 2. 起本地桩服务验证：/compact 命中 /summarize；已注册命令报错返回 Err 而非 Ok(false)；未注册斜杠文本放行。
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let timeout = std::time::Duration::from_secs(10);
            listener.set_nonblocking(true).unwrap();
            for _ in 0..2 {
                let deadline = std::time::Instant::now() + timeout;
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(std::time::Instant::now() < deadline, "missing slash request");
                            std::thread::sleep(std::time::Duration::from_millis(5));
                        }
                        Err(error) => panic!("accept failed: {error}"),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream.set_read_timeout(Some(timeout)).unwrap();
                use std::io::{BufRead, BufReader};
                let mut reader = BufReader::new(&stream);
                let mut req = String::new();
                reader.read_line(&mut req).unwrap();
                let mut length = 0;
                for line in reader.by_ref().lines() {
                    let line = line.unwrap();
                    if line.is_empty() {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':') {
                        if name.eq_ignore_ascii_case("content-length") {
                            length = value.trim().parse().unwrap();
                        }
                    }
                }
                reader.read_exact(&mut vec![0; length]).unwrap();
                if req.starts_with("POST /session/ses_1/summarize ") {
                    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 2\r\n\r\n{}");
                } else {
                    let _ = stream.write_all(b"HTTP/1.1 500 Internal Server Error\r\nConnection: close\r\nContent-Length: 19\r\n\r\n{\"error\":\"timeout\"}");
                }
            }
        });

        let http = OpencodeHttp::new(format!("http://{addr}"), "pw");
        let cmds = vec![
            ChatCommandDto { name: "compact".into(), kind: "command".into(), token: "/".into(), description: None, argument_hint: None },
            ChatCommandDto { name: "review".into(), kind: "command".into(), token: "/".into(), description: None, argument_hint: None },
        ];
        let compact_model = resolve_compact_model(&empty, None, Some("anthropic/claude-sonnet-4"));
        assert_eq!(dispatch_server_slash(&http, "ses_1", &cmds, compact_model.clone(), "compact", ""), Ok(true));

        // 已注册的 /review 失败时必须返回 Err，防止上层回退 prompt_async 二次执行。
        let err = dispatch_server_slash(&http, "ses_1", &cmds, compact_model.clone(), "review", "main").unwrap_err();
        assert!(err.contains("review"), "unexpected err: {err}");

        // 未注册路径（如 /etc/hosts）直接放行，不打 /command。
        assert_eq!(dispatch_server_slash(&http, "ses_1", &cmds, compact_model, "etc/hosts", ""), Ok(false));

        server.join().unwrap();
    }

    /// 隔离真机探针：在临时 `OPENCODE_CONFIG_DIR` / `XDG_DATA_HOME` 里拉起真实 `opencode serve`，
    /// 验证 Basic Auth 握手、建会话、SSE `/event` 连接、`/config/providers`、`/command`、`/fork` 与优雅释放。
    #[test]
    #[ignore]
    fn real_opencode_http_live_probe() {
        let inst = meowo_agent::installation(meowo_agent::id::OPENCODE).expect("本机未安装 opencode");
        let exe = inst.launch_argv().into_iter().next().expect("缺少 opencode 可执行文件");
        let tmp = tempfile::tempdir().unwrap();
        let cfg_dir = tmp.path().join("oc-config");
        let data_dir = tmp.path().join("oc-data");
        let work_dir = tmp.path().join("work");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::create_dir_all(&work_dir).unwrap();

        let broker = crate::pty::PtyBroker::new().unwrap();
        let env = vec![
            ("OPENCODE_CONFIG_DIR".into(), cfg_dir.to_string_lossy().into_owned()),
            ("XDG_DATA_HOME".into(), data_dir.to_string_lossy().into_owned()),
        ];
        let mut launched = launch(&broker, &exe, &work_dir.to_string_lossy(), &env, None).expect("启动 opencode serve 失败");
        assert!(launched.http.origin.starts_with("http://127.0.0.1:"));

        // 校验 Basic Auth 生效：无认证请求会被 401 拒绝。
        let unauth = ureq::get(&format!("{}/config/providers", launched.http.origin)).call();
        assert!(unauth.is_err(), "未认证请求应被 401 拒绝");

        // 校验建会话、拉取模型与命令目录、SSE 连接与分叉。
        let created = launched.http.post("/session", Some(&json!({}))).expect("建会话失败");
        let oc_id = created["id"].as_str().expect("缺少 session id").to_string();
        assert!(!oc_id.is_empty());

        let providers = launched.http.get("/config/providers").expect("读取 providers 失败");
        assert!(providers["providers"].is_array());

        let cmds = launched.http.get("/command").expect("读取命令列表失败");
        assert!(cmds.is_array());

        let sse_url = format!("{}/event", launched.http.origin);
        let mut sse = SseReader::connect(&sse_url, Some(&launched.http.auth_header), Duration::from_secs(10))
            .expect("连接 SSE 失败");
        let first_ev = sse.next_data().expect("SSE 应收到 server.connected 首帧");
        assert!(first_ev.contains("server.connected"), "首帧不是 server.connected: {first_ev}");

        let forked = launched.http.post(&format!("/session/{oc_id}/fork"), Some(&json!({}))).expect("分叉会话失败");
        assert!(forked["id"].as_str().is_some_and(|id| !id.is_empty() && id != oc_id));

        launched.kill();
    }
}

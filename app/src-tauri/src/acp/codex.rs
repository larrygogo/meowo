//! Codex 的对话界面宿主：拉起 `codex app-server`（stdio 上的 JSON-RPC），同 Orca。一个进程一个 thread。
//!
//! 和 ACP 宿主（[`super::session`]）同一个分工（decisions D11）：对话内容不经这里转发，thread 就是 rollout，
//! 对话页照旧读 `~/.codex/sessions/**/rollout-*-<thread id>.jsonl`。这里只做：
//! 1. `initialize` → `initialized` → `thread/start`（带权限三字段），用 thread id 建会话行；
//! 2. 发消息 `turn/start`、中断 `turn/interrupt`，按 `turn/completed` 收回合；
//! 3. 命令 / 改文件的审批请求（`item/commandExecution/requestApproval`、`item/fileChange/requestApproval`）
//!    接现有审批卡，其余反向请求按 Orca 的安全答法回；
//! 4. 进程退出时收尾会话行，撤掉挂着的卡。
//!
//! Meowo 自己的 codex hook 在这个进程里关掉（同 Orca `codexOrcaHooksOffArgs`）：状态与权限由宿主直接管，
//! hook 再走一遍只会多一张审批卡。传输复用 ACP 的 JSON-RPC 层（[`super::peer`]，codex 0.169 实测接受
//! 带 `jsonrpc` 字段的消息）。

use std::collections::HashMap;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use meowo_protocol::broker::{ApprovalDecision, ApprovalRequest};
use serde_json::{json, Value};

use super::peer::{Incoming, Peer};

/// 握手、建 thread 的等待上限：app-server 冷启动要连 MCP，实测数秒。
const SETUP_TIMEOUT: Duration = Duration::from_secs(60);
/// `turn/start`、`turn/interrupt` 这类即时应答的请求。
const RPC_TIMEOUT: Duration = Duration::from_secs(30);
/// 权限卡等人作答的上限，与 hook 审批同一口径。
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(300);

const COMMAND_APPROVAL: &str = "item/commandExecution/requestApproval";
const FILE_CHANGE_APPROVAL: &str = "item/fileChange/requestApproval";

struct CodexSession {
    peer: Arc<Peer>,
    child: Mutex<Child>,
    thread_id: String,
    /// 正在跑的回合 id（`turn/start` 的应答或 `turn/started` 通知里来），中断要用。
    turn_id: Mutex<Option<String>>,
    /// 本回合最后一条 agent 回复（`item/completed` 的 agentMessage），回合结束写进 last_ai_text。
    reply: Mutex<Option<String>>,
    /// 还没答的审批卡 request_id，中断或退出时撤卡。
    open_requests: Mutex<Vec<String>>,
    broker: crate::pty::PtyBroker,
}

impl CodexSession {
    fn cancel_open_cards(&self) {
        for request_id in self
            .open_requests
            .lock()
            .map(|r| r.clone())
            .unwrap_or_default()
        {
            self.broker.cancel_external_approval(&request_id);
        }
    }
}

fn sessions() -> &'static Mutex<HashMap<i64, Arc<CodexSession>>> {
    static S: OnceLock<Mutex<HashMap<i64, Arc<CodexSession>>>> = OnceLock::new();
    S.get_or_init(Mutex::default)
}

fn get(session_id: i64) -> Option<Arc<CodexSession>> {
    sessions().lock().ok()?.get(&session_id).cloned()
}

pub(crate) fn is_active(session_id: i64) -> bool {
    sessions().lock().is_ok_and(|s| s.contains_key(&session_id))
}

/// app-server 进程的 argv 与 `thread/start` 要带的模型。`argv` 是终端会话本来的 argv：可执行前缀照用，
/// `-c`/`--enable`/`--disable` 交给 app-server，`-m/--model` 改成 thread 参数，其余 TUI 参数（权限、
/// 子命令）丢掉——权限由 `thread/start` 的三字段给。拆不开（`--profile`、`--oss` 等）返回 None。
pub(crate) fn server_argv(
    argv: &[String],
    owns: impl Fn(&str) -> bool,
    hooks_off: &[String],
) -> Option<(Vec<String>, Option<String>)> {
    let split = crate::lead_native::codex_app_server::split_argv(argv, owns)?;
    let model = split
        .tui
        .iter()
        .position(|a| a == "-m" || a == "--model")
        .and_then(|i| split.tui.get(i + 1).cloned())
        .or_else(|| {
            split
                .tui
                .iter()
                .find_map(|a| a.strip_prefix("--model=").map(str::to_string))
        });
    let mut out = split.prefix;
    out.push("app-server".into());
    out.extend(split.server);
    out.extend(hooks_off.iter().cloned());
    Some((out, model))
}

/// 拉起 `codex app-server`、握手、建 thread，返回 sessions 表的行 id。
pub(crate) fn start(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    argv: &[String],
    cwd: &str,
    env: &[(String, String)],
    policy: Option<Value>,
) -> Result<i64, String> {
    let agent = meowo_agent::registry::by_id("codex").ok_or("未知 agent")?;
    let hooks_off = meowo_agent::plugins::codex::chat_hooks_off_args(env);
    let (server, model) = server_argv(argv, |name| agent.owns_process(name), &hooks_off)
        .ok_or("这条 Codex 启动命令带了对话界面不支持的参数（如 --profile、--oss），请改用终端")?;
    let mut cmd = Command::new(&server[0]);
    cmd.args(&server[1..])
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    crate::clean_env::strip_inherited_agent_env_cmd(&mut cmd, true);
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.env_remove(meowo_reporter::hook_http::ENV_PORT)
        .env_remove(meowo_reporter::hook_http::ENV_TOKEN)
        .env_remove("MEOWO_PTY_LAUNCH")
        .env_remove("MEOWO_PTY_DB");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动 codex app-server 失败：{e}"))?;
    let pid = child.id();
    let stdin = child.stdin.take().ok_or("拿不到 Codex 进程的 stdin")?;
    let stdout = child.stdout.take().ok_or("拿不到 Codex 进程的 stdout")?;

    // 读线程先起来；thread 建好、会话行建好之前不会有审批请求（还没有回合）。
    let slot: Arc<OnceLock<i64>> = Arc::default();
    let handler_slot = slot.clone();
    let handler_app = app.clone();
    let peer_cell: Arc<OnceLock<Arc<Peer>>> = Arc::default();
    let handler_peer = peer_cell.clone();
    let peer = Peer::start(Box::new(stdout), Box::new(stdin), move |msg| {
        let Some(&sid) = handler_slot.get() else {
            // 会话行建好之前的反向请求（不该有）也要答，不能让 codex 干等。
            if let (Incoming::Request { id, .. }, Some(peer)) = (&msg, handler_peer.get()) {
                let _ = peer.respond(id.clone(), Err((-32001, "Meowo 会话还没建好".into())));
            }
            return;
        };
        on_incoming(&handler_app, sid, &handler_peer, msg);
    });
    let _ = peer_cell.set(peer.clone());

    let fail = |child: &mut Child, e: String| {
        crate::proc::kill_descendants(child.id());
        let _ = child.kill();
        e
    };
    let init = peer.request(
        "initialize",
        crate::lead_native::codex_app_server::meowo_client_info(),
        Some(SETUP_TIMEOUT),
    );
    if let Err(e) = init {
        return Err(fail(&mut child, format!("Codex 对话界面握手失败：{e}")));
    }
    let _ = peer.notify("initialized", json!({}));
    let started = match peer.request(
        "thread/start",
        thread_start_params(cwd, policy.as_ref(), model.as_deref()),
        Some(SETUP_TIMEOUT),
    ) {
        Ok(v) => v,
        Err(e) => return Err(fail(&mut child, format!("Codex 建对话失败：{e}"))),
    };
    let Some(thread_id) = started["thread"]["id"].as_str().map(str::to_string) else {
        return Err(fail(&mut child, "Codex 建对话没有返回 thread id".into()));
    };
    let sid = match super::session::create_row("codex", cwd, &thread_id, pid) {
        Ok(sid) => sid,
        Err(e) => return Err(fail(&mut child, e)),
    };
    let session = Arc::new(CodexSession {
        peer,
        child: Mutex::new(child),
        thread_id,
        turn_id: Mutex::default(),
        reply: Mutex::default(),
        open_requests: Mutex::default(),
        broker,
    });
    sessions()
        .lock()
        .map_err(|_| "对话界面会话表锁失效")?
        .insert(sid, session);
    let _ = slot.set(sid);
    crate::watch::emit_board_changed(&app, "chat-codex-start");
    Ok(sid)
}

pub(crate) fn thread_start_params(cwd: &str, policy: Option<&Value>, model: Option<&str>) -> Value {
    let mut params = json!({"cwd": cwd});
    if let Some(Value::Object(policy)) = policy {
        for (k, v) in policy {
            params[k] = v.clone();
        }
    }
    if let Some(model) = model {
        params["model"] = json!(model);
    }
    params
}

/// 发一句话：`turn/start` 应答（带回合 id）就返回，回合结束由 `turn/completed` 收。回合进行中再发，
/// codex 会把它并进当前回合（同终端里回合中途插话）。
pub(crate) fn prompt(app: tauri::AppHandle, session_id: i64, text: String) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    if let Ok(store) = crate::open_store(&crate::db_path()) {
        let now = crate::now_ms();
        let _ = store.on_user_prompt(session_id, &text, now);
        let _ = store.set_last_user_text(session_id, &text, now);
        let _ = store.set_session_status(session_id, meowo_store::SessionStatus::Running, now);
    }
    crate::watch::emit_board_changed(&app, "chat-codex-prompt");
    let reply = session
        .peer
        .request(
            "turn/start",
            turn_start_params(&session.thread_id, &text),
            Some(RPC_TIMEOUT),
        )
        .map_err(|e| format!("Codex 没接下这句话：{e}"))?;
    if let Some(turn) = reply["turn"]["id"].as_str() {
        if let Ok(mut t) = session.turn_id.lock() {
            *t = Some(turn.to_string());
        }
    }
    Ok(())
}

pub(crate) fn turn_start_params(thread_id: &str, text: &str) -> Value {
    json!({
        "threadId": thread_id,
        "input": [{"type": "text", "text": text, "text_elements": []}],
    })
}

/// 中断当前回合（`turn/interrupt`），挂着的卡一并撤掉；codex 随后发 `turn/completed`（interrupted）。
pub(crate) fn cancel(session_id: i64) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    session.cancel_open_cards();
    let Some(turn) = session.turn_id.lock().ok().and_then(|t| t.clone()) else {
        return Ok(()); // 没有在跑的回合
    };
    session
        .peer
        .request(
            "turn/interrupt",
            json!({"threadId": session.thread_id, "turnId": turn}),
            Some(RPC_TIMEOUT),
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// 结束 app-server（连同它起的命令子进程）。会话行由 Closed 收尾；之后「恢复」在终端里 `codex resume <id>`。
pub(crate) fn stop(session_id: i64) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    let mut child = session.child.lock().map_err(|_| "Codex 进程锁失效")?;
    crate::proc::kill_descendants(child.id());
    child.kill().map_err(|e| e.to_string())?;
    let _ = child.wait();
    Ok(())
}

fn on_incoming(app: &tauri::AppHandle, sid: i64, peer: &OnceLock<Arc<Peer>>, msg: Incoming) {
    match msg {
        Incoming::Notification { method, params } => on_notification(app, sid, &method, &params),
        Incoming::Request { id, method, params } => {
            let Some(peer) = peer.get().cloned() else {
                return;
            };
            if method != COMMAND_APPROVAL && method != FILE_CHANGE_APPROVAL {
                let _ = match safe_reply(&method) {
                    Ok(result) => peer.respond(id, Ok(result)),
                    Err(message) => peer.respond(id, Err((-32001, message))),
                };
                return;
            }
            // 等人作答可能要几分钟，不能占着读线程。
            let _ = std::thread::Builder::new()
                .name("codex-chat-permission".into())
                .spawn(move || {
                    let decision = ask_permission(sid, &method, &params);
                    let _ = peer.respond(id, Ok(json!({"decision": decision})));
                });
        }
        Incoming::Closed => {
            let removed = sessions().lock().ok().and_then(|mut s| s.remove(&sid));
            if let Some(session) = removed {
                session.cancel_open_cards();
                if let Ok(mut child) = session.child.lock() {
                    crate::proc::kill_descendants(child.id());
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
            if let Ok(store) = crate::open_store(&crate::db_path()) {
                let _ = store.end_session(sid, crate::now_ms());
            }
            crate::watch::emit_board_changed(app, "chat-codex-closed");
        }
    }
}

fn on_notification(app: &tauri::AppHandle, sid: i64, method: &str, params: &Value) {
    let Some(session) = get(sid) else { return };
    match method {
        "turn/started" => {
            if let (Some(turn), Ok(mut t)) = (params["turn"]["id"].as_str(), session.turn_id.lock())
            {
                *t = Some(turn.to_string());
            }
            if let Ok(mut r) = session.reply.lock() {
                *r = None;
            }
        }
        "item/completed" if params["item"]["type"] == "agentMessage" => {
            if let (Some(text), Ok(mut r)) = (params["item"]["text"].as_str(), session.reply.lock())
            {
                *r = Some(text.to_string());
            }
        }
        "turn/completed" => {
            if let Ok(mut t) = session.turn_id.lock() {
                *t = None;
            }
            let reply = session.reply.lock().ok().and_then(|mut r| r.take());
            if let Ok(store) = crate::open_store(&crate::db_path()) {
                let text = reply.as_deref().filter(|t| !t.trim().is_empty());
                let _ = store.finish_turn(sid, text, crate::now_ms());
            }
            crate::watch::emit_board_changed(app, "chat-codex-turn-done");
        }
        _ => {}
    }
}

/// 不接审批卡的反向请求怎么答（同 Orca `disposeCodexServerRequest`）：都给不放行的安全答复，不让 codex 干等。
pub(crate) fn safe_reply(method: &str) -> Result<Value, String> {
    match method {
        "mcpServer/elicitation/request" => {
            Ok(json!({"action": "decline", "content": null, "_meta": null}))
        }
        "item/permissions/requestApproval" => {
            Ok(json!({"permissions": {}, "scope": "turn", "strictAutoReview": true}))
        }
        "item/tool/call" => Ok(json!({"contentItems": [], "success": false})),
        "applyPatchApproval" | "execCommandApproval" => Ok(json!({"decision": "abort"})),
        _ => Err(format!("Meowo 不支持 {method}")),
    }
}

fn ask_permission(sid: i64, method: &str, params: &Value) -> &'static str {
    let Some(session) = get(sid) else {
        return "cancel";
    };
    let card = approval_request(sid, method, params);
    if let Ok(mut open) = session.open_requests.lock() {
        open.push(card.request_id.clone());
    }
    let decision = session
        .broker
        .hold_external_approval(&card, APPROVAL_TIMEOUT);
    if let Ok(mut open) = session.open_requests.lock() {
        open.retain(|id| id != &card.request_id);
    }
    decision_for(&decision)
}

pub(crate) fn approval_request(sid: i64, method: &str, params: &Value) -> ApprovalRequest {
    let command = params["command"].as_str().map(str::to_string).or_else(|| {
        params["command"].as_array().map(|parts| {
            parts
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" ")
        })
    });
    let reason = params["reason"].as_str().filter(|r| !r.trim().is_empty());
    let (tool_name, input) = if method == COMMAND_APPROVAL {
        (
            "Bash",
            json!({"command": command.clone().unwrap_or_default(), "cwd": params["cwd"]}),
        )
    } else {
        (
            "Edit",
            json!({"grantRoot": params["grantRoot"], "reason": params["reason"]}),
        )
    };
    ApprovalRequest {
        session_id: sid,
        request_id: format!(
            "{}{sid}-{}-{}",
            super::REQUEST_PREFIX,
            params["itemId"].as_str().unwrap_or_default(),
            crate::now_ms()
        ),
        provider: "codex".into(),
        tool_name: tool_name.into(),
        description: reason.map(str::to_string).or(command),
        input: serde_json::to_string_pretty(&input).unwrap_or_else(|_| "{}".into()),
        permission_suggestions: Vec::new(),
        pre_tool_use: false,
    }
}

/// 审批卡的决定 → codex 的 decision。「总是允许」= 本会话内同类不再问；没人答、被撤回 = cancel（中断回合，
/// 不替用户放行）。
pub(crate) fn decision_for(decision: &ApprovalDecision) -> &'static str {
    match decision {
        ApprovalDecision::Allow | ApprovalDecision::Answer(_) => "accept",
        ApprovalDecision::AllowWithPermissions(_) => "acceptForSession",
        ApprovalDecision::Deny | ApprovalDecision::DenyWith(_) => "decline",
        ApprovalDecision::Pass => "cancel",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    fn owns(name: &str) -> bool {
        matches!(name, "codex" | "codex.exe")
    }

    #[test]
    fn terminal_argv_becomes_app_server_argv() {
        let exe = if cfg!(windows) {
            r"C:\x\codex.exe"
        } else {
            "/x/codex"
        };
        let argv = s(&[
            exe,
            "-m",
            "gpt-x",
            "--sandbox",
            "workspace-write",
            "--ask-for-approval",
            "on-request",
            "-c",
            "approvals_reviewer=auto_review",
            "-c",
            "mcp_servers.m.command=x",
        ]);
        let off = s(&["-c", "hooks.state={}"]);
        let (server, model) = server_argv(&argv, owns, &off).unwrap();
        assert_eq!(model.as_deref(), Some("gpt-x"));
        assert_eq!(
            server,
            s(&[
                exe,
                "app-server",
                "-c",
                "approvals_reviewer=auto_review",
                "-c",
                "mcp_servers.m.command=x",
                "-c",
                "hooks.state={}",
            ])
        );
        // 对话界面没法替用户选 profile：拆不开就报错，不悄悄丢掉。
        assert!(server_argv(&s(&[exe, "--profile", "p"]), owns, &[]).is_none());
    }

    /// 真机：本机装了 codex 时手动跑
    /// `cargo test -p meowo-app --lib acp::codex::tests::real_codex -- --ignored --nocapture`（会用掉一点额度）。
    /// 用宿主同一套参数拉起 app-server（关掉我方 hook）、握手、按「只读」档建 thread、发一句要写文件的话：
    /// 审批请求到达宿主、拒绝后文件没写、`turn/completed` 收回合，rollout 文件名带 thread id。
    #[test]
    #[ignore]
    fn real_codex_permission_round_trip() {
        let exe = which("codex").expect("本机没装 codex");
        let dir =
            std::env::temp_dir().join(format!("meowo-codex-chat-real-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 对照组：设 MEOWO_TEST_CODEX_HOOKS_ON=1 时不关 hook，看 hook 会不会给同一个 thread 另建会话行。
        let off = if std::env::var_os("MEOWO_TEST_CODEX_HOOKS_ON").is_some() {
            Vec::new()
        } else {
            meowo_agent::plugins::codex::chat_hooks_off_args(&[])
        };
        eprintln!("关 hook 参数：{off:?}");
        let (server, _) = server_argv(&[exe.to_string_lossy().into_owned()], owns, &off).unwrap();
        let mut cmd = Command::new(&server[0]);
        cmd.args(&server[1..])
            .current_dir(&dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        crate::clean_env::strip_inherited_agent_env_cmd(&mut cmd, true);
        cmd.env_remove("MEOWO_PTY_LAUNCH")
            .env_remove("MEOWO_PTY_DB");
        let mut child = cmd.spawn().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let peer = Peer::start(
            Box::new(child.stdout.take().unwrap()),
            Box::new(child.stdin.take().unwrap()),
            move |m| {
                let _ = tx.send(m);
            },
        );
        let init = peer
            .request(
                "initialize",
                crate::lead_native::codex_app_server::meowo_client_info(),
                Some(SETUP_TIMEOUT),
            )
            .unwrap();
        eprintln!("userAgent：{}", init["userAgent"]);
        peer.notify("initialized", json!({})).unwrap();
        let policy = json!({"approvalPolicy": "on-request", "sandbox": "read-only", "approvalsReviewer": "user"});
        let started = peer
            .request(
                "thread/start",
                thread_start_params(&dir.to_string_lossy(), Some(&policy), None),
                Some(SETUP_TIMEOUT),
            )
            .unwrap();
        let thread = started["thread"]["id"].as_str().unwrap().to_string();
        peer.request(
            "turn/start",
            turn_start_params(&thread, "Create a file named hi.txt containing hi in the current directory. Do not ask me first."),
            Some(RPC_TIMEOUT),
        )
        .unwrap();
        let (mut asked, mut completed) = (None, None);
        while let Ok(m) = rx.recv_timeout(Duration::from_secs(240)) {
            match m {
                Incoming::Request { id, method, params } => {
                    if method == COMMAND_APPROVAL || method == FILE_CHANGE_APPROVAL {
                        let card = approval_request(1, &method, &params);
                        eprintln!(
                            "审批请求：{method} / {} / {:?}",
                            card.tool_name, card.description
                        );
                        peer.respond(
                            id,
                            Ok(json!({"decision": decision_for(&ApprovalDecision::Deny)})),
                        )
                        .unwrap();
                        asked = Some(card);
                    } else {
                        eprintln!("其他反向请求：{method}");
                        let _ = match safe_reply(&method) {
                            Ok(r) => peer.respond(id, Ok(r)),
                            Err(e) => peer.respond(id, Err((-32001, e))),
                        };
                    }
                }
                Incoming::Notification { method, params } if method == "turn/completed" => {
                    completed = Some(params);
                    break;
                }
                Incoming::Closed => break,
                _ => {}
            }
        }
        crate::proc::kill_descendants(child.id());
        let _ = child.kill();
        let _ = child.wait();
        eprintln!(
            "回合结束：{}",
            completed
                .as_ref()
                .map(|c| c["turn"]["status"].to_string())
                .unwrap_or_default()
        );
        assert!(completed.is_some(), "回合应当以 turn/completed 结束");
        assert!(asked.is_some(), "只读档下写文件应当发审批请求");
        assert!(!dir.join("hi.txt").exists(), "拒绝后不应写出文件");
        let home = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .unwrap();
        assert!(
            find_rollout(
                &std::path::Path::new(&home).join(".codex").join("sessions"),
                &thread
            ),
            "rollout 应当以 thread id 落盘"
        );
    }

    fn find_rollout(dir: &std::path::Path, id: &str) -> bool {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .any(|e| {
                let p = e.path();
                if p.is_dir() {
                    find_rollout(&p, id)
                } else {
                    p.file_name()
                        .is_some_and(|n| n.to_string_lossy().contains(id))
                }
            })
    }

    fn which(name: &str) -> Option<std::path::PathBuf> {
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path).find_map(|d| {
            [format!("{name}.exe"), name.to_string()]
                .iter()
                .map(|n| d.join(n))
                .find(|p| p.is_file())
        })
    }

    #[test]
    fn thread_and_turn_params() {
        let policy = json!({"approvalPolicy": "on-request", "sandbox": "read-only", "approvalsReviewer": "user"});
        let p = thread_start_params("D:/w", Some(&policy), Some("gpt-x"));
        assert_eq!(p["cwd"], "D:/w");
        assert_eq!(p["sandbox"], "read-only");
        assert_eq!(p["model"], "gpt-x");
        let p = thread_start_params("D:/w", None, None);
        assert!(p.get("sandbox").is_none() && p.get("model").is_none());
        let t = turn_start_params("th", "hi");
        assert_eq!(t["threadId"], "th");
        assert_eq!(t["input"][0]["text"], "hi");
    }

    #[test]
    fn approval_requests_become_cards_and_decisions_map_back() {
        let card = approval_request(
            3,
            COMMAND_APPROVAL,
            &json!({"threadId": "th", "turnId": "tu", "itemId": "i1", "command": "Remove-Item x", "cwd": "D:/w", "reason": null}),
        );
        assert!(card.request_id.starts_with(crate::acp::REQUEST_PREFIX));
        assert_eq!(card.tool_name, "Bash");
        assert_eq!(card.description.as_deref(), Some("Remove-Item x"));
        assert!(card.input.contains("Remove-Item x"));
        let edit = approval_request(
            3,
            FILE_CHANGE_APPROVAL,
            &json!({"itemId": "i2", "reason": "写 hi.txt"}),
        );
        assert_eq!(edit.tool_name, "Edit");
        assert_eq!(edit.description.as_deref(), Some("写 hi.txt"));
        assert_eq!(decision_for(&ApprovalDecision::Allow), "accept");
        assert_eq!(
            decision_for(&ApprovalDecision::AllowWithPermissions(vec![])),
            "acceptForSession"
        );
        assert_eq!(decision_for(&ApprovalDecision::Deny), "decline");
        assert_eq!(decision_for(&ApprovalDecision::Pass), "cancel");
        assert!(safe_reply("item/tool/requestUserInput").is_err());
        assert_eq!(
            safe_reply("execCommandApproval").unwrap()["decision"],
            "abort"
        );
    }
}

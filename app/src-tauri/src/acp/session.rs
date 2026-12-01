//! 对话界面会话：宿主拉起 `<cli> acp` 子进程，一个进程一个会话（照 Orca 的 AcpSessionHost）。
//!
//! 对话内容不经这里转发：kimi 的 ACP 会话与 TUI 写同一套会话存储，对话页照旧用 kimi 的
//! transcript 解析读出来（decisions D11）。这里只做四件事：
//! 1. 建会话行（`cc_session_id` = ACP 的 sessionId，provider = agent id），写 pid 让存活判定认得它；
//! 2. 发消息（`session/prompt`）、中断（`session/cancel`），并把回合状态写进 sessions；
//! 3. 把 `session/request_permission` 接到现有审批卡（[`crate::pty::PtyBroker::hold_external_approval`]）；
//! 4. 进程退出时收尾会话行，撤掉挂着的卡。

use std::collections::HashMap;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use meowo_protocol::broker::{ApprovalDecision, ApprovalRequest};
use serde_json::{json, Value};

use super::peer::{AcpError, Incoming, Peer};

/// 握手、建会话这类短请求的等待上限。kimi 冷启动（含加载 MCP）实测数秒。
const SETUP_TIMEOUT: Duration = Duration::from_secs(60);
/// 权限卡等人作答的上限，与 hook 审批同一口径。
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(300);

struct AcpSession {
    peer: Arc<Peer>,
    child: Mutex<Child>,
    acp_session_id: String,
    /// 本回合 agent 回复的正文累积（agent_message_chunk），回合结束时写进 last_ai_text。
    reply: Mutex<String>,
    /// 还没答的权限请求 id，中断或退出时撤卡。
    open_requests: Mutex<Vec<String>>,
    /// 撤卡要经审批表（中断时用）。
    broker: crate::pty::PtyBroker,
    /// 完全访问且这家声明由宿主答权限请求：直接允许，不弹卡（照 Orca `fullAccessAnswersRequests`）。
    auto_allow: bool,
}

fn sessions() -> &'static Mutex<HashMap<i64, Arc<AcpSession>>> {
    static S: OnceLock<Mutex<HashMap<i64, Arc<AcpSession>>>> = OnceLock::new();
    S.get_or_init(Mutex::default)
}

fn get(session_id: i64) -> Option<Arc<AcpSession>> {
    sessions().lock().ok()?.get(&session_id).cloned()
}

pub(crate) fn is_active(session_id: i64) -> bool {
    sessions().lock().is_ok_and(|s| s.contains_key(&session_id))
}

/// 这家 agent 新建会话是否走对话界面：声明了 ACP 且用户在设置里选了「对话界面」。默认终端。
pub(crate) fn chat_ui_selected(agent_id: &str) -> bool {
    meowo_agent::registry::by_id(agent_id).is_some_and(|a| a.chat_protocol().is_some())
        && crate::settings::load_settings()
            .agent_ui
            .get(agent_id)
            .is_some_and(|ui| ui == "chat")
}

/// 拉起 ACP 子进程、握手、建会话，返回 sessions 表的行 id。
pub(crate) fn start(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    provider: &str,
    exe: &str,
    cwd: &str,
    env: &[(String, String)],
    tier: Option<meowo_agent::acp::AcpTier>,
) -> Result<i64, String> {
    let agent = meowo_agent::registry::by_id(provider).ok_or("未知 agent")?;
    let spec = agent.acp().ok_or("这个 agent 没有对话界面")?;
    let full_access = tier == Some(meowo_agent::acp::AcpTier::FullAccess);
    let mut cmd = Command::new(exe);
    cmd.args(spec.args)
        .args(if full_access { spec.full_access_args } else { &[] })
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // 外层会话的标记不能漏给它（与 Claude、Codex 宿主一致）：继承的 MEOWO_PROFILE 会让 reporter
    // 把这条会话记到外层账号上，「在终端继续」时按那个账号找目录，找不到就报「账号已被删除」（redteam-2 N1）。
    crate::clean_env::strip_inherited_agent_env_cmd(&mut cmd, true);
    for (k, v) in env {
        cmd.env(k, v);
    }
    for (k, v) in spec.env {
        cmd.env(k, v);
    }
    // 托管终端注入的 hook 端点不给 ACP 进程：它没有终端，状态由这里直接写。
    cmd.env_remove(meowo_reporter::hook_http::ENV_PORT)
        .env_remove(meowo_reporter::hook_http::ENV_TOKEN);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| format!("启动 {exe} acp 失败：{e}"))?;
    let pid = child.id();
    let stdin = child.stdin.take().ok_or("拿不到 ACP 进程的 stdin")?;
    let stdout = child.stdout.take().ok_or("拿不到 ACP 进程的 stdout")?;

    // 读线程先起来，握手期间来的通知也不丢；会话行建好之前不会有反向请求。
    let slot: Arc<OnceLock<i64>> = Arc::default();
    let handler_slot = slot.clone();
    let handler_app = app.clone();
    let handler_broker = broker.clone();
    let handler_provider = provider.to_string();
    let peer_cell: Arc<OnceLock<Arc<Peer>>> = Arc::default();
    let handler_peer = peer_cell.clone();
    let peer = Peer::start(Box::new(stdout), Box::new(stdin), move |msg| {
        let Some(&sid) = handler_slot.get() else {
            return;
        };
        on_incoming(&handler_app, &handler_broker, &handler_provider, sid, &handler_peer, msg);
    });
    let _ = peer_cell.set(peer.clone());

    let fail = |child: &mut Child, e: String| {
        let _ = child.kill();
        e
    };
    let mut caps = json!({"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false});
    if let Ok(Value::Object(extra)) = serde_json::from_str::<Value>(spec.extra_client_capabilities) {
        for (k, v) in extra {
            caps[k] = v;
        }
    }
    let init = peer.request(
        "initialize",
        json!({
            "protocolVersion": 1,
            "clientCapabilities": caps,
            "clientInfo": {"name": "meowo", "version": env!("CARGO_PKG_VERSION")},
        }),
        Some(SETUP_TIMEOUT),
    );
    if let Err(e) = init {
        return Err(fail(&mut child, format!("ACP 握手失败：{e}")));
    }
    let created = match peer.request(
        "session/new",
        json!({"cwd": cwd, "mcpServers": []}),
        Some(SETUP_TIMEOUT),
    ) {
        Ok(v) => v,
        Err(e) => return Err(fail(&mut child, format!("ACP 建会话失败：{e}"))),
    };
    let Some(acp_id) = created.get("sessionId").and_then(Value::as_str).map(str::to_string) else {
        return Err(fail(&mut child, "ACP 建会话没有返回 sessionId".into()));
    };
    // 权限档跟用户在设置 / 新建页选的那一档（照 Orca：新对话按 agent 的权限设置建）。没选、或选的是
    // 「使用自己的设置」时不设，照 CLI 自己的配置走。这家没有对应 mode 时也不设。失败不致命。
    // CLI 在 session/new 里列了可用 mode 时先核对：声明的 mode 这一版没有，就记一笔，别悄悄停在默认档。
    if let Some(mode) = tier.and_then(|tier| spec.modes.mode_for(tier)) {
        if mode_available(&created, mode) {
            let _ = peer.request(
                "session/set_mode",
                json!({"sessionId": acp_id, "modeId": mode}),
                Some(SETUP_TIMEOUT),
            );
        } else {
            eprintln!("[acp] {provider} 没有 mode {mode}，权限照 CLI 自己的默认档");
        }
    }

    let sid = match create_row(provider, cwd, &acp_id, pid) {
        Ok(sid) => sid,
        Err(e) => return Err(fail(&mut child, e)),
    };
    let session = Arc::new(AcpSession {
        peer,
        child: Mutex::new(child),
        acp_session_id: acp_id,
        reply: Mutex::default(),
        open_requests: Mutex::default(),
        broker: broker.clone(),
        auto_allow: full_access && spec.full_access_answers_requests,
    });
    sessions()
        .lock()
        .map_err(|_| "ACP 会话表锁失效")?
        .insert(sid, session);
    let _ = slot.set(sid);
    crate::watch::emit_board_changed(&app, "acp-start");
    Ok(sid)
}

pub(super) fn create_row(provider: &str, cwd: &str, acp_id: &str, pid: u32) -> Result<i64, String> {
    let store = crate::open_store(&crate::db_path())?;
    let now = crate::now_ms();
    let (root, name) = meowo_reporter::dispatch::project_root_and_name_pub(cwd);
    let project = store
        .upsert_project_by_root(&root, &name, now)
        .map_err(|e| e.to_string())?;
    let (sid, _) = store
        .start_session(project, acp_id, now)
        .map_err(|e| e.to_string())?;
    store.set_session_provider(sid, provider).map_err(|e| e.to_string())?;
    store.set_session_cwd(sid, cwd, now).map_err(|e| e.to_string())?;
    // 写 pid：没有它，存活判定看不到这条会话，reaper 两分钟后就把它收尾成「已结束」。
    store
        .set_session_shared_pid(sid, i64::from(pid), now)
        .map_err(|e| e.to_string())?;
    store
        .set_session_status(sid, meowo_store::SessionStatus::Waiting, now)
        .map_err(|e| e.to_string())?;
    Ok(sid)
}

/// 发一句话：立刻返回，回合在后台线程里跑完后把状态写回 waiting。
pub(crate) fn prompt(app: tauri::AppHandle, session_id: i64, text: String) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    if let Ok(store) = crate::open_store(&crate::db_path()) {
        let now = crate::now_ms();
        let _ = store.on_user_prompt(session_id, &text, now);
        let _ = store.set_last_user_text(session_id, &text, now);
        let _ = store.set_session_status(session_id, meowo_store::SessionStatus::Running, now);
    }
    crate::watch::emit_board_changed(&app, "acp-prompt");
    if let Ok(mut reply) = session.reply.lock() {
        reply.clear();
    }
    std::thread::Builder::new()
        .name("acp-turn".into())
        .spawn(move || {
            let result = session.peer.request(
                "session/prompt",
                json!({
                    "sessionId": session.acp_session_id,
                    "prompt": [{"type": "text", "text": text}],
                }),
                None,
            );
            if matches!(result, Err(AcpError::Closed)) {
                return; // 进程退出由 Closed 处理收尾
            }
            let reply = session.reply.lock().map(|r| r.clone()).unwrap_or_default();
            if let Ok(store) = crate::open_store(&crate::db_path()) {
                let last = (!reply.trim().is_empty()).then_some(reply.as_str());
                let _ = store.finish_turn(session_id, last, crate::now_ms());
            }
            crate::watch::emit_board_changed(&app, "acp-turn-done");
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// 中断当前回合（`session/cancel`），挂着的权限卡一并撤掉。
///
/// ACP 要求客户端取消后对仍挂着的 `session/request_permission` 回 `cancelled`；只发 cancel 不撤卡，
/// 卡片和 agent 的回合都会挂到 APPROVAL_TIMEOUT（redteam-1 D3）。撤卡让 hold_external_approval
/// 立即返回 Pass，ask_permission 据此回 cancelled。
pub(crate) fn cancel(session_id: i64) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    let sent = session
        .peer
        .notify("session/cancel", json!({"sessionId": session.acp_session_id}))
        .map_err(|e| e.to_string());
    for request_id in session.open_requests.lock().map(|r| r.clone()).unwrap_or_default() {
        session.broker.cancel_external_approval(&request_id);
    }
    sent
}

/// 结束 ACP 进程。会话行由 Closed 处理收尾成 ended；之后「恢复」即在终端里接着这个会话。
pub(crate) fn stop(session_id: i64) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    let mut child = session.child.lock().map_err(|_| "ACP 进程锁失效")?;
    child.kill().map_err(|e| e.to_string())?;
    let _ = child.wait();
    Ok(())
}

fn on_incoming(
    app: &tauri::AppHandle,
    broker: &crate::pty::PtyBroker,
    provider: &str,
    sid: i64,
    peer: &OnceLock<Arc<Peer>>,
    msg: Incoming,
) {
    match msg {
        Incoming::Notification { method, params } if method == "session/update" => {
            on_update(sid, &params);
        }
        Incoming::Notification { .. } => {}
        Incoming::Request { id, method, params } => {
            let Some(peer) = peer.get().cloned() else { return };
            if method != "session/request_permission" {
                let _ = peer.respond(id, Err((-32601, format!("Meowo 不支持 {method}"))));
                return;
            }
            // 等人作答可能要几分钟，不能占着读线程。
            let broker = broker.clone();
            let provider = provider.to_string();
            let _ = std::thread::Builder::new()
                .name("acp-permission".into())
                .spawn(move || {
                    let outcome = ask_permission(&broker, &provider, sid, &params);
                    let _ = peer.respond(id, Ok(json!({"outcome": outcome})));
                });
        }
        Incoming::Closed => {
            let removed = sessions().lock().ok().and_then(|mut s| s.remove(&sid));
            if let Some(session) = removed {
                for request_id in session.open_requests.lock().map(|r| r.clone()).unwrap_or_default() {
                    broker.cancel_external_approval(&request_id);
                }
                if let Ok(mut child) = session.child.lock() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
            if let Ok(store) = crate::open_store(&crate::db_path()) {
                let _ = store.end_session(sid, crate::now_ms());
            }
            crate::watch::emit_board_changed(app, "acp-closed");
        }
    }
}

fn on_update(sid: i64, params: &Value) {
    let update = &params["update"];
    if update["sessionUpdate"] == "agent_message_chunk" {
        if let (Some(text), Some(session)) = (update["content"]["text"].as_str(), get(sid)) {
            if let Ok(mut reply) = session.reply.lock() {
                reply.push_str(text);
            }
        }
    }
}

/// 一个 ACP 权限请求走现有审批卡，返回 ACP 的 `outcome` 对象。
fn ask_permission(
    broker: &crate::pty::PtyBroker,
    provider: &str,
    sid: i64,
    params: &Value,
) -> Value {
    let options = params["options"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let session = get(sid);
    // 完全访问：宿主替用户允许，不弹卡。
    if session.as_ref().is_some_and(|s| s.auto_allow) {
        return outcome_for(&ApprovalDecision::Allow, options);
    }
    let request = approval_request(provider, sid, params);
    if let Some(s) = &session {
        if let Ok(mut open) = s.open_requests.lock() {
            open.push(request.request_id.clone());
        }
    }
    let decision = broker.hold_external_approval(&request, APPROVAL_TIMEOUT);
    if let Some(s) = &session {
        if let Ok(mut open) = s.open_requests.lock() {
            open.retain(|id| id != &request.request_id);
        }
    }
    outcome_for(&decision, options)
}

pub(crate) fn approval_request(provider: &str, sid: i64, params: &Value) -> ApprovalRequest {
    let call = &params["toolCall"];
    let title = call["title"].as_str().unwrap_or_default().trim().to_string();
    let kind = call["kind"].as_str().unwrap_or_default();
    let tool_name = if title.is_empty() { kind.to_string() } else { title.clone() };
    let call_id = call["toolCallId"].as_str().unwrap_or_default();
    // kimi 2.8.1 实测：权限请求不带 rawInput，要做的事写在 content 的文字块里
    //（「Requesting approval to Writing hello.txt」）。卡片说明优先用它，没有再退回标题。
    let detail = call["content"]
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|b| b["content"]["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .filter(|t| !t.trim().is_empty());
    ApprovalRequest {
        session_id: sid,
        request_id: format!("{}{sid}-{call_id}-{}", super::REQUEST_PREFIX, crate::now_ms()),
        provider: provider.to_string(),
        tool_name: if tool_name.is_empty() { "tool".into() } else { tool_name },
        description: detail.or((!title.is_empty()).then_some(title)),
        input: call
            .get("rawInput")
            .map(Value::to_string)
            .unwrap_or_else(|| "{}".into()),
        permission_suggestions: Vec::new(),
        pre_tool_use: false,
    }
}

/// 审批卡的决定 → ACP 的 outcome。按 option 的 kind 选，选不到就回 cancelled（agent 视作取消）。
pub(crate) fn outcome_for(decision: &ApprovalDecision, options: &[Value]) -> Value {
    let wanted: &[&str] = match decision {
        ApprovalDecision::Allow | ApprovalDecision::Answer(_) => &["allow_once", "allow_always"],
        ApprovalDecision::AllowWithPermissions(_) => &["allow_always", "allow_once"],
        ApprovalDecision::Deny | ApprovalDecision::DenyWith(_) => &["reject_once", "reject_always"],
        ApprovalDecision::Pass => &[],
    };
    wanted
        .iter()
        .find_map(|kind| options.iter().find(|o| o["kind"] == *kind))
        .and_then(|o| o["optionId"].as_str())
        .map(|id| json!({"outcome": "selected", "optionId": id}))
        .unwrap_or_else(|| json!({"outcome": "cancelled"}))
}

/// `session/new` 的回包里列了 `modes.availableModes` 时，`mode` 在不在里面；没列就当在（老 CLI 不报）。
fn mode_available(created: &Value, mode: &str) -> bool {
    match created.pointer("/modes/availableModes").and_then(Value::as_array) {
        Some(list) => list.iter().any(|m| m.get("id").and_then(Value::as_str) == Some(mode)),
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_is_checked_against_available_modes() {
        let created = json!({"sessionId": "s", "modes": {"currentModeId": "default", "availableModes": [{"id": "default"}, {"id": "auto"}]}});
        assert!(mode_available(&created, "auto"));
        assert!(!mode_available(&created, "yolo"));
        assert!(mode_available(&json!({"sessionId": "s"}), "auto"), "没列可用 mode 的老 CLI 照常设");
    }

    fn options() -> Vec<Value> {
        vec![
            json!({"optionId": "a1", "kind": "allow_once"}),
            json!({"optionId": "a2", "kind": "allow_always"}),
            json!({"optionId": "r1", "kind": "reject_once"}),
        ]
    }

    #[test]
    fn decisions_map_to_option_kinds() {
        let o = options();
        assert_eq!(outcome_for(&ApprovalDecision::Allow, &o)["optionId"], "a1");
        assert_eq!(outcome_for(&ApprovalDecision::AllowWithPermissions(vec![]), &o)["optionId"], "a2");
        assert_eq!(outcome_for(&ApprovalDecision::Deny, &o)["optionId"], "r1");
        assert_eq!(outcome_for(&ApprovalDecision::DenyWith("x".into()), &o)["optionId"], "r1");
        // 没人答、超时：取消，不替用户做选择。
        assert_eq!(outcome_for(&ApprovalDecision::Pass, &o), json!({"outcome": "cancelled"}));
        // 没有拒绝选项时拒绝也不能误选成允许。
        assert_eq!(
            outcome_for(&ApprovalDecision::Deny, &o[..2]),
            json!({"outcome": "cancelled"})
        );
    }

    /// 真机：本机装了 kimi 时手动跑 `cargo test -p meowo-app --lib acp::session::tests::real_kimi -- --ignored --nocapture`。
    /// 验证握手、切到询问档后真的发权限请求、拒绝后回合正常结束，以及会话落在 kimi 自己的存储里。
    #[test]
    #[ignore]
    fn real_kimi_permission_round_trip() {
        let exe = which_kimi().expect("本机没装 kimi");
        let dir = std::env::temp_dir().join(format!("meowo-acp-real-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let spec = meowo_agent::registry::by_id("kimi").unwrap().acp().unwrap();
        let mut child = Command::new(&exe)
            .args(spec.args)
            .envs(spec.env.iter().copied())
            .current_dir(&dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let peer = Peer::start(
            Box::new(child.stdout.take().unwrap()),
            Box::new(child.stdin.take().unwrap()),
            move |m| {
                let _ = tx.send(m);
            },
        );
        peer.request("initialize", json!({"protocolVersion": 1, "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false}}), Some(SETUP_TIMEOUT)).unwrap();
        let created = peer.request("session/new", json!({"cwd": dir.to_string_lossy(), "mcpServers": []}), Some(SETUP_TIMEOUT)).unwrap();
        let acp_id = created["sessionId"].as_str().unwrap().to_string();
        peer.request("session/set_mode", json!({"sessionId": acp_id, "modeId": spec.modes.ask}), Some(SETUP_TIMEOUT)).unwrap();
        let p2 = peer.clone();
        let answering = std::thread::spawn(move || {
            let mut asked = None;
            while let Ok(m) = rx.recv() {
                if let Incoming::Request { id, method, params } = m {
                    if method == "session/request_permission" {
                        let req = approval_request("kimi", 1, &params);
                        eprintln!("权限请求：{} / {} / {}", req.tool_name, req.input, params);
                        let outcome = outcome_for(&ApprovalDecision::Deny, params["options"].as_array().unwrap());
                        p2.respond(id, Ok(json!({"outcome": outcome}))).unwrap();
                        asked = Some(req);
                    }
                } else if let Incoming::Closed = m {
                    break;
                }
            }
            asked
        });
        let done = peer.request(
            "session/prompt",
            json!({"sessionId": acp_id, "prompt": [{"type": "text", "text": "Create a file named hello.txt containing hi in the current directory. Use your file write tool, do not ask me first."}]}),
            Some(Duration::from_secs(240)),
        ).unwrap();
        eprintln!("回合结束：{done}");
        let _ = child.kill();
        let _ = child.wait();
        drop(peer);
        let asked = answering.join().unwrap();
        assert!(asked.is_some(), "询问档下写文件应当发权限请求");
        assert!(!dir.join("hello.txt").exists(), "拒绝后不应写出文件");
        assert!(acp_id.starts_with("session_"));
    }

    fn which_kimi() -> Option<std::path::PathBuf> {
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path).find_map(|d| {
            ["kimi.exe", "kimi"].iter().map(|n| d.join(n)).find(|p| p.is_file())
        })
    }

    #[test]
    fn permission_request_becomes_a_card() {
        let req = approval_request(
            "kimi",
            7,
            &json!({"toolCall": {"toolCallId": "c1", "title": "Run `ls`", "kind": "execute", "rawInput": {"command": "ls"}}}),
        );
        assert!(req.request_id.starts_with(crate::acp::REQUEST_PREFIX));
        assert!(req.request_id.len() >= 8);
        assert_eq!(req.tool_name, "Run `ls`");
        assert_eq!(req.description.as_deref(), Some("Run `ls`"));
        assert_eq!(req.input, r#"{"command":"ls"}"#);
        assert_eq!(req.session_id, 7);
        // kimi 2.8.1 的真实形状：没有 rawInput，说明在 content 里。
        let req = approval_request(
            "kimi",
            7,
            &json!({"toolCall": {"toolCallId": "0:c", "title": "Write", "content": [{"type": "content", "content": {"type": "text", "text": "Requesting approval to Writing hello.txt"}}]}}),
        );
        assert_eq!(req.tool_name, "Write");
        assert_eq!(req.description.as_deref(), Some("Requesting approval to Writing hello.txt"));
        assert_eq!(req.input, "{}");
    }
}

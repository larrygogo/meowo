//! 对话界面的后端：照 Orca 按家选结构化协议（decisions D5、D11）。
//! - [`session`]：ACP（Kimi、OpenCode、Antigravity）；
//! - [`claude`]：Claude 的 stream-json 控制协议；
//! - [`codex`]：`codex app-server`。
//!
//! 前端只认一组命令（`send_acp_prompt` 等），这里按会话属于哪个宿主分派。

pub mod claude;
pub mod codex;
pub mod failure;
pub mod peer;
pub mod session;

/// ACP 权限请求在审批表里的 request_id 前缀：运行时作答据此放行（见 pty.rs runtime_request_kind）。
pub(crate) const REQUEST_PREFIX: &str = "acp-";

/// 重新打开已结束的对话会话时沿用原会话行：复活成等待、记新进程 pid。各宿主的 `reopen` 共用。
pub(crate) fn revive_row(sid: i64, pid: u32) -> Result<(), String> {
    let store = crate::open_store(&crate::db_path())?;
    let now = crate::now_ms();
    store.revive_for_resume(sid, now, None).map_err(|e| e.to_string())?;
    // revive_for_resume 只复活 ended / 没认领 pid 的行；写 pid 让存活判定认得新进程。
    store
        .set_session_shared_pid(sid, i64::from(pid), now)
        .map_err(|e| e.to_string())?;
    store
        .set_session_status(sid, meowo_store::SessionStatus::Waiting, now)
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// 重新打开时原会话没存下来、新开了一个：同一行改指新的原生会话 id。
pub(crate) fn rebind_row(sid: i64, new_id: &str) -> Result<(), String> {
    let store = crate::open_store(&crate::db_path())?;
    store.rebind_session_id(sid, new_id).map_err(|e| e.to_string())
}

/// 对话界面判版本用的 CLI 版本：有上次读到的就直接用，后台再刷新一次；没有才当场探测。
/// `--version` 慢的要近 1 秒（opencode 实测 910 ms），探测缓存过期后每个新对话会话都要等它。
/// 照 Orca 启动时预跑探测（claude-cli-flag-prewarm.ts），见 [`prewarm_versions`]。刚升级 CLI 的那一次
/// 可能还按旧版本判，后台刷新后下一次就对。
pub(crate) fn chat_cli_version(agent: &'static dyn meowo_agent::AgentPlugin) -> Option<String> {
    let id = agent.id().as_str().to_string();
    let known = last_known_versions().lock().ok().and_then(|m| m.get(&id).cloned());
    match known {
        Some(version) => {
            let _ = std::thread::Builder::new()
                .name("chat-version-refresh".into())
                .spawn(move || remember_version(agent));
            version
        }
        None => remember_version(agent),
    }
}

fn last_known_versions() -> &'static std::sync::Mutex<std::collections::HashMap<String, Option<String>>> {
    static M: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, Option<String>>>> =
        std::sync::OnceLock::new();
    M.get_or_init(Default::default)
}

fn remember_version(agent: &'static dyn meowo_agent::AgentPlugin) -> Option<String> {
    let version = crate::probe_cli_version(agent);
    if let Ok(mut m) = last_known_versions().lock() {
        m.insert(agent.id().as_str().to_string(), version.clone());
    }
    version
}

/// App 启动时在后台探测设置里选了对话界面的那几家，第一次新建对话会话不用等。
pub(crate) fn prewarm_versions() {
    let _ = std::thread::Builder::new().name("chat-version-prewarm".into()).spawn(|| {
        for (id, ui) in crate::settings::load_settings().agent_ui {
            if ui != "chat" {
                continue;
            }
            if let Some(agent) = meowo_agent::registry::by_id(&id).filter(|a| a.chat_protocol().is_some()) {
                remember_version(agent);
            }
        }
    });
}

/// App 退出时收掉所有对话界面进程，连同它们拉起的子进程（MCP、正在跑的命令）。不收的话它们靠 stdin
/// 断开才退，回合进行中会带着工具子进程在后台无人看着继续跑。Windows 上 Orca 同样在退出时杀整棵进程树。
/// 会话行写成已结束，下次打开对话页可以「恢复」回到对话。
pub(crate) fn retire_all() {
    let Ok(store) = crate::open_store(&crate::db_path()) else {
        return;
    };
    let live = store.live_session_liveness().unwrap_or_default();
    for (sid, pid, _) in live {
        if !is_active(sid) {
            continue;
        }
        if let Some(pid) = pid.and_then(|p| u32::try_from(p).ok()) {
            crate::proc::kill_descendants(pid);
        }
        let _ = stop(sid);
        let _ = store.end_session(sid, crate::now_ms());
    }
}

/// 这条会话是不是对话界面会话（不论哪种协议）。
pub(crate) fn is_active(session_id: i64) -> bool {
    session::is_active(session_id) || claude::is_active(session_id) || codex::is_active(session_id)
}

/// 拉起对话界面会话（用户在设置里把这家切到了「对话」）。`argv` 是终端会话本来的 argv，
/// 各宿主取其程序、按需沿用其余参数；`selections` 是启动选择，权限档从它换算。
pub(crate) fn start(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    provider: &str,
    argv: &[String],
    cwd: &str,
    env: &[(String, String)],
    selections: &std::collections::HashMap<String, String>,
) -> Result<i64, String> {
    use meowo_agent::acp::{acp_permission_tier, codex_permission_policy, ChatProtocol};
    let agent = meowo_agent::registry::by_id(provider).ok_or("未知 agent")?;
    let tier = acp_permission_tier(agent.launch_options(), selections);
    match agent.chat_protocol().ok_or("这个 agent 没有对话界面")? {
        ChatProtocol::Acp(_) => {
            let exe = argv.first().ok_or("找不到启动命令")?;
            session::start(app, broker, provider, exe, cwd, env, tier)
        }
        ChatProtocol::ClaudeStreamJson => claude::start(app, broker, argv, cwd, env, tier),
        ChatProtocol::CodexAppServer => {
            let policy = codex_permission_policy(agent.launch_options(), selections);
            codex::start(app, broker, argv, cwd, env, policy)
        }
    }
}

/// 重新打开已结束的对话会话（恢复回到对话），沿用原会话行 `sid` 与原生会话 id `prior_id`。
#[allow(clippy::too_many_arguments)]
pub(crate) fn reopen(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    sid: i64,
    provider: &str,
    argv: &[String],
    prior_id: &str,
    cwd: &str,
    env: &[(String, String)],
    selections: &std::collections::HashMap<String, String>,
) -> Result<(), String> {
    use meowo_agent::acp::{acp_permission_tier, codex_permission_policy, ChatProtocol};
    let agent = meowo_agent::registry::by_id(provider).ok_or("未知 agent")?;
    let tier = acp_permission_tier(agent.launch_options(), selections);
    failure::clear(sid);
    let result = match agent.chat_protocol().ok_or("这个 agent 没有对话界面")? {
        ChatProtocol::ClaudeStreamJson => {
            claude::reopen(app.clone(), broker, sid, argv, prior_id, cwd, env, tier)
        }
        ChatProtocol::CodexAppServer => {
            let policy = codex_permission_policy(agent.launch_options(), selections);
            codex::reopen(app.clone(), broker, sid, argv, prior_id, cwd, env, policy)
        }
        ChatProtocol::Acp(_) => {
            let exe = argv.first().ok_or("找不到启动命令")?;
            session::reopen(app.clone(), broker, sid, provider, exe, prior_id, cwd, env, tier)
        }
    };
    crate::watch::emit_board_changed(&app, "chat-reopen");
    result
}

fn prompt(app: tauri::AppHandle, session_id: i64, text: String) -> Result<(), String> {
    failure::clear(session_id);
    if claude::is_active(session_id) {
        return claude::prompt(app, session_id, text);
    }
    if codex::is_active(session_id) {
        return codex::prompt(app, session_id, text);
    }
    session::prompt(app, session_id, text)
}

fn cancel(session_id: i64) -> Result<(), String> {
    if claude::is_active(session_id) {
        return claude::cancel(session_id);
    }
    if codex::is_active(session_id) {
        return codex::cancel(session_id);
    }
    session::cancel(session_id)
}

pub(crate) fn stop(session_id: i64) -> Result<(), String> {
    if claude::is_active(session_id) {
        return claude::stop(session_id);
    }
    if codex::is_active(session_id) {
        return codex::stop(session_id);
    }
    session::stop(session_id)
}

#[tauri::command]
pub(crate) async fn send_acp_prompt(app: tauri::AppHandle, session_id: i64, text: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || prompt(app, session_id, text))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn cancel_acp_turn(session_id: i64) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || cancel(session_id))
        .await
        .map_err(|e| e.to_string())?
}

/// 结束对话界面的进程；会话行收尾后，对话页的「恢复」即在终端里接着这个会话。
/// `for_terminal`：「在终端继续」先过 [`check_continue_in_terminal`]，不过就报错、不关进程，
/// 免得恢复失败时对话也没了（照 Orca 的先校验后动作，decisions D9）。
#[tauri::command]
pub(crate) async fn stop_acp_session(session_id: i64, for_terminal: Option<bool>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        if for_terminal == Some(true) {
            check_continue_in_terminal(session_id)?;
        }
        stop(session_id)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 「在终端继续」关进程前的校验。Orca 转终端前同样逐项核对（structured-chat-cli-fork.ts）：
/// 所属账号还在、这一轮没在跑、这家有恢复参数、CLI 存了可接续的会话。
/// Claude 没有会话文件也放行：终端那边改用 `--session-id <同一 id>` 新开（同 Orca 对话重启的做法）。
fn check_continue_in_terminal(session_id: i64) -> Result<(), String> {
    crate::terminal::ensure_resumable_profile(session_id)?;
    let store = crate::open_store(&crate::db_path())?;
    let header = store.session_header(session_id).map_err(|e| e.to_string())?;
    continue_in_terminal_verdict(
        &header.provider,
        &header.status,
        || {
            meowo_agent::by_id(&header.provider)
                .and_then(|agent| agent.telemetry())
                .and_then(|telemetry| telemetry.transcript())
                .and_then(|spec| spec.resolve_transcript_path(None, header.cwd.as_deref(), &header.cc_session_id))
                .is_some()
        },
    )
}

/// 纯判断（便于单测）：`has_saved` 只在需要时才去找会话文件。
fn continue_in_terminal_verdict(
    provider: &str,
    status: &str,
    has_saved: impl FnOnce() -> bool,
) -> Result<(), String> {
    if status == "running" {
        return Err("这一轮还在进行，等它结束或先点中断，再到终端继续".into());
    }
    let agent = meowo_agent::resolve(Some(provider)).ok_or("未知 agent")?;
    if agent.resume_args().is_empty() {
        return Err(format!("{} 不支持在终端恢复会话", agent.display_name()));
    }
    if provider != "claude" && !has_saved() {
        return Err("这条对话还没有保存下来的内容，没法在终端接着；先在对话里发一句话".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::continue_in_terminal_verdict as verdict;

    #[test]
    fn continue_in_terminal_checks_before_stopping() {
        assert!(verdict("claude", "running", || true).unwrap_err().contains("还在进行"));
        assert!(verdict("codex", "waiting", || false).unwrap_err().contains("没有保存"));
        assert!(verdict("codex", "waiting", || true).is_ok());
        assert!(verdict("antigravity", "waiting", || true).is_ok());
        // Claude 没有会话文件也放行（终端改用 --session-id），而且不必去找文件。
        assert!(verdict("claude", "waiting", || panic!("不该查文件")).is_ok());
    }
}

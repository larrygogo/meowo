//! 对话界面的后端：照 Orca 按家选结构化协议（decisions D5、D11）。
//! - [`session`]：ACP（Kimi、OpenCode、Antigravity）；
//! - [`claude`]：Claude 的 stream-json 控制协议；
//! - [`codex`]：`codex app-server`。
//!
//! 前端只认一组命令（`send_acp_prompt` 等），这里按会话属于哪个宿主分派。

pub mod claude;
pub mod codex;
pub mod peer;
pub mod session;

/// ACP 权限请求在审批表里的 request_id 前缀：运行时作答据此放行（见 pty.rs runtime_request_kind）。
pub(crate) const REQUEST_PREFIX: &str = "acp-";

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

fn prompt(app: tauri::AppHandle, session_id: i64, text: String) -> Result<(), String> {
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
/// `for_terminal`：「在终端继续」先核对这条会话能不能在终端恢复（所属账号还在），不能就报错、
/// 不关进程，免得恢复失败时对话也没了（redteam-2 N1）。
#[tauri::command]
pub(crate) async fn stop_acp_session(session_id: i64, for_terminal: Option<bool>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        if for_terminal == Some(true) {
            crate::terminal::ensure_resumable_profile(session_id)?;
        }
        stop(session_id)
    })
    .await
    .map_err(|e| e.to_string())?
}

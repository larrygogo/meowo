//! ACP（Agent Client Protocol）客户端：照 Orca 把 ACP 作为「对话界面」的后端（decisions D5、D11）。

pub mod peer;
pub mod session;

pub(crate) use session::is_active;

/// ACP 权限请求在审批表里的 request_id 前缀：运行时作答据此放行（见 pty.rs runtime_request_kind）。
pub(crate) const REQUEST_PREFIX: &str = "acp-";

#[tauri::command]
pub(crate) async fn send_acp_prompt(app: tauri::AppHandle, session_id: i64, text: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || session::prompt(app, session_id, text))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn cancel_acp_turn(session_id: i64) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || session::cancel(session_id))
        .await
        .map_err(|e| e.to_string())?
}

/// 结束对话界面的进程；会话行收尾后，对话页的「恢复」即在终端里接着这个会话。
#[tauri::command]
pub(crate) async fn stop_acp_session(session_id: i64) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || session::stop(session_id))
        .await
        .map_err(|e| e.to_string())?
}

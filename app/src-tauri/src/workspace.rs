//! 实现已迁到 meowo-git（crates/meowo-git/src/workspace.rs）；这里再导出并保留命令薄壳。
//! 「隐藏的工作区」存在宿主 settings 里，由 workspace_list 薄壳读出来传给库，库不碰宿主 settings。

pub(crate) use meowo_git::workspace::*;

use meowo_protocol::workspace::WorkspaceDto;

#[tauri::command]
pub(crate) async fn workspace_list() -> Result<Vec<WorkspaceDto>, String> {
    meowo_git::workspace::workspace_list(crate::settings::load_settings().hidden_workspaces).await
}

#[tauri::command]
pub(crate) async fn workspace_create(app: tauri::AppHandle, name: String, dirs: Vec<String>) -> Result<WorkspaceDto, String> {
    meowo_git::workspace::workspace_create(app, name, dirs).await
}

#[tauri::command]
pub(crate) async fn workspace_update(app: tauri::AppHandle, hub: String, name: String, dirs: Vec<String>) -> Result<WorkspaceDto, String> {
    meowo_git::workspace::workspace_update(app, hub, name, dirs).await
}

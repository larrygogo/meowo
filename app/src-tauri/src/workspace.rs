//! 实现已迁到 meowo-git（crates/meowo-git/src/workspace.rs）；这里再导出并保留命令薄壳。
//! 「隐藏的工作区」存在宿主 settings 里，由 workspace_list 薄壳读出来传给库，库不碰宿主 settings。

pub(crate) use meowo_git::workspace::*;

use meowo_protocol::workspace::WorkspaceDto;

#[tauri::command]
pub(crate) async fn shared_rules_status() -> std::collections::BTreeMap<String, String> {
    let root = root();
    list_in(&root).into_iter().map(|workspace| {
        let status = shared_rules::status(&root, std::path::Path::new(&workspace.hub));
        (workspace.hub, status.to_owned())
    }).collect()
}

#[tauri::command]
pub(crate) async fn shared_rules_load() -> Result<shared_rules::Rules, String> {
    shared_rules::load(&root())
}

#[tauri::command]
pub(crate) async fn shared_rules_save(previous: shared_rules::Rules, next: shared_rules::Rules) -> Result<(), String> {
    shared_rules::save(&root(), &previous, &next)
}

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

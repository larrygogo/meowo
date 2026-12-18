//! 实现已迁到 meowo-git（crates/meowo-git/src/team_personal.rs）；这里再导出并保留命令薄壳。

#[allow(unused_imports)] // 再导出给宿主单测等使用；非 test 编译下可能没人引用。
pub(crate) use meowo_git::team_personal::*;

use meowo_protocol::ipc::{SaveTeamPersonalConfigArgs, TeamPersonalConfigDto};

#[tauri::command]
pub(crate) async fn team_personal_config() -> Result<TeamPersonalConfigDto, String> {
    meowo_git::team_personal::team_personal_config().await
}

#[tauri::command]
pub(crate) async fn save_team_personal_config(args: SaveTeamPersonalConfigArgs) -> Result<TeamPersonalConfigDto, String> {
    meowo_git::team_personal::save_team_personal_config(args).await
}

#[tauri::command]
pub(crate) async fn create_team_taste(token: String) -> Result<TeamPersonalConfigDto, String> {
    meowo_git::team_personal::create_team_taste(token).await
}

#[tauri::command]
pub(crate) async fn open_team_personal(target: String) -> Result<(), String> {
    meowo_git::team_personal::open_team_personal(target).await
}

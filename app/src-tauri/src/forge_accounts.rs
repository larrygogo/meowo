//! 实现已迁到 meowo-git（crates/meowo-git/src/forge_accounts.rs）；这里再导出并保留命令薄壳。

pub(crate) use meowo_git::forge_accounts::*;

use meowo_protocol::ipc::{ForgeAccountsDto, ForgeDeviceCodeDto};

#[tauri::command]
pub(crate) async fn forge_accounts() -> Result<ForgeAccountsDto, String> {
    meowo_git::forge_accounts::forge_accounts().await
}

#[tauri::command]
pub(crate) async fn forge_account_add(platform: String, host: String, token: String, user: Option<String>) -> Result<ForgeAccountsDto, String> {
    meowo_git::forge_accounts::forge_account_add(platform, host, token, user).await
}

#[tauri::command]
pub(crate) async fn forge_account_remove(platform: String, host: String) -> Result<ForgeAccountsDto, String> {
    meowo_git::forge_accounts::forge_account_remove(platform, host).await
}

#[tauri::command]
pub(crate) async fn forge_login_start() -> Result<ForgeDeviceCodeDto, String> {
    meowo_git::forge_accounts::forge_login_start().await
}

#[tauri::command]
pub(crate) async fn forge_login_cancel() -> Result<(), String> {
    meowo_git::forge_accounts::forge_login_cancel().await
}

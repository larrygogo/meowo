//! 实现已迁到 meowo-git（crates/meowo-git/src/git_tool.rs）；这里再导出并保留命令薄壳。

#[allow(unused_imports)] // 再导出给宿主单测等使用；非 test 编译下可能没人引用。
pub(crate) use meowo_git::git_tool::*;

use meowo_protocol::ipc::GitToolDto;

#[tauri::command]
pub(crate) async fn git_tool_status() -> Result<GitToolDto, String> {
    meowo_git::git_tool::git_tool_status().await
}

#[tauri::command]
pub(crate) async fn git_identity_set(name: String, email: String) -> Result<GitToolDto, String> {
    meowo_git::git_tool::git_identity_set(name, email).await
}

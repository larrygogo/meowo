//! 实现已迁到 meowo-git（crates/meowo-git/src/fsutil.rs）；这里再导出全部工具函数，
//! 并保留 #[tauri::command] 薄壳：前端命令名与参数不变，只做转发。
//! 同名薄壳遮蔽 glob 再导出的库函数（Rust 里本地条目优先于 glob import），其余条目原样透出。

pub(crate) use meowo_git::fsutil::*;

use meowo_protocol::ipc::{DirEntryDto, FileOpenerDto, FileTextDto, ImagePreviewDto, SearchResultDto, WorkspaceTextIndexDto, WorkspaceTextPageDto};

#[tauri::command]
pub(crate) async fn open_workspace_text(cwd: String, rel: String) -> Result<WorkspaceTextIndexDto, String> {
    meowo_git::fsutil::open_workspace_text(cwd, rel).await
}

#[tauri::command]
pub(crate) async fn read_workspace_page(cwd: String, rel: String, page: WorkspaceTextPageDto, gbk: bool) -> Result<String, String> {
    meowo_git::fsutil::read_workspace_page(cwd, rel, page, gbk).await
}

#[tauri::command]
pub(crate) async fn save_workspace_pages(
    cwd: String, rel: String, revision: String, gbk: bool, changes: Vec<(u32, String)>,
) -> Result<(), String> {
    meowo_git::fsutil::save_workspace_pages(cwd, rel, revision, gbk, changes).await
}

#[tauri::command]
pub(crate) async fn save_workspace_text(cwd: String, rel: String, original: String, text: String) -> Result<Option<String>, String> {
    meowo_git::fsutil::save_workspace_text(cwd, rel, original, text).await
}

#[tauri::command]
pub(crate) async fn workspace_entry(cwd: String, action: String, rel: String, name: String) -> Result<(), String> {
    meowo_git::fsutil::workspace_entry(cwd, action, rel, name).await
}

#[tauri::command]
pub(crate) async fn list_dir_entries(cwd: String, rel: String) -> Result<Vec<DirEntryDto>, String> {
    meowo_git::fsutil::list_dir_entries(cwd, rel).await
}

#[tauri::command]
pub(crate) async fn open_chat_file(cwd: String, path: String, try_default: bool) -> Result<Option<String>, String> {
    meowo_git::fsutil::open_chat_file(cwd, path, try_default).await
}

#[tauri::command]
pub(crate) async fn can_preview_file(cwd: String, rel: String) -> bool {
    meowo_git::fsutil::can_preview_file(cwd, rel).await
}

#[tauri::command]
pub(crate) async fn read_file_text(cwd: String, rel: String) -> Result<FileTextDto, String> {
    meowo_git::fsutil::read_file_text(cwd, rel).await
}

#[tauri::command]
pub(crate) async fn read_image_preview(cwd: String, rel: String) -> Result<ImagePreviewDto, String> {
    meowo_git::fsutil::read_image_preview(cwd, rel).await
}

#[tauri::command]
pub(crate) async fn search_project_files(cwd: String, query: String) -> Result<SearchResultDto, String> {
    meowo_git::fsutil::search_project_files(cwd, query).await
}

#[tauri::command]
pub(crate) async fn file_mention_candidates(cwd: String, query: String) -> Result<Vec<String>, String> {
    meowo_git::fsutil::file_mention_candidates(cwd, query).await
}

#[tauri::command]
pub(crate) async fn list_file_openers(cwd: String, rel: String) -> Result<Vec<FileOpenerDto>, String> {
    meowo_git::fsutil::list_file_openers(cwd, rel).await
}

#[tauri::command]
pub(crate) async fn open_path_with(cwd: String, rel: String, opener: String) -> Result<(), String> {
    meowo_git::fsutil::open_path_with(cwd, rel, opener).await
}

#[tauri::command]
pub(crate) async fn export_text_file(path: String, text: String) -> Result<(), String> {
    meowo_git::fsutil::export_text_file(path, text).await
}

#[tauri::command]
pub(crate) async fn reveal_path_in_file_manager(cwd: String, rel: String) -> Result<(), String> {
    meowo_git::fsutil::reveal_path_in_file_manager(cwd, rel).await
}

#[tauri::command]
pub(crate) async fn reveal_terminal_path(cwd: String, path: String) -> Result<(), String> {
    meowo_git::fsutil::reveal_terminal_path(cwd, path).await
}

#[tauri::command]
pub(crate) async fn terminal_paths_exist(cwd: String, paths: Vec<String>) -> Vec<bool> {
    meowo_git::fsutil::terminal_paths_exist(cwd, paths).await
}

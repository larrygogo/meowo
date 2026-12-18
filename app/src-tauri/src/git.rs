//! 实现已迁到 meowo-git（crates/meowo-git/src/git.rs）；这里再导出并保留命令薄壳。
//! 同名薄壳遮蔽 glob 再导出的库函数，其余条目（blocking 实现、缓存、DTO 等）原样透出。

pub(crate) use meowo_git::git::*;

use meowo_protocol::ipc::{GitChangedFileDto, GitDiffSummaryDto, GitFileDiffDto, PullRequestDto, RepoChangesDto};

#[tauri::command]
pub(crate) async fn git_diff_summary(cwd: String) -> Result<GitDiffSummaryDto, String> {
    meowo_git::git::git_diff_summary(cwd).await
}

#[tauri::command]
pub(crate) async fn git_untracked_dir_files(cwd: String, path: String) -> Result<Vec<GitChangedFileDto>, String> {
    meowo_git::git::git_untracked_dir_files(cwd, path).await
}

#[tauri::command]
pub(crate) async fn git_ignore_dir(cwd: String, path: String) -> Result<(), String> {
    meowo_git::git::git_ignore_dir(cwd, path).await
}

#[tauri::command]
pub(crate) async fn git_changes_overview(
    cwd: String,
    touched: Vec<String>,
    commands: Option<Vec<String>>,
    detail: Option<String>,
) -> Result<Vec<RepoChangesDto>, String> {
    meowo_git::git::git_changes_overview(cwd, touched, commands, detail).await
}

#[tauri::command]
pub(crate) async fn git_file_diff(
    cwd: String,
    path: String,
    untracked: bool,
    base: Option<String>,
) -> Result<GitFileDiffDto, String> {
    meowo_git::git::git_file_diff(cwd, path, untracked, base).await
}

#[tauri::command]
pub(crate) async fn git_pull_request(cwd: String) -> Result<Option<PullRequestDto>, String> {
    meowo_git::git::git_pull_request(cwd).await
}

#[tauri::command]
pub(crate) async fn git_pull_request_by_url(cwd: String, url: String) -> Result<Option<PullRequestDto>, String> {
    meowo_git::git::git_pull_request_by_url(cwd, url).await
}

#[tauri::command]
pub(crate) async fn git_stage(cwd: String, paths: Vec<String>) -> Result<(), String> {
    meowo_git::git::git_stage(cwd, paths).await
}

#[tauri::command]
pub(crate) async fn git_unstage(cwd: String, paths: Vec<String>) -> Result<(), String> {
    meowo_git::git::git_unstage(cwd, paths).await
}

#[tauri::command]
pub(crate) async fn git_discard(cwd: String, paths: Vec<String>) -> Result<Option<String>, String> {
    meowo_git::git::git_discard(cwd, paths).await
}

#[tauri::command]
pub(crate) async fn git_discard_undo(cwd: String, undo_id: String) -> Result<(), String> {
    meowo_git::git::git_discard_undo(cwd, undo_id).await
}

#[tauri::command]
pub(crate) async fn git_commit(cwd: String, message: String, all: bool, paths: Option<Vec<String>>) -> Result<String, String> {
    meowo_git::git::git_commit(cwd, message, all, paths).await
}

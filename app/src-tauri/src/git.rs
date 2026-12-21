//! 实现已迁到 meowo-git（crates/meowo-git/src/git.rs）；这里再导出并保留命令薄壳。
//! 同名薄壳遮蔽 glob 再导出的库函数，其余条目（blocking 实现、缓存、DTO 等）原样透出。

pub(crate) use meowo_git::git::*;

use meowo_protocol::ipc::{GitChangedFileDto, GitDiffSummaryDto, GitFileDiffDto, PullRequestDto, RepoChangesDto};

use meowo_protocol::ipc::{GitHistoryEntryDto, GitBlamePageDto, GitBranchDto};

#[tauri::command]
pub(crate) async fn git_history(cwd: String, anchor: Option<String>, offset: u32, path: Option<String>) -> Result<Vec<GitHistoryEntryDto>, String> {
    meowo_git::git::git_history(cwd, anchor, offset, path).await
}

#[tauri::command]
pub(crate) async fn git_history_files(cwd: String, oid: String) -> Result<Vec<GitChangedFileDto>, String> {
    meowo_git::git::git_history_files(cwd, oid).await
}

#[tauri::command]
pub(crate) async fn git_history_diff(cwd: String, oid: String, path: String) -> Result<GitFileDiffDto, String> {
    meowo_git::git::git_history_diff(cwd, oid, path).await
}

#[tauri::command]
pub(crate) async fn git_blame(cwd: String, path: String, anchor: Option<String>, offset: u32) -> Result<GitBlamePageDto, String> {
    meowo_git::git::git_blame(cwd, path, anchor, offset).await
}

#[tauri::command]
pub(crate) async fn git_branches(cwd: String) -> Result<Vec<GitBranchDto>, String> {
    meowo_git::git::git_branches(cwd).await
}

#[tauri::command]
pub(crate) async fn git_branch_action(cwd: String, action: String, branch: String, name: String) -> Result<(), String> {
    meowo_git::git::git_branch_action(cwd, action, branch, name).await
}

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
    staged: Option<bool>,
) -> Result<GitFileDiffDto, String> {
    meowo_git::git::git_file_diff(cwd, path, untracked, base, staged).await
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

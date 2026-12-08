//! 实现已迁到 meowo-git（crates/meowo-git/src/forge.rs 与 forge/）；这里再导出并保留命令薄壳。
//! badge/review 的子模块也以同名内联模块透出；pr_monitor_wake 需要拼宿主 AppState 与
//! prompt_queue/managed_terminal，整条留在宿主（库里的 wake_with 是它的实现）。
//! PR 监视器的系统通知/手机推送经 notify_pr_event 注入库（host_hooks）。

pub(crate) use meowo_git::forge::*;

use meowo_protocol::ipc::{ForgeStatusDto, GitJobDto, MergeResultDto, PullRequestDto, PushResultDto};

#[tauri::command]
pub(crate) async fn git_push(cwd: String) -> Result<PushResultDto, String> {
    meowo_git::forge::git_push(cwd).await
}

#[tauri::command]
pub(crate) async fn git_push_start(cwd: String) -> Result<String, String> {
    meowo_git::forge::git_push_start(cwd).await
}

#[tauri::command]
pub(crate) async fn git_job_status(job_id: String) -> Result<GitJobDto, String> {
    meowo_git::forge::git_job_status(job_id).await
}

#[tauri::command]
pub(crate) async fn git_pull_start(cwd: String) -> Result<String, String> {
    meowo_git::forge::git_pull_start(cwd).await
}

#[tauri::command]
pub(crate) async fn git_set_identity(cwd: String, name: String, email: String) -> Result<(), String> {
    meowo_git::forge::git_set_identity(cwd, name, email).await
}

#[tauri::command]
pub(crate) async fn git_forge_status(cwd: String, force: Option<bool>) -> Result<ForgeStatusDto, String> {
    meowo_git::forge::git_forge_status(cwd, force).await
}

#[tauri::command]
pub(crate) async fn gh_pr_create(
    cwd: String,
    title: Option<String>,
    body: Option<String>,
    base: Option<String>,
    draft: Option<bool>,
) -> Result<PullRequestDto, String> {
    meowo_git::forge::gh_pr_create(cwd, title, body, base, draft).await
}

#[tauri::command]
pub(crate) async fn gh_pr_merge(cwd: String, number: u32, method: String, expected_head_oid: String) -> Result<MergeResultDto, String> {
    meowo_git::forge::gh_pr_merge(cwd, number, method, expected_head_oid).await
}

#[tauri::command]
pub(crate) async fn forge_choose_repo(cwd: String, remote: String) -> Result<(), String> {
    meowo_git::forge::forge_choose_repo(cwd, remote).await
}

pub(crate) mod badge {
    #[allow(unused_imports)] // 同上：宿主单测经这个命名空间用 badge 的辅助函数。
    pub(crate) use meowo_git::forge::badge::*;

    use meowo_protocol::ipc::SidebarGitBadgeDto;

    #[tauri::command]
    pub(crate) async fn sidebar_git_badges(window: tauri::WebviewWindow, cwds: Vec<String>) -> Result<Vec<SidebarGitBadgeDto>, String> {
        meowo_git::forge::badge::sidebar_git_badges(window, cwds).await
    }
}

pub(crate) mod review {
    pub(crate) use meowo_git::forge::review::*;

    use meowo_protocol::ipc::{PrReviewDto, QueueDraftDto};

    #[tauri::command]
    pub(crate) async fn pr_review(state: tauri::State<'_, crate::AppState>, cwd: String, _session_id: i64) -> Result<Option<PrReviewDto>, String> {
        meowo_git::forge::review::pr_review(state.db_path.clone(), cwd, _session_id).await
    }

    #[tauri::command]
    pub(crate) async fn pr_comment(cwd: String, number: u32, body: String, review: bool) -> Result<(), String> {
        meowo_git::forge::review::pr_comment(cwd, number, body, review).await
    }

    #[tauri::command]
    pub(crate) async fn pr_line_comment(cwd: String, number: u32, path: String, line: i64, side: String, body: String) -> Result<(), String> {
        meowo_git::forge::review::pr_line_comment(cwd, number, path, line, side, body).await
    }

    #[tauri::command]
    pub(crate) async fn pr_monitor_set(state: tauri::State<'_, crate::AppState>, cwd: String, session_id: i64, enabled: bool, key: Option<String>) -> Result<(), String> {
        meowo_git::forge::review::pr_monitor_set(state.db_path.clone(), cwd, session_id, enabled, key).await
    }

    #[tauri::command]
pub async fn pr_monitor_wake(app: tauri::AppHandle, state: tauri::State<'_, crate::AppState>, session_id: i64, monitor_key: String, event_id: String) -> Result<String, String> {
        let queue_app = app.clone();
        let queue_state = state.clone();
        let queue = move |prompt| {
            let draft = QueueDraftDto { prompt, attachments: Vec::new() };
            let app = queue_app.clone();
            let state = queue_state.clone();
            async move { crate::prompt_queue::prompt_queue_enqueue(app, state, session_id, draft).map(|_| ()) }
        };
        let write_state = state.clone();
        let write = move |prompt| async move { crate::managed_terminal::write_pty(write_state, session_id, prompt).await };
        wake_with(&state.db_path, session_id, &monitor_key, &event_id, queue, write).await
    }

    /// PR 监视器事件的系统通知与手机推送（库 poll 到事件时经 host_hooks 调到这里）。
    pub(crate) fn notify_pr_event(app: &tauri::AppHandle, monitor: &meowo_store::PrMonitor, event: &meowo_store::PrMonitorEvent) {
        let settings = crate::settings::load_settings();
        crate::push::push_session(&settings, crate::push::PushMessage { title: monitor_title(monitor), body: event.summary.clone(), session_id: monitor.session_id, urgent: false });
        if let Ok(store) = meowo_store::open_store(&crate::db_path()) {
            if let Ok(header) = store.session_header(monitor.session_id) {
                let lang = crate::settings::ui_lang(&settings);
                crate::watch::show_session_notification(app, monitor_title(monitor), event.summary.clone(), monitor.session_id, header.pid.unwrap_or(0), header.title.clone().unwrap_or_default(), header.cwd, None, false, crate::watch::NotifyKind::Waiting, lang.to_string(), settings.notification_sound);
            }
        }
    }
}

// 真实 GitHub 演练（#[ignore]，要 MEOWO_DRILL_REPO）：用到宿主 worktree 的清理/删除，留在宿主。
#[cfg(test)]
#[path = "forge_drill.rs"]
mod drill;

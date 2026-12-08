//! 宿主运行时才有的事实与能力，由宿主在 run() 启动时注册：
//! - 代理：存在宿主 settings 里（settings 与宿主其它模块深度耦合，不随本 crate 迁移）。
//! - PR 监视器事件通知：系统通知与手机推送走宿主 watch/push。
//!
//! 未注册时：代理为 None（直连）、事件只发 Tauri 事件不送系统通知——单测不依赖宿主装配。

use std::sync::OnceLock;

static PROXY: OnceLock<fn() -> Option<String>> = OnceLock::new();

pub fn set_proxy_resolver(f: fn() -> Option<String>) {
    let _ = PROXY.set(f);
}

pub(crate) fn proxy() -> Option<String> {
    PROXY.get().map(|f| f()).unwrap_or(None)
}

type PrEventNotifier = fn(&tauri::AppHandle, &meowo_store::PrMonitor, &meowo_store::PrMonitorEvent);
static PR_EVENT_NOTIFIER: OnceLock<PrEventNotifier> = OnceLock::new();

pub fn set_pr_event_notifier(f: PrEventNotifier) {
    let _ = PR_EVENT_NOTIFIER.set(f);
}

pub(crate) fn notify_pr_event(app: &tauri::AppHandle, monitor: &meowo_store::PrMonitor, event: &meowo_store::PrMonitorEvent) {
    if let Some(f) = PR_EVENT_NOTIFIER.get() {
        f(app, monitor, event);
    }
}

type ProcessKiller = fn(u32);
static PROCESS_KILLER: OnceLock<ProcessKiller> = OnceLock::new();

/// 取消 git 后台任务时杀子进程的整棵子孙树（宿主 proc 的进程表能力，不随本 crate 迁移）。
/// 未注册时是 no-op：单测里取消只改任务状态，不真杀进程。
pub fn set_process_killer(f: ProcessKiller) {
    let _ = PROCESS_KILLER.set(f);
}

pub(crate) fn kill_descendants(root: u32) {
    if let Some(f) = PROCESS_KILLER.get() {
        f(root);
    }
}

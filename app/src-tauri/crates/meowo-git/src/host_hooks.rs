//! 宿主运行时才有的事实与能力，由宿主在 run() 启动时注册：
//! - 代理：存在宿主 settings 里（settings 与宿主其它模块深度耦合，不随本 crate 迁移）。
//! - PR 监视器事件通知：系统通知与手机推送走宿主 watch/push。
//!
//! - 杀进程树：宿主 proc 的进程表能力。
//!
//! 未注册时：代理为 None（直连）、事件只发 Tauri 事件不送系统通知、取消只杀直接子进程——单测不依赖
//! 宿主装配。发行版里宿主在 run() 第一步就注册；万一有路径在注册前走到，打一次日志，别静默降级。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

/// 钩子未注册却被用到：每个钩子只记一次。测试构建里未注册是常态，不打。
fn warn_unregistered(flag: &AtomicBool, name: &str) {
    if cfg!(any(test, feature = "test-support")) {
        return;
    }
    if !flag.swap(true, Ordering::Relaxed) {
        eprintln!("meowo-git: 宿主钩子 {name} 未注册就被调用，已按未注册行为降级");
    }
}

static PROXY: OnceLock<fn() -> Option<String>> = OnceLock::new();

pub fn set_proxy_resolver(f: fn() -> Option<String>) {
    let _ = PROXY.set(f);
}

pub(crate) fn proxy() -> Option<String> {
    static WARNED: AtomicBool = AtomicBool::new(false);
    match PROXY.get() {
        Some(f) => f(),
        None => {
            warn_unregistered(&WARNED, "proxy（请求将直连）");
            None
        }
    }
}

type PrEventNotifier = fn(&tauri::AppHandle, &meowo_store::PrMonitor, &meowo_store::PrMonitorEvent);
static PR_EVENT_NOTIFIER: OnceLock<PrEventNotifier> = OnceLock::new();

pub fn set_pr_event_notifier(f: PrEventNotifier) {
    let _ = PR_EVENT_NOTIFIER.set(f);
}

pub(crate) fn notify_pr_event(app: &tauri::AppHandle, monitor: &meowo_store::PrMonitor, event: &meowo_store::PrMonitorEvent) {
    static WARNED: AtomicBool = AtomicBool::new(false);
    match PR_EVENT_NOTIFIER.get() {
        Some(f) => f(app, monitor, event),
        None => warn_unregistered(&WARNED, "pr_event_notifier（不发系统通知）"),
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
    static WARNED: AtomicBool = AtomicBool::new(false);
    match PROCESS_KILLER.get() {
        Some(f) => f(root),
        None => warn_unregistered(&WARNED, "process_killer（只杀直接子进程）"),
    }
}

//! 手机远程更新（2026-12-06 用户要求「在手机上也能够点击更新，然后远程把这个更新好」）。
//!
//! 不复用桌面的 check_update / download_update / install_downloaded_update 三条命令：它们按调用窗口
//! 的 label 判断回退模式，进度靠窗口事件推送，手机都拿不到。这里由后端一条龙跑完
//! 检查 → 下载 → 安装，状态存在内存里，手机每秒轮询 `remote_update_status`。
//!
//! 安全边界（remote.rs 模块头「例外」一节）：三条命令都不收参数。检查按 `from_updater=false`
//! 走——只看当前通道清单，回退模式不生效；装的包照常过 updater 的签名校验（内嵌公钥），
//! 手机端没法指定版本、地址或安装包。更新窗口正在「回到正式版」时拒绝，免得两边抢同一个槽。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use tauri::Manager;

use crate::AppState;

/// 远程更新的进行状态。`phase`：idle（没在更新）/ checking / downloading / installing（安装器已拉起，
/// 电脑马上重启）/ latest（检查发现已是最新）/ failed。
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteUpdateStatus {
    /// 电脑上正在运行的 Meowo 版本。手机重连后拿它确认更新成功。
    current: String,
    phase: &'static str,
    /// 正在装的版本（checking 之后才有）。
    version: Option<String>,
    downloaded: u64,
    total: Option<u64>,
    /// failed 时的原因（后端原文，手机端按 update/* 前缀映射文案，其余原样显示）。
    error: Option<String>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteUpdateCheck {
    current: String,
    /// 当前通道有新版时的版本号。
    available: Option<String>,
    body: Option<String>,
}

struct Progress {
    phase: &'static str,
    version: Option<String>,
    error: Option<String>,
}

pub(crate) struct RemoteUpdate {
    busy: AtomicBool,
    progress: Mutex<Progress>,
}

impl Default for RemoteUpdate {
    fn default() -> Self {
        Self {
            busy: AtomicBool::new(false),
            progress: Mutex::new(Progress { phase: "idle", version: None, error: None }),
        }
    }
}

impl RemoteUpdate {
    fn set(&self, phase: &'static str, version: Option<String>, error: Option<String>) {
        let mut p = self.progress.lock().unwrap_or_else(|e| e.into_inner());
        p.phase = phase;
        if version.is_some() {
            p.version = version;
        }
        p.error = error;
    }
}

fn current_version(app: &tauri::AppHandle) -> String {
    app.package_info().version.to_string()
}

fn ensure_not_rolling_back(app: &tauri::AppHandle) -> Result<(), String> {
    if app.state::<AppState>().update_rollback.load(Ordering::Acquire) {
        return Err("update/rollback_in_progress".into());
    }
    Ok(())
}

pub(crate) fn remote_update_status(app: &tauri::AppHandle) -> RemoteUpdateStatus {
    let remote = app.state::<RemoteUpdate>();
    let p = remote.progress.lock().unwrap_or_else(|e| e.into_inner());
    let (downloaded, total) = if p.phase == "downloading" || p.phase == "installing" {
        app.state::<AppState>()
            .update_progress
            .lock()
            .map(|g| *g)
            .unwrap_or((0, None))
    } else {
        (0, None)
    };
    RemoteUpdateStatus {
        current: current_version(app),
        phase: p.phase,
        version: p.version.clone(),
        downloaded,
        total,
        error: p.error.clone(),
    }
}

pub(crate) async fn remote_update_check(app: &tauri::AppHandle) -> Result<RemoteUpdateCheck, String> {
    ensure_not_rolling_back(app)?;
    let update = crate::check_update_inner(app, false).await?;
    Ok(RemoteUpdateCheck {
        current: current_version(app),
        available: update.as_ref().map(|u| u.version.clone()),
        body: update.and_then(|u| u.body),
    })
}

/// 开始远程更新，立即返回；进度看 `remote_update_status`。已在进行中时直接返回（手机连点、两台手机同时点）。
pub(crate) fn remote_update_start(app: &tauri::AppHandle) -> Result<(), String> {
    ensure_not_rolling_back(app)?;
    let remote = app.state::<RemoteUpdate>();
    if remote
        .busy
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Ok(());
    }
    remote.set("checking", None, None);
    {
        let mut p = remote.progress.lock().unwrap_or_else(|e| e.into_inner());
        p.version = None;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let remote = app.state::<RemoteUpdate>();
        let outcome = run(&app, &remote).await;
        match outcome {
            Ok(true) => {}
            Ok(false) => remote.set("latest", None, None),
            Err(error) => {
                eprintln!("Meowo remote-update: 失败：{error}");
                remote.set("failed", None, Some(error));
            }
        }
        remote.busy.store(false, Ordering::Release);
    });
    Ok(())
}

/// Ok(false)：已是最新。Ok(true)：安装器已拉起（Windows 上进程在 install 里就退出了）。
async fn run(app: &tauri::AppHandle, remote: &RemoteUpdate) -> Result<bool, String> {
    // 每次都重新检查：手机上的「检查」结果可能已经过时，装的永远是此刻当前通道的那一版。
    let Some(update) = crate::check_update_inner(app, false).await? else {
        return Ok(false);
    };
    // 检查和开始之间更新窗口进了回退模式：check 不会写槽（keep_slots），继续下去会下到旧目标。
    ensure_not_rolling_back(app)?;
    remote.set("downloading", Some(update.version.clone()), None);
    let mut state = crate::download_update_inner(app, false).await?;
    // 主窗的自动更新已经在下同一个包：等它下完，不另起一份。
    while state == "downloading" {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let s = app.state::<AppState>();
        if s.downloaded_update
            .lock()
            .map_err(|_| "内部状态异常，请重启 Meowo".to_string())?
            .as_ref()
            .is_some_and(|d| d.update.version == update.version)
        {
            state = "ready".into();
        } else if !s.update_downloading.load(Ordering::Acquire) {
            // 那边的下载失败或被取消了：自己再下一次。
            state = crate::download_update_inner(app, false).await?;
            if state == "downloading" {
                continue;
            }
        }
    }
    if state != "ready" {
        // available = 下载被电脑上的「取消下载」取消；superseded = 通道里已经没有这个版本。
        return Err(format!("update/download_{state}"));
    }
    remote.set("installing", None, None);
    eprintln!("Meowo remote-update: 安装 v{}", update.version);
    crate::install_downloaded_update(app.clone()).await?;
    restart_after_install(app);
    Ok(true)
}

/// macOS：install 原地覆盖 .app 不退出，桌面更新窗口装完会 relaunch，这里同样重启。
#[cfg(not(windows))]
fn restart_after_install(app: &tauri::AppHandle) {
    app.restart();
}

/// Windows：安装器带 /R，插件 install 后直接 process::exit，走不到这里。
#[cfg(windows)]
fn restart_after_install(_app: &tauri::AppHandle) {}

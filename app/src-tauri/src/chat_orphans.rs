//! 对话界面宿主子进程的生命周期：跟 Meowo 同生共死。
//!
//! 对话界面会话（Claude stream-json、Codex app-server、ACP）的 agent 进程由 Meowo 直接 spawn，
//! 靠 stdin/stdout 管道说话。Meowo 正常退出时 `acp::retire_all` 会收掉它们；但被强制结束时
//! （手动运行安装器、崩溃、任务管理器结束进程）退出收尾不会跑，子进程成了孤儿：管道断了，
//! 新起的 Meowo 跟它说不上话，看板却因为「pid 活着、不在自己的托管表里」把它判成外部会话
//! （2026-12-05 用户装新版后报「有些会话不显示了」，实为被收进外部分组）。
//!
//! 两道防线：
//! - Windows：子进程放进一个带 KILL_ON_JOB_CLOSE 的 Job 对象。Meowo 进程无论怎么结束，
//!   系统关掉 Job 句柄时一并结束整组进程，不再产生孤儿。
//! - 启动清理（各平台）：未结束、带对话界面标记、进程还活着、父进程却已经不在的会话，
//!   就是上一个 Meowo 留下的孤儿，杀掉进程树并落 ended，之后按原会话 id 重新打开即可接着聊。
//!   判据看父进程而不看「是不是我托管的」：dev 与安装版共用 `~/.meowo`，对方托管的会话父进程
//!   还活着，不会被误杀。

/// 把对话宿主子进程放进 Meowo 的 Job 对象（Windows）。失败只记日志：退化为原来的行为，
/// 由启动清理兜底。其他平台什么都不做。
pub(crate) fn bind_to_app(child: &std::process::Child) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::io::AsRawHandle;
        if let Err(e) = windows_job::assign(child.as_raw_handle()) {
            eprintln!("Meowo chat-host: 子进程 {} 放进 Job 失败：{e}", child.id());
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = child;
}

#[cfg(target_os = "windows")]
mod windows_job {
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    /// 进程级唯一的 Job 句柄，故意不关：它随 Meowo 进程退出由系统关闭，正是触发
    /// KILL_ON_JOB_CLOSE 的时刻。存成 usize 让 OnceLock 可跨线程共享。
    static JOB: OnceLock<Result<usize, String>> = OnceLock::new();

    pub(super) fn job() -> Result<HANDLE, String> {
        JOB.get_or_init(|| unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const core::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            Ok(job as usize)
        })
        .clone()
        .map(|h| h as HANDLE)
    }

    pub(super) fn assign(process: std::os::windows::io::RawHandle) -> Result<(), String> {
        let job = job()?;
        // Win8 起支持嵌套 Job：Meowo 自己已在别的 Job 里（比如从终端启动）也能再套一层。
        if unsafe { AssignProcessToJobObject(job, process as HANDLE) } == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(())
    }
}

/// 父进程是否已经不在：Windows 上看快照里有没有这个父 pid；Unix 上孤儿会被过继给 1 号进程。
/// 父 pid 被别的进程复用时会判成「还在」，方向是少杀不误杀。
fn parent_gone(parent: Option<u32>, parent_exists: impl Fn(u32) -> bool) -> bool {
    match parent {
        None | Some(0) => true,
        Some(1) if cfg!(not(target_os = "windows")) => true,
        Some(p) => !parent_exists(p),
    }
}

/// 启动时收掉上一个 Meowo 留下的对话宿主孤儿进程。在后台线程跑，不挡启动。
pub(crate) fn reap_on_startup() {
    std::thread::spawn(|| {
        let db = crate::db_path();
        let Ok(store) = crate::open_store(&db) else { return };
        let Ok(live) = store.live_session_liveness() else { return };
        drop(store);
        let alive = crate::proc::agent_pids_snapshot();
        let parents = parent_lookup();
        for (sid, pid, _) in live {
            let Some(pid) = pid.and_then(|p| u32::try_from(p).ok()).filter(|p| *p > 0) else { continue };
            if !alive.contains(&(pid as i64)) {
                continue;
            }
            let chat = crate::session_settings::stored_selections_of(sid)
                .get(crate::terminal::CHAT_SESSION_MARKER)
                .is_some_and(|ui| ui == "chat");
            if !chat || crate::acp::is_active(sid) {
                continue;
            }
            if !parent_gone(parents.parent_of(pid), |p| parents.exists(p)) {
                continue;
            }
            match crate::managed_terminal::stop_orphan_by_pid(&db, sid, &alive) {
                Some(Ok(())) => eprintln!("Meowo chat-host: 收掉上次遗留的对话进程 pid={pid} session={sid}"),
                Some(Err(e)) => eprintln!("Meowo chat-host: 收遗留对话进程 session={sid} 落库失败：{e}"),
                None => {}
            }
        }
    });
}

/// 进程父子关系的一次快照。
struct ParentLookup {
    #[cfg(target_os = "windows")]
    map: std::collections::HashMap<u32, (u32, String)>,
    #[cfg(not(target_os = "windows"))]
    sys: sysinfo::System,
}

fn parent_lookup() -> ParentLookup {
    #[cfg(target_os = "windows")]
    {
        ParentLookup { map: crate::proc::snapshot_processes() }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let mut sys = sysinfo::System::new();
        sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
        ParentLookup { sys }
    }
}

impl ParentLookup {
    fn parent_of(&self, pid: u32) -> Option<u32> {
        #[cfg(target_os = "windows")]
        {
            self.map.get(&pid).map(|(ppid, _)| *ppid)
        }
        #[cfg(not(target_os = "windows"))]
        {
            self.sys
                .process(sysinfo::Pid::from_u32(pid))
                .and_then(|p| p.parent())
                .map(|p| p.as_u32())
        }
    }

    fn exists(&self, pid: u32) -> bool {
        #[cfg(target_os = "windows")]
        {
            self.map.contains_key(&pid)
        }
        #[cfg(not(target_os = "windows"))]
        {
            self.sys.process(sysinfo::Pid::from_u32(pid)).is_some()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parent_gone_only_when_parent_missing() {
        assert!(parent_gone(None, |_| true), "查不到父进程按孤儿算");
        assert!(parent_gone(Some(0), |_| true));
        assert!(parent_gone(Some(4242), |_| false), "父 pid 不在进程表里");
        assert!(!parent_gone(Some(4242), |_| true), "父进程还在（dev / 安装版互看）不动");
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn reparented_to_init_counts_as_orphan() {
        assert!(parent_gone(Some(1), |_| true));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn child_in_job_dies_when_job_closes() {
        // 用独立的 Job 验证 KILL_ON_JOB_CLOSE 语义：不能用进程级 JOB（关了它会连带测试进程别的子进程）。
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::*;
        let mut child = std::process::Command::new("cmd")
            .args(["/c", "ping -n 30 127.0.0.1 >nul"])
            .spawn()
            .unwrap();
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            assert_ne!(
                SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const core::ffi::c_void,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                ),
                0
            );
            assert_ne!(AssignProcessToJobObject(job, child.as_raw_handle() as _), 0);
            CloseHandle(job);
        }
        let start = std::time::Instant::now();
        loop {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(5), "关掉 Job 后子进程应被结束");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn process_job_can_be_created_and_assigned() {
        let mut child = std::process::Command::new("cmd").args(["/c", "exit 0"]).spawn().unwrap();
        // 进程可能已经退出：Assign 对已退出进程会失败，这里只要求 Job 本身能建出来。
        let _ = windows_job::assign(std::os::windows::io::AsRawHandle::as_raw_handle(&child));
        assert!(windows_job::job().is_ok());
        let _ = child.wait();
    }
}

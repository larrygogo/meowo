//! CLI 意外退出的判定（纯函数）。从宿主 exit_report 下沉（终端解耦第 2b 步）：pty 生成退出快照时要用，
//! 提醒与通知仍在宿主 exit_report。

/// Windows 上 Ctrl+C 结束控制台进程的退出码（STATUS_CONTROL_C_EXIT）。
pub const STATUS_CONTROL_C_EXIT: u32 = 0xC000_013A;
/// Unix 上 SIGINT 结束的惯例退出码（128 + 2）。
pub const SIGINT_EXIT: u32 = 130;

/// 算不算「意外退出」：退出码不为 0，且不是用户结束的（点了「结束会话」、退出 Meowo、
/// 在终端里按 Ctrl+C 退出），也不在就地重启的窗口内（切模型、接管换参数会先退出再起新进程）。
/// 拿不到退出码（收尸超时）不报：宁可漏一次，也不把正常结束说成崩溃。
pub fn is_unexpected_exit(code: Option<u32>, user_stopped: bool, restarted: bool) -> bool {
    if user_stopped || restarted {
        return false;
    }
    matches!(code, Some(code) if code != 0 && code != STATUS_CONTROL_C_EXIT && code != SIGINT_EXIT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nonzero_exit_without_user_stop_is_unexpected() {
        assert!(is_unexpected_exit(Some(1), false, false));
        assert!(
            is_unexpected_exit(Some(0xC000_0005), false, false),
            "访问冲突崩溃"
        );
    }

    #[test]
    fn clean_exit_user_stop_restart_and_unknown_code_are_not_reported() {
        assert!(!is_unexpected_exit(Some(0), false, false), "正常退出");
        assert!(
            !is_unexpected_exit(Some(1), true, false),
            "用户点了结束会话 / 退出 Meowo"
        );
        assert!(!is_unexpected_exit(Some(1), false, true), "就地重启窗口内");
        assert!(!is_unexpected_exit(None, false, false), "拿不到退出码不报");
        assert!(
            !is_unexpected_exit(Some(STATUS_CONTROL_C_EXIT), false, false),
            "终端里 Ctrl+C"
        );
        assert!(
            !is_unexpected_exit(Some(SIGINT_EXIT), false, false),
            "Unix 上 Ctrl+C"
        );
    }
}

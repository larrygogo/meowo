//! 托管终端：PTY broker（含审批）、屏幕状态检测、进程表、子进程环境清理；另有对话窗面板里的普通终端
//! shell_terminal（同日随后搬入）。
//! 从宿主 meowo-app 拆出（2026-12-08，终端解耦第 2b 步）。宿主能力经 [`pty::PtyHost`] 注入，
//! 宿主以 `pub(crate) use meowo_pty::…::*` 再导出，调用路径不变。

pub mod clean_env;
pub mod detect;
pub mod exit;
pub mod launch;
pub mod proc;
pub mod pty;
pub mod shell_terminal;

pub(crate) use meowo_store::{now_ms, open_store};
use std::path::PathBuf;

/// 与宿主 `db_path()` 同一套规则：`MEOWO_DB` 优先；单测落临时库（与宿主同一路径），绝不碰真实库。
/// 宿主跑单测时本 crate 不是 test 编译，靠宿主 dev-dependencies 打开的 `test-support` 特性兜住
/// （同 meowo-git）。公开是为了让宿主的守卫测试核对这条路径（lib.rs 的 test_data_isolation_tests）。
pub fn db_path() -> PathBuf {
    if let Ok(p) = std::env::var("MEOWO_DB") {
        return PathBuf::from(p);
    }
    #[cfg(any(test, feature = "test-support"))]
    {
        return std::env::temp_dir()
            .join(format!("meowo-unit-{}", std::process::id()))
            .join("board.db");
    }
    #[allow(unreachable_code)]
    meowo_store::db_path()
}

/// 严格 token 生成：OS RNG 不可用直接失败（调用方应拒绝启用对应功能）。
/// pty.rs 的 broker/launch token 亦走本函数——那里曾有 pid+时间戳的弱随机回退，
/// 已删除：loopback 语境的论证（只听本机）不成立，本机任意进程同样能来试门。
/// 生产调用方是宿主设置页的 `remote_access_info`（随二维码配对一并交付；宿主 remote 再导出本函数）。
pub fn generate_token() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| format!("系统随机数不可用：{e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

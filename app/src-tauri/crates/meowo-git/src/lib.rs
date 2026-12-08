//! git / forge / github / team 与它们脚下的通用工具（fsutil、openwith、workspace）。
//! 从宿主 meowo-app 拆出：这些模块只依赖下层 crate，宿主以 `pub(crate) use meowo_git::*`
//! 再导出，并把 `#[tauri::command]` 留在宿主当薄壳转发。

pub mod fsutil;
pub mod forge;
pub mod forge_accounts;
pub mod git;
pub mod git_target;
pub mod git_tool;
pub mod github;
pub mod host_hooks;
#[cfg(target_os = "windows")]
pub mod openwith;
pub mod pr;
pub mod proxy_url;
pub mod team;
pub mod team_personal;
pub mod workspace;

use std::path::PathBuf;

/// 与宿主 `db_path()` 同一套规则：`MEOWO_DB` 优先；本 crate 单测落临时库，绝不碰真实库
/// （cfg(test) 只在本 crate 测试编译生效，所以每个调用方 crate 各留一份，见 meowo_store::host）。
pub(crate) fn db_path() -> PathBuf {
    if let Ok(p) = std::env::var("MEOWO_DB") {
        return PathBuf::from(p);
    }
    #[cfg(test)]
    {
        return std::env::temp_dir()
            .join(format!("meowo-unit-{}", std::process::id()))
            .join("board.db");
    }
    #[allow(unreachable_code)]
    meowo_store::db_path()
}

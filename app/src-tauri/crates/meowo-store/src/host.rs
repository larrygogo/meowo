//! 宿主与功能 crate 共用的小工具：数据库路径、打开数据库、毫秒时间戳。
//! 放在最下层 crate，meowo-git 等功能 crate 不必为此反向依赖宿主。
//! 注意：单测「绝不碰真实库」的临时库兜底留在各调用方 crate 自己的 `db_path()` 里——
//! `cfg(test)` 只在编译本 crate 测试时生效，依赖方跑测试时这里看到的是非 test 编译。

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::Store;

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 数据库路径：`MEOWO_DB` 优先，否则 `~/.meowo/board.db`。
pub fn db_path() -> PathBuf {
    if let Ok(p) = std::env::var("MEOWO_DB") {
        return PathBuf::from(p);
    }
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".meowo").join("board.db")
}

pub fn open_store(path: &std::path::Path) -> Result<Store, String> {
    Store::open(path).map_err(|e| e.to_string())
}

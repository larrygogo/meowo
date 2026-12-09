//! bot 的登记与 DTO（任务 20261209-meowo-bots 第一期）。
//!
//! bot = Meowo 里起的名字 + 人设 + 一份由 Meowo 自己管的记忆。它在 Meowo 数据目录下有自己的家目录
//! （`<数据目录>/bots/<id>/`，里面是 SOUL.md、MEMORY.md、memory/），它的长期会话 cwd 就是家目录。
//! 和虚拟工作区一样按 cwd 认身份、登记放在家目录**旁边**（`bots/<id>.json`），不进数据库：
//! agent 改不到自己的登记，任意目录也冒充不了 bot。
//!
//! 记忆的修改历史、上次记录、拼好的启动指令放在家目录之外（`<数据目录>/bot-state/<id>/`），
//! agent 在家目录里删改不到它们。

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// 家目录的父目录名（与 board.db 同级）。
pub const ROOT_DIR: &str = "bots";
/// 每个 bot 的历史与运行状态的父目录名（与 board.db 同级，在家目录之外）。
pub const STATE_DIR: &str = "bot-state";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotManifest {
    pub version: u32,
    pub name: String,
    /// 用哪家 CLI（插件 id）。第一期只有支持「追加指令文件」插件槽的那几家能选。
    pub agent: String,
    pub created_at: i64,
}

fn key(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let s = s.trim_end_matches('/');
    if cfg!(windows) { s.to_lowercase() } else { s.to_string() }
}

/// `home` 是 bot 根下的一个家目录时，返回它的登记文件路径；其余路径一律 None。
pub fn manifest_path(root: &Path, home: &Path) -> Option<PathBuf> {
    let name = home.file_name()?.to_str()?;
    if name.is_empty() || name.starts_with('.') || key(home.parent()?) != key(root) {
        return None;
    }
    Some(root.join(format!("{name}.json")))
}

pub fn read_manifest(root: &Path, home: &Path) -> Option<BotManifest> {
    let text = std::fs::read_to_string(manifest_path(root, home)?).ok()?;
    serde_json::from_str(&text).ok()
}

/// 这个 cwd 是哪个 bot 的家目录：返回（家目录, 登记）。
pub fn owner(root: &Path, cwd: &str) -> Option<(PathBuf, BotManifest)> {
    let cwd = cwd.trim();
    if cwd.is_empty() {
        return None;
    }
    let home = PathBuf::from(cwd);
    let manifest = read_manifest(root, &home)?;
    Some((home, manifest))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct BotDto {
    /// 家目录名，命令里用它指 bot。
    pub id: String,
    /// 家目录（会话 cwd、侧栏分组的键）。
    pub home: String,
    pub name: String,
    pub agent: String,
    #[cfg_attr(test, ts(type = "number"))]
    pub created_at: i64,
    /// MEMORY.md 里的记忆条数（以 `- ` 开头的行）。
    pub memory_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct BotMemoryLineDto {
    /// MEMORY.md 里这一行的原文（forget 按原文删，行号会变）。
    pub line: String,
    /// 行首 `- YYYY-MM-DD ` 里的日期；没写日期为 None。
    pub date: Option<String>,
    /// 去掉列表符和日期后的正文。
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub enum BotChangeKind {
    /// agent 在会话里改了记忆或人设（回合结束时记下）。
    Agent,
    /// agent 删掉的行被 Meowo 写回。
    Restore,
    /// 用户在 Meowo 里删了一条记忆。
    Forget,
    /// 用户在 Meowo 里改了人设。
    Soul,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct BotChangeDto {
    /// 撤销时用的 id。
    pub id: String,
    #[cfg_attr(test, ts(type = "number"))]
    pub at: i64,
    pub kind: BotChangeKind,
    /// `MEMORY.md` 或 `SOUL.md`。
    pub file: String,
    /// 新增的行（人设改动时为空）。
    pub added: Vec<String>,
    /// 删掉的行（人设改动时为空）。
    pub removed: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct BotDetailDto {
    pub bot: BotDto,
    pub soul: String,
    pub memory: Vec<BotMemoryLineDto>,
    /// 最近的修改，新的在前。
    pub changes: Vec<BotChangeDto>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_homes_directly_under_root_are_bots() {
        let root = Path::new("C:/Users/me/.meowo/bots");
        assert_eq!(
            manifest_path(root, Path::new("C:/Users/me/.meowo/bots/helper-0003e8")),
            Some(root.join("helper-0003e8.json"))
        );
        assert_eq!(manifest_path(root, Path::new("C:/Users/me/.meowo/bots/helper/memory")), None);
        assert_eq!(manifest_path(root, Path::new("C:/Users/me/.meowo/bots/.hidden")), None);
        assert_eq!(manifest_path(root, Path::new("C:/elsewhere/helper")), None);
    }
}

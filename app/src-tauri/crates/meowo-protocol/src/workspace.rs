//! 虚拟工作区的 DTO（任务 20261205-virtual-workspace）。
//!
//! 虚拟工作区 = Meowo 里起的名字 + 一个或多个实体目录。它在 Meowo 数据目录下有自己的中枢目录，
//! 会话 cwd 就是这个目录，实体目录走各家 CLI 的附加目录机制交给 agent（决定 D2）。
//! 中枢目录路径同时是它的身份：置顶、隐藏、排序、侧栏分组都沿用按路径的老机制（决定 D3）。

use serde::{Deserialize, Serialize};
use std::path::Path;

/// 登记文件名，放在中枢目录（及 worktree 层）里。登记不进数据库：hook、导入、对话宿主、终端里手动起的
/// 会话只要 cwd 是中枢目录就自动归到这个工作区（决定 D3），也省掉一次 schema 迁移。
pub const MANIFEST: &str = ".meowo-workspace.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub version: u32,
    pub name: String,
    pub dirs: Vec<String>,
    /// worktree 层（`~/.meowo/worktrees/<工作区>/<用途>/`）记它属于哪个中枢目录；中枢目录自己为 None。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hub: Option<String>,
    pub created_at: i64,
}

pub fn read_manifest(dir: &Path) -> Option<Manifest> {
    let text = std::fs::read_to_string(dir.join(MANIFEST)).ok()?;
    serde_json::from_str(&text).ok()
}

/// 这个 cwd 属于哪个虚拟工作区：返回（中枢目录, 工作区当前名字）。cwd 是中枢目录本身，或是登记了 hub
/// 的 worktree 层（名字取中枢目录里的最新登记，改名后 worktree 会话也跟着变）。
pub fn owner(cwd: &str) -> Option<(String, String)> {
    let cwd = cwd.trim();
    if cwd.is_empty() {
        return None;
    }
    let manifest = read_manifest(Path::new(cwd))?;
    match manifest.hub {
        Some(hub) => {
            let name = read_manifest(Path::new(&hub)).map(|m| m.name).unwrap_or(manifest.name);
            Some((hub, name))
        }
        None => Some((cwd.to_string(), manifest.name)),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceDirDto {
    pub path: String,
    /// 磁盘上还在（被删、被改名、所在盘没插时为 false，启动时跳过它）。
    pub exists: bool,
    pub is_git: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceDto {
    /// 中枢目录（会话 cwd、置顶/隐藏/排序的键）。
    pub hub: String,
    pub name: String,
    pub dirs: Vec<WorkspaceDirDto>,
    #[cfg_attr(test, ts(type = "number"))]
    pub created_at: i64,
}

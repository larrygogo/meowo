//! 虚拟工作区的 DTO（任务 20261205-virtual-workspace）。
//!
//! 虚拟工作区 = Meowo 里起的名字 + 一个或多个实体目录。它在 Meowo 数据目录下有自己的中枢目录，
//! 会话 cwd 就是这个目录，实体目录走各家 CLI 的附加目录机制交给 agent（决定 D2）。
//! 中枢目录路径同时是它的身份：置顶、隐藏、排序、侧栏分组都沿用按路径的老机制（决定 D3）。

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// 中枢目录的父目录名（`<Meowo 数据目录>/workspaces`，与 board.db 同级）。
pub const ROOT_DIR: &str = "workspaces";

/// 登记：不进数据库，hook、导入、对话宿主、终端里手动起的会话只要 cwd 是中枢目录就自动归到这个工作区
/// （决定 D3），也省掉一次 schema 迁移。
///
/// 登记放在中枢目录**旁边**（`<工作区根>/<中枢目录名>.json`），不放进中枢目录（决定 D6）：中枢目录是
/// agent 的 cwd，放在里面 agent 能改自己的目录清单；而且「cwd 里有登记文件就当工作区」会让任何仓库塞一个
/// 登记文件冒充工作区，骗 Meowo 预写信任、把任意目录交给 agent。现在只认工作区根下的中枢目录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub version: u32,
    pub name: String,
    pub dirs: Vec<String>,
    pub created_at: i64,
}

/// 路径比较键：斜杠统一、去尾斜杠，Windows 不分大小写（cwd 来自 hook、库、前端，写法不一）。
fn key(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let s = s.trim_end_matches('/');
    if cfg!(windows) { s.to_lowercase() } else { s.to_string() }
}

/// `hub` 是工作区根下的一个中枢目录时，返回它的登记文件路径；其余路径一律 None。
pub fn manifest_path(root: &Path, hub: &Path) -> Option<PathBuf> {
    let name = hub.file_name()?.to_str()?;
    if name.is_empty() || name.starts_with('.') || key(hub.parent()?) != key(root) {
        return None;
    }
    Some(root.join(format!("{name}.json")))
}

pub fn read_manifest(root: &Path, hub: &Path) -> Option<Manifest> {
    let text = std::fs::read_to_string(manifest_path(root, hub)?).ok()?;
    serde_json::from_str(&text).ok()
}

/// 这个 cwd 属于哪个虚拟工作区：返回（中枢目录, 工作区当前名字）。只有工作区根下、有登记的中枢目录算。
pub fn owner(root: &Path, cwd: &str) -> Option<(String, String)> {
    let cwd = cwd.trim();
    if cwd.is_empty() {
        return None;
    }
    let manifest = read_manifest(root, Path::new(cwd))?;
    Some((cwd.to_string(), manifest.name))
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
    /// 「从列表中移除」过、之后再没用过：新建页、手机面板不列它（名字照样能查，旧会话仍显示工作区名）。
    #[serde(default)]
    pub hidden: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_hubs_directly_under_root_have_a_manifest() {
        let root = Path::new("C:/Users/me/.meowo/workspaces");
        assert_eq!(
            manifest_path(root, Path::new("C:/Users/me/.meowo/workspaces/xbot-0003e8")),
            Some(root.join("xbot-0003e8.json"))
        );
        // 斜杠、大小写不同也认（cwd 来源写法不一）。
        if cfg!(windows) {
            assert!(manifest_path(root, Path::new("c:\\users\\me\\.meowo\\workspaces\\xbot-0003e8\\")).is_some());
        }
        for other in [
            "C:/Users/me/.meowo/workspaces",
            "C:/Users/me/.meowo/workspaces/a/b",
            "C:/repo/workspaces/evil",
            "C:/repo",
            "C:/Users/me/.meowo/workspaces/.hidden",
        ] {
            assert_eq!(manifest_path(root, Path::new(other)), None, "{other}");
        }
        assert_eq!(owner(root, "  "), None);
    }
}

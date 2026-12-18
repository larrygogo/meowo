//! 统一记忆第 1 阶段：把一个目录里已有的自动记忆并进另一个目录（纯文件操作，不认识具体 agent）。
//!
//! 场景：单仓库的 Meowo 工作区。会话开在中枢目录 `~/.meowo/workspaces/<id>`，它不在 git 仓库里，Claude
//! 就按中枢目录单独存一份记忆，读不到所属仓库攒下的（2026-12-08 实测：meowo 工作区看得到 1 条，
//! 仓库有 81 条）。宿主改用启动参数把记忆指到仓库那份之后，中枢目录里已经写下的记忆要并过去，不然
//! 切换那一刻起它们就再也读不到了。
//!
//! 规矩（任务 20261209-unified-memory-stage1 的 M3）：
//! - 只复制，不删原文件：删用户数据要先问（全局规则「权限边界」）。
//! - 同名不覆盖：仓库那份是更常用的一份，冲突时以它为准。
//! - 每个文件只处理一次，记在源目录的 `.meowo-merged.json` 里：用户后来在仓库里删掉一条从中枢复制
//!   过去的记忆，下次启动不会再从中枢复制回来（删掉的复活是最伤信任的那种错）。
//! - `MEMORY.md` 是索引：只把「指向本次复制过去的文件」的那几行追加到目标索引末尾，目标里已经有指向
//!   同名文件的行就不再追加。

use std::collections::BTreeSet;
use std::io;
use std::path::Path;

/// 索引文件名（Claude Code auto memory 的约定，2.1.339 实测）。
pub const INDEX: &str = "MEMORY.md";
/// 源目录里记「哪些文件已经处理过」的标记。以 `.` 开头：Claude 只按需读 `.md` 主题文件，不会把它当记忆。
const MARKER: &str = ".meowo-merged.json";
/// dev 与安装版共用 `~/.meowo`、同一工作区可能同时开两个会话（AGENTS.md「多实例」）：合并串行做。
const LOCK: &str = ".meowo-merge.lock";

/// 一次合并的结果（给测试和日志用）。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct MergeReport {
    /// 复制过去的文件名。
    pub copied: Vec<String>,
    /// 目标已有同名文件、没有复制的。
    pub conflicts: Vec<String>,
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct Marker {
    /// 已处理过的文件名（复制了的和同名冲突跳过的都算）。
    handled: BTreeSet<String>,
}

/// 把 `source` 里的记忆并进 `target`。`source` 不存在、或两者是同一个目录时什么都不做。
pub fn merge_into(source: &Path, target: &Path) -> io::Result<MergeReport> {
    let mut report = MergeReport::default();
    if !source.is_dir() || same_dir(source, target) {
        return Ok(report);
    }
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(source.join(LOCK))?;
    lock.lock()?;

    let marker_path = source.join(MARKER);
    let mut marker: Marker = std::fs::read_to_string(&marker_path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();

    let mut names: Vec<String> = std::fs::read_dir(source)?
        .flatten()
        .filter(|entry| entry.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.ends_with(".md") && name != INDEX && !marker.handled.contains(name))
        .collect();
    if names.is_empty() {
        return Ok(report);
    }
    names.sort();

    std::fs::create_dir_all(target)?;
    for name in names {
        let to = target.join(&name);
        if to.exists() {
            report.conflicts.push(name.clone());
        } else {
            std::fs::copy(source.join(&name), &to)?;
            report.copied.push(name.clone());
        }
        marker.handled.insert(name);
    }

    if !report.copied.is_empty() {
        append_index(source, target, &report.copied)?;
    }
    let body = serde_json::to_string_pretty(&marker).map_err(io::Error::other)?;
    crate::fsutil::write_atomic(&marker_path, &body)?;
    Ok(report)
}

/// 源索引里指向 `copied` 的行追加到目标索引末尾；目标已有指向同名文件的行就跳过。
/// 源索引里没写到的文件不补行：主题文件照样在目录里，Claude 整理记忆时会自己补，Meowo 不替它编描述。
fn append_index(source: &Path, target: &Path, copied: &[String]) -> io::Result<()> {
    let source_index = std::fs::read_to_string(source.join(INDEX)).unwrap_or_default();
    let target_path = target.join(INDEX);
    let mut target_index = std::fs::read_to_string(&target_path).unwrap_or_default();
    let mut added = false;
    for line in source_index.lines() {
        let Some(name) = copied.iter().find(|name| links_to(line, name)) else {
            continue;
        };
        if target_index.lines().any(|existing| links_to(existing, name)) {
            continue;
        }
        if !target_index.is_empty() && !target_index.ends_with('\n') {
            target_index.push('\n');
        }
        target_index.push_str(line);
        target_index.push('\n');
        added = true;
    }
    if added {
        crate::fsutil::write_atomic(&target_path, &target_index)?;
    }
    Ok(())
}

/// 索引行是否链接到这个文件：Claude 的索引行形如 `- [标题](name.md) — 说明`。
fn links_to(line: &str, name: &str) -> bool {
    line.contains(&format!("]({name})"))
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tmp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("meowo-memscope-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, body: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }

    #[test]
    fn copies_new_files_appends_index_and_keeps_originals() {
        let root = tmp("copy");
        let (src, dst) = (root.join("hub"), root.join("repo"));
        write(&src.join(INDEX), "- [甲](a.md) — 甲说明\n- [乙](b.md) — 乙说明\n");
        write(&src.join("a.md"), "A");
        write(&src.join("b.md"), "B-hub");
        write(&dst.join(INDEX), "- [乙](b.md) — 仓库里的乙"); // 没有结尾换行
        write(&dst.join("b.md"), "B-repo");

        let report = merge_into(&src, &dst).unwrap();
        assert_eq!(report.copied, vec!["a.md"]);
        assert_eq!(report.conflicts, vec!["b.md"]);
        assert_eq!(std::fs::read_to_string(dst.join("a.md")).unwrap(), "A");
        // 同名不覆盖。
        assert_eq!(std::fs::read_to_string(dst.join("b.md")).unwrap(), "B-repo");
        // 只追加复制过去的那一行，且补上换行。
        assert_eq!(
            std::fs::read_to_string(dst.join(INDEX)).unwrap(),
            "- [乙](b.md) — 仓库里的乙\n- [甲](a.md) — 甲说明\n"
        );
        // 原文件不动。
        assert_eq!(std::fs::read_to_string(src.join("a.md")).unwrap(), "A");
        assert!(src.join(INDEX).exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn deleted_in_target_does_not_come_back_but_new_hub_files_do() {
        let root = tmp("revive");
        let (src, dst) = (root.join("hub"), root.join("repo"));
        write(&src.join(INDEX), "- [甲](a.md) — 甲\n");
        write(&src.join("a.md"), "A");
        merge_into(&src, &dst).unwrap();

        // 用户在仓库里删掉了这条。
        std::fs::remove_file(dst.join("a.md")).unwrap();
        std::fs::write(dst.join(INDEX), "").unwrap();
        let again = merge_into(&src, &dst).unwrap();
        assert_eq!(again, MergeReport::default());
        assert!(!dst.join("a.md").exists());

        // 中枢里后来又多了一条（比如旧版 Meowo 开的会话写的），照样并过去。
        write(&src.join("c.md"), "C");
        let later = merge_into(&src, &dst).unwrap();
        assert_eq!(later.copied, vec!["c.md"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_source_or_same_dir_is_a_no_op() {
        let root = tmp("noop");
        let dst = root.join("repo");
        assert_eq!(merge_into(&root.join("nope"), &dst).unwrap(), MergeReport::default());
        assert!(!dst.exists(), "源不存在时不建目标目录");
        write(&dst.join("a.md"), "A");
        assert_eq!(merge_into(&dst, &dst).unwrap(), MergeReport::default());
        assert!(!dst.join(MARKER).exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn index_line_already_in_target_is_not_duplicated() {
        let root = tmp("dup");
        let (src, dst) = (root.join("hub"), root.join("repo"));
        write(&src.join(INDEX), "- [甲](a.md) — 甲\n");
        write(&src.join("a.md"), "A");
        // 目标索引已经指向 a.md（上次合并写完索引、没来得及写标记就被打断），文件本身不在。
        write(&dst.join(INDEX), "- [甲](a.md) — 甲\n");
        let report = merge_into(&src, &dst).unwrap();
        assert_eq!(report.copied, vec!["a.md"]);
        assert_eq!(std::fs::read_to_string(dst.join(INDEX)).unwrap(), "- [甲](a.md) — 甲\n");
        let _ = std::fs::remove_dir_all(&root);
    }
}

//! 目录已删的会话在原项目主目录里接着聊（「在原项目里继续」）。
//!
//! worktree 被清理后，会话的工作目录没了。各家 CLI 续接时找会话记录、定工作目录的办法不同，
//! 换到原项目主目录能不能用**原会话 id** 接上，只能逐家实测。声明了 [`ResumeElsewhere`] 的才给
//! 「在原项目里继续」，其余仍只给「在原项目新开会话」。
//!
//! 实测（2026-12-05，本机；临时 git 仓库 + 它的 worktree 里起会话让它记住暗号 → 删 worktree →
//! 在主目录续接 → 问暗号）：
//!
//! | agent | 版本 | 结果 | 做法 |
//! |---|---|---|---|
//! | claude | 2.1.337 | 续上，暗号对 | 正文按工作目录分目录存；不复制时 `--resume` 也能全局找到，但新内容写回旧目录那份，Meowo 按新目录找不到。先把正文复制到新目录对应的位置，CLI 就续写这份副本（原件字节不变） |
//! | codex | 0.173.0 | 续上，暗号对 | rollout 全局按日期存，不用复制。终端界面不带参数时弹「用会话目录还是当前目录」，`-C <新目录>` 直接定下；app-server 的 `thread/resume` 带 `cwd` 同样生效 |
//! | kimi | 2.9.0 | 不支持 | 能续上对话，但工作目录固定取会话自己记的旧目录（`-r`、ACP `session/load` 都一样），命令全部报目录不存在。改目录要改写它的会话记录 |
//! | antigravity | 1.5.24 | 不支持 | 同 kimi：工作区随对话存，命令在已删目录里跑失败 |
//! | opencode | 1.19.5 | 不支持 | 续接时切回会话记的目录，直接报服务端错误 |

use std::path::Path;

/// 把会话记录复制到新目录对应的位置：`(会话 id, 新目录)`。
pub type CopyRecord = fn(&str, &str) -> Result<(), String>;

/// 该 agent 的会话能在别的目录（原项目主目录）用原会话 id 续接。字段都是「续接前宿主要做什么」。
#[derive(Debug, Clone, Copy)]
pub struct ResumeElsewhere {
    /// 恢复 argv 里放在 resume 子命令**之前**、后跟工作目录的参数（codex `-C`）。`None` = 进程的
    /// 工作目录就是会话目录（claude）。
    pub cwd_flag: Option<&'static str>,
    /// 续接前把会话记录复制到新目录对应的位置：`(会话 id, 新目录)`。只复制、不改不删原件；
    /// 目标已存在的文件不覆盖（那是上一次复制过去、之后又续写过的那份）。`None` = 记录不按目录存，不用复制。
    pub copy_record: Option<CopyRecord>,
}

/// 把 `source` 文件（及与它同名的侧车目录，如果有）复制进 `target_dir`。目标里已有的文件一律不覆盖。
/// 给按工作目录分目录存记录的 agent 用：正文 `<目录>/<id>.jsonl`，子任务在旁边的 `<目录>/<id>/`。
pub fn copy_record_into(source: &Path, target_dir: &Path) -> Result<(), String> {
    let name = source.file_name().ok_or("relocate/record_path")?;
    std::fs::create_dir_all(target_dir).map_err(|e| e.to_string())?;
    let target = target_dir.join(name);
    if !same_file(source, &target) && !target.exists() {
        std::fs::copy(source, &target).map_err(|e| e.to_string())?;
    }
    if let (Some(stem), Some(parent)) = (source.file_stem(), source.parent()) {
        let beside = parent.join(stem);
        if beside.is_dir() {
            copy_dir_new_only(&beside, &target_dir.join(stem))?;
        }
    }
    Ok(())
}

fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(x), Ok(y)) if x == y)
}

fn copy_dir_new_only(from: &Path, to: &Path) -> Result<(), String> {
    if same_file(from, to) {
        return Ok(());
    }
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    for entry in std::fs::read_dir(from).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let dest = to.join(entry.file_name());
        if path.is_dir() {
            copy_dir_new_only(&path, &dest)?;
        } else if !dest.exists() {
            std::fs::copy(&path, &dest).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("meowo-relocate-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn copies_record_and_sidecar_leaving_original_untouched() {
        let root = scratch("copy");
        let old = root.join("old-proj");
        std::fs::create_dir_all(old.join("s1").join("subagents")).unwrap();
        std::fs::write(old.join("s1.jsonl"), "line1\n").unwrap();
        std::fs::write(old.join("s1").join("subagents").join("a.jsonl"), "sub\n").unwrap();
        let before = std::fs::metadata(old.join("s1.jsonl")).unwrap().modified().unwrap();

        let new = root.join("new-proj");
        copy_record_into(&old.join("s1.jsonl"), &new).unwrap();

        assert_eq!(std::fs::read_to_string(new.join("s1.jsonl")).unwrap(), "line1\n");
        assert_eq!(std::fs::read_to_string(new.join("s1").join("subagents").join("a.jsonl")).unwrap(), "sub\n");
        // 原件还在、内容和修改时间都没变。
        assert_eq!(std::fs::read_to_string(old.join("s1.jsonl")).unwrap(), "line1\n");
        assert_eq!(std::fs::metadata(old.join("s1.jsonl")).unwrap().modified().unwrap(), before);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn never_overwrites_an_existing_copy() {
        // 上次复制过去、之后又在新目录续写过：再点一次继续不能拿旧原件盖掉新内容。
        let root = scratch("keep");
        let old = root.join("old");
        let new = root.join("new");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(old.join("s1.jsonl"), "old\n").unwrap();
        std::fs::write(new.join("s1.jsonl"), "old\nnewer\n").unwrap();
        copy_record_into(&old.join("s1.jsonl"), &new).unwrap();
        assert_eq!(std::fs::read_to_string(new.join("s1.jsonl")).unwrap(), "old\nnewer\n");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn copying_onto_itself_is_a_no_op() {
        let root = scratch("self");
        std::fs::write(root.join("s1.jsonl"), "x\n").unwrap();
        copy_record_into(&root.join("s1.jsonl"), &root).unwrap();
        assert_eq!(std::fs::read_to_string(root.join("s1.jsonl")).unwrap(), "x\n");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 能力表与实测一致：只有 claude、codex 声明；codex 靠 `-C`、claude 靠复制。
    #[test]
    fn declared_only_where_measured() {
        let of = |id: &str| crate::registry::by_id(id).and_then(|p| p.resume_elsewhere());
        let claude = of("claude").expect("claude 实测可续");
        assert!(claude.copy_record.is_some() && claude.cwd_flag.is_none());
        let codex = of("codex").expect("codex 实测可续");
        assert_eq!(codex.cwd_flag, Some("-C"));
        assert!(codex.copy_record.is_none());
        for id in ["kimi", "antigravity", "opencode"] {
            assert!(of(id).is_none(), "{id} 实测续不上，不能声明");
        }
    }
}

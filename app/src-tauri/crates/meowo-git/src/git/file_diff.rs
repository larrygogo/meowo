//! 已暂存比较 HEAD 与索引，未暂存比较索引与工作区。旧调用方不传 staged，仍看全部改动。
use super::{
    git_read_stdout, is_commit_sha, truncate_utf8, work_tree_root, GitFileDiffDto, MAX_DIFF_BYTES,
};
use std::io::Read;
use std::path::Path;

pub async fn git_file_diff(
    cwd: String,
    path: String,
    untracked: bool,
    base: Option<String>,
    staged: Option<bool>,
) -> Result<GitFileDiffDto, String> {
    tauri::async_runtime::spawn_blocking(move || {
        git_file_diff_blocking(&cwd, &path, untracked, base.as_deref(), staged)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 只在内存保留展示窗口。继续排空管道再取退出状态，避免大文件被误判为 Git 失败。
pub(super) fn diff_prefix(dir: &str, args: &[&str]) -> Result<(String, bool), String> {
    let mut bytes = Vec::new();
    git_read_stdout(dir, args, "git/diff_failed", |pipe| {
        (&mut *pipe)
            .take((MAX_DIFF_BYTES + 1) as u64)
            .read_to_end(&mut bytes)?;
        std::io::copy(pipe, &mut std::io::sink())?;
        Ok(())
    })?;
    let truncated = bytes.len() > MAX_DIFF_BYTES;
    bytes.truncate(MAX_DIFF_BYTES);
    let (text, clipped) = truncate_utf8(crate::fsutil::decode_text_bytes(&bytes), MAX_DIFF_BYTES);
    Ok((text, truncated || clipped))
}

pub(super) fn git_file_diff_blocking(
    cwd: &str,
    path: &str,
    untracked: bool,
    base: Option<&str>,
    staged: Option<bool>,
) -> Result<GitFileDiffDto, String> {
    let dir = cwd.trim();
    if dir.is_empty() || !Path::new(dir).is_dir() {
        return Err("目录不存在".into());
    }
    if let Some(base) = base {
        if !is_commit_sha(base) {
            return Err("git/bad_base".into());
        }
    } else if untracked {
        return untracked_file_diff(dir, path);
    }
    // 改动清单里的路径都相对仓库根（porcelain / name-status 的口径），而 `-- path` 默认按 cwd
    // 解析：cwd 是仓库子目录时 diff 是空的（做空复现）。`:(top)` 让它从仓库根算。
    // literal：`app/[id]/page.tsx` 这类文件名里的 `[ ] * ?` 不当通配符（Next.js 动态路由，做空复现
    // 一次拉回三个文件的 diff）。
    let spec = format!(":(top,literal){path}");
    let mut args = vec![
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--no-relative",
    ];
    match (base, staged) {
        (Some(base), _) => args.extend([base, "HEAD"]),
        // 不显式传 HEAD，才能在还没有首个 commit 时查看暂存的文件。
        (None, Some(true)) => args.push("--cached"),
        (None, Some(false)) => {}
        (None, None) => args.push("HEAD"),
    }
    args.extend(["--", &spec]);
    let (diff, truncated) = diff_prefix(dir, &args)?;
    if diff_is_binary(&diff) {
        return Ok(binary(path, "M"));
    }
    Ok(GitFileDiffDto {
        path: path.to_string(),
        status: "M".into(),
        diff,
        truncated,
    })
}

fn binary(path: &str, status: &str) -> GitFileDiffDto {
    GitFileDiffDto {
        path: path.to_string(),
        status: status.into(),
        diff: "(binary file)\n".into(),
        truncated: false,
    }
}

/// `git diff` 对二进制文件只吐一行 `Binary files a/… and b/… differ`(新增/删除侧
/// 是 `/dev/null`),没有 `@@` hunk。命中即视为二进制,归一到 `(binary file)` 占位。
pub(super) fn diff_is_binary(diff: &str) -> bool {
    diff.lines()
        .any(|line| line.starts_with("Binary files ") && line.ends_with(" differ"))
}

pub(super) fn untracked_file_diff(dir: &str, path: &str) -> Result<GitFileDiffDto, String> {
    // 清单路径相对仓库根。子目录会话也要按这个根做真实路径校验。
    let full = crate::fsutil::resolve_inside(&work_tree_root(dir), path)?;
    let mut bytes = Vec::new();
    let Some(mut truncated) =
        crate::fsutil::read_text_prefix(&full, MAX_DIFF_BYTES, false, &mut bytes)
            .map_err(|e| format!("无法读取文件：{e}"))?
    else {
        return Ok(binary(path, "U"));
    };
    let text = crate::fsutil::decode_text_bytes(&bytes);
    let mut diff = format!("--- /dev/null\n+++ b/{path}\n");
    for line in text.lines() {
        diff.push('+');
        diff.push_str(line);
        diff.push('\n');
        if diff.len() > MAX_DIFF_BYTES {
            (diff, truncated) = truncate_utf8(diff, MAX_DIFF_BYTES);
            break;
        }
    }
    Ok(GitFileDiffDto {
        path: path.to_string(),
        status: "U".into(),
        diff,
        truncated,
    })
}

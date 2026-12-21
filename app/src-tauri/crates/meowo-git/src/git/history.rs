//! 浏览当前分支与单文件历史。翻页钉住首次查询的提交，仓库继续提交时不会出现重复项。
use super::{
    file_diff, git_output, git_read_stdout, is_commit_sha, parse_name_status_z, parse_numstat_z,
    unsafe_rel_path,
};
use meowo_protocol::ipc::{
    GitBlameLineDto, GitBlamePageDto, GitChangedFileDto, GitFileDiffDto, GitHistoryEntryDto,
};
use std::io::Read;

fn check_oid(oid: &str) -> Result<(), String> {
    if matches!(oid.len(), 40 | 64) && is_commit_sha(oid) {
        Ok(())
    } else {
        Err("git/history_failed".into())
    }
}

fn check_path(path: &str) -> Result<(), String> {
    if unsafe_rel_path(path) || path.ends_with('/') {
        Err("git/not_in_changes".into())
    } else {
        Ok(())
    }
}

// 提交标题、单行源码和文件数都可能很大。超过上限明确报错，不回半条记录。
fn read(dir: &str, args: &[&str]) -> Result<Vec<u8>, String> {
    const LIMIT: usize = 8 * 1024 * 1024;
    let mut data = Vec::new();
    git_read_stdout(dir, args, "git/history_failed", |pipe| {
        (&mut *pipe)
            .take((LIMIT + 1) as u64)
            .read_to_end(&mut data)?;
        std::io::copy(pipe, &mut std::io::sink())?;
        Ok(())
    })?;
    if data.len() > LIMIT {
        return Err("git/history_large".into());
    }
    Ok(data)
}

pub(super) fn page(
    dir: &str,
    anchor: Option<&str>,
    offset: u32,
    path: Option<&str>,
) -> Result<Vec<GitHistoryEntryDto>, String> {
    if let Some(oid) = anchor {
        check_oid(oid)?;
    } else {
        let head = git_output(dir, &["rev-parse", "--verify", "--quiet", "HEAD"])
            .map_err(|e| format!("git/failed: {e}"))?;
        if head.status.code() == Some(1) {
            return Ok(Vec::new());
        }
        if !head.status.success() {
            return Err("git/history_failed".into());
        }
    }
    let skip = format!("--skip={offset}");
    let mut args = vec![
        "log",
        "--no-show-signature",
        "--no-color",
        "--no-notes",
        "--max-count=41",
        &skip,
        "-z",
        "--format=%H%x00%aI%x00%an%x00%s",
    ];
    let literal;
    if let Some(path) = path {
        check_path(path)?;
        literal = format!(":(literal){path}");
        args.extend(["--follow", anchor.unwrap_or("HEAD"), "--", &literal]);
    } else {
        args.extend([anchor.unwrap_or("HEAD"), "--"]);
    }
    let bytes = read(dir, &args)?;
    let mut fields = bytes.split(|b| *b == 0);
    let mut entries = Vec::new();
    while let Some(id) = fields.next().filter(|id| !id.is_empty()) {
        let oid = super::stdout_text(id);
        check_oid(&oid)?;
        let mut next = || {
            fields
                .next()
                .map(super::stdout_text)
                .ok_or("git/history_failed")
        };
        entries.push(GitHistoryEntryDto {
            oid,
            date: next()?,
            author: next()?,
            subject: next()?,
        });
    }
    Ok(entries)
}

pub(super) fn files(dir: &str, oid: &str) -> Result<Vec<GitChangedFileDto>, String> {
    check_oid(oid)?;
    // 初始提交相对空树，合并提交相对第一父提交。文件清单与单文件差异用同一口径。
    let show = |mode| {
        read(
            dir,
            &[
                "show",
                "--format=",
                "--no-show-signature",
                "--root",
                "--diff-merges=first-parent",
                "--no-renames",
                "--no-ext-diff",
                "--no-textconv",
                "--no-relative",
                "-z",
                mode,
                oid,
                "--",
            ],
        )
    };
    let mut files = parse_name_status_z(&show("--name-status")?);
    if let Ok(stats) = show("--numstat") {
        let counts = parse_numstat_z(&stats);
        for file in &mut files {
            if let Some(&(added, deleted)) = counts.get(&file.path) {
                file.additions = Some(added);
                file.deletions = Some(deleted);
            }
        }
    }
    Ok(files)
}

pub(super) fn diff(dir: &str, oid: &str, path: &str) -> Result<GitFileDiffDto, String> {
    check_oid(oid)?;
    check_path(path)?;
    let spec = format!(":(top,literal){path}");
    let (mut diff, truncated) = file_diff::diff_prefix(
        dir,
        &[
            "show",
            "--format=",
            "--no-show-signature",
            "--root",
            "--diff-merges=first-parent",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "--no-relative",
            "--no-color",
            oid,
            "--",
            &spec,
        ],
    )?;
    if file_diff::diff_is_binary(&diff) {
        diff = "(binary file)\n".into();
    }
    Ok(GitFileDiffDto {
        path: path.into(),
        status: "M".into(),
        diff,
        truncated,
    })
}

pub(super) fn blame(
    dir: &str,
    path: &str,
    anchor: Option<&str>,
    offset: u32,
) -> Result<GitBlamePageDto, String> {
    check_path(path)?;
    let revision = match anchor {
        Some(oid) => oid.to_owned(),
        None => super::stdout_text(&read(dir, &["rev-parse", "--verify", "HEAD^{commit}"])?)
            .trim()
            .to_owned(),
    };
    check_oid(&revision)?;
    let range = format!("{},+201", u64::from(offset) + 1);
    let bytes = read(
        dir,
        &[
            "blame",
            "--line-porcelain",
            "--no-textconv",
            "-L",
            &range,
            &revision,
            "--",
            path,
        ],
    )?;
    let mut lines = Vec::new();
    let mut oid = String::new();
    let mut author = String::new();
    for line in bytes.split(|b| *b == b'\n') {
        if let Some(code) = line.strip_prefix(b"\t") {
            if code.contains(&0) {
                return Err("files/not_editable".into());
            }
            lines.push(GitBlameLineDto {
                oid: std::mem::take(&mut oid),
                author: std::mem::take(&mut author),
                text: super::stdout_text(code).trim_end_matches('\r').into(),
            });
        } else if let Some(name) = line.strip_prefix(b"author ") {
            author = super::stdout_text(name);
        } else if oid.is_empty() && !line.is_empty() {
            oid = super::stdout_text(line.split(|b| *b == b' ').next().unwrap_or_default());
            check_oid(&oid)?;
        }
    }
    Ok(GitBlamePageDto { revision, lines })
}

pub async fn git_history(
    cwd: String,
    anchor: Option<String>,
    offset: u32,
    path: Option<String>,
) -> Result<Vec<GitHistoryEntryDto>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        page(&cwd, anchor.as_deref(), offset, path.as_deref())
    })
    .await
    .map_err(|e| e.to_string())?
}
pub async fn git_history_files(cwd: String, oid: String) -> Result<Vec<GitChangedFileDto>, String> {
    tauri::async_runtime::spawn_blocking(move || files(&cwd, &oid))
        .await
        .map_err(|e| e.to_string())?
}
pub async fn git_history_diff(
    cwd: String,
    oid: String,
    path: String,
) -> Result<GitFileDiffDto, String> {
    tauri::async_runtime::spawn_blocking(move || diff(&cwd, &oid, &path))
        .await
        .map_err(|e| e.to_string())?
}
pub async fn git_blame(
    cwd: String,
    path: String,
    anchor: Option<String>,
    offset: u32,
) -> Result<GitBlamePageDto, String> {
    tauri::async_runtime::spawn_blocking(move || blame(&cwd, &path, anchor.as_deref(), offset))
        .await
        .map_err(|e| e.to_string())?
}

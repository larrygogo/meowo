//! 分支操作由桌面确认后执行。切换和拉取都不自动暂存、清理或覆盖本地文件。
use super::{classify_git_failure, git_output, stdout_text};
use crate::forge;
use meowo_protocol::ipc::GitBranchDto;

fn run(dir: &str, args: &[&str]) -> Result<String, String> {
    let output = git_output(dir, args).map_err(|e| format!("git/failed: {e}"))?;
    if !output.status.success() {
        return Err(classify_git_failure(&output));
    }
    Ok(stdout_text(&output.stdout)
        .trim_end_matches(['\n', '\r'])
        .to_owned())
}

pub(super) fn list(dir: &str) -> Result<Vec<GitBranchDto>, String> {
    let refs = run(
        dir,
        &[
            "for-each-ref",
            "--sort=refname",
            "--format=%(refname)%00%(HEAD)%00%(upstream:short)%00%(worktreepath)%00%(symref)",
            "refs/heads",
            "refs/remotes",
        ],
    )?;
    let mut entries = Vec::new();
    for line in refs.lines() {
        let mut fields = line.split('\0');
        let Some(reference) = fields.next() else {
            continue;
        };
        let current = fields.next() == Some("*");
        let upstream = fields.next().unwrap_or_default().to_owned();
        let occupied = fields.next().is_some_and(|s| !s.is_empty()) && !current;
        if fields.next().is_none_or(|s| !s.is_empty()) {
            continue;
        }
        let (name, remote) = if let Some(name) = reference.strip_prefix("refs/heads/") {
            (name, false)
        } else if let Some(name) = reference.strip_prefix("refs/remotes/") {
            (name, true)
        } else {
            continue;
        };
        entries.push(GitBranchDto {
            name: name.into(),
            current,
            upstream,
            remote,
            occupied,
        });
    }
    Ok(entries)
}

fn require_clean(dir: &str) -> Result<(), String> {
    // 只问有没有改动。工作区再大也不需要把所有未跟踪路径拼成一个字符串。
    let mut dirty = false;
    super::git_read_stdout(
        dir,
        &[
            "status",
            "--porcelain",
            "-z",
            "--untracked-files=normal",
            "--ignore-submodules=none",
        ],
        "git/branch_changed",
        |pipe| {
            dirty = std::io::copy(pipe, &mut std::io::sink())? > 0;
            Ok(())
        },
    )?;
    if dirty {
        return Err("git/branch_dirty".into());
    }
    Ok(())
}

fn pull(dir: &str, branch: &str) -> Result<(), String> {
    let branch_ref = format!("refs/heads/{branch}");
    let read_plan = || {
        run(
            dir,
            &[
                "for-each-ref",
                "--count=1",
                "--format=%(upstream:remotename)%00%(upstream:remoteref)%00%(upstream)",
                &branch_ref,
            ],
        )
    };
    let plan = read_plan()?;
    let (remote, rest) = plan.split_once('\0').ok_or("git/no_upstream")?;
    let (source, upstream) = rest.split_once('\0').ok_or("git/no_upstream")?;
    if remote.is_empty() || !source.starts_with("refs/heads/") || !upstream.starts_with("refs/") {
        return Err("git/no_upstream".into());
    }
    // 拉取使用跟踪分支，可能与推送到的 fork 不同。抓取期间有人切了分支或改了文件就停下。
    let before = run(dir, &["rev-parse", "--verify", "HEAD"])?;
    let fetched = forge::git_step(
        dir,
        &[
            "fetch",
            "--no-write-fetch-head",
            "--no-prune",
            "--no-tags",
            "--no-recurse-submodules",
            "--",
            remote,
            source,
        ],
        &[],
        forge::PUSH_TIMEOUT,
    )?;
    if !fetched.ok() {
        return Err(forge::classify_pull_failure(&fetched));
    }
    // 只读取计划中的上游引用。FETCH_HEAD 在其他窗口抓取任何分支时都会变化。
    let tip = run(
        dir,
        &["rev-parse", "--verify", &format!("{upstream}^{{commit}}")],
    )?;
    if run(dir, &["symbolic-ref", "-q", "HEAD"])? != branch_ref
        || read_plan()? != plan
        || run(dir, &["rev-parse", "--verify", "HEAD"])? != before
    {
        return Err("git/branch_changed".into());
    }
    require_clean(dir)?;
    let out = forge::git_step(
        dir,
        &[
            "merge",
            "--ff-only",
            "--no-autostash",
            "--no-overwrite-ignore",
            &tip,
        ],
        &[],
        forge::PUSH_TIMEOUT,
    )?;
    if !out.ok() {
        if out.both().to_lowercase().contains("fast-forward") {
            return Err("git/not_fast_forward".into());
        }
        return Err(forge::classify_pull_failure(&out));
    }
    Ok(())
}

pub(super) fn apply(dir: &str, action: &str, branch: &str, name: &str) -> Result<(), String> {
    if branch.starts_with('-') {
        return Err("git/branch_invalid".into());
    }
    let branches = list(dir)?;
    let target = branches
        .iter()
        .find(|b| b.name == branch && b.remote == (action == "track"))
        .ok_or("git/branch_changed")?;
    if target.occupied && action != "create" {
        return Err("git/branch_occupied".into());
    }
    if matches!(action, "rename" | "create" | "track")
        && (name.starts_with('-')
            || name == "HEAD"
            || name.is_empty()
            || run(dir, &["check-ref-format", "--branch", name]).as_deref() != Ok(name))
    {
        return Err("git/branch_invalid".into());
    }
    match action {
        "create" => {
            run(
                dir,
                &[
                    "branch",
                    "--no-track",
                    "--",
                    name,
                    &format!("refs/heads/{branch}"),
                ],
            )?;
        }
        "rename" => {
            run(dir, &["branch", "-m", "--", branch, name])?;
        }
        "delete" if !target.current => {
            // -d 也可能只检查上游，额外要求改动已合入当前分支。
            if run(
                dir,
                &[
                    "merge-base",
                    "--is-ancestor",
                    &format!("refs/heads/{branch}"),
                    "HEAD",
                ],
            )
            .is_err()
            {
                return Err("git/branch_unmerged".into());
            }
            run(dir, &["branch", "-d", "--", branch])?;
        }
        "switch" | "track" => {
            require_clean(dir)?;
            if action == "track" {
                run(
                    dir,
                    &[
                        "switch",
                        "--no-overwrite-ignore",
                        "-c",
                        name,
                        "--track",
                        "--",
                        &format!("refs/remotes/{branch}"),
                    ],
                )?;
            } else {
                run(
                    dir,
                    &[
                        "switch",
                        "--no-overwrite-ignore",
                        "--no-guess",
                        "--",
                        branch,
                    ],
                )?;
            }
        }
        "pull" if target.current => {
            require_clean(dir)?;
            pull(dir, branch)?;
        }
        _ => return Err("git/branch_changed".into()),
    }
    Ok(())
}

pub async fn git_branches(cwd: String) -> Result<Vec<GitBranchDto>, String> {
    tauri::async_runtime::spawn_blocking(move || list(&cwd))
        .await
        .map_err(|e| e.to_string())?
}

pub async fn git_branch_action(
    cwd: String,
    action: String,
    branch: String,
    name: String,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let result = apply(&cwd, &action, &branch, &name);
        super::invalidate_caches();
        forge::invalidate_after_write(&cwd);
        result
    })
    .await
    .map_err(|e| e.to_string())?
}

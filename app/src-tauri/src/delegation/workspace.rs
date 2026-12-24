//! 给执行者单独建 worktree。放在主检出旁边，合并后由 worktree 自动清理收走。

use super::dispatch::Worktree;
use meowo_git::git;
use std::path::{Path, PathBuf};

const FAILED: &str = "delegation/worktree_failed";

pub(super) struct Made {
    /// 执行者的工作目录。主会话在子目录里时，这里也是对应的子目录。
    pub(super) cwd: String,
    repo: String,
    path: String,
    branch: String,
}

/// worktree 当前所在的分支，报给主会话好合并。
pub(super) fn branch(cwd: &str) -> Option<String> {
    let out = git::git_output(cwd, &["branch", "--show-current"]).ok()?;
    let name = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!name.is_empty()).then_some(name)
}

/// 几个会话同时新建时，查重和创建不能交错，否则会撤掉别人刚建的。
static CREATING: std::sync::Mutex<()> = std::sync::Mutex::new(());

impl Made {
    /// 刚建好、还没人用过，登记不成就撤掉。
    pub(super) fn discard(&self) {
        // 目录里检出的是这个分支才算自己建的。同名目录可能是别人抢先建的。
        if branch(&self.path).as_deref() == Some(self.branch.as_str()) {
            let _ = git::git_output(&self.repo, &["worktree", "remove", "--force", &self.path]);
        }
        // 不用 -D：分支上要是已经有了提交，就留着。
        let _ = git::git_output(&self.repo, &["branch", "-d", &self.branch]);
    }
}

/// 短名会成为目录名和分支名，只留下两边都安全的字符。
fn slug(name: Option<&str>) -> Result<String, String> {
    let text: String = name
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect();
    let words: Vec<_> = text.split('-').filter(|w| !w.is_empty()).collect();
    let mut short = words.join("-");
    short.truncate(40);
    let short = short.trim_end_matches('-');
    // 分支叫 head 会让仓库的 HEAD 有歧义。
    if !short.is_empty() && short != "head" {
        return Ok(short.into());
    }
    let id = getrandom::u32().map_err(|_| FAILED)?;
    Ok(format!("worker-{id:08x}"))
}

/// 在哪个仓库里建。工作区挂了多个仓库时必须写明，不替模型挑。
fn repository(cwd: &str, wanted: Option<&str>) -> Result<String, String> {
    let unclear = |known: &[String]| {
        format!("delegation/worktree_repo 请用 repo 写明在哪个仓库建：{}", known.join("，"))
    };
    if let Some(wanted) = wanted {
        // 只认这个会话本来就能用的仓库，不能借这个参数在别处写东西。
        let known = git::related_roots(cwd);
        let root = git::repo_root(wanted).or_else(|| git::repo_root(&Path::new(cwd).join(wanted).to_string_lossy()));
        if let Some(root) = root.filter(|root| known.iter().any(|r| git::same_path(r, root))) {
            return Ok(root);
        }
        // 模型常只写仓库名。
        let named = |r: &&String| Path::new(r).file_name().is_some_and(|n| n.eq_ignore_ascii_case(wanted));
        return match known.iter().filter(named).collect::<Vec<_>>().as_slice() {
            [only] => Ok((*only).clone()),
            _ if known.is_empty() => Err("delegation/worktree_repo".into()),
            _ => Err(unclear(&known)),
        };
    }
    if let Some(root) = git::repo_root(cwd) {
        return Ok(root);
    }
    let mut known = git::workspace_repo_roots(cwd);
    if known.is_empty() {
        known = git::related_roots(cwd);
    }
    match known.as_slice() {
        [only] => Ok(only.clone()),
        [] => Err("delegation/worktree_repo".into()),
        many => Err(unclear(many)),
    }
}

/// 登记过的 worktree 的某一项。`worktree ` 是目录，第一个是主检出，被移走的也在内。
/// `branch refs/heads/` 是检出的分支，还没有提交的也在内。
fn listed(repo: &str, field: &str) -> Vec<String> {
    lines(repo, &["worktree", "list", "--porcelain"])
        .iter()
        .filter_map(|l| l.strip_prefix(field))
        .map(String::from)
        .collect()
}

fn lines(repo: &str, args: &[&str]) -> Vec<String> {
    git::git_output(repo, args)
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().map(String::from).collect())
        .unwrap_or_default()
}

/// 已有 JIRA-1 时，不分大小写的文件系统上 jira-1 就是同一个分支。已有 fix/abc 时也建不了 fix。
fn branch_taken(branches: &[String], wanted: &str) -> bool {
    branches.iter().map(|b| b.to_lowercase()).any(|b| b == wanted || b.starts_with(&format!("{wanted}/")))
}

fn failure(output: &std::process::Output) -> String {
    let why = String::from_utf8_lossy(&output.stderr);
    let why = why.lines().last().map(str::trim).filter(|l| !l.is_empty());
    format!("{FAILED} {}", why.unwrap_or("git worktree add 没有成功，请检查仓库的 post-checkout 钩子"))
}

pub(super) fn create(cwd: &str, wanted: &Worktree) -> Result<Made, String> {
    let repo = repository(cwd, wanted.repo.as_deref())?;
    let known = listed(&repo, "worktree ");
    let main = known.first().map(PathBuf::from).ok_or(FAILED)?;
    let (home, project) = (
        main.parent().ok_or(FAILED)?,
        main.file_name().ok_or(FAILED)?.to_string_lossy().into_owned(),
    );
    let base = slug(wanted.name.as_deref())?;
    let _creating = CREATING.lock().map_err(|_| FAILED)?;
    let mut branches = lines(&repo, &["for-each-ref", "--format=%(refname:lstrip=2)", "refs/heads"]);
    branches.extend(listed(&repo, "branch refs/heads/"));
    for n in 1..=20 {
        let branch = if n == 1 { base.clone() } else { format!("{base}-{n}") };
        let path = home.join(format!("{project}-{branch}"));
        let text = path.to_string_lossy().into_owned();
        if branch_taken(&branches, &branch) || path.exists() || known.iter().any(|w| git::same_path(w, &text)) {
            continue;
        }
        let path = text;
        // 先单独建分支。建成了才知道它是自己的，后面失败时才能撤。
        let own = git::git_output(&repo, &["branch", "--no-track", &branch, "HEAD"]).map_err(|_| FAILED)?;
        if !own.status.success() {
            return Err(failure(&own));
        }
        let added = git::git_output(&repo, &["worktree", "add", "-q", &path, &branch]);
        if !added.as_ref().is_ok_and(|o| o.status.success()) {
            // 仓库的 post-checkout 钩子失败时，目录已经建好了，要一起撤掉。
            Made { cwd: path.clone(), repo, path, branch }.discard();
            return Err(added.map_or_else(|_| FAILED.into(), |o| failure(&o)));
        }
        // 主会话在仓库的子目录里时，执行者也从同一个子目录开始。
        let inner = Path::new(cwd)
            .strip_prefix(&repo)
            .ok()
            .map(|sub| Path::new(&path).join(sub))
            .filter(|dir| dir.is_dir());
        let cwd = inner.map_or_else(|| path.clone(), |dir| dir.to_string_lossy().into_owned());
        return Ok(Made { cwd, repo, path, branch });
    }
    Err(FAILED.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(dir: &Path) -> String {
        let root = dir.join("shop");
        std::fs::create_dir_all(root.join("app")).unwrap();
        std::fs::write(root.join("app/a.txt"), "a").unwrap();
        let root = root.to_string_lossy().into_owned();
        for args in [
            &["init", "-q"][..],
            &["add", "."],
            &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "a"],
        ] {
            assert!(git::git_output(&root, args).unwrap().status.success());
        }
        root
    }

    fn ask(name: &str) -> Worktree {
        Worktree { name: Some(name.into()), repo: None }
    }

    #[test]
    fn delegation_worktree_sits_beside_the_repo_and_never_reuses_a_name() {
        let dir = tempfile::tempdir().unwrap();
        let root = repo(dir.path());
        let first = create(&root, &ask("Fix Date/格式")).unwrap();
        assert_eq!(first.branch, "fix-date");
        assert!(dir.path().join("shop-fix-date/app/a.txt").is_file());
        let second = create(&root, &ask("fix-date")).unwrap();
        assert_eq!(second.branch, "fix-date-2");
        assert_ne!(first.cwd, second.cwd);
        // 从 worktree 里再建，仍放在主检出旁边，不会越套越深。
        let nested = create(&first.cwd, &ask("next")).unwrap();
        assert!(dir.path().join("shop-next").is_dir());
        nested.discard();
        assert!(!dir.path().join("shop-next").exists());
        assert!(create(&root, &ask("next")).is_ok_and(|m| m.branch == "next"));
    }

    #[test]
    fn delegation_worktree_failure_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let root = repo(dir.path());
        assert!(git::git_output(&root, &["branch", "fix/abc"]).unwrap().status.success());
        let made = create(&root, &ask("fix")).unwrap();
        assert_eq!(made.branch, "fix-2");
        assert_eq!(branch(&made.cwd).as_deref(), Some("fix-2"));
        std::fs::create_dir_all(Path::new(&root).join(".git/hooks")).unwrap();
        let hook = Path::new(&root).join(".git/hooks/post-checkout");
        std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let error = create(&root, &ask("next")).err().unwrap();
        assert!(error.starts_with(FAILED) && error.len() > FAILED.len() + 1, "{error}");
        assert!(!dir.path().join("shop-next").exists());
        let left = git::git_output(&root, &["branch", "--list", "next"]).unwrap();
        assert!(left.stdout.is_empty());
    }

    #[test]
    fn delegation_worktree_never_removes_what_the_user_made() {
        let dir = tempfile::tempdir().unwrap();
        let root = repo(dir.path());
        let run = |args: &[&str]| {
            let out = git::git_output(&root, args).unwrap();
            assert!(out.status.success(), "{args:?} {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        // 用户的分支带大写，上面有没合并的提交。
        run(&["checkout", "-q", "-b", "JIRA-123"]);
        run(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "b"]);
        let tip = run(&["rev-parse", "HEAD"]);
        run(&["checkout", "-q", "-"]);
        assert_eq!(create(&root, &ask("jira-123")).unwrap().branch, "jira-123-2");
        assert_eq!(run(&["rev-parse", "JIRA-123"]), tip);
        // 用户把 worktree 目录移走了，登记还在，要留着。
        let gone = create(&root, &ask("gone")).unwrap();
        let moved = dir.path().join("moved");
        std::fs::rename(&gone.path, &moved).unwrap();
        run(&["branch", "-m", "gone", "kept"]);
        assert_eq!(create(&root, &ask("gone")).unwrap().branch, "gone-2");
        assert!(listed(&root, "worktree ").iter().any(|w| git::same_path(w, &gone.path)));
        // 别的 worktree 里还没有提交的分支，不能替用户填上内容。
        let blank = create(&root, &ask("blank")).unwrap();
        assert!(git::git_output(&blank.cwd, &["checkout", "-q", "--orphan", "draft"]).unwrap().status.success());
        assert_eq!(create(&root, &ask("draft")).unwrap().branch, "draft-2");
        assert!(run(&["for-each-ref", "refs/heads/draft"]).is_empty());
        // 别人抢先在同一位置建了目录，撤销自己那份时不能动它。
        let other = create(&root, &ask("other")).unwrap();
        run(&["branch", "mine"]);
        Made { cwd: other.cwd.clone(), repo: root.clone(), path: other.path.clone(), branch: "mine".into() }.discard();
        assert!(Path::new(&other.path).is_dir());
        assert_eq!(branch(&other.path).as_deref(), Some("other"));
        assert!(run(&["branch", "--list", "mine"]).is_empty());
    }

    #[test]
    fn delegation_worktree_accepts_a_repo_name_and_lists_choices() {
        let dir = tempfile::tempdir().unwrap();
        repo(dir.path());
        let cwd = dir.path().to_string_lossy().into_owned();
        let by_name = Worktree { name: Some("one".into()), repo: Some("shop".into()) };
        assert!(create(&cwd, &by_name).is_ok());
        let wrong = Worktree { name: None, repo: Some("missing".into()) };
        assert!(create(&cwd, &wrong).err().unwrap().contains("shop"));
    }

    #[test]
    fn delegation_worktree_starts_in_the_same_folder_and_rejects_other_repos() {
        let dir = tempfile::tempdir().unwrap();
        let root = repo(dir.path());
        let inner = Path::new(&git::repo_root(&root).unwrap()).join("app").to_string_lossy().into_owned();
        let made = create(&inner, &ask("inner")).unwrap();
        assert!(Path::new(&made.cwd).join("a.txt").is_file(), "{}", made.cwd);
        let other = tempfile::tempdir().unwrap();
        let outside = Worktree { name: None, repo: Some(repo(other.path())) };
        assert!(create(&root, &outside).err().unwrap().starts_with("delegation/worktree_repo"));
        assert!(slug(None).unwrap().starts_with("worker-"));
        assert!(slug(Some("格式")).unwrap().starts_with("worker-"));
        assert!(slug(Some("HEAD")).unwrap().starts_with("worker-"));
    }
}

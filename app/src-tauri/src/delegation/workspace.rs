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
        let _ = git::git_output(&self.repo, &["worktree", "remove", "--force", &self.path]);
        let _ = git::git_output(&self.repo, &["branch", "-D", &self.branch]);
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
    if !short.is_empty() {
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

fn main_checkout(repo: &str) -> Option<PathBuf> {
    let listed = git::git_output(repo, &["worktree", "list", "--porcelain"]).ok()?;
    let text = String::from_utf8_lossy(&listed.stdout).into_owned();
    text.lines().find_map(|l| l.strip_prefix("worktree ")).map(PathBuf::from)
}

pub(super) fn create(cwd: &str, wanted: &Worktree) -> Result<Made, String> {
    let repo = repository(cwd, wanted.repo.as_deref())?;
    let main = main_checkout(&repo).ok_or(FAILED)?;
    let (home, project) = (
        main.parent().ok_or(FAILED)?,
        main.file_name().ok_or(FAILED)?.to_string_lossy().into_owned(),
    );
    let base = slug(wanted.name.as_deref())?;
    let _creating = CREATING.lock().map_err(|_| FAILED)?;
    for n in 1..=20 {
        let branch = if n == 1 { base.clone() } else { format!("{base}-{n}") };
        let path = home.join(format!("{project}-{branch}"));
        // 已有 fix/abc 时也建不了 fix，一并算占用。
        let taken = git::git_output(&repo, &["for-each-ref", "--count=1", &format!("refs/heads/{branch}")])
            .is_ok_and(|o| !o.stdout.is_empty());
        if taken || path.exists() {
            continue;
        }
        let path = path.to_string_lossy().into_owned();
        let made = git::git_output(&repo, &["worktree", "add", "-q", "-b", &branch, &path, "HEAD"])
            .map_err(|_| FAILED)?;
        if !made.status.success() {
            // 仓库的 post-checkout 钩子失败时，目录和分支已经建好了，要一起撤掉。
            Made { cwd: path.clone(), repo, path, branch }.discard();
            let why = String::from_utf8_lossy(&made.stderr);
            let why = why.lines().last().map(str::trim).filter(|l| !l.is_empty());
            return Err(format!("{FAILED} {}", why.unwrap_or("git worktree add 没有成功，请检查仓库的 post-checkout 钩子")));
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
    }
}

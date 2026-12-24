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
    if let Some(wanted) = wanted {
        let root = git::repo_root(wanted).ok_or("delegation/worktree_repo")?;
        // 只认这个会话本来就能用的仓库，不能借这个参数在别处写东西。
        let known = git::related_roots(cwd);
        return known
            .iter()
            .any(|r| git::same_path(r, &root))
            .then_some(root)
            .ok_or_else(|| "delegation/worktree_repo".into());
    }
    if let Some(root) = git::repo_root(cwd) {
        return Ok(root);
    }
    match git::workspace_repo_roots(cwd).as_slice() {
        [only] => Ok(only.clone()),
        [] => Err("delegation/worktree_repo".into()),
        many => Err(format!(
            "delegation/worktree_repo 工作区里有多个仓库，请用 repo 写明在哪个仓库建：{}",
            many.join("，")
        )),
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
    for n in 1..=20 {
        let branch = if n == 1 { base.clone() } else { format!("{base}-{n}") };
        let path = home.join(format!("{project}-{branch}"));
        let taken = git::git_output(&repo, &["show-ref", "--verify", "--quiet", &format!("refs/heads/{branch}")])
            .is_ok_and(|o| o.status.success());
        if taken || path.exists() {
            continue;
        }
        let path = path.to_string_lossy().into_owned();
        let made = git::git_output(&repo, &["worktree", "add", "-q", "-b", &branch, &path, "HEAD"])
            .map_err(|_| FAILED)?;
        if !made.status.success() {
            let why = String::from_utf8_lossy(&made.stderr);
            return Err(format!("{FAILED} {}", why.lines().last().unwrap_or_default().trim()));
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
    fn delegation_worktree_starts_in_the_same_folder_and_rejects_other_repos() {
        let dir = tempfile::tempdir().unwrap();
        let root = repo(dir.path());
        let inner = Path::new(&git::repo_root(&root).unwrap()).join("app").to_string_lossy().into_owned();
        let made = create(&inner, &ask("inner")).unwrap();
        assert!(Path::new(&made.cwd).join("a.txt").is_file(), "{}", made.cwd);
        let other = tempfile::tempdir().unwrap();
        let outside = Worktree { name: None, repo: Some(repo(other.path())) };
        assert_eq!(create(&root, &outside).err().as_deref(), Some("delegation/worktree_repo"));
        assert!(slug(None).unwrap().starts_with("worker-"));
        assert!(slug(Some("格式")).unwrap().starts_with("worker-"));
    }
}

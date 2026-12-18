use super::*;
#[cfg(test)]
use serde_json::json;
use serde_json::Value;

#[derive(Default)]
pub(super) struct Scopes {
    pub workspace: String,
    pub project: String,
}

fn key(path: &Path) -> String {
    let path = path.to_string_lossy();
    if cfg!(windows) {
        path.trim_start_matches(r"\\?\")
            .replace('/', "\\")
            .to_lowercase()
    } else {
        path.into_owned()
    }
}

fn repository(dir: &Path) -> String {
    // Only follow a linked worktree when the common directory points back to it.
    let Some(root) = dir.ancestors().find(|p| p.join(".git").exists()) else {
        return key(dir);
    };
    let marker = root.join(".git");
    let linked = || {
        let file = std::fs::read_to_string(&marker).ok()?;
        let git = root
            .join(file.trim().strip_prefix("gitdir: ")?)
            .canonicalize()
            .ok()?;
        if git.parent()?.file_name()? != "worktrees" {
            return None;
        }
        let common = git.parent()?.parent()?;
        if common.file_name()? != ".git" {
            return None;
        }
        let back = std::fs::read_to_string(git.join("gitdir")).ok()?;
        if Path::new(back.trim()).canonicalize().ok()? != marker.canonicalize().ok()? {
            return None;
        }
        Some(key(common.parent()?))
    };
    // Match the canonical worktree path even through symlinks or Windows short names.
    linked().unwrap_or_else(|| match root.canonicalize() {
        Ok(real) => key(&real),
        Err(_) => key(root),
    })
}

impl Scopes {
    pub(super) fn resolve(cwd: &Path, target: Option<&str>) -> Self {
        let root = crate::workspace::root();
        if !cwd.starts_with(&root) {
            return Self {
                workspace: String::new(),
                project: repository(cwd),
            };
        }
        let Some(manifest) = meowo_protocol::workspace::read_manifest(&root, cwd) else {
            return Self::default();
        };
        Self::mounted(cwd, &manifest.dirs, target)
    }

    fn mounted(cwd: &Path, dirs: &[String], target: Option<&str>) -> Self {
        let selected = match target {
            Some(path) => dirs
                .iter()
                .find(|dir| key(Path::new(dir)) == key(Path::new(path))),
            None if dirs.len() == 1 => dirs.first(),
            _ => None,
        };
        Self {
            workspace: format!("workspace:{}", key(cwd)),
            project: selected
                .map(|dir| repository(Path::new(dir)))
                .unwrap_or_default(),
        }
    }
}

pub(crate) fn agent_save(session: i64, args: &Value) -> Result<Value, String> {
    let cwd = crate::open_store(&crate::db_path())
        .ok()
        .and_then(|store| store.session_cwd(session).ok().flatten())
        .ok_or("memory/session")?;
    let scopes = Scopes::resolve(Path::new(&cwd), args["project"].as_str());
    let db = open().map_err(|_| "memory/open")?;
    let mut checked = args.clone();
    let evidence = args["evidence"]
        .as_str()
        .or_else(|| args["text"].as_str())
        .ok_or("memory/text")?;
    let verified = super::tools::verify_source(session, evidence);
    if !verified {
        checked["review"] = Value::Bool(true);
    }
    persist(&db, &scopes, session, &checked)
}

pub(super) fn persist(
    db: &Connection,
    scopes: &Scopes,
    session: i64,
    args: &Value,
) -> Result<Value, String> {
    let text = args["text"].as_str().ok_or("memory/text")?.trim();
    if text.is_empty()
        || text.chars().count() > 500
        || text.chars().any(char::is_control)
        || sensitive(text)
    {
        return Err("memory/text".into());
    }
    let scope = match args["scope"].as_str() {
        Some("global") => "",
        Some("workspace") if !scopes.workspace.is_empty() => &scopes.workspace,
        Some("project") if !scopes.project.is_empty() => &scopes.project,
        _ => return Err("memory/scope".into()),
    };
    tools::write(db, scope, session, text, args)
}

#[test]
fn isolated_scopes_and_clean_repository() {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("repo");
    let git = |args: &[&str]| {
        let result = std::process::Command::new("git")
            .current_dir(temp.path())
            .args(args)
            .output()
            .unwrap();
        assert!(result.status.success(), "{:?}", result.stderr);
        result.stdout
    };
    git(&["init", "repo"]);
    git(&[
        "-C",
        "repo",
        "-c",
        "user.name=test",
        "-c",
        "user.email=test@example.org",
        "commit",
        "--allow-empty",
        "-m",
        "init",
    ]);
    git(&["-C", "repo", "worktree", "add", "--detach", "../linked"]);
    assert_eq!(repository(&repo), repository(&temp.path().join("linked")));
    let dirs = vec![key(&repo), "second".to_string()];
    let a = Scopes::mounted(Path::new("one"), &dirs, Some(&dirs[0]));
    let b = Scopes::mounted(Path::new("two"), &dirs, Some("outside"));
    let db = Connection::open(temp.path().join("memory.db")).unwrap();
    init(&db).unwrap();
    for scope in ["global", "workspace", "project"] {
        persist(
            &db,
            &a,
            1,
            &json!({"scope":scope,"review":false,"text":scope}),
        )
        .unwrap();
    }
    assert_eq!(
        select(&db, &a.project, &a.workspace, "global project workspace")
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        select(&db, &b.project, &b.workspace, "global project workspace")
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        select(&db, &a.project, &b.workspace, "global project workspace")
            .unwrap()
            .len(),
        2
    );
    let save = json!({"scope":"project","review":false,"text":"project"});
    assert!(persist(&db, &b, 2, &save).is_err());
    let id = select(&db, &a.project, &a.workspace, "project").unwrap()[0].id;
    forget(&db, id).unwrap();
    assert!(persist(&db, &a, 2, &save).is_err());
    assert!(git(&["-C", "repo", "status", "--porcelain", "--ignored"]).is_empty());
    assert!(git(&["-C", "linked", "status", "--porcelain", "--ignored"]).is_empty());
}

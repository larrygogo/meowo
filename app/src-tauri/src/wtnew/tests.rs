use super::*;
use std::path::{Path, PathBuf};
use std::process::Command as StdCommand;

// ═══ 临时仓库 ═══

struct Sandbox {
    root: PathBuf,
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn run(dir: &Path, args: &[&str]) -> String {
    let out = StdCommand::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git 可执行");
    assert!(
        out.status.success(),
        "git {args:?} 失败: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// bare 远端 `remote.git` + 主检出 `app`（已推 main）。
struct Fx {
    sandbox: Sandbox,
    main: PathBuf,
}

impl Fx {
    fn root(&self) -> &Path {
        &self.sandbox.root
    }
}

fn fixture(tag: &str) -> Fx {
    let root = std::env::temp_dir().join(format!(
        "meowo-origin-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let root = dunce::canonicalize(&root).unwrap();
    let sandbox = Sandbox { root: root.clone() };
    let remote = root.join("remote.git");
    let main = root.join("app");
    StdCommand::new("git")
        .args(["init", "-q", "--bare", "-b", "main"])
        .arg(&remote)
        .output()
        .unwrap();
    StdCommand::new("git")
        .args(["init", "-q", "-b", "main"])
        .arg(&main)
        .output()
        .unwrap();
    run(&main, &["config", "user.name", "t"]);
    run(&main, &["config", "user.email", "t@t"]);
    std::fs::write(main.join("a.txt"), "a\n").unwrap();
    run(&main, &["add", "."]);
    run(&main, &["commit", "-qm", "init"]);
    run(
        &main,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    run(&main, &["push", "-q", "-u", "origin", "main"]);
    Fx { sandbox, main }
}

// ═══ #18 originRoot 推算 ═══

#[test]
fn 原项目推算_主检出_linked_worktree_子目录_非_git() {
    let fx = fixture("origin");
    assert_eq!(
        origin::origin_root_of(&fx.main),
        None,
        "主检出自己不算 worktree"
    );
    std::fs::create_dir_all(fx.main.join("apps/web")).unwrap();
    assert_eq!(origin::origin_root_of(&fx.main.join("apps/web")), None);
    let wt = fx.root().join("app-wt");
    run(
        &fx.main,
        &["worktree", "add", "-q", "-b", "w", wt.to_str().unwrap()],
    );
    assert_eq!(origin::origin_root_of(&wt), Some(fx.main.clone()));
    std::fs::create_dir_all(wt.join("deep/er")).unwrap();
    assert_eq!(
        origin::origin_root_of(&wt.join("deep/er")),
        Some(fx.main.clone()),
        "worktree 的子目录"
    );
    // git 写的 commondir 是相对路径（"../.."）。
    let gitdir = fx.main.join(".git/worktrees/app-wt");
    assert_eq!(
        std::fs::read_to_string(gitdir.join("commondir"))
            .unwrap()
            .trim(),
        "../.."
    );
    let plain = fx.root().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    assert_eq!(origin::origin_root_of(&plain), None, "不在 git 里");
}

#[test]
fn 原项目推算_相对_gitdir_绝对_commondir_子模块_bare() {
    let fx = fixture("origin2");
    // 手写一个 worktree：.git 文件里是相对 gitdir（git 2.48+ worktree.useRelativePaths 就这么写），
    // commondir 写成绝对路径。
    let wt = fx.root().join("hand-wt");
    let meta = fx.main.join(".git/worktrees/hand");
    std::fs::create_dir_all(&meta).unwrap();
    std::fs::create_dir_all(&wt).unwrap();
    std::fs::write(wt.join(".git"), "gitdir: ../app/.git/worktrees/hand\n").unwrap();
    std::fs::write(
        meta.join("commondir"),
        format!("{}\n", fx.main.join(".git").display()),
    )
    .unwrap();
    assert_eq!(origin::origin_root_of(&wt), Some(fx.main.clone()));
    // 子模块：.git 文件指向 .git/modules/sub，那里没有 commondir。
    let sub = fx.main.join("sub");
    let modules = fx.main.join(".git/modules/sub");
    std::fs::create_dir_all(&modules).unwrap();
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(sub.join(".git"), "gitdir: ../.git/modules/sub\n").unwrap();
    assert_eq!(origin::origin_root_of(&sub), None, "子模块不是 worktree");
    // bare 仓库的 worktree：公共目录不叫 .git，没有主检出。
    let bare = fx.root().join("remote.git");
    let bare_wt = fx.root().join("bare-wt");
    run(
        &bare,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "bw",
            bare_wt.to_str().unwrap(),
            "main",
        ],
    );
    assert_eq!(origin::origin_root_of(&bare_wt), None);
}

// ═══ 目录已删除的会话推原项目 ═══

#[test]
fn 目录已删_记过的原项目优先_其次按路径形状猜() {
    let fx = fixture("gone");
    let main = fx.main.to_string_lossy().replace('\\', "/");
    // 记过且还在：直接用。
    let gone = fx.root().join("elsewhere/whatever");
    assert_eq!(
        origin::origin_for_missing(Some(&main), gone.to_str().unwrap()),
        Some(main.clone())
    );
    // Meowo 的同级命名 `<仓库名>-<用途>`（用途里带连字符）。主检出叫 app。
    let sibling = fx.root().join("app-fix-login-1112");
    assert_eq!(
        origin::origin_for_missing(None, sibling.to_str().unwrap()),
        Some(main.clone())
    );
    // 记过的原项目也删了：退回按路径猜。
    let dead = fx.root().join("dead-repo").to_string_lossy().into_owned();
    assert_eq!(
        origin::origin_for_missing(Some(&dead), sibling.to_str().unwrap()),
        Some(main.clone())
    );
    // Claude Code 的 `<仓库>/.claude/worktrees/<名字>`，子目录也认。
    let claude_wt = fx.main.join(".claude/worktrees/brave-otter/packages/web");
    assert_eq!(
        origin::origin_for_missing(None, claude_wt.to_str().unwrap()),
        Some(main.clone())
    );
}

#[test]
fn 目录已删_猜不出就返回_none_不把用户带到猜错的地方() {
    let fx = fixture("gone2");
    // 同级有目录但不是仓库。
    std::fs::create_dir_all(fx.root().join("notes")).unwrap();
    let a = fx.root().join("notes-2026");
    assert_eq!(origin::origin_for_missing(None, a.to_str().unwrap()), None);
    // 名字里没有连字符、也不在 .claude/worktrees 下。
    let b = fx.root().join("scratch");
    assert_eq!(origin::origin_for_missing(None, b.to_str().unwrap()), None);
    // .claude/worktrees 的上一级不是仓库。
    let c = fx.root().join("plain/.claude/worktrees/x");
    assert_eq!(origin::origin_for_missing(None, c.to_str().unwrap()), None);
    // 空串。
    assert_eq!(origin::origin_for_missing(Some("  "), ""), None);
}

#[test]
fn 标记完成时趁目录还在记下原项目() {
    let fx = fixture("archive-origin");
    let wt = fx.root().join("app-wt");
    run(
        &fx.main,
        &["worktree", "add", "-q", "-b", "w", wt.to_str().unwrap()],
    );
    let store = meowo_store::Store::open_in_memory().unwrap();
    let project = store.upsert_project_by_root("/p", "p", 1).unwrap();
    let (in_wt, _) = store.start_session(project, "wt", 1).unwrap();
    let (in_main, _) = store.start_session(project, "main", 1).unwrap();
    store
        .set_session_cwd(in_wt, &wt.to_string_lossy(), 2)
        .unwrap();
    store
        .set_session_cwd(in_main, &fx.main.to_string_lossy(), 2)
        .unwrap();
    crate::session_command::apply_archived(&store, in_wt, true, 3).unwrap();
    crate::session_command::apply_archived(&store, in_main, true, 3).unwrap();
    assert_eq!(
        store.session_origin_root(in_wt).unwrap(),
        Some(fx.main.to_string_lossy().replace('\\', "/"))
    );
    assert_eq!(
        store.session_origin_root(in_main).unwrap(),
        None,
        "主检出不是 worktree，不记"
    );
}

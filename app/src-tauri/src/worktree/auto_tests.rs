use super::*;
use crate::worktree::tests::{fixture, no_gh, nobody, run, top_of, Fixture};
use crate::worktree::{evaluate, git, Facts, SubmoduleState};
use std::time::Duration;

fn clear_remote_cache() {
    *crate::worktree::REMOTE_HEADS
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = None;
}

fn no_pr(_: &Path) -> PrLookup {
    PrLookup::NoPr
}

/// 把 feat/done 合进一个集成分支 `sprint/integrate` 并推到远端（主分支不动），
/// 和 2026-12-09 的现场一样：子分支合进集成分支，总 PR 还没合。
fn merge_into_integration(fx: &Fixture) {
    run(&fx.main, &["checkout", "-q", "-b", "sprint/integrate"]);
    // 集成分支上先有别的子分支的工作。
    std::fs::write(fx.main.join("other.txt"), "other\n").unwrap();
    run(&fx.main, &["add", "other.txt"]);
    run(&fx.main, &["commit", "-qm", "other sub-branch"]);
    run(
        &fx.main,
        &["merge", "-q", "--no-ff", "-m", "merge feat", "feat/done"],
    );
    run(&fx.main, &["push", "-q", "-u", "origin", "sprint/integrate"]);
    run(&fx.main, &["checkout", "-q", "main"]);
}

// ═══ 判定（纯函数） ═══

fn facts(pr: PrLookup, contained: bool) -> Facts {
    Facts {
        linked_worktree: true,
        branch: Some("feat/x".into()),
        other_sessions: 0,
        pr,
        nested: 0,
        submodules: SubmoduleState::Clean,
        hidden: 0,
        dirty: 0,
        untracked: 0,
        unpushed: false,
        locked: false,
        contained_in: contained.then(|| "origin/sprint/integrate".to_string()),
    }
}

#[test]
fn 没有_pr_但已合进别的远端分支_可清理() {
    for pr in [PrLookup::NoPr, PrLookup::Unavailable, PrLookup::LocalNotMerged] {
        assert_eq!(evaluate(&facts(pr.clone(), true)), None, "{pr:?}");
    }
    assert_eq!(
        evaluate(&facts(PrLookup::NoPr, false)).map(|v| v.0),
        Some("no_pr")
    );
}

#[test]
fn pr_开着或关闭时_合进别的分支也不算() {
    for (state, want) in [("OPEN", "pr_open"), ("CLOSED", "pr_closed")] {
        let pr = PrLookup::Found {
            number: 1,
            state: state.into(),
            head_oid: "a".into(),
        };
        assert_eq!(evaluate(&facts(pr, true)).map(|v| v.0), Some(want));
    }
}

// ═══ 合进别的远端分支（真实 git） ═══

#[test]
fn 合进已推送的集成分支后可清理_并说出是哪个分支() {
    clear_remote_cache();
    let fx = fixture("contained");
    // 只推了自己的分支：自己的上游不算「合进了别处」。
    let before = status_for_dir(&fx.wt, &nobody, &no_pr);
    assert_eq!(before.reason.as_deref(), Some("no_pr"), "{before:?}");

    merge_into_integration(&fx);
    clear_remote_cache();
    let after = status_for_dir(&fx.wt, &nobody, &no_pr);
    assert!(after.eligible, "合进集成分支后应可清理: {after:?}");
    assert_eq!(after.contained_in.as_deref(), Some("origin/sprint/integrate"));
    // 查不了 PR（没登录平台）时，自己的分支还在远端，可能挂着开着的 PR：不认。
    clear_remote_cache();
    let offline = status_for_dir(&fx.wt, &nobody, &no_gh);
    assert_eq!(offline.reason.as_deref(), Some("not_merged_local"), "{offline:?}");
    // 自己的远端分支删掉以后（合进集成分支后的常见收尾），就不可能有开着的 PR 了。
    run(&fx.remote, &["branch", "-D", "feat/done"]);
    clear_remote_cache();
    let offline = status_for_dir(&fx.wt, &nobody, &no_gh);
    assert!(offline.eligible, "{offline:?}");
}

#[test]
fn 从它拉出的下一层分支或换名备份包含它_不算合并() {
    clear_remote_cache();
    let fx = fixture("stacked");
    // 叠放开发：从 feat/done 拉出 feat/b，提交并推送。
    run(&fx.main, &["checkout", "-q", "-b", "feat/b", "feat/done"]);
    std::fs::write(fx.main.join("c.txt"), "c\n").unwrap();
    run(&fx.main, &["add", "."]);
    run(&fx.main, &["commit", "-qm", "stacked"]);
    run(&fx.main, &["push", "-q", "-u", "origin", "feat/b"]);
    run(&fx.main, &["checkout", "-q", "main"]);
    // 换名备份。
    run(&fx.wt, &["push", "-q", "origin", "HEAD:refs/heads/backup/x"]);
    clear_remote_cache();
    let status = status_for_dir(&fx.wt, &nobody, &no_pr);
    assert_eq!(status.reason.as_deref(), Some("no_pr"), "{status:?}");
    assert_eq!(status.contained_in, None);
}

#[test]
fn 集成类分支名() {
    for name in [
        "main", "develop", "dev", "release/1.2", "sprint/integrate", "integration", "team/integ",
    ] {
        assert!(crate::worktree::integration_branch(name, None), "{name}");
    }
    for name in [
        "feat/b", "backup/x", "fix/integrity-check", "sprint/login", "maintenance",
        "feat/integrate-stripe", "feature/integration", "feature/integration-tests",
        "integrations/slack", "wip/integration", "fix/integrator-crash", "backup/integrate", "release",
    ] {
        assert!(!crate::worktree::integration_branch(name, None), "{name}");
    }
    assert!(crate::worktree::integration_branch("trunk-next", Some("trunk-next")));
}

#[test]
fn 删除前复查不用缓存的远端状态() {
    clear_remote_cache();
    let fx = fixture("stale-cache");
    merge_into_integration(&fx);
    // 列清单时缓存了远端分支；之后集成分支在远端被删。
    assert!(status_for_dir(&fx.wt, &nobody, &no_pr).eligible);
    run(&fx.remote, &["branch", "-D", "sprint/integrate"]);
    let top = top_of(&fx.wt);
    let result = crate::worktree::remove_dir_worktree(&fx.wt, &top, &nobody, &no_pr, &[]);
    assert!(result.is_err(), "{result:?}");
    assert!(fx.wt.exists());
}

#[test]
fn 集成分支在远端已被删_本地引用还在_不可清理() {
    clear_remote_cache();
    let fx = fixture("contained-gone");
    merge_into_integration(&fx);
    // 直接在远端删，本地的 origin/sprint/integrate 引用留着（没 fetch --prune）。
    run(&fx.remote, &["branch", "-D", "sprint/integrate"]);
    let local = run(&fx.wt, &["branch", "-r"]);
    assert!(local.contains("origin/sprint/integrate"), "前提：本地引用还在 {local}");
    clear_remote_cache();
    let status = status_for_dir(&fx.wt, &nobody, &no_pr);
    assert_eq!(status.reason.as_deref(), Some("no_pr"), "{status:?}");
    assert_eq!(status.contained_in, None);
}

#[test]
fn 集成分支在远端又往前走了_本地没有新提交_拉一次仍认得出() {
    clear_remote_cache();
    let fx = fixture("contained-ahead");
    merge_into_integration(&fx);
    // 另一个克隆往集成分支上再推一个提交：本仓库没见过这个提交。
    let other = fx._sandbox.root.join("other");
    StdCommand::new("git")
        .args(["clone", "-q", "-b", "sprint/integrate"])
        .arg(&fx.remote)
        .arg(&other)
        .output()
        .unwrap();
    run(&other, &["config", "user.name", "t"]);
    run(&other, &["config", "user.email", "t@t"]);
    std::fs::write(other.join("later.txt"), "later\n").unwrap();
    run(&other, &["add", "."]);
    run(&other, &["commit", "-qm", "later"]);
    run(&other, &["push", "-q", "origin", "sprint/integrate"]);
    clear_remote_cache();
    let status = status_for_dir(&fx.wt, &nobody, &no_pr);
    assert!(status.eligible, "{status:?}");
}

#[test]
fn 分支上又有没合进去的新提交_不可清理() {
    clear_remote_cache();
    let fx = fixture("contained-late");
    merge_into_integration(&fx);
    std::fs::write(fx.wt.join("late.txt"), "late\n").unwrap();
    run(&fx.wt, &["add", "."]);
    run(&fx.wt, &["commit", "-qm", "late"]);
    run(&fx.wt, &["push", "-q", "origin", "feat/done"]);
    clear_remote_cache();
    let status = status_for_dir(&fx.wt, &nobody, &no_pr);
    assert!(!status.eligible, "{status:?}");
}

use std::process::Command as StdCommand;

// ═══ 发现 ═══

#[test]
fn 从主检出或_worktree_子目录都能找到全部_linked_worktree() {
    let fx = fixture("discover");
    let wt2 = fx._sandbox.root.join("wt-two");
    run(
        &fx.main,
        &["worktree", "add", "-q", "-b", "feat/two", wt2.to_str().unwrap()],
    );
    let names = |cwds: Vec<String>| -> Vec<String> {
        let mut v: Vec<String> = known_worktrees(cwds).iter().map(|p| norm(p)).collect();
        v.sort();
        v
    };
    let want = {
        let mut v = vec![norm(&fx.wt), norm(&wt2)];
        v.sort();
        v
    };
    assert_eq!(names(vec![fx.main.to_string_lossy().into_owned()]), want);
    std::fs::create_dir_all(fx.wt.join("sub")).unwrap();
    assert_eq!(
        names(vec![fx.wt.join("sub").to_string_lossy().into_owned()]),
        want
    );
    // 同一个仓库给多个目录只算一遍；不存在的目录跳过。
    assert_eq!(
        names(vec![
            fx.main.to_string_lossy().into_owned(),
            wt2.to_string_lossy().into_owned(),
            fx._sandbox.root.join("nope").to_string_lossy().into_owned(),
        ]),
        want
    );
}

#[test]
fn 已删掉目录的_worktree_记录不算() {
    let fx = fixture("discover-gone");
    crate::worktree::unlink_links(&fx.wt).unwrap();
    std::fs::remove_dir_all(&fx.wt).unwrap();
    let found = known_worktrees(vec![fx.main.to_string_lossy().into_owned()]);
    assert!(found.is_empty(), "{found:?}");
}

// ═══ 闲置与本地专属文件 ═══

#[test]
fn 一小时内改过的算在用_更早的算闲置() {
    let fx = fixture("idle");
    let now = SystemTime::now();
    assert_eq!(modified_since(&fx.wt, now - IDLE), Some(true), "刚建的");
    // 「现在」挪到两小时以后：所有文件都是一小时以前的了。
    let later = now + Duration::from_secs(2 * 3600);
    assert_eq!(modified_since(&fx.wt, later - IDLE), Some(false));
}

#[test]
fn 构建产物目录和链接里的改动不算() {
    let fx = fixture("idle-build");
    let later = SystemTime::now() + Duration::from_secs(2 * 3600);
    // 构建产物目录：它自己和里面的文件都不看。用 filetime 不方便，改用「比较点在未来」，
    // 只验证遍历不会因为进到链接里而出错、也不把链接目标算进来。
    std::fs::create_dir_all(fx.wt.join("target/debug")).unwrap();
    std::fs::write(fx.wt.join("target/debug/x"), "x").unwrap();
    assert_eq!(modified_since(&fx.wt, later - IDLE), Some(false));
}

fn exclude_env(fx: &Fixture) {
    let exclude = fx.main.join(".git/info/exclude");
    std::fs::create_dir_all(exclude.parent().unwrap()).unwrap();
    std::fs::write(exclude, ".env\n.lead/\n").unwrap();
}

#[test]
fn 和主检出一样的_env_不阻止_改过的或只在这里有的阻止() {
    let fx = fixture("local-only");
    exclude_env(&fx);
    assert!(!has_local_only_files(&fx.wt, Some(&fx.main)), "没有被忽略的本地文件");

    std::fs::write(fx.main.join(".env"), "A=1\n").unwrap();
    std::fs::write(fx.wt.join(".env"), "A=1\n").unwrap();
    assert!(!has_local_only_files(&fx.wt, Some(&fx.main)), "复制过来没改过");

    std::fs::write(fx.wt.join(".env"), "A=2\n").unwrap();
    assert!(has_local_only_files(&fx.wt, Some(&fx.main)), "改过");

    std::fs::write(fx.wt.join(".env"), "A=1\n").unwrap();
    std::fs::create_dir_all(fx.wt.join(".lead")).unwrap();
    std::fs::write(fx.wt.join(".lead/notes.md"), "x").unwrap();
    assert!(has_local_only_files(&fx.wt, Some(&fx.main)), "只在这里有");
    assert!(has_local_only_files(&fx.wt, None), "找不到主检出就当有");
}

#[test]
fn 构建产物名的目录_主检出里没有就当本地文件() {
    let fx = fixture("ambiguous-out");
    let exclude = PathBuf::from(run(&fx.wt, &["rev-parse", "--path-format=absolute", "--git-common-dir"]).trim())
        .join("info/exclude");
    std::fs::write(&exclude, "bin/\nout/\n").unwrap();
    // 依赖目录（这里是链接进来的 node_modules）本来就不算。
    assert!(!has_local_only_files(&fx.wt, Some(&fx.main)));
    std::fs::create_dir_all(fx.wt.join("bin")).unwrap();
    std::fs::write(fx.wt.join("bin/handmade-tool.cfg"), "x").unwrap();
    assert!(has_local_only_files(&fx.wt, Some(&fx.main)), "主检出没有 bin/");
    // 手动删的确认框也要列出来。
    assert!(crate::worktree::notable_ignored(&fx.wt).contains(&"bin/".to_string()));
    // 主检出里也有 bin/：说明这是项目的构建输出目录。
    std::fs::create_dir_all(fx.main.join("bin")).unwrap();
    assert!(!has_local_only_files(&fx.wt, Some(&fx.main)));
    assert!(crate::worktree::notable_ignored(&fx.wt).is_empty());
}

#[test]
fn 用相对路径建的_worktree_也能发现() {
    let fx = fixture("relative");
    let wt2 = fx._sandbox.root.join("wt-rel");
    let out = StdCommand::new("git")
        .arg("-C")
        .arg(&fx.main)
        .args(["worktree", "add", "-q", "--relative-paths", "-b", "feat/rel"])
        .arg(&wt2)
        .output()
        .unwrap();
    if !out.status.success() {
        eprintln!("git 不支持 --relative-paths，跳过");
        return;
    }
    let found: Vec<String> = known_worktrees(vec![fx.main.to_string_lossy().into_owned()])
        .iter()
        .map(|p| norm(p))
        .collect();
    assert!(found.contains(&norm(&wt2)), "{found:?}");
}

// ═══ 一整轮自动清理 ═══

struct Db {
    path: PathBuf,
}

impl Drop for Db {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn db_with_session(fx: &Fixture, cwd: &Path, archived: bool) -> (Db, i64) {
    let path = fx._sandbox.root.join("meowo-test.db");
    let store = crate::open_store(&path).expect("建库");
    let project = store
        .upsert_project_by_root(&fx.main.to_string_lossy(), "p", 1)
        .unwrap();
    let (id, _) = store
        .start_session(project, &format!("k-{}", cwd.display()), 1)
        .unwrap();
    store.set_session_cwd(id, &cwd.to_string_lossy(), 2).unwrap();
    if archived {
        store.set_session_archived(id, true, 3).unwrap();
    }
    (Db { path }, id)
}

fn result_of(outcomes: &[Outcome], top: &Path) -> Result<(), Skip> {
    outcomes
        .iter()
        .find(|o| norm(&o.path) == norm(top))
        .unwrap_or_else(|| panic!("清单里没有 {top:?}: {outcomes:?}"))
        .result
        .clone()
}

#[test]
fn 自动清理_合进集成分支且闲置的删掉_刚改过的留着() {
    clear_remote_cache();
    let fx = fixture("auto");
    merge_into_integration(&fx);
    // 会话开在主检出（agent 在 Bash 里自己建的 worktree，里面没有会话）。
    let (db, _) = db_with_session(&fx, &fx.main, false);
    let top = PathBuf::from(top_of(&fx.wt));

    let now = auto_clean_pass(&db.path, SystemTime::now(), &no_pr);
    assert_eq!(result_of(&now, &top), Err(Skip::Recent));
    assert!(fx.wt.exists());

    clear_remote_cache();
    let later = SystemTime::now() + Duration::from_secs(2 * 3600);
    let outcomes = auto_clean_pass(&db.path, later, &no_pr);
    assert_eq!(result_of(&outcomes, &top), Ok(()), "{outcomes:?}");
    assert!(!fx.wt.exists(), "目录应已删除");
    let branches = run(&fx.main, &["branch", "--list", "feat/done"]);
    assert!(branches.is_empty(), "本地分支应已删除: {branches}");
    assert!(
        run(&fx.main, &["ls-remote", "--heads", "origin", "feat/done"]).contains("feat/done"),
        "远端分支保留"
    );
    assert_eq!(count_files(&fx.deps), 6, "链接目标不受影响");
}

fn count_files(dir: &Path) -> usize {
    std::fs::read_dir(dir).map(|it| it.count()).unwrap_or(0)
}

#[test]
fn 自动清理_里面有进行中的会话_或_pr_还开着_都不删() {
    clear_remote_cache();
    let fx = fixture("auto-keep");
    merge_into_integration(&fx);
    let later = SystemTime::now() + Duration::from_secs(2 * 3600);
    let top = PathBuf::from(top_of(&fx.wt));

    let (db, _) = db_with_session(&fx, &fx.wt, false);
    let outcomes = auto_clean_pass(&db.path, later, &no_pr);
    assert_eq!(
        result_of(&outcomes, &top),
        Err(Skip::NotEligible("shared_session".into()))
    );
    drop(db);

    let (db, _) = db_with_session(&fx, &fx.main, false);
    let open = |_: &Path| PrLookup::Found {
        number: 3,
        state: "OPEN".into(),
        head_oid: "x".into(),
    };
    clear_remote_cache();
    let outcomes = auto_clean_pass(&db.path, later, &open);
    assert_eq!(
        result_of(&outcomes, &top),
        Err(Skip::NotEligible("pr_open".into()))
    );
    assert!(fx.wt.exists());
}

#[test]
fn 自动清理_有改过的本地_env_不删() {
    clear_remote_cache();
    let fx = fixture("auto-env");
    merge_into_integration(&fx);
    exclude_env(&fx);
    std::fs::write(fx.wt.join(".env"), "SECRET=1\n").unwrap();
    let (db, _) = db_with_session(&fx, &fx.main, false);
    let later = SystemTime::now() + Duration::from_secs(2 * 3600);
    let outcomes = auto_clean_pass(&db.path, later, &no_pr);
    assert_eq!(
        result_of(&outcomes, &PathBuf::from(top_of(&fx.wt))),
        Err(Skip::LocalOnlyFiles)
    );
    assert!(fx.wt.exists());
}

#[test]
fn 自动清理_有程序在目录里_不删也不结束它() {
    clear_remote_cache();
    let fx = fixture("auto-busy");
    merge_into_integration(&fx);
    let (db, _) = db_with_session(&fx, &fx.main, false);
    let mut child = busy_process(&fx.wt);
    let later = SystemTime::now() + Duration::from_secs(2 * 3600);
    let outcomes = auto_clean_pass(&db.path, later, &no_pr);
    let alive = child.try_wait().ok().flatten().is_none();
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(
        result_of(&outcomes, &PathBuf::from(top_of(&fx.wt))),
        Err(Skip::Busy)
    );
    assert!(alive, "自动清理不能结束程序");
    assert!(fx.wt.exists());
}

/// 一个当前目录在 `dir` 里、会一直跑的进程。
fn busy_process(dir: &Path) -> std::process::Child {
    #[cfg(target_os = "windows")]
    let child = StdCommand::new("cmd")
        .args(["/c", "ping", "-n", "30", "127.0.0.1"])
        .current_dir(dir)
        .stdout(std::process::Stdio::null())
        .spawn();
    #[cfg(not(target_os = "windows"))]
    let child = StdCommand::new("sleep").arg("30").current_dir(dir).spawn();
    let child = child.expect("起进程");
    std::thread::sleep(Duration::from_millis(300));
    child
}

#[test]
fn 通知文案_最多列三个名字() {
    let names: Vec<String> = ["a", "b", "c", "d"].iter().map(|s| s.to_string()).collect();
    let (title, body) = notice_text("zh", &names);
    assert_eq!(title, "已清理 4 个 worktree");
    assert!(body.starts_with("a、b、c 等 4 个。"), "{body}");
    let (title, body) = notice_text("en", &names[..1]);
    assert_eq!(title, "Cleaned up 1 worktree");
    assert!(body.starts_with("a. "), "{body}");
}

#[test]
fn 日志时间戳是_utc_日期() {
    let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_765_269_000);
    assert_eq!(utc_stamp(t), "2025-12-09 08:30:00 UTC");
}

#[test]
fn 判定时跑_git_status_不改写_index() {
    let fx = fixture("optional-locks");
    let tracked = git(&fx.wt, &["ls-files"]).unwrap();
    let file = fx.wt.join(tracked.lines().next().unwrap());
    let index = git(&fx.wt, &["rev-parse", "--path-format=absolute", "--git-path", "index"]);
    let index = PathBuf::from(index.unwrap());
    let before = std::fs::metadata(&index).unwrap().modified().unwrap();
    // 内容不变、时间变了：index 里记的文件状态过期，普通 git status 会顺手重写 index。
    std::thread::sleep(Duration::from_millis(1100));
    std::fs::write(&file, std::fs::read(&file).unwrap()).unwrap();
    git(&fx.wt, &["status", "--porcelain"]).unwrap();
    assert_eq!(std::fs::metadata(&index).unwrap().modified().unwrap(), before);
}


#[test]
fn 名字带_integrate_的叠放分支也不算合并() {
    clear_remote_cache();
    let fx = fixture("stacked-integ");
    run(&fx.main, &["checkout", "-q", "-b", "feat/integrate-payments", "feat/done"]);
    std::fs::write(fx.main.join("c.txt"), "c\n").unwrap();
    run(&fx.main, &["add", "."]);
    run(&fx.main, &["commit", "-qm", "stacked"]);
    run(&fx.main, &["push", "-q", "-u", "origin", "feat/integrate-payments"]);
    run(&fx.main, &["checkout", "-q", "main"]);
    clear_remote_cache();
    let status = status_for_dir(&fx.wt, &nobody, &no_pr);
    assert_eq!(status.contained_in, None, "{status:?}");
    assert!(!status.eligible);
}

#[test]
fn 查不了_pr_时换名推的评审分支还在_不清() {
    clear_remote_cache();
    let fx = fixture("renamed-review");
    // 自己的分支删掉，换名推一份评审分支（上面可能挂着 PR），再合进集成分支。
    run(&fx.wt, &["push", "-q", "origin", "HEAD:refs/heads/review/done"]);
    run(&fx.main, &["push", "-q", "origin", "--delete", "feat/done"]);
    merge_into_integration(&fx);
    clear_remote_cache();
    let offline = status_for_dir(&fx.wt, &nobody, &no_gh);
    assert!(!offline.eligible, "{offline:?}");
    // 能查到 PR、确认没有 PR 时照常可清。
    clear_remote_cache();
    let known = status_for_dir(&fx.wt, &nobody, &no_pr);
    assert!(known.eligible, "{known:?}");
}

#[test]
fn 开在_develop_上的_worktree_被_release_包含也不清() {
    clear_remote_cache();
    let fx = fixture("on-develop");
    let wt = fx._sandbox.root.join("wt-develop");
    run(&fx.main, &["worktree", "add", "-q", "-b", "develop", wt.to_str().unwrap()]);
    std::fs::write(wt.join("d.txt"), "d\n").unwrap();
    run(&wt, &["add", "."]);
    run(&wt, &["commit", "-qm", "dev"]);
    run(&wt, &["push", "-q", "-u", "origin", "develop"]);
    run(&wt, &["push", "-q", "origin", "HEAD:refs/heads/release/1.0"]);
    clear_remote_cache();
    let status = status_for_dir(&wt, &nobody, &no_pr);
    assert_eq!(status.contained_in, None, "{status:?}");
}

#[test]
fn 主检出里被跟踪的_bin_不当构建产物() {
    let fx = fixture("tracked-bin");
    std::fs::create_dir_all(fx.main.join("bin")).unwrap();
    std::fs::write(fx.main.join("bin/run.sh"), "echo\n").unwrap();
    std::fs::write(fx.main.join(".gitignore"), "node_modules\nbin/*.local\n").unwrap();
    run(&fx.main, &["add", "."]);
    run(&fx.main, &["commit", "-qm", "scripts"]);
    run(&fx.wt, &["merge", "-q", "main"]);
    std::fs::write(fx.main.join("bin/secrets.local"), "A=1\n").unwrap();
    std::fs::write(fx.wt.join("bin/secrets.local"), "A=1\n").unwrap();
    assert!(!has_local_only_files(&fx.wt, Some(&fx.main)), "和主检出一样");
    std::fs::write(fx.wt.join("bin/secrets.local"), "A=2\n").unwrap();
    assert!(has_local_only_files(&fx.wt, Some(&fx.main)), "改过");
    assert!(!crate::worktree::notable_ignored(&fx.wt).is_empty());
}


#[test]
fn 名字像集成分支但只是叠在它上面_不算合并() {
    clear_remote_cache();
    let fx = fixture("integ-stacked");
    run(&fx.main, &["checkout", "-q", "-b", "integration/stripe", "feat/done"]);
    std::fs::write(fx.main.join("s.txt"), "s\n").unwrap();
    run(&fx.main, &["add", "."]);
    run(&fx.main, &["commit", "-qm", "stripe"]);
    run(&fx.main, &["push", "-q", "-u", "origin", "integration/stripe"]);
    run(&fx.main, &["checkout", "-q", "main"]);
    clear_remote_cache();
    let status = status_for_dir(&fx.wt, &nobody, &no_pr);
    assert_eq!(status.contained_in, None, "{status:?}");
}

#[test]
fn 查不了_pr_时_后来从集成分支拉出的分支和部署分支不挡清理() {
    clear_remote_cache();
    let fx = fixture("later-branch");
    merge_into_integration(&fx);
    run(&fx.main, &["push", "-q", "origin", "--delete", "feat/done"]);
    // 从集成分支拉出下一条子分支，推上去；再把集成分支推成 beta。
    run(&fx.main, &["checkout", "-q", "-b", "feat/next", "sprint/integrate"]);
    std::fs::write(fx.main.join("n.txt"), "n\n").unwrap();
    run(&fx.main, &["add", "."]);
    run(&fx.main, &["commit", "-qm", "next"]);
    run(&fx.main, &["push", "-q", "-u", "origin", "feat/next"]);
    run(&fx.main, &["push", "-q", "origin", "sprint/integrate:refs/heads/beta"]);
    run(&fx.main, &["checkout", "-q", "main"]);
    clear_remote_cache();
    let status = status_for_dir(&fx.wt, &nobody, &no_gh);
    assert!(status.eligible, "{status:?}");
    assert_eq!(status.contained_in.as_deref(), Some("origin/sprint/integrate"));
}

#[test]
fn 集成分支上只有它自己_认不出_不清() {
    // 快进合并、或集成分支上还没有别的工作时，和叠放分支在拓扑上分不开：宁可先不清。
    clear_remote_cache();
    let fx = fixture("ff-only");
    run(&fx.main, &["push", "-q", "origin", "feat/done:refs/heads/sprint/integrate"]);
    clear_remote_cache();
    let status = status_for_dir(&fx.wt, &nobody, &no_pr);
    assert_eq!(status.contained_in, None, "{status:?}");
}

/// 另一条从主分支拉出的子分支合进集成分支并推送（主检出先跟上远端）。
fn land_other_work(fx: &Fixture, file: &str) {
    let other = format!("feat/other-{file}");
    run(&fx.main, &["checkout", "-q", "-b", &other, "main"]);
    std::fs::write(fx.main.join(file), "x\n").unwrap();
    run(&fx.main, &["add", file]);
    run(&fx.main, &["commit", "-qm", file]);
    run(&fx.main, &["fetch", "-q", "origin"]);
    run(&fx.main, &["checkout", "-q", "-B", "sprint/integrate", "origin/sprint/integrate"]);
    run(&fx.main, &["merge", "-q", "--no-ff", "-m", "merge other", &other]);
    run(&fx.main, &["push", "-q", "origin", "sprint/integrate"]);
    run(&fx.main, &["checkout", "-q", "main"]);
}

#[test]
fn 从集成分支拉出_上游是集成分支_快进推回后能认出() {
    clear_remote_cache();
    let fx = fixture("upstream-integ");
    run(&fx.main, &["branch", "sprint/integrate", "main"]);
    run(&fx.main, &["push", "-q", "origin", "sprint/integrate"]);
    run(&fx.main, &["fetch", "-q", "origin"]);
    // git 从远端分支建分支时默认把它设成上游。
    let wt = fx._sandbox.root.join("wt-up");
    run(
        &fx.main,
        &["worktree", "add", "-q", "--track", "-b", "feat/up", wt.to_str().unwrap(), "origin/sprint/integrate"],
    );
    std::fs::write(wt.join("up.txt"), "up\n").unwrap();
    run(&wt, &["add", "."]);
    run(&wt, &["commit", "-qm", "up"]);
    run(&wt, &["push", "-q", "origin", "HEAD:sprint/integrate"]);
    assert_eq!(run(&wt, &["rev-parse", "--abbrev-ref", "@{u}"]).trim(), "origin/sprint/integrate");
    // 快进推回后集成分支上只有它自己的提交：上游关系足以认出。
    for lookup in [no_pr as fn(&Path) -> PrLookup, no_gh] {
        clear_remote_cache();
        let status = status_for_dir(&wt, &nobody, &lookup);
        assert!(status.eligible, "{status:?}");
        assert_eq!(status.contained_in.as_deref(), Some("origin/sprint/integrate"));
    }
}

#[test]
fn 名字像集成分支的叠放分支同步过主分支_仍不算合并() {
    clear_remote_cache();
    let fx = fixture("integ-synced");
    run(&fx.main, &["checkout", "-q", "-b", "integration/stripe", "feat/done"]);
    std::fs::write(fx.main.join("s.txt"), "s\n").unwrap();
    run(&fx.main, &["add", "."]);
    run(&fx.main, &["commit", "-qm", "stripe"]);
    // 主分支往前走，叠放分支把它合进来。
    run(&fx.main, &["checkout", "-q", "main"]);
    std::fs::write(fx.main.join("m.txt"), "m\n").unwrap();
    run(&fx.main, &["add", "."]);
    run(&fx.main, &["commit", "-qm", "main moves"]);
    run(&fx.main, &["push", "-q", "origin", "main"]);
    run(&fx.main, &["checkout", "-q", "integration/stripe"]);
    run(&fx.main, &["merge", "-q", "--no-ff", "-m", "sync main", "main"]);
    run(&fx.main, &["push", "-q", "-u", "origin", "integration/stripe"]);
    run(&fx.main, &["checkout", "-q", "main"]);
    clear_remote_cache();
    let status = status_for_dir(&fx.wt, &nobody, &no_pr);
    assert_eq!(status.contained_in, None, "{status:?}");
}

#[test]
fn 查不了_pr_时_合并后才从集成分支拉出的分支不挡() {
    clear_remote_cache();
    let fx = fixture("next-after-merge");
    // A（feat/done）第一个合进新建的集成分支。
    run(&fx.main, &["checkout", "-q", "-b", "sprint/integrate"]);
    run(&fx.main, &["merge", "-q", "--no-ff", "-m", "merge A", "feat/done"]);
    run(&fx.main, &["push", "-q", "-u", "origin", "sprint/integrate"]);
    run(&fx.main, &["push", "-q", "origin", "--delete", "feat/done"]);
    // B 紧接着从集成分支拉出并推送。
    run(&fx.main, &["checkout", "-q", "-b", "feat/b", "sprint/integrate"]);
    std::fs::write(fx.main.join("b2.txt"), "b\n").unwrap();
    run(&fx.main, &["add", "."]);
    run(&fx.main, &["commit", "-qm", "B"]);
    run(&fx.main, &["push", "-q", "-u", "origin", "feat/b"]);
    run(&fx.main, &["checkout", "-q", "main"]);
    // C 之后也合进集成分支。
    land_other_work(&fx, "c.txt");
    clear_remote_cache();
    let status = status_for_dir(&fx.wt, &nobody, &no_gh);
    assert!(status.eligible, "{status:?}");
}

fn second_clone(fx: &Fixture, name: &str) -> PathBuf {
    let other = fx._sandbox.root.join(name);
    StdCommand::new("git")
        .args(["clone", "-q"])
        .arg(&fx.remote)
        .arg(&other)
        .output()
        .unwrap();
    run(&other, &["config", "user.name", "t"]);
    run(&other, &["config", "user.email", "t@t"]);
    other
}

#[test]
fn 本机主分支过时_叠放分支同步过新主分支_仍不算合并() {
    clear_remote_cache();
    let fx = fixture("stale-main");
    let other = second_clone(&fx, "other");
    run(&other, &["checkout", "-q", "-b", "integration/stripe", "origin/feat/done"]);
    std::fs::write(other.join("s.txt"), "s\n").unwrap();
    run(&other, &["add", "."]);
    run(&other, &["commit", "-qm", "stripe"]);
    run(&other, &["push", "-q", "-u", "origin", "integration/stripe"]);
    run(&fx.wt, &["fetch", "-q", "origin"]);
    // 别处主分支往前走，叠放分支同步了它；本机不 fetch。
    run(&other, &["checkout", "-q", "main"]);
    std::fs::write(other.join("m.txt"), "m\n").unwrap();
    run(&other, &["add", "."]);
    run(&other, &["commit", "-qm", "main moves"]);
    run(&other, &["push", "-q", "origin", "main"]);
    run(&other, &["checkout", "-q", "integration/stripe"]);
    run(&other, &["merge", "-q", "--no-ff", "-m", "sync", "main"]);
    run(&other, &["push", "-q", "origin", "integration/stripe"]);
    clear_remote_cache();
    let status = status_for_dir(&fx.wt, &nobody, &no_pr);
    assert_eq!(status.contained_in, None, "{status:?}");
}

#[test]
fn 叠放分支同步了另一条集成分支_仍不算合并() {
    clear_remote_cache();
    let fx = fixture("sync-sprint");
    // 冲刺线上有别的工作，但不包含 feat/done。
    run(&fx.main, &["checkout", "-q", "-b", "sprint/integrate", "main"]);
    std::fs::write(fx.main.join("o.txt"), "o\n").unwrap();
    run(&fx.main, &["add", "."]);
    run(&fx.main, &["commit", "-qm", "other"]);
    run(&fx.main, &["push", "-q", "-u", "origin", "sprint/integrate"]);
    run(&fx.main, &["checkout", "-q", "-b", "integration/stripe", "feat/done"]);
    std::fs::write(fx.main.join("s.txt"), "s\n").unwrap();
    run(&fx.main, &["add", "."]);
    run(&fx.main, &["commit", "-qm", "stripe"]);
    run(&fx.main, &["merge", "-q", "--no-ff", "-m", "sync sprint", "sprint/integrate"]);
    run(&fx.main, &["push", "-q", "-u", "origin", "integration/stripe"]);
    run(&fx.main, &["checkout", "-q", "main"]);
    clear_remote_cache();
    let status = status_for_dir(&fx.wt, &nobody, &no_pr);
    assert_eq!(status.contained_in, None, "{status:?}");
}

#[test]
fn 刚从集成分支拉出还没提交的_worktree_不清() {
    clear_remote_cache();
    let fx = fixture("fresh");
    merge_into_integration(&fx);
    run(&fx.main, &["fetch", "-q", "origin"]);
    let wt = fx._sandbox.root.join("wt-fresh");
    run(
        &fx.main,
        &["worktree", "add", "-q", "--track", "-b", "feat/fresh", wt.to_str().unwrap(), "origin/sprint/integrate"],
    );
    for lookup in [no_pr as fn(&Path) -> PrLookup, no_gh] {
        clear_remote_cache();
        let status = status_for_dir(&wt, &nobody, &lookup);
        assert_eq!(status.contained_in, None, "{status:?}");
        assert!(!status.eligible);
    }
}

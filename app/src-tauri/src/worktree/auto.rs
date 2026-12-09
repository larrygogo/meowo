//! 找出 Meowo 知道的全部 worktree，并在后台自动清理已合并、闲置的那些。
//!
//! 起因（2026-12-09 用户实拍）：一个项目攒了 30 个 worktree。agent 在 Bash 里自己 `git worktree add`，
//! 会话开在主检出，所以「已归档会话所在目录」这份清单里根本没有它们；子分支又是合进集成分支、
//! 不是合进主分支，原来的判定也不认。用户同意的做法：
//! - 发现：任何会话工作目录所在仓库的全部 linked worktree，不论里面有没有会话；
//! - 判定：沿用 [`super::status_for_dir`]（新增「已合进另一个仍在远端的分支」）；
//! - 自动清理（设置开关，默认关）：只删「可清理 + 1 小时内没改动 + 没有进程占用 + 没有和主检出
//!   不同的本地专属文件」的；从不结束进程；删完发一条通知。
//!
//! 删除本身走 [`super::remove_dir_worktree`]：删前再判定一次、改名试探、只拆链接、git 删、确认目录没了。

use super::{
    count_other_sessions, ignored_entries, is_link, norm, processes_using_in, pr_lookup,
    remove_dir_worktree, scan_processes, sessions_inside, status_for_dir, PrLookup, REBUILDABLE,
};

/// 查 PR 的函数（测试里换成假的，不碰真实平台账号）。
type Lookup<'a> = &'a (dyn Fn(&Path) -> PrLookup + Sync);
use meowo_protocol::ipc::{CleanableWorktreeDto, WorktreeRemovalDto};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use tauri::State;

// ═══ 发现 ═══

/// 目录所在仓库的公共 .git 目录。只读文件、不起 git 进程：会话目录可能有上百个。
/// 向上找 `.git`：是目录就是它；是文件（linked worktree、子模块）就顺着 `gitdir:` 和 `commondir` 找。
pub(crate) fn common_dir_of(dir: &Path) -> Option<PathBuf> {
    let mut cur = dir;
    loop {
        let dot_git = cur.join(".git");
        match std::fs::symlink_metadata(&dot_git) {
            Ok(meta) if meta.is_dir() => return Some(dot_git),
            Ok(_) => {
                let text = std::fs::read_to_string(&dot_git).ok()?;
                let gitdir = text
                    .lines()
                    .find_map(|l| l.trim().strip_prefix("gitdir:"))?
                    .trim();
                let gitdir = resolve(cur, gitdir);
                // 子模块的 gitdir 没有 commondir：它自己就是公共目录。
                return Some(match std::fs::read_to_string(gitdir.join("commondir")) {
                    Ok(common) => resolve(&gitdir, common.trim()),
                    Err(_) => gitdir,
                });
            }
            Err(_) => {}
        }
        cur = cur.parent()?;
    }
}

fn resolve(base: &Path, p: &str) -> PathBuf {
    let path = PathBuf::from(p);
    if path.is_absolute() {
        path
    } else {
        base.join(path)
    }
}

/// 仓库的 linked worktree 根目录：读 `<公共目录>/worktrees/<名字>/gitdir`（里面是 worktree 的 `.git`
/// 文件路径）。目录已经不在的（等着 prune 的记录）跳过。
pub(crate) fn linked_tops(common: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(common.join("worktrees")) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let gitdir = std::fs::read_to_string(entry.path().join("gitdir")).ok()?;
            // `git worktree add --relative-paths` 写的是相对路径，基准是这条记录自己的目录。
            let dot_git = resolve(&entry.path(), gitdir.trim());
            dot_git.parent().map(Path::to_path_buf)
        })
        .filter(|top| top.join(".git").is_file())
        .collect()
}

/// 这些目录所在仓库的全部 linked worktree，去重。同一个仓库只读一次。
pub(crate) fn known_worktrees<I: IntoIterator<Item = String>>(cwds: I) -> Vec<PathBuf> {
    let mut seen_dirs = HashSet::new();
    let mut seen_repos = HashSet::new();
    let mut seen_tops = HashSet::new();
    let mut out = Vec::new();
    for cwd in cwds {
        if !seen_dirs.insert(cwd.clone()) {
            continue;
        }
        let dir = Path::new(&cwd);
        if !dir.is_dir() {
            continue;
        }
        let Some(common) = common_dir_of(dir) else {
            continue;
        };
        if !seen_repos.insert(norm(&common)) {
            continue;
        }
        for top in linked_tops(&common) {
            if seen_tops.insert(norm(&top)) {
                out.push(top);
            }
        }
    }
    out
}

/// 所有会话（进行中与已完成）的工作目录。
fn all_session_cwds(store: &meowo_store::Store) -> Vec<String> {
    store
        .unarchived_session_cwds()
        .into_iter()
        .chain(store.archived_session_cwds())
        .flatten()
        .map(|(_, cwd)| cwd)
        .collect()
}

/// 一个 worktree 的判定：里面的已完成会话算这个 worktree 的（删的时候一起标记原项目），
/// 进行中的会话一个也不能有。
fn status_of(
    db_path: &Path,
    store: &meowo_store::Store,
    top: &Path,
    lookup: Lookup,
) -> CleanableWorktreeDto {
    let top_s = top.to_string_lossy().into_owned();
    let archived: HashSet<i64> = store
        .archived_session_cwds()
        .unwrap_or_default()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    let session_ids = sessions_inside(store, &top_s)
        .into_iter()
        .filter(|id| archived.contains(id))
        .collect();
    CleanableWorktreeDto {
        session_ids,
        status: status_for_dir(top, &|t| count_other_sessions(db_path, &[], t), lookup),
    }
}

/// 批量清理清单：Meowo 知道的全部 worktree，各附判定。查 PR 要联网，最多 4 个一起查。
pub(crate) fn list_all(db_path: &Path) -> Result<Vec<CleanableWorktreeDto>, String> {
    let store = crate::open_store(db_path)?;
    let tops = known_worktrees(all_session_cwds(&store));
    let mut out = Vec::with_capacity(tops.len());
    for chunk in tops.chunks(4) {
        let results: Vec<CleanableWorktreeDto> = std::thread::scope(|s| {
            let handles: Vec<_> = chunk
                .iter()
                .map(|top| {
                    s.spawn(move || {
                        let store = crate::open_store(db_path).ok()?;
                        Some(status_of(db_path, &store, top, &pr_lookup))
                    })
                })
                .collect();
            handles
                .into_iter()
                .filter_map(|h| h.join().ok().flatten())
                .collect()
        });
        out.extend(results);
    }
    Ok(out)
}

/// 按目录删一个 worktree（清单里没有会话的那些用；有会话的也可以）。只收清单里出现过的目录：
/// 手机端经远程桥调用时，不能借它删任意路径。
#[tauri::command]
pub(crate) async fn remove_worktree_path(
    app: tauri::AppHandle,
    state: State<'_, crate::AppState>,
    path: String,
    confirmed_pids: Vec<u32>,
) -> Result<WorktreeRemovalDto, String> {
    let db_path = state.db_path.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let store = crate::open_store(&db_path)?;
        let want = norm(Path::new(&path));
        let top = known_worktrees(all_session_cwds(&store))
            .into_iter()
            .find(|t| norm(t) == want)
            .ok_or("worktree/not_worktree")?;
        remove_and_record(&db_path, &store, &top, &path, &confirmed_pids, &pr_lookup)
    })
    .await
    .map_err(|e| e.to_string())?;
    if matches!(&result, Ok(r) if r.removed) {
        crate::watch::emit_board_changed(&app, "remove_worktree");
    }
    result
}

/// 删除 + 善后：目录里的会话记下原项目（目录没了以后「在原项目新开会话」靠它）。
/// 这里的会话都已完成（进行中的会话会让判定拒绝删除），不用再标记。
fn remove_and_record(
    db_path: &Path,
    store: &meowo_store::Store,
    top: &Path,
    expected: &str,
    confirmed_pids: &[u32],
    lookup: Lookup,
) -> Result<WorktreeRemovalDto, String> {
    let origin = crate::wtnew::origin::origin_root_of(top);
    let inside = sessions_inside(store, &top.to_string_lossy());
    let result = remove_dir_worktree(
        top,
        expected,
        &|t| count_other_sessions(db_path, &[], t),
        lookup,
        confirmed_pids,
    )?;
    if result.removed {
        if let Some(origin) = origin {
            let origin = origin.to_string_lossy().replace('\\', "/");
            for id in inside {
                let _ = store.set_session_origin_root(id, &origin);
            }
        }
    }
    Ok(result)
}

// ═══ 自动清理的额外条件 ═══

/// 多久没改动才算闲置（Orca 的清理规则也是 1 小时宽限）。
pub(crate) const IDLE: Duration = Duration::from_secs(60 * 60);
/// 遍历目录时最多看这么多项；超了说明目录太大，查不完就当它在用。
const WALK_LIMIT: usize = 200_000;

/// worktree 最近一次被改动的时刻：目录里的文件和子目录（不进 `.git`、构建产物目录和链接），
/// 加上 git 给这个 worktree 记的 HEAD、index、reflog（提交、切分支、暂存都会动它们）。
/// 看到比 `since` 新的就提前返回。查不清楚（读目录出错、目录太大）返回 None，按「在用」处理。
pub(crate) fn modified_since(top: &Path, since: SystemTime) -> Option<bool> {
    let newer = |meta: &std::fs::Metadata| meta.modified().map(|m| m > since).unwrap_or(true);
    if let Some(admin) = admin_dir(top) {
        for rel in ["HEAD", "index", "logs/HEAD"] {
            if let Ok(meta) = std::fs::metadata(admin.join(rel)) {
                if newer(&meta) {
                    return Some(true);
                }
            }
        }
    }
    let mut seen = 0usize;
    let mut stack = vec![top.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = std::fs::read_dir(&dir).ok()?;
        for entry in entries {
            let entry = entry.ok()?;
            seen += 1;
            if seen > WALK_LIMIT {
                return None;
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if dir == top && name == ".git" {
                continue;
            }
            let meta = std::fs::symlink_metadata(entry.path()).ok()?;
            if is_link(&meta) {
                continue;
            }
            if meta.is_dir() && REBUILDABLE.contains(&name.as_ref()) {
                continue;
            }
            if newer(&meta) {
                return Some(true);
            }
            if meta.is_dir() {
                stack.push(entry.path());
            }
        }
    }
    Some(false)
}

/// worktree 在公共目录里的管理目录（`.git/worktrees/<名字>`）。
fn admin_dir(top: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(top.join(".git")).ok()?;
    let gitdir = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("gitdir:"))?
        .trim();
    Some(resolve(top, gitdir))
}

/// 被忽略的本地文件里，有没有主检出里没有、或内容不一样的。有就不自动删（`.env` 改过、`.lead/`
/// 这类只在这里有的东西删了找不回来），留给用户在确认框里看过再删。Meowo 建 worktree 时从主检出
/// 复制过来、没改过的 `.env` 不算。查不清楚返回 true。
pub(crate) fn has_local_only_files(top: &Path, main: Option<&Path>) -> bool {
    let Some(entries) = ignored_entries(top) else {
        return true;
    };
    let entries: Vec<String> = entries
        .into_iter()
        .filter(|rel| !rebuildable_here(rel, main))
        .collect();
    if entries.is_empty() {
        return false;
    }
    let Some(main) = main else {
        return true;
    };
    let mut budget = 2_000usize;
    entries
        .iter()
        .any(|rel| !same_as_main(&top.join(rel), &main.join(rel), &mut budget))
}

/// 这些目录名常是构建输出，但也有人拿来放手工下载的工具、导出的报告，或者是被跟踪的脚本目录。
/// 主检出里也有同名目录、而且没被 git 跟踪时才当构建产物，否则当成只在这里有的文件。
const AMBIGUOUS_OUTPUT: &[&str] = &["dist", "dist-mobile", "build", "out", "bin", "obj", "coverage"];

/// 被忽略的条目 `rel` 落在能重新生成的目录里。依赖、缓存目录直接算；有歧义的目录名要主检出里也有。
pub(crate) fn rebuildable_here(rel: &str, main: Option<&Path>) -> bool {
    let parts: Vec<&str> = rel.trim_end_matches('/').split('/').collect();
    let Some(i) = parts.iter().position(|p| REBUILDABLE.contains(p)) else {
        return false;
    };
    if !AMBIGUOUS_OUTPUT.contains(&parts[i]) {
        return true;
    }
    let dir = parts[..=i].join("/");
    main.is_some_and(|m| {
        m.join(&dir).is_dir()
            && super::git(m, &["ls-files", "--", &dir]).is_some_and(|out| out.is_empty())
    })
}

/// `here` 和 `there` 内容完全一样（目录则逐个文件比）。比较的文件数超过预算就当不一样。
fn same_as_main(here: &Path, there: &Path, budget: &mut usize) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(here) else {
        return false;
    };
    if is_link(&meta) {
        return true; // 链接只拆不进，删了不丢目标
    }
    if *budget == 0 {
        return false;
    }
    *budget -= 1;
    if meta.is_dir() {
        let Ok(entries) = std::fs::read_dir(here) else {
            return false;
        };
        return entries
            .flatten()
            .all(|e| same_as_main(&e.path(), &there.join(e.file_name()), budget));
    }
    match (std::fs::read(here), std::fs::read(there)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// 自动清理里跳过一个 worktree 的原因（写进日志，方便用户回头查为什么没删）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Skip {
    Recent,
    Busy,
    NotEligible(String),
    LocalOnlyFiles,
    Failed(String),
}

/// 一轮自动清理里每个 worktree 的结果。
#[derive(Debug, Clone)]
pub(crate) struct Outcome {
    pub(crate) path: PathBuf,
    pub(crate) branch: Option<String>,
    pub(crate) result: Result<(), Skip>,
}

/// 跑一轮自动清理。`now` 由调用方给（测试里可以把「现在」挪到以后，免得真的等一小时）。
pub(crate) fn auto_clean_pass(db_path: &Path, now: SystemTime, lookup: Lookup) -> Vec<Outcome> {
    let Ok(store) = crate::open_store(db_path) else {
        return Vec::new();
    };
    let tops = known_worktrees(all_session_cwds(&store));
    if tops.is_empty() {
        return Vec::new();
    }
    let since = now.checked_sub(IDLE).unwrap_or(SystemTime::UNIX_EPOCH);
    let procs = scan_processes();
    let mut out = Vec::new();
    for top in tops {
        let outcome = |result, branch| Outcome {
            path: top.clone(),
            branch,
            result,
        };
        // 先做不联网的检查：刚改过、有程序占着的，不必去查 PR。
        if modified_since(&top, since) != Some(false) {
            out.push(outcome(Err(Skip::Recent), None));
            continue;
        }
        if !processes_using_in(procs.clone(), &top).is_empty() {
            out.push(outcome(Err(Skip::Busy), None));
            continue;
        }
        let item = status_of(db_path, &store, &top, lookup);
        let status = item.status;
        if !status.eligible {
            let reason = status.reason.unwrap_or_default();
            out.push(outcome(Err(Skip::NotEligible(reason)), status.branch));
            continue;
        }
        let main = crate::wtnew::origin::origin_root_of(&top);
        if has_local_only_files(&top, main.as_deref()) {
            out.push(outcome(Err(Skip::LocalOnlyFiles), status.branch));
            continue;
        }
        // 上面联网判定可能花了十几秒，这期间有人动过就不删。
        if modified_since(&top, since) != Some(false) {
            out.push(outcome(Err(Skip::Recent), status.branch));
            continue;
        }
        let expected = status.path.clone().unwrap_or_default();
        // 不传任何确认过的进程：有程序占着就停手，自动清理不结束任何程序。
        let result = match remove_and_record(db_path, &store, &top, &expected, &[], lookup) {
            Ok(r) if r.removed => Ok(()),
            Ok(_) => Err(Skip::Busy),
            Err(e) => Err(Skip::Failed(e)),
        };
        out.push(outcome(result, status.branch));
    }
    out
}

// ═══ 后台循环 ═══

/// 第一轮在启动后多久跑（让启动时的其他活先忙完）。
const FIRST_DELAY: Duration = Duration::from_secs(5 * 60);
/// 之后每隔多久跑一轮。
const EVERY: Duration = Duration::from_secs(30 * 60);

fn env_secs(name: &str) -> Option<Duration> {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(Duration::from_secs)
}

/// 后台自动清理。每轮先读设置，关着就什么都不做（开关随时生效，不用重启）。
/// 开发版默认不跑：开发版和安装版共用一份数据，两边一起删会互相抢（同 auto_wire 的做法）；
/// 要在开发版里试，设 `MEOWO_DEV_AUTOCLEAN=1`，`MEOWO_AUTOCLEAN_FIRST_SECS` / `MEOWO_AUTOCLEAN_EVERY_SECS`
/// 可以把间隔改短。
pub(crate) fn spawn_auto_clean(app: tauri::AppHandle) {
    let dev = cfg!(debug_assertions);
    if dev && std::env::var("MEOWO_DEV_AUTOCLEAN").ok().as_deref() != Some("1") {
        return;
    }
    let (first, every) = if dev {
        (
            env_secs("MEOWO_AUTOCLEAN_FIRST_SECS").unwrap_or(FIRST_DELAY),
            env_secs("MEOWO_AUTOCLEAN_EVERY_SECS").unwrap_or(EVERY),
        )
    } else {
        (FIRST_DELAY, EVERY)
    };
    std::thread::spawn(move || {
        std::thread::sleep(first);
        loop {
            if crate::settings::load_settings().worktree_auto_clean {
                let outcomes = auto_clean_pass(&crate::db_path(), SystemTime::now(), &pr_lookup);
                report(&app, &outcomes);
            }
            std::thread::sleep(every);
        }
    });
}

/// 写日志（`~/.meowo/worktree-cleanup.log`，删了什么、为什么没删），删了东西时发一条通知。
fn report(app: &tauri::AppHandle, outcomes: &[Outcome]) {
    if outcomes.is_empty() {
        return;
    }
    append_log(outcomes);
    let removed: Vec<&Outcome> = outcomes.iter().filter(|o| o.result.is_ok()).collect();
    if removed.is_empty() {
        return;
    }
    crate::watch::emit_board_changed(app, "auto_clean_worktrees");
    let settings = crate::settings::load_settings();
    if !settings.notifications_enabled {
        return;
    }
    let lang = crate::settings::ui_lang(&settings);
    let names: Vec<String> = removed
        .iter()
        .map(|o| {
            o.path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        })
        .collect();
    let (title, body) = notice_text(lang, &names);
    crate::watch::show_app_notification(app, title, body, settings.notification_sound);
}

/// 通知的标题和正文。名字最多列 3 个。
pub(crate) fn notice_text(lang: &str, names: &[String]) -> (String, String) {
    let shown = names.iter().take(3).cloned().collect::<Vec<_>>();
    let more = names.len().saturating_sub(shown.len());
    let zh = lang != "en";
    let title = if zh {
        format!("已清理 {} 个 worktree", names.len())
    } else if names.len() == 1 {
        "Cleaned up 1 worktree".to_string()
    } else {
        format!("Cleaned up {} worktrees", names.len())
    };
    let mut body = shown.join(if zh { "、" } else { ", " });
    if more > 0 {
        body.push_str(&if zh {
            format!(" 等 {} 个", names.len())
        } else {
            format!(" and {more} more")
        });
    }
    body.push_str(if zh {
        "。分支都已合并，远端分支保留。"
    } else {
        ". Their branches were merged; remote branches are kept."
    });
    (title, body)
}

fn append_log(outcomes: &[Outcome]) {
    use std::io::Write;
    let Some(dir) = crate::db_path().parent().map(Path::to_path_buf) else {
        return;
    };
    let path = dir.join("worktree-cleanup.log");
    // 只留最近的：超过 256KB 就从头写。
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 256 * 1024) {
        let _ = std::fs::remove_file(&path);
    }
    let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    else {
        return;
    };
    let stamp = utc_stamp(SystemTime::now());
    for o in outcomes {
        let what = match &o.result {
            Ok(()) => "removed".to_string(),
            Err(Skip::Recent) => "kept: modified within the last hour".to_string(),
            Err(Skip::Busy) => "kept: in use by a process".to_string(),
            Err(Skip::LocalOnlyFiles) => "kept: has ignored local-only files".to_string(),
            Err(Skip::NotEligible(r)) => format!("kept: {r}"),
            Err(Skip::Failed(e)) => format!("failed: {e}"),
        };
        let _ = writeln!(
            file,
            "{stamp}\t{}\t{}\t{what}",
            o.path.display(),
            o.branch.as_deref().unwrap_or("-")
        );
    }
}

/// `2026-12-09 08:30:00 UTC`（不为一行日志引入时区库）。
pub(crate) fn utc_stamp(t: SystemTime) -> String {
    let secs = t
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // 公历日期换算（Howard Hinnant 的 civil_from_days）。
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02} UTC",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
#[path = "auto_tests.rs"]
mod tests;

//! 已合并 worktree 的清理：判断会话所在 worktree 能不能删，以及安全地删掉它。
//!
//! 起因（2026-11-09 用户实拍）：并行开任务攒下 67 个 worktree，PR 合并后没人回头删；手工清理时
//! 踩到 junction 删不掉留空壳、残留预览服务占着目录、子模块提交没推三个坑。规格见用户确认的
//! 「只在条件全满足时可删，不提供强制删除」：判定宁可保守，也绝不误删——任何一项查不清楚
//! （git 命令失败、输出读不懂）都按「不能删」处理。
//!
//! 判定条件（全部满足才 eligible）：
//! - 会话目录在一个 linked worktree 里（主检出永远不删）
//! - 没有别的未归档会话也在这个 worktree 里
//! - 平台（经设置里的账号）查到当前分支的 PR 是 MERGED——用 PR 状态而不是提交祖先关系，squash 合并后
//!   分支提交不在主干历史里，祖先判断会全部误判成「没合并」（这次清理里有 30+ 个这样的分支）
//!   查不了时（没账号、令牌失效）改用 git 本地判断：分支内容已经全部进了远端主分支才算合并，
//!   squash 合并靠「把整条分支压成一个提交再比 patch-id」认出来（[`local_merge_check`]）。
//!   2026-11-10 leader 定（关卡 Q-no-gh）：查不了 PR 的用户也要能清理。
//! - worktree 里没有嵌套的仓库或 worktree（Claude Code 的 `.claude/worktrees/` 通常被忽略，
//!   status 看不见，`git worktree remove` 却会连它一起删）
//! - 每个子模块干净，且子模块 HEAD 在它的远端存在
//! - 没有被 skip-worktree / assume-unchanged 藏起来的文件（这类改动 status 看不见）
//! - 工作区没有未提交改动和未跟踪文件（被忽略的文件不算，比如 node_modules、target）
//! - 本地 HEAD 等于 PR 的 head 提交或是它的祖先
//!
//! 删除顺序：再判定一次（状态可能变了）→ 查占用进程（有就停，等用户确认）→ 改名试探
//! （改不动说明还有句柄，停手，一个文件都不动）→ 只拆链接不进入 → `git worktree remove`
//! （失败就停，不自己动手删）→ prune → 删本地分支 → 确认目录真的没了。远端分支不动。
//! 所有作用在仓库上的 git 命令都用 `--git-dir=<公共 .git 目录>`，bare 仓库布局也不会找错仓库。

use meowo_protocol::ipc::{
    CleanableWorktreeDto, WorktreeProcessDto, WorktreeRemovalDto, WorktreeStatusDto,
};
use std::path::{Path, PathBuf};
use std::process::Command;
use tauri::State;

// ═══ 判定 ═══

/// 查当前分支 PR 的结论（类型在 meowo-git::pr，forge 的平台查询也用它）。
pub(crate) use meowo_git::pr::PrLookup;

/// 子模块状况，按严重程度取最坏的一个。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SubmoduleState {
    Clean,
    Dirty,
    /// 子模块 HEAD 在它的远端找不到（或者查不清楚）：删了就可能丢了。
    Unpushed,
}

/// 判定用到的全部事实。从磁盘和 git 收集（[`gather_facts`]），判定本身是纯函数（[`evaluate`]）。
#[derive(Debug, Clone)]
pub(crate) struct Facts {
    pub(crate) linked_worktree: bool,
    pub(crate) branch: Option<String>,
    pub(crate) other_sessions: u32,
    pub(crate) pr: PrLookup,
    /// worktree 里嵌套的仓库 / worktree 个数（子模块除外）。
    pub(crate) nested: u32,
    pub(crate) submodules: SubmoduleState,
    /// 被 skip-worktree / assume-unchanged 标记的文件数。
    pub(crate) hidden: u32,
    pub(crate) dirty: u32,
    pub(crate) untracked: u32,
    pub(crate) unpushed: bool,
    pub(crate) locked: bool,
    /// HEAD 已被另一个此刻仍在远端的分支包含（如合进了集成分支 `origin/sprint/integrate`）：
    /// 删了不丢东西。只在没有 PR、或查不了 PR 时才算数（见 [`evaluate`]）。值是那个远端分支名。
    pub(crate) contained_in: Option<String>,
}

/// 不可清理的原因码 + 附带数量。顺序即优先级：先说最根本的那个原因。
pub(crate) fn evaluate(f: &Facts) -> Option<(&'static str, Option<u32>)> {
    if !f.linked_worktree {
        return Some(("not_worktree", None));
    }
    if f.branch.is_none() {
        return Some(("detached", None));
    }
    if f.locked {
        return Some(("locked", None));
    }
    if f.other_sessions > 0 {
        return Some(("shared_session", Some(f.other_sessions)));
    }
    // 没有 PR、或查不了 PR 时，「已合进另一个仍在远端的分支」也算合并（2026-12-09 用户同意：
    // 子分支合进集成分支、总 PR 还没合时，子分支的 worktree 就该清）。PR 开着或关闭时不适用：
    // 开着的 PR 可能还要改，关闭的 PR 是放弃了。
    let contained = f.contained_in.is_some();
    match &f.pr {
        PrLookup::Unavailable if !contained => return Some(("gh_unavailable", None)),
        PrLookup::NoPr if !contained => return Some(("no_pr", None)),
        PrLookup::LocalNotMerged if !contained => return Some(("not_merged_local", None)),
        PrLookup::Unavailable | PrLookup::NoPr | PrLookup::LocalNotMerged => {}
        PrLookup::LocalMerged => {}
        PrLookup::Found { state, .. } => match state.as_str() {
            "MERGED" => {}
            "CLOSED" => return Some(("pr_closed", None)),
            _ => return Some(("pr_open", None)),
        },
    }
    if f.nested > 0 {
        return Some(("nested_repo", Some(f.nested)));
    }
    match f.submodules {
        SubmoduleState::Unpushed => return Some(("submodule_unpushed", None)),
        SubmoduleState::Dirty => return Some(("submodule_dirty", None)),
        SubmoduleState::Clean => {}
    }
    if f.hidden > 0 {
        return Some(("hidden_changes", Some(f.hidden)));
    }
    if f.dirty > 0 {
        return Some(("dirty", Some(f.dirty)));
    }
    if f.untracked > 0 {
        return Some(("untracked", Some(f.untracked)));
    }
    if f.unpushed {
        return Some(("unpushed", None));
    }
    None
}

// ═══ git / 平台 ═══

fn command(program: &str) -> Command {
    // mut 只有 Windows 要用（设 creation_flags），macOS 上 clippy 会报 unused_mut（CI 实测）。
    #[cfg_attr(not(target_os = "windows"), allow(unused_mut))]
    let mut command = Command::new(program);
    // Windows：GUI 进程 spawn 控制台子进程会闪现 conhost 黑窗，压掉（同 git.rs）。
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    command
}

/// 在工作目录里跑 git。失败返回 None——调用方必须把 None 当成「查不清楚」，按不能删处理。
/// 关掉可选锁：`git status` 默认会顺手刷新 index，这会让下一轮把 worktree 当成「刚改过」。
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = command("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// 对仓库本身跑 git（worktree 列表、删 worktree、删分支）。用 `--git-dir` 指向公共 .git 目录，
/// 不靠「公共目录的上一级就是主检出」这种猜测——bare 仓库布局下那一级可能是别的仓库，
/// 之前会因此在别的仓库里删掉同名分支（做空验证复现）。
fn git_repo(common: &Path, args: &[&str]) -> std::io::Result<std::process::Output> {
    let mut git_dir = std::ffi::OsString::from("--git-dir=");
    git_dir.push(common.as_os_str());
    command("git").arg(git_dir).args(args).output()
}

/// 查当前分支的 PR（不走 git.rs 的 60s 缓存：删除前要的是此刻的状态）。经统一的平台接口与设置里的账号；
/// 没账号、令牌失效、远端认不出平台时按「查不了」走本地判定。Meowo 不调用本机 gh。
pub(crate) fn pr_lookup(dir: &Path) -> PrLookup {
    crate::forge::platform_pr_lookup(dir)
}

// ═══ 查不了 PR 时的本地判定 ═══

/// 远端主分支的 remote-tracking 引用：优先 origin/HEAD 指向的那个，没有就试 origin/main、origin/master。
/// 只认远端引用不认本地 main：本地 main 上可能有没推的合并，删了 worktree 东西就只剩本机一份。
fn remote_default_ref(top: &Path) -> Option<String> {
    if let Some(r) =
        git(top, &["symbolic-ref", "-q", "refs/remotes/origin/HEAD"]).filter(|r| !r.is_empty())
    {
        return Some(r);
    }
    ["refs/remotes/origin/main", "refs/remotes/origin/master"]
        .into_iter()
        .find(|r| git(top, &["rev-parse", "-q", "--verify", r]).is_some())
        .map(str::to_string)
}

/// 每个仓库最多 5 分钟 fetch 一次主分支：清理列表一次会判很多个 worktree，它们共用同一个仓库，
/// 不能每个都联网一次。
static LAST_FETCH: std::sync::Mutex<
    Option<std::collections::HashMap<PathBuf, std::time::Instant>>,
> = std::sync::Mutex::new(None);
const FETCH_EVERY: std::time::Duration = std::time::Duration::from_secs(300);
const FETCH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// 先把远端主分支拉到最新，免得刚在网页上合并的 PR 被判成没合并。失败或超时就用本地已有的引用：
/// 判错只会偏向「没合并」（引用旧了只会少认，不会多认），不会误删。
fn refresh_default_ref(common: &Path, top: &Path, reference: &str) {
    let key = PathBuf::from(norm(common));
    {
        let mut guard = LAST_FETCH.lock().unwrap_or_else(|e| e.into_inner());
        let map = guard.get_or_insert_with(Default::default);
        if map.get(&key).is_some_and(|t| t.elapsed() < FETCH_EVERY) {
            return;
        }
        map.insert(key, std::time::Instant::now());
    }
    let Some(branch) = reference.strip_prefix("refs/remotes/origin/") else {
        return;
    };
    let Ok(mut child) = command("git")
        .arg("-C")
        .arg(top)
        .args(["fetch", "--quiet", "--no-tags", "origin", branch])
        // 没有凭据时别卡在命令行密码提示上：这里没有终端可以输。
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        return;
    };
    let start = std::time::Instant::now();
    while start.elapsed() < FETCH_TIMEOUT {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => return,
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// 本地判断 HEAD 的内容是不是已经全部在远端主分支里。三种合并都要认：
/// 1. 快进或普通合并：HEAD 是主分支的祖先；
/// 2. rebase 合并：每个提交在主分支上都有 patch-id 相同的提交（`git cherry` 全是 `-`）；
/// 3. squash 合并：先试 `merge-tree`（合进去结果不变就算合并过），再退回把 merge-base 到 HEAD
///    整条压成一个临时提交、比 patch-id（git-delete-squashed 的做法）。
///
/// 任何一步 git 失败都返回 Unavailable，按「判断不了」处理。
pub(crate) fn local_merge_check(common: &Path, top: &Path) -> PrLookup {
    let Some(base) = remote_default_ref(top) else {
        return PrLookup::Unavailable;
    };
    refresh_default_ref(common, top, &base);
    if git(top, &["merge-base", "--is-ancestor", "HEAD", &base]).is_some() {
        return PrLookup::LocalMerged;
    }
    // 把分支合进主分支，结果树和主分支的树一模一样，说明分支没有主分支里还缺的东西。
    // 主分支在分支改动附近也改过时，下面的 patch-id 比对认不出 squash（做空实测：3 行内有改动就漏判），
    // merge-tree 按三方合并算，认得出。git 2.38 之前没有 --write-tree，失败就往下走老办法。
    if let (Some(merged), Some(base_tree)) = (
        git(top, &["merge-tree", "--write-tree", &base, "HEAD"]),
        git(top, &["rev-parse", &format!("{base}^{{tree}}")]),
    ) {
        // 有冲突时 merge-tree 退出码非 0，git() 已返回 None；成功时第一行是结果树。
        if merged.lines().next() == Some(base_tree.as_str()) {
            return PrLookup::LocalMerged;
        }
    }
    let Some(cherry) = git(top, &["cherry", &base, "HEAD"]) else {
        return PrLookup::Unavailable;
    };
    if !cherry.is_empty() && cherry.lines().all(|l| l.starts_with('-')) {
        return PrLookup::LocalMerged;
    }
    let (Some(mb), Some(tree)) = (
        git(top, &["merge-base", &base, "HEAD"]),
        git(top, &["rev-parse", "HEAD^{tree}"]),
    ) else {
        return PrLookup::Unavailable;
    };
    // commit-tree 只往对象库里写一个没人引用的提交，不动任何分支，gc 时自然回收。
    let Some(squashed) = git(
        top,
        &[
            // 没配 user.name 的机器上 commit-tree 会直接失败，临时给一个身份，只用来算 patch-id。
            "-c",
            "user.name=meowo",
            "-c",
            "user.email=meowo@localhost",
            "commit-tree",
            &tree,
            "-p",
            &mb,
            "-m",
            "meowo squash probe",
        ],
    ) else {
        return PrLookup::Unavailable;
    };
    match git(top, &["cherry", &base, &squashed]) {
        Some(out) if out.starts_with('-') => PrLookup::LocalMerged,
        Some(_) => PrLookup::LocalNotMerged,
        None => PrLookup::Unavailable,
    }
}

// ═══ 合进别的远端分支 ═══

/// 每个远端最多 5 分钟问一次它此刻有哪些分支（`git ls-remote --heads`）。键是（公共 .git 目录, 远端名）。
type RemoteHeads = std::collections::HashMap<String, String>;
/// （公共 .git 目录, 远端名）→（问的时刻, 远端分支；问不到为 None）。
type RemoteHeadsCache =
    std::collections::HashMap<(PathBuf, String), (std::time::Instant, Option<RemoteHeads>)>;
pub(crate) static REMOTE_HEADS: std::sync::Mutex<Option<RemoteHeadsCache>> =
    std::sync::Mutex::new(None);

/// 在 `dir` 里跑一条联网的 git 命令，最多等 [`FETCH_TIMEOUT`]。成功返回 stdout，失败或超时返回 None。
/// 输出边读边收（分支多时 ls-remote 的输出会塞满管道，不读的话子进程卡住，只能等超时）。
fn git_net(dir: &Path, args: &[&str]) -> Option<String> {
    use std::io::Read;
    let mut child = command("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        // 没有凭据时别卡在命令行密码提示上：后台没有终端可以输。
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if start.elapsed() < FETCH_TIMEOUT => {
                std::thread::sleep(std::time::Duration::from_millis(50))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let out = reader.join().ok()?;
    status
        .filter(|s| s.success())
        .map(|_| String::from_utf8_lossy(&out).into_owned())
}

/// 远端此刻的分支 → 提交。问不到（离线、没权限、超时）返回 None，调用方按「核实不了」处理。
fn remote_heads(common: &Path, top: &Path, remote: &str) -> Option<RemoteHeads> {
    let key = (PathBuf::from(norm(common)), remote.to_string());
    {
        let guard = REMOTE_HEADS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, heads)) = guard.as_ref().and_then(|m| m.get(&key)) {
            if at.elapsed() < FETCH_EVERY {
                return heads.clone();
            }
        }
    }
    let heads = git_net(top, &["ls-remote", "--heads", remote]).map(|out| {
        out.lines()
            .filter_map(|l| l.split_once('\t'))
            .filter_map(|(sha, r)| {
                r.strip_prefix("refs/heads/")
                    .map(|b| (b.to_string(), sha.trim().to_string()))
            })
            .collect::<RemoteHeads>()
    });
    REMOTE_HEADS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(Default::default)
        .insert(key, (std::time::Instant::now(), heads.clone()));
    heads
}

/// HEAD 被哪个**别的**远端分支包含，并且那个分支此刻还在远端、远端的提交仍包含 HEAD。
/// 返回 `origin/sprint/integrate` 这样的名字。
///
/// - 不算自己的上游和同名远端分支：那只说明推过，不说明合进了别处（推了但没开 PR 的工作不能删）。
/// - 只看本地 remote-tracking 引用不够：远端分支已被删、本地 `git fetch --prune` 没跑过时，
///   引用还在但远端已经没有了，删掉本地分支后提交只剩这条陈旧引用撑着。所以要问远端此刻的状态。
/// - 远端分支往前走了、新提交本地还没有时，拉一次那个分支再比。
/// - 只认集成类分支（[`integration_branch`]）。叠放开发时从它拉出去的下一层分支、换名推上去的备份，
///   也都包含 HEAD，但它本身并没有合进去（第一轮做空验证复现）。
/// - `pr_known` 为 false（平台查不了 PR）时，分支自己还在远端就不认：可能挂着开着的 PR。
pub(crate) fn remote_containing(common: &Path, top: &Path, pr_known: bool) -> Option<String> {
    let branch = git(top, &["symbolic-ref", "--short", "-q", "HEAD"]).filter(|b| !b.is_empty())?;
    let head = git(top, &["rev-parse", "HEAD"])?;
    let upstream = git(
        top,
        &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
    );
    let own_remote = upstream
        .as_deref()
        .and_then(|u| u.split_once('/'))
        .map_or("origin", |(r, _)| r);
    // 远端默认分支名。没设 `<remote>/HEAD` 时退回 main、master。
    let default_of = |remote: &str| {
        git(
            top,
            &["symbolic-ref", "--short", "-q", &format!("refs/remotes/{remote}/HEAD")],
        )
        .and_then(|d| d.strip_prefix(&format!("{remote}/")).map(str::to_string))
        .or_else(|| {
            ["main", "master"]
                .into_iter()
                .find(|b| {
                    git(top, &["rev-parse", "-q", "--verify", &format!("refs/remotes/{remote}/{b}")])
                        .is_some()
                })
                .map(str::to_string)
        })
    };
    // 自己就是集成分支（开在 develop 上的常驻 worktree）：被 release/* 包含不说明它用完了。
    if integration_branch(&branch, default_of(own_remote).as_deref()) {
        return None;
    }
    // 刚从集成分支拉出、自己还没提交过（reflog 只有「Created from」一条）：被包含只因为还没开工。
    let reflog = git(top, &["reflog", "show", "--format=%gs", &format!("refs/heads/{branch}")])?;
    let entries: Vec<&str> = reflog.lines().filter(|l| !l.trim().is_empty()).collect();
    if entries.len() == 1 && entries[0].starts_with("branch: Created from") {
        return None;
    }
    // 自己的远端分支只认同名的那条。从 origin/sprint/integrate 拉出的分支，git 默认把上游设成集成分支，
    // 那不是「自己的」，照常参与包含判定（之前把它跳过了，合进去也永远认不出）。
    if !pr_known && remote_heads(common, top, own_remote)?.contains_key(branch.as_str()) {
        return None; // 查不了 PR，自己的分支还在远端：可能挂着开着的 PR。问不到远端也不认。
    }
    let refs = git(
        top,
        &[
            "for-each-ref",
            "--contains",
            "HEAD",
            "--format=%(refname)",
            "refs/remotes",
        ],
    )?;
    let mut integration = Vec::new();
    let mut others = Vec::new();
    for full in refs.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let Some(short) = full.strip_prefix("refs/remotes/") else {
            continue;
        };
        let Some((remote, rbranch)) = short.split_once('/') else {
            continue;
        };
        if rbranch == "HEAD" || rbranch == branch {
            continue;
        }
        let default = default_of(remote);
        if integration_branch(rbranch, default.as_deref()) {
            integration.push((short, remote, rbranch, default));
        } else if !deploy_branch(rbranch) {
            others.push((remote, rbranch, default));
        }
    }
    // 算「别的工作」时要排除的提交：远端此刻的主分支，和还没包含 HEAD 的其他集成分支
    // （同步主分支、同步冲刺线带进来的提交不算别的工作）。用远端此刻的提交，不用本地可能过时的引用；
    // 本地没有就拉一次，拉不到就不排除这一条。
    let exclude_of = |remote: &str, default: &Option<String>, except: &str| -> Vec<String> {
        let Some(heads) = remote_heads(common, top, remote) else {
            return Vec::new();
        };
        let default = default.clone().or_else(|| {
            ["main", "master", "trunk", "develop"]
                .into_iter()
                .find(|b| heads.contains_key(*b))
                .map(str::to_string)
        });
        let mut out = Vec::new();
        for (name, tip) in &heads {
            if name == except || !integration_branch(name, default.as_deref()) {
                continue;
            }
            let local = git(top, &["cat-file", "-e", &format!("{tip}^{{commit}}")]).is_some()
                || (git_net(top, &["fetch", "--quiet", "--no-tags", remote, name]).is_some()
                    && git(top, &["cat-file", "-e", &format!("{tip}^{{commit}}")]).is_some());
            if !local {
                continue;
            }
            let is_default = default.as_deref() == Some(name.as_str());
            if is_default || git(top, &["merge-base", "--is-ancestor", "HEAD", tip]).is_none() {
                out.push(tip.clone());
            }
        }
        out
    };
    // 上游排最前：从它拉出来就是认它当基线，合回去就是用完了。
    integration.sort_by_key(|(short, ..)| upstream.as_deref() != Some(*short));
    let mut found = None;
    for (short, remote, rbranch, default) in integration {
        let is_upstream = upstream.as_deref() == Some(short);
        let Some(heads) = remote_heads(common, top, remote) else {
            continue;
        };
        let Some(live) = heads.get(rbranch) else {
            continue; // 远端已经没有这个分支了
        };
        // 主分支本身不排除；别的集成分支排除主分支和其他集成分支上已有的提交。
        let exclude = if default.as_deref() == Some(rbranch) {
            Vec::new()
        } else {
            exclude_of(remote, &default, rbranch)
        };
        // 上游（从它拉出来的）包含 HEAD 就算合回去了，快进合并也认得出。
        // 别的集成分支还要上面有别的工作：只有从 HEAD 长出来的提交的，是叠放在它上面的分支，
        // 名字再像集成分支（integration/stripe）也不算合进去了。快进合并进非上游的分支因此认不出（安全侧）。
        let merged = || {
            git(top, &["merge-base", "--is-ancestor", "HEAD", live]).is_some()
                && (is_upstream || has_other_work(top, live, &exclude) == Some(true))
        };
        // 远端提交本地没有：拉一次再比。拉不到就算了，不当成包含。
        if merged()
            || (git(top, &["cat-file", "-e", &format!("{live}^{{commit}}")]).is_none()
                && git_net(top, &["fetch", "--quiet", "--no-tags", remote, rbranch]).is_some()
                && merged())
        {
            found = Some((short.to_string(), live.clone()));
            break;
        }
    }
    let (name, integration_tip) = found?;
    if !pr_known {
        // 查不了 PR 时，远端还有只叠在它上面的分支（换名推的评审分支、下一层功能分支），
        // 可能挂着开着的 PR 或还在开发：不认。这两种不挡：带着别的工作的；
        // 和集成分支的分叉点不是 HEAD 的（合并之后才从集成分支拉出来的）。
        for (remote, rbranch, default) in others {
            let Some(live) = remote_heads(common, top, remote)?.get(rbranch).cloned() else {
                continue;
            };
            if has_other_work(top, &live, &exclude_of(remote, &default, rbranch)) == Some(true) {
                continue;
            }
            if git(top, &["merge-base", &live, &integration_tip]).is_some_and(|mb| mb != head) {
                continue;
            }
            return None;
        }
    }
    Some(name)
}

/// `tip` 上有没有不是从 HEAD 长出来的提交（别的分支合进来的、HEAD 合进去之前就有的）。
/// 叠放分支、换名备份上的提交全都从 HEAD 长出来，返回 false。`exclude` 里这些提交上已有的不算
/// （主分支、别的集成分支：同步它们带进来的不算别的工作）。本地没有这个提交时返回 None。
fn has_other_work(top: &Path, tip: &str, exclude: &[String]) -> Option<bool> {
    let range = format!("HEAD..{tip}");
    let not: Vec<String> = exclude.iter().map(|e| format!("^{e}")).collect();
    let count = |ancestry: bool| -> Option<u64> {
        let mut args = vec!["rev-list", "--count"];
        if ancestry {
            // 只算 HEAD 的后代（git 2.38+；更老的 git 不认这个写法，命令失败，按认不出处理）。
            args.push("--ancestry-path=HEAD");
        }
        args.push(&range);
        args.extend(not.iter().map(String::as_str));
        git(top, &args)?.trim().parse().ok()
    };
    Some(count(false)? > count(true)?)
}

/// 部署分支（beta、prod、deploy/* 等）：常从当前状态直接推上去，提交和某个子分支一样，
/// 但不是评审分支也不是开发线。既不算集成分支，也不挡清理。
fn deploy_branch(name: &str) -> bool {
    const NAMES: &[&str] = &[
        "alpha", "beta", "canary", "gh-pages", "nightly", "next", "preview", "prod", "production",
        "qa", "stable", "test", "testing", "uat",
    ];
    NAMES.contains(&name)
        || ["deploy/", "env/", "environments/"].iter().any(|p| name.starts_with(p))
}

/// 集成类分支：远端默认分支、常见主干名、`release/*`，以及某一段正好是 integrate / integration / integ
/// 的分支（如 `sprint/integrate`）。第一段是 feat、fix 这类功能前缀的不算（`feat/integrate-stripe`、
/// `feature/integration` 是功能分支）。只有合进这些分支才算「合进了别处」。
fn integration_branch(name: &str, default: Option<&str>) -> bool {
    const NAMES: &[&str] = &["main", "master", "trunk", "develop", "development", "dev", "staging"];
    const SEGMENTS: &[&str] = &["integrate", "integration", "integ"];
    const WORK_PREFIXES: &[&str] = &[
        "feat", "feature", "features", "fix", "bugfix", "hotfix", "wip", "backup", "chore", "docs",
        "refactor", "test", "tests", "exp", "experiment", "spike", "tmp", "temp",
    ];
    if default == Some(name) || NAMES.contains(&name) {
        return true;
    }
    let first = name.split('/').next().unwrap_or_default();
    if first == "release" || first == "releases" {
        return name.contains('/');
    }
    if WORK_PREFIXES.contains(&first) {
        return false;
    }
    name.split('/').any(|seg| SEGMENTS.contains(&seg))
}

/// 清掉这个仓库的远端分支缓存。删除前复查用：要的是此刻的远端，不是几分钟前的。
pub(crate) fn forget_remote_heads(common: &Path) {
    let key = PathBuf::from(norm(common));
    if let Some(map) = REMOTE_HEADS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        map.retain(|(c, _), _| *c != key);
    }
}

/// worktree 根目录与公共 .git 目录。不在 git 里返回 None。
struct Layout {
    top: PathBuf,
    common: PathBuf,
    linked: bool,
}

fn layout(dir: &Path) -> Option<Layout> {
    let top = PathBuf::from(git(dir, &["rev-parse", "--show-toplevel"])?);
    let git_dir = abs_from(dir, &git(dir, &["rev-parse", "--git-dir"])?);
    let common = abs_from(dir, &git(dir, &["rev-parse", "--git-common-dir"])?);
    let linked = norm(&git_dir) != norm(&common);
    Some(Layout {
        top,
        common,
        linked,
    })
}

fn abs_from(base: &Path, p: &str) -> PathBuf {
    let path = PathBuf::from(p);
    if path.is_absolute() {
        path
    } else {
        base.join(path)
    }
}

/// 路径比较口径：正斜杠、去尾斜杠；Windows 不分大小写。dunce 去掉 `\\?\` 前缀。
pub(crate) fn norm(p: &Path) -> String {
    let resolved = dunce::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let s = resolved
        .to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_string();
    if cfg!(target_os = "windows") {
        s.to_lowercase()
    } else {
        s
    }
}

/// `child` 是否就是 `root` 或在它里面（两者都已 [`norm`] 过）。
pub(crate) fn is_under(child: &str, root: &str) -> bool {
    child == root || child.starts_with(&format!("{root}/"))
}

/// 读不到 worktree 列表时当作「锁着」：查不清楚就不删。
fn is_locked(common: &Path, top: &Path) -> bool {
    let Some(list) = git_repo(common, &["worktree", "list", "--porcelain"])
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    else {
        return true;
    };
    let want = norm(top);
    let mut current: Option<String> = None;
    for line in list.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            current = Some(norm(Path::new(p)));
        } else if (line == "locked" || line.starts_with("locked "))
            && current.as_deref() == Some(want.as_str())
        {
            return true;
        }
    }
    false
}

/// 已初始化子模块的绝对路径（递归）。`foreach` 跳过没初始化的；每行一个路径，带空格也不会被切开。
/// 命令失败返回 None。
fn submodule_dirs(top: &Path) -> Option<Vec<PathBuf>> {
    let list = git(
        top,
        &[
            "submodule",
            "foreach",
            "--quiet",
            "--recursive",
            "git rev-parse --show-toplevel",
        ],
    )?;
    Some(
        list.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(PathBuf::from)
            .collect(),
    )
}

/// 每个子模块：HEAD 必须在它的远端分支里（不管父仓库记录的是不是同一个提交——父仓库干净时
/// 子模块里也可能有只在本地的提交，做空验证复现过），工作区必须干净。任何一步查不清楚都算 Unpushed。
///
/// 不只看 HEAD：在 linked worktree 里初始化的子模块，整个仓库放在 `.git/worktrees/<id>/modules/`
/// 下，`git worktree remove` 会连它的所有本地分支和 stash 一起删（第二轮做空验证复现：
/// 侧分支上的本地提交和 stash 删后在哪都找不到）。所以每个本地分支都要在远端找得到，且不能有 stash。
fn submodule_state(subs: &[PathBuf]) -> SubmoduleState {
    let mut worst = SubmoduleState::Clean;
    for sub in subs {
        let Some(heads) = git(
            sub,
            &["for-each-ref", "--format=%(objectname)", "refs/heads"],
        ) else {
            return SubmoduleState::Unpushed;
        };
        let tips =
            std::iter::once("HEAD").chain(heads.lines().map(str::trim).filter(|l| !l.is_empty()));
        for tip in tips {
            match git(sub, &["branch", "-r", "--contains", tip]) {
                Some(s) if !s.is_empty() => {}
                _ => return SubmoduleState::Unpushed,
            }
        }
        match git(sub, &["stash", "list"]) {
            Some(s) if s.is_empty() => {}
            _ => return SubmoduleState::Unpushed,
        }
        match git(sub, &["status", "--porcelain", "--untracked-files=all"]) {
            Some(s) if s.is_empty() => {}
            Some(_) => worst = SubmoduleState::Dirty,
            None => return SubmoduleState::Unpushed,
        }
    }
    worst
}

/// worktree 里嵌套的仓库和 worktree：除了自己的 `.git` 和已初始化子模块之外，任何位置出现
/// `.git`（目录或文件）都算。不跟进链接（链接指向的是别处的东西，不会被删）。
/// 读目录出错时返回 u32::MAX：查不清楚就不删。
fn count_nested_repos(top: &Path, subs: &[PathBuf]) -> u32 {
    let skip: Vec<String> = subs.iter().map(|p| norm(p)).collect();
    let mut count = 0u32;
    let mut stack = vec![top.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return u32::MAX;
        };
        for entry in entries {
            let Ok(entry) = entry else { return u32::MAX };
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                return u32::MAX;
            };
            if is_link(&meta) {
                continue;
            }
            if entry.file_name() == ".git" {
                if dir != top && !skip.contains(&norm(&dir)) {
                    count += 1;
                }
                continue; // 不进 .git 目录本身
            }
            if meta.is_dir() {
                stack.push(path);
            }
        }
    }
    count
}

/// 被 skip-worktree（`S`）或 assume-unchanged（小写标记）的文件数：它们的改动 status 看不见。
fn hidden_changes(top: &Path) -> u32 {
    let Some(list) = git(top, &["ls-files", "-v"]) else {
        return u32::MAX;
    };
    list.lines()
        .filter(|l| {
            l.chars()
                .next()
                .is_some_and(|c| c == 'S' || c.is_ascii_lowercase())
        })
        .count() as u32
}

/// 未提交改动数 / 未跟踪文件数。显式 `--untracked-files=all`：用户把 status.showUntrackedFiles
/// 设成 no 时，新文件不会出现在默认输出里。子模块内容单独看（[`submodule_state`]），
/// 但子模块指针变了要算作改动（`=dirty` 只忽略子模块里的脏内容）。
fn worktree_changes(top: &Path) -> (u32, u32) {
    let Some(list) = git(
        top,
        &[
            "status",
            "--porcelain",
            "--ignore-submodules=dirty",
            "--untracked-files=all",
        ],
    ) else {
        return (u32::MAX, 0); // 读不到状态就当脏的：宁可不删
    };
    let mut dirty = 0;
    let mut untracked = 0;
    for line in list.lines().filter(|l| !l.is_empty()) {
        if line.starts_with("??") {
            untracked += 1;
        } else {
            dirty += 1;
        }
    }
    (dirty, untracked)
}

/// 本地 HEAD 必须等于 PR 的 head 提交或是它的祖先：PR 合并时远端拿到的就是这个提交，
/// 本地没有多出来的东西。不再用「某个远端分支包含 HEAD」兜底——分支名沿用旧名时，平台会
/// 拿到旧的已合并 PR，那时 HEAD 往往也在远端（刚推的新提交），兜底会把没合并的工作判成可删。
fn has_unpushed(top: &Path, pr: &PrLookup, contained: bool) -> bool {
    // 本地判定已合并时，HEAD 的内容已经在远端主分支里（判定本身就是拿 HEAD 比的），删了不丢东西。
    if *pr == PrLookup::LocalMerged {
        return false;
    }
    // 被别的远端分支包含：判定时已经核对过远端此刻的提交包含 HEAD。
    if contained && !matches!(pr, PrLookup::Found { .. }) {
        return false;
    }
    let PrLookup::Found { head_oid, .. } = pr else {
        return true;
    };
    let Some(head) = git(top, &["rev-parse", "HEAD"]) else {
        return true;
    };
    !(head.eq_ignore_ascii_case(head_oid)
        || git(top, &["merge-base", "--is-ancestor", "HEAD", head_oid]).is_some())
}

fn gather_facts(lay: &Layout, other_sessions: u32, pr_lookup: &dyn Fn(&Path) -> PrLookup) -> Facts {
    let top = &lay.top;
    let branch = git(top, &["symbolic-ref", "--short", "-q", "HEAD"]).filter(|b| !b.is_empty());
    let mut facts = Facts {
        linked_worktree: lay.linked,
        branch,
        other_sessions,
        pr: PrLookup::Unavailable,
        nested: 0,
        submodules: SubmoduleState::Clean,
        hidden: 0,
        dirty: 0,
        untracked: 0,
        unpushed: false,
        locked: false,
        contained_in: None,
    };
    // 前面的条件不满足就不往下查：查 PR 要联网，没必要对主检出也问一遍。
    // 注意不能拿 evaluate 判断——此时 pr 还是默认的 Unavailable，会直接短路掉 PR 查询。
    if !facts.linked_worktree || facts.branch.is_none() || facts.other_sessions > 0 {
        return facts;
    }
    facts.locked = is_locked(&lay.common, top);
    facts.pr = pr_lookup(top);
    let pr_known = facts.pr != PrLookup::Unavailable;
    if facts.pr == PrLookup::Unavailable {
        facts.pr = local_merge_check(&lay.common, top);
    }
    if matches!(
        facts.pr,
        PrLookup::Unavailable | PrLookup::NoPr | PrLookup::LocalNotMerged
    ) && !facts.locked
    {
        facts.contained_in = remote_containing(&lay.common, top, pr_known);
    }
    if evaluate(&facts).is_some() {
        return facts;
    }
    match submodule_dirs(top) {
        Some(subs) => {
            facts.nested = count_nested_repos(top, &subs);
            facts.submodules = submodule_state(&subs);
        }
        // 连子模块都列不出来（比如 `git add` 了一个嵌套仓库却没有 .gitmodules 映射）：
        // 里面可能有只在本地的提交，按不能删处理。
        None => facts.submodules = SubmoduleState::Unpushed,
    }
    facts.hidden = hidden_changes(top);
    (facts.dirty, facts.untracked) = worktree_changes(top);
    facts.unpushed = has_unpushed(top, &facts.pr, facts.contained_in.is_some());
    facts
}

/// 一个目录的完整结论。`other_sessions`：除这条会话外，还有几个未归档会话在这个 worktree 里——
/// 要先知道 worktree 根目录才能数，所以传一个回调。
pub(crate) fn status_for_dir(
    dir: &Path,
    other_sessions: &dyn Fn(&str) -> u32,
    pr_lookup: &dyn Fn(&Path) -> PrLookup,
) -> WorktreeStatusDto {
    let refuse = |path: Option<String>, reason: &str| WorktreeStatusDto {
        path,
        branch: None,
        pr_number: None,
        eligible: false,
        reason: Some(reason.to_string()),
        count: None,
        ignored: Vec::new(),
        contained_in: None,
    };
    if !dir.is_dir() {
        return refuse(Some(dir.to_string_lossy().into_owned()), "dir_missing");
    }
    let Some(lay) = layout(dir) else {
        return refuse(Some(dir.to_string_lossy().into_owned()), "not_repo");
    };
    let facts = gather_facts(&lay, other_sessions(&norm(&lay.top)), pr_lookup);
    let verdict = evaluate(&facts);
    // 只在可删时才列：不可删时用户看到的是原因，这份清单只服务于删除前的确认框。
    let ignored = if verdict.is_none() {
        notable_ignored(&lay.top)
    } else {
        Vec::new()
    };
    WorktreeStatusDto {
        path: Some(dunce::simplified(&lay.top).to_string_lossy().into_owned()),
        branch: facts.branch.clone(),
        pr_number: match facts.pr {
            PrLookup::Found { number, .. } => Some(number),
            _ => None,
        },
        eligible: verdict.is_none(),
        reason: verdict.map(|(r, _)| r.to_string()),
        count: verdict.and_then(|(_, c)| c),
        ignored,
        // 只在它真的是「算合并」的依据时才给（PR 已合并时说「合进了某分支」反而误导）。
        contained_in: facts.contained_in.clone().filter(|_| {
            matches!(
                facts.pr,
                PrLookup::Unavailable | PrLookup::NoPr | PrLookup::LocalNotMerged
            )
        }),
    }
}

/// 构建产物和依赖目录：被忽略很正常，删了能重新生成，不必在确认框里吓人。
pub(crate) const REBUILDABLE: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "dist-mobile",
    "build",
    "out",
    ".next",
    ".nuxt",
    ".turbo",
    ".cache",
    ".parcel-cache",
    ".svelte-kit",
    ".venv",
    "venv",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    "coverage",
    ".gradle",
    ".dart_tool",
    "bin",
    "obj",
];

/// 被 git 忽略、但不是构建产物的文件（如 `.env`、`CLAUDE.local.md`、`.lead/`）：判定里不算改动，
/// 删 worktree 时会一起没掉，而且只在本地、哪儿都找不回来（第二轮做空验证提出）。
/// 列给确认框看，不静默删。最多 20 条；查不出来返回空（不影响判定，只少一句提醒）。
fn notable_ignored(top: &Path) -> Vec<String> {
    // 有歧义的目录名（bin/、out/ 等）按主检出判断，和自动清理用同一个标准。
    let main = crate::wtnew::origin::origin_root_of(top);
    ignored_entries(top)
        .unwrap_or_default()
        .into_iter()
        .filter(|rel| !auto::rebuildable_here(rel, main.as_deref()))
        .take(20)
        .collect()
}

/// 全部被 git 忽略的条目（目录以 `/` 结尾）。查不出来返回 None。
pub(crate) fn ignored_entries(top: &Path) -> Option<Vec<String>> {
    let list = git(
        top,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
        ],
    )?;
    Some(
        list.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect(),
    )
}

// ═══ 占用进程 ═══

/// 当前目录或可执行文件落在 `root` 里的进程（不含本进程）。
///
/// 不按命令行匹配（2026-11-09 真机探针实测）：命令行里「提到」这个路径的进程并不一定在用它——
/// 探针自己的 shell 就因为环境变量里写着路径被列成了占用者，用户在确认框里看到一串 bash.exe，
/// 很可能顺手把无关的终端结束掉。真正占着目录的进程，当前目录就在里面；漏掉的还有改名试探兜底。
pub(crate) fn processes_using(root: &Path) -> Vec<WorktreeProcessDto> {
    processes_using_in(scan_processes(), root)
}

/// 同 [`processes_using`]，但用现成的进程快照：自动清理一轮要看很多个目录，进程只扫一遍。
pub(crate) fn processes_using_in(procs: Vec<ProcInfo>, root: &Path) -> Vec<WorktreeProcessDto> {
    let root = norm(root);
    let me = std::process::id();
    let mut out: Vec<WorktreeProcessDto> = procs
        .into_iter()
        .filter(|p| p.pid != me)
        .filter(|p| {
            p.paths.iter().any(|path| {
                let n = path.replace('\\', "/").trim_end_matches('/').to_string();
                let n = if cfg!(target_os = "windows") {
                    n.to_lowercase()
                } else {
                    n
                };
                // 进程当前目录是它自己设的原样字符串，可能是 8.3 短名（GitHub Windows 机器的
                // 临时目录就是 C:/Users/RUNNER~1/...），root 却经 canonicalize 成了长名，字符串
                // 对不上就漏掉占用进程（CI 实测）。带 `~` 的再按 root 同一套规则解析一次；只在
                // 对不上时才解析，不给每个进程都多一次系统调用。
                is_under(&n, &root) || (n.contains('~') && is_under(&norm(Path::new(path)), &root))
            })
        })
        .map(|p| WorktreeProcessDto {
            pid: p.pid,
            name: p.name,
        })
        .collect();
    out.sort_by_key(|p| p.pid);
    out.dedup_by_key(|p| p.pid);
    out
}

#[derive(Clone)]
pub(crate) struct ProcInfo {
    pid: u32,
    name: String,
    /// 当前目录 + 可执行文件路径。
    paths: Vec<String>,
}

#[cfg(target_os = "windows")]
pub(crate) fn scan_processes() -> Vec<ProcInfo> {
    crate::proc::snapshot_processes()
        .into_iter()
        .filter(|(pid, _)| *pid > 4)
        .map(|(pid, (_, name))| {
            let (cwd, image) = win_peb::read(pid);
            ProcInfo {
                pid,
                name,
                paths: cwd.into_iter().chain(image).collect(),
            }
        })
        .collect()
}

/// macOS：`lsof -d cwd` 拿每个进程的当前目录，`ps` 拿可执行文件路径。
#[cfg(not(target_os = "windows"))]
pub(crate) fn scan_processes() -> Vec<ProcInfo> {
    use std::collections::HashMap;
    let mut cwds: HashMap<u32, String> = HashMap::new();
    if let Ok(out) = command("lsof")
        .args(["-n", "-P", "-d", "cwd", "-F", "pn"])
        .output()
    {
        let mut pid = 0u32;
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            if let Some(p) = line.strip_prefix('p') {
                pid = p.parse().unwrap_or(0);
            } else if let Some(n) = line.strip_prefix('n') {
                cwds.insert(pid, n.to_string());
            }
        }
    }
    let mut out = Vec::new();
    if let Ok(ps) = command("ps")
        .args(["-axww", "-o", "pid=", "-o", "comm="])
        .output()
    {
        for line in String::from_utf8_lossy(&ps.stdout).lines() {
            let line = line.trim_start();
            let Some((pid, comm)) = line.split_once(char::is_whitespace) else {
                continue;
            };
            let Ok(pid) = pid.parse::<u32>() else {
                continue;
            };
            let comm = comm.trim().to_string();
            let name = comm.rsplit('/').next().unwrap_or(&comm).to_string();
            let mut paths = vec![comm];
            paths.extend(cwds.get(&pid).cloned());
            out.push(ProcInfo { pid, name, paths });
        }
    }
    out
}

/// 读别的进程的当前目录：PEB → RTL_USER_PROCESS_PARAMETERS。Windows 没有公开 API
/// 能拿到别的进程的当前目录，而「某个 shell cd 进了这个目录」恰恰是最常见的占用方式。
/// 只处理 64 位进程（偏移按 x64 布局）；32 位进程读出来是垃圾就丢掉——宁可漏报，
/// 漏掉的占用还有改名试探兜底。
#[cfg(target_os = "windows")]
mod win_peb {
    use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation};
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows_sys::Win32::System::Threading::{
        IsWow64Process, OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_INFORMATION,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
    };

    /// PROCESS_BASIC_INFORMATION 的 x64 布局。windows-sys 把它放在 Win32_System_Kernel 特性后面，
    /// 为一个结构体多开一整个特性不值得，按文档布局自己声明。
    #[repr(C)]
    struct BasicInfo {
        exit_status: i32,
        peb_base: usize,
        affinity: usize,
        base_priority: i32,
        unique_pid: usize,
        parent_pid: usize,
    }

    const PEB_PROCESS_PARAMETERS: usize = 0x20;
    const PARAMS_CURRENT_DIRECTORY: usize = 0x38;

    /// (当前目录, 可执行文件路径)
    pub(super) fn read(pid: u32) -> (Option<String>, Option<String>) {
        unsafe {
            let image = {
                let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                if h.is_null() {
                    None
                } else {
                    let mut buf = [0u16; 1024];
                    let mut len = buf.len() as u32;
                    let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0;
                    CloseHandle(h);
                    ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
                }
            };
            let h = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid);
            if h.is_null() {
                return (None, image);
            }
            let mut wow: i32 = 0;
            if IsWow64Process(h, &mut wow) == 0 || wow != 0 {
                CloseHandle(h);
                return (None, image);
            }
            let mut info: BasicInfo = std::mem::zeroed();
            let mut ret = 0u32;
            let status = NtQueryInformationProcess(
                h,
                ProcessBasicInformation,
                &mut info as *mut _ as *mut core::ffi::c_void,
                std::mem::size_of::<BasicInfo>() as u32,
                &mut ret,
            );
            if status < 0 || info.peb_base == 0 {
                CloseHandle(h);
                return (None, image);
            }
            let peb = info.peb_base;
            let params = read_usize(h, peb + PEB_PROCESS_PARAMETERS);
            let cwd = match params {
                Some(p) if p != 0 => read_unicode_string(h, p + PARAMS_CURRENT_DIRECTORY),
                _ => None,
            };
            CloseHandle(h);
            (cwd, image)
        }
    }

    unsafe fn read_bytes(h: *mut core::ffi::c_void, addr: usize, buf: &mut [u8]) -> bool {
        let mut got = 0usize;
        ReadProcessMemory(
            h,
            addr as *const core::ffi::c_void,
            buf.as_mut_ptr() as *mut core::ffi::c_void,
            buf.len(),
            &mut got,
        ) != 0
            && got == buf.len()
    }

    unsafe fn read_usize(h: *mut core::ffi::c_void, addr: usize) -> Option<usize> {
        let mut b = [0u8; 8];
        read_bytes(h, addr, &mut b).then(|| usize::from_le_bytes(b))
    }

    /// UNICODE_STRING：Length(u16) MaximumLength(u16) 填充(4) Buffer(ptr)。
    unsafe fn read_unicode_string(h: *mut core::ffi::c_void, addr: usize) -> Option<String> {
        let mut head = [0u8; 2];
        if !read_bytes(h, addr, &mut head) {
            return None;
        }
        let len = u16::from_le_bytes(head) as usize;
        if len == 0 || len > 65534 || !len.is_multiple_of(2) {
            return None;
        }
        let ptr = read_usize(h, addr + 8)?;
        if ptr == 0 {
            return None;
        }
        let mut raw = vec![0u8; len];
        if !read_bytes(h, ptr, &mut raw) {
            return None;
        }
        let wide: Vec<u16> = raw
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        Some(String::from_utf16_lossy(&wide))
    }
}

// ═══ 删除 ═══

/// 只拆链接、不进入链接目标地删掉 `dir` 里的所有链接（junction / 符号链接）。
/// worktree 里的 `node_modules` 常常是指向主仓库的 junction：跟进去删就把主仓库的依赖删了，
/// 不拆又会让 `git worktree remove` 删到一半失败、留下空壳（这次清理留了 40 个）。
pub(crate) fn unlink_links(dir: &Path) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)?;
        if is_link(&meta) {
            remove_link(&path, &meta)?;
        } else if meta.is_dir() {
            unlink_links(&path)?;
        }
    }
    Ok(())
}

/// 只认真正的链接：符号链接和 junction（标准库对这两种 name-surrogate 重解析点都报 is_symlink）。
/// 不看「带重解析属性」——OneDrive 的云文件、去重文件也带这个属性，它们是真内容，不是链接。
fn is_link(meta: &std::fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

/// 目录型链接（junction、目录符号链接）用 RemoveDirectory：只删链接本身，不碰目标。
#[cfg(target_os = "windows")]
fn remove_link(path: &Path, meta: &std::fs::Metadata) -> std::io::Result<()> {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
    if meta.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0 {
        std::fs::remove_dir(path)
    } else {
        std::fs::remove_file(path)
    }
}

#[cfg(not(target_os = "windows"))]
fn remove_link(path: &Path, _meta: &std::fs::Metadata) -> std::io::Result<()> {
    std::fs::remove_file(path)
}

/// 不跟进链接的递归删除。只用在 `git worktree remove` 已经成功、目录却还剩空壳的收尾上。
fn remove_tree_no_follow(dir: &Path) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let meta = std::fs::symlink_metadata(&path)?;
        if is_link(&meta) {
            remove_link(&path, &meta)?;
        } else if meta.is_dir() {
            remove_tree_no_follow(&path)?;
        } else {
            let mut perms = meta.permissions();
            if perms.readonly() {
                #[allow(clippy::permissions_set_readonly_false)]
                perms.set_readonly(false);
                let _ = std::fs::set_permissions(&path, perms);
            }
            std::fs::remove_file(&path)?;
        }
    }
    std::fs::remove_dir(dir)
}

/// 改名试探：目录里还有被打开的句柄（某个进程 cd 在里面、开着文件）时，Windows 拒绝改名。
/// 改得动就立刻改回去。这一步在动任何文件之前做，避免删到一半才发现删不动。
fn rename_probe(top: &Path) -> Result<(), String> {
    let name = top
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let probe = top.with_file_name(format!(".{name}.meowo-probe-{}", std::process::id()));
    std::fs::rename(top, &probe).map_err(|_| "worktree/busy".to_string())?;
    std::fs::rename(&probe, top).map_err(|e| format!("worktree/probe_restore: {e}"))
}

/// 原因码 → 结构化错误串。逐条写成字面量：前端 errors.ts 的对账测试要求每个匹配串
/// 在 Rust 源码里有字面出处，拼出来的串对不上账。
fn refusal_error(reason: &str) -> &'static str {
    match reason {
        "not_worktree" => "worktree/not_worktree",
        "not_repo" => "worktree/not_repo",
        "dir_missing" => "worktree/dir_missing",
        "detached" => "worktree/detached",
        "locked" => "worktree/locked",
        "shared_session" => "worktree/shared_session",
        "gh_unavailable" => "worktree/gh_unavailable",
        "no_pr" => "worktree/no_pr",
        "not_merged_local" => "worktree/not_merged_local",
        "pr_open" => "worktree/pr_open",
        "pr_closed" => "worktree/pr_closed",
        "nested_repo" => "worktree/nested_repo",
        "submodule_unpushed" => "worktree/submodule_unpushed",
        "submodule_dirty" => "worktree/submodule_dirty",
        "hidden_changes" => "worktree/hidden_changes",
        "dirty" => "worktree/dirty",
        "untracked" => "worktree/untracked",
        "unpushed" => "worktree/unpushed",
        _ => "worktree/not_repo",
    }
}

/// 删除主流程。有占用进程时：只有当它们全都在 `confirmed_pids`（用户在确认框里看过的那批）
/// 里，才结束它们继续删；否则什么都不动，返回此刻的占用清单让用户再确认一次——
/// 不能结束用户没看到名字的进程（比如两次调用之间刚在这个目录开的终端）。
///
/// `expected_top`：用户在确认框里看到的那个 worktree 目录。此刻重新解析出的目录和它对不上就拒绝——
/// 比如嵌套 worktree 上次删到一半、`.git` 没了，会话目录会被解析成外层 worktree，
/// 不能拿用户对内层的确认去删外层（第二轮做空验证推演）。
pub(crate) fn remove_dir_worktree(
    dir: &Path,
    expected_top: &str,
    other_sessions: &dyn Fn(&str) -> u32,
    pr_lookup: &dyn Fn(&Path) -> PrLookup,
    confirmed_pids: &[u32],
) -> Result<WorktreeRemovalDto, String> {
    // 删前复查要此刻的远端：清单可能是几分钟前列的，集成分支这期间可能被删了。
    if let Some(common) = auto::common_dir_of(dir) {
        forget_remote_heads(&common);
    }
    let status = status_for_dir(dir, other_sessions, pr_lookup);
    if !status.eligible {
        return Err(refusal_error(status.reason.as_deref().unwrap_or_default()).into());
    }
    let resolved = status.path.as_deref().map(|p| norm(Path::new(p)));
    if resolved != Some(norm(Path::new(expected_top))) {
        return Err("worktree/target_changed".into());
    }
    let lay = layout(dir).ok_or("worktree/not_repo")?;
    let top = lay.top.clone();
    let branch = status.branch.clone().ok_or("worktree/detached")?;

    let blockers = processes_using(&top);
    if !blockers.is_empty() {
        if !blockers.iter().all(|p| confirmed_pids.contains(&p.pid)) {
            return Ok(WorktreeRemovalDto {
                removed: false,
                blockers,
                branch_deleted: false,
            });
        }
        for p in &blockers {
            crate::proc::kill_pid(p.pid);
        }
        // 进程退出、句柄释放要一点时间。
        for _ in 0..20 {
            if processes_using(&top).is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    rename_probe(&top)?;
    unlink_links(&top).map_err(|e| format!("worktree/unlink_failed: {e}"))?;

    let top_s = top.to_string_lossy().into_owned();
    // 单个 --force：允许删掉被忽略的文件和含子模块的 worktree（干不干净上面已经查过）；
    // 不用两个 --force，被 lock 的 worktree 仍然会被拒绝。
    let out = git_repo(&lay.common, &["worktree", "remove", "--force", &top_s])
        .map_err(|e| format!("worktree/git_failed: {e}"))?;
    if !out.status.success() {
        // git 删不掉就停下报错，不自己动手递归删：那会绕过 git 自己的保护（锁定、找错仓库）。
        // 但 git 一旦开始删就不回头（源码注释原话 "there's no going back from here"），
        // 中途失败时目录多半已经少了文件：如实说，并 prune 掉悬空的 worktree 记录。分支不删。
        let _ = git_repo(&lay.common, &["worktree", "prune"]);
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if top.join(".git").exists() {
            return Err(format!("worktree/remove_failed: {stderr}"));
        }
        if top.exists() {
            return Err(format!("worktree/partial_removed: {stderr}"));
        }
        // 目录已经没了：git 报错但实际删完了，按成功收尾（继续删分支）。
    }
    // git 说删好了但还剩空壳（极少见，比如杀软刚放开句柄）：这时里面只可能是空目录。
    if top.exists() {
        remove_tree_no_follow(&top).map_err(|e| format!("worktree/remove_failed: {e}"))?;
    }
    let _ = git_repo(&lay.common, &["worktree", "prune"]);
    if top.exists() {
        return Err("worktree/still_exists".into());
    }
    // squash 合并后 `-d` 会认为没合并而拒绝；没推的提交上面已经排除，这里用 -D。
    let branch_deleted = git_repo(&lay.common, &["branch", "-D", &branch])
        .map(|o| o.status.success())
        .unwrap_or(false);
    Ok(WorktreeRemovalDto {
        removed: true,
        blockers: Vec::new(),
        branch_deleted,
    })
}

// ═══ Tauri 命令 ═══

/// 除 `exclude` 外，cwd 落在 `top` 里的未归档会话数。
fn count_other_sessions(db_path: &Path, exclude: &[i64], top: &str) -> u32 {
    let Ok(store) = super::open_store(db_path) else {
        return u32::MAX;
    };
    let Ok(rows) = store.unarchived_session_cwds() else {
        return u32::MAX;
    };
    rows.iter()
        .filter(|(id, _)| !exclude.contains(id))
        .filter(|(_, cwd)| is_under(&norm(Path::new(cwd)), top))
        .count() as u32
}

/// worktree 删掉之后的善后（只改标记、不删任何会话数据）：
/// - 目录里的会话都记下原项目，目录没了以后照样能给「在原项目新开会话」；
/// - 发起删除的会话若还没标记完成就顺手标上——它的目录已经没了，留在「进行中」只会是一张续不上的卡。
///   同目录的其他会话不用管：没标记完成的会话在用这个目录时，判定会以 shared_session 拒绝删除。
pub(crate) fn after_removal(
    store: &meowo_store::Store,
    session_id: i64,
    inside: &[i64],
    origin: Option<&Path>,
) {
    if let Some(origin) = origin {
        let origin = origin.to_string_lossy().replace('\\', "/");
        for &id in inside {
            let _ = store.set_session_origin_root(id, &origin);
        }
    }
    if store.session_header(session_id).is_ok_and(|h| !h.archived) {
        let _ = store.set_session_archived(session_id, true, super::now_ms());
    }
}

/// cwd 落在 `top` 里的全部会话（已完成与进行中）。
pub(crate) fn sessions_inside(store: &meowo_store::Store, top: &str) -> Vec<i64> {
    let top = norm(Path::new(top));
    store
        .archived_session_cwds()
        .into_iter()
        .chain(store.unarchived_session_cwds())
        .flatten()
        .filter(|(_, cwd)| is_under(&norm(Path::new(cwd)), &top))
        .map(|(id, _)| id)
        .collect()
}

fn session_dir(db_path: &Path, session_id: i64) -> Result<PathBuf, String> {
    let store = super::open_store(db_path)?;
    let cwd = store
        .session_cwd(session_id)
        .map_err(|e| e.to_string())?
        .filter(|c| !c.trim().is_empty())
        .ok_or("worktree/no_cwd")?;
    Ok(PathBuf::from(cwd))
}

#[tauri::command]
pub(crate) async fn worktree_status(
    state: State<'_, super::AppState>,
    session_id: i64,
) -> Result<WorktreeStatusDto, String> {
    let db_path = state.db_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let dir = session_dir(&db_path, session_id)?;
        Ok(status_for_dir(
            &dir,
            &|top| count_other_sessions(&db_path, &[session_id], top),
            &pr_lookup,
        ))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 删除会话所在的 worktree。只收会话 id、不收路径：手机端经远程桥调用时，能删的只有
/// 某个会话自己的 worktree，并且要过同一套判定。
#[tauri::command]
pub(crate) async fn remove_session_worktree(
    app: tauri::AppHandle,
    state: State<'_, super::AppState>,
    session_id: i64,
    expected_path: String,
    confirmed_pids: Vec<u32>,
) -> Result<WorktreeRemovalDto, String> {
    let db_path = state.db_path.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let dir = session_dir(&db_path, session_id)?;
        // 原项目和目录里有哪些会话都要在删之前算：删完 `.git` 文件没了，路径也规范化不了。
        let origin = crate::wtnew::origin::origin_root_of(&dir);
        let inside = super::open_store(&db_path)
            .map(|store| sessions_inside(&store, &expected_path))
            .unwrap_or_default();
        // 同一个 worktree 下其他已归档会话不算「在用」：它们本来就会跟着一起显示「目录已删除」。
        let result = remove_dir_worktree(
            &dir,
            &expected_path,
            &|top| count_other_sessions(&db_path, &[session_id], top),
            &pr_lookup,
            &confirmed_pids,
        );
        if matches!(&result, Ok(r) if r.removed) {
            if let Ok(store) = super::open_store(&db_path) {
                after_removal(&store, session_id, &inside, origin.as_deref());
            }
        }
        result
    })
    .await
    .map_err(|e| e.to_string())?;
    if matches!(&result, Ok(r) if r.removed) {
        super::watch::emit_board_changed(&app, "remove_worktree");
    }
    result
}

/// 批量清理清单：Meowo 知道的全部 worktree（任何会话目录所在仓库的 linked worktree，
/// 不论里面有没有会话），各附判定结果。见 [`auto::list_all`]。
#[tauri::command]
pub(crate) async fn list_cleanable_worktrees(
    state: State<'_, super::AppState>,
) -> Result<Vec<CleanableWorktreeDto>, String> {
    let db_path = state.db_path.clone();
    tauri::async_runtime::spawn_blocking(move || auto::list_all(&db_path))
        .await
        .map_err(|e| e.to_string())?
}

pub(crate) mod auto;
pub(crate) use auto::{remove_worktree_path, spawn_auto_clean};

#[cfg(test)]
mod tests;

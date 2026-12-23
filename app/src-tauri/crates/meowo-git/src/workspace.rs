//! 虚拟工作区（任务 20261205-virtual-workspace）：Meowo 里起的名字 + 一个或多个实体目录。
//!
//! 每个虚拟工作区在 `~/.meowo/workspaces/` 下有一个中枢目录，会话 cwd 就是它（决定 D2）。
//! 登记放在中枢目录旁边的 `<中枢目录名>.json`，不进数据库：hook、导入、对话宿主、终端里手动起的会话只要
//! cwd 是中枢目录就自动归到这个工作区（决定 D3），也省掉一次 schema 迁移（dev 与安装版共用 `~/.meowo`，
//! 版本门控出过事）。登记不放进中枢目录、只认工作区根下的中枢目录，见决定 D6。
//!
//! 为什么不用 junction 把实体目录挂进中枢目录：实测 ripgrep 默认不跟随 junction（`rg needle` 返回 2，
//! 加 `--follow` 才命中），Claude Code 的 Grep/Glob 搜不到代码。改为各家 CLI 的附加目录机制
//! （见 [`grant_dirs`] 与 `lead_runtime::dir_grant`），中枢目录里写一份 AGENTS.md 告诉 agent 有哪些目录。

use meowo_protocol::workspace::{manifest_path, WorkspaceDirDto, WorkspaceDto};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

pub use meowo_protocol::workspace::Manifest;

const NAME_MAX_CHARS: usize = 60;

// 宿主（另一个 crate）的单测也经 set_test_root 用沙箱根，那时本 crate 不是 test 编译，
// 所以门槛是 test-support 特性（宿主只在 dev-dependencies 打开），发行版里没有这个覆盖口。
#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static TEST_ROOT: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// 测试里把本线程的工作区根指到沙箱（不改进程环境变量，并行测试互不干扰）。
#[cfg(any(test, feature = "test-support"))]
pub fn set_test_root(root: Option<PathBuf>) {
    TEST_ROOT.with(|r| *r.borrow_mut() = root);
}

/// 所有中枢目录的父目录，与数据库同级（`MEOWO_DB` 指到别处时跟着走）。
pub fn root() -> PathBuf {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(r) = TEST_ROOT.with(|r| r.borrow().clone()) {
        return r;
    }
    crate::db_path().with_file_name(meowo_protocol::workspace::ROOT_DIR)
}

#[cfg(test)]
pub(crate) fn read_manifest(hub: &Path) -> Option<Manifest> {
    meowo_protocol::workspace::read_manifest(&root(), hub)
}

/// 这个 cwd 属于哪个虚拟工作区：（中枢目录, 名字）。
pub fn owner(cwd: &str) -> Option<(String, String)> {
    meowo_protocol::workspace::owner(&root(), cwd)
}

pub mod shared_rules;

/// 启动时要交给 agent 的实体目录：cwd 是中枢目录时，取登记里磁盘上还在的目录。
/// 新建与恢复都在启动时现读，编辑工作区后恢复旧会话就按新列表（验收 4）。
pub fn grant_dirs(cwd: Option<&str>) -> Vec<PathBuf> {
    grant_dirs_at(&root(), cwd)
}

/// 只读解析工作区当前合法的实体目录（不含刷新说明文件的副作用，供远程文件浏览鉴权等只读路径使用）。
fn resolve_grant_dirs(root: &Path, cwd: Option<&str>) -> Option<(Manifest, Vec<PathBuf>)> {
    let cwd = cwd.map(str::trim).filter(|c| !c.is_empty())?;
    let manifest = meowo_protocol::workspace::read_manifest(root, Path::new(cwd))?;
    // 启动时按建立时的同一套规则复核：登记文件万一被改（手动、或别的程序），越界的目录也不交出去、不预写信任。
    let dirs: Vec<_> = manifest
        .dirs
        .iter()
        .map(PathBuf::from)
        .filter(|p| p.is_dir() && dir_rule(p, root).is_ok())
        .collect();
    Some((manifest, dirs))
}

fn grant_dirs_at(root: &Path, cwd: Option<&str>) -> Vec<PathBuf> {
    let Some(cwd_str) = cwd.map(str::trim).filter(|c| !c.is_empty()) else {
        return Vec::new();
    };
    let Some((manifest, dirs)) = resolve_grant_dirs(root, Some(cwd_str)) else {
        return Vec::new();
    };
    shared_rules::refresh(root, Path::new(cwd_str), &manifest, &dirs);
    dirs
}

/// 远程文件浏览的根目录授权（2026-12-07 用户：会话目录及其子目录、挂载目录、会话相关的 worktree）。
/// 放行的「锚点」三类：会话 cwd、它作为虚拟工作区登记挂载的实体目录、`related` 给出的相关仓库
/// （git::related_roots：worktree、下层子仓库、挂载仓库的 worktree，与手机「更改」页同一份清单）。
/// 请求目录是某个锚点本身或其子目录才放行。返回规范化后的根，后续读盘不再信任客户端原始 cwd；
/// Agent 的可写权限不在这里隐式继承。
///
/// 锚点和请求目录都按真实目标过 file_dir_rule：Meowo 数据目录及其内部和上级、盘根、家目录不能当锚点，
/// 也不能被当成某个锚点的子目录读到（会话开在家目录时，`~/.ssh` 不因「是会话子目录」而放行）。
/// 唯一例外是合法 hub 本身（只含 Meowo 写的说明文件），只精确匹配、不放行其下子目录。
/// `related` 要起 git 进程，只在前两类都不命中时才算。
#[cfg(test)]
pub fn authorize_file_root(session_cwd: &str, cwd: &str) -> Result<PathBuf, String> {
    authorize_file_root_at(&root(), session_cwd, cwd, Vec::new)
}

pub fn authorize_file_root_at(
    root: &Path,
    session_cwd: &str,
    cwd: &str,
    related: impl FnOnce() -> Vec<String>,
) -> Result<PathBuf, String> {
    let denied = || "remote/not_session_dir".to_string();
    let session = std::fs::canonicalize(session_cwd).map_err(|_| denied())?;
    let requested = std::fs::canonicalize(cwd).map_err(|_| denied())?;
    let canonical_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let same = |left: &Path, right: &Path| {
        if cfg!(windows) {
            path_key(left) == path_key(right)
        } else {
            left == right
        }
    };
    // 按路径分量判断「在锚点内」：键带上结尾的 `/` 再比前缀，`C:/a/b` 不会放行 `C:/a/bc`。
    let within = |anchor: &Path| {
        let (anchor, target) = (path_key(anchor), path_key(&requested));
        target == anchor || target.starts_with(&format!("{anchor}/"))
    };
    let safe = |path: &Path| file_dir_rule(path, root, &canonical_root).is_ok();
    // 例外只给实际仍直接位于 workspaces 根下、且旁边 Manifest 有效的 hub。
    // 原始路径的 Manifest 不能替指向数据目录或别处的 hub 链接背书。
    let legitimate_hub = requested.parent().is_some_and(|parent| same(parent, &canonical_root))
        && meowo_protocol::workspace::read_manifest(&canonical_root, &requested).is_some();
    if legitimate_hub && same(&session, &requested) {
        return Ok(requested);
    }
    if !safe(&requested) {
        return Err(denied());
    }
    let anchored = |anchor: &Path| safe(anchor) && within(anchor);
    if anchored(&session)
        || resolve_grant_dirs(root, Some(session_cwd))
            .is_some_and(|(_, dirs)| dirs.iter()
            .any(|dir| std::fs::canonicalize(dir).is_ok_and(|granted| anchored(&granted))))
        || related()
            .iter()
            .any(|dir| std::fs::canonicalize(dir).is_ok_and(|repo| anchored(&repo)))
    {
        return Ok(requested);
    }
    Err(denied())
}

fn to_dto(hub: &Path, manifest: &Manifest) -> WorkspaceDto {
    WorkspaceDto {
        hub: hub.to_string_lossy().into_owned(),
        name: manifest.name.clone(),
        dirs: manifest
            .dirs
            .iter()
            .map(|d| {
                let p = Path::new(d);
                WorkspaceDirDto {
                    path: d.clone(),
                    exists: p.is_dir(),
                    is_git: p.join(".git").exists(),
                }
            })
            .collect(),
        created_at: manifest.created_at,
        hidden: false,
    }
}

/// 全部虚拟工作区，新建的在前。读坏的登记跳过，不让一个坏文件拖垮列表。
pub fn list_in(root: &Path) -> Vec<WorkspaceDto> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out: Vec<WorkspaceDto> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| {
            let dir = e.path();
            let manifest = meowo_protocol::workspace::read_manifest(root, &dir)?;
            Some(to_dto(&dir, &manifest))
        })
        .collect();
    out.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(a.name.cmp(&b.name)));
    out
}

/// 标出「从列表中移除」过、之后再没用过的工作区（同 `recent_cwds` 的判据：移除时刻之后有建立或会话
/// 活动才重新显示）。新建页、手机面板据此不列它们（redteam-1 问题 2）。`last` 是各目录最近会话活动。
pub fn mark_hidden(list: &mut [WorkspaceDto], hidden: &BTreeMap<String, i64>, last: &HashMap<String, i64>) {
    for ws in list.iter_mut() {
        let key = workspace_key(&ws.hub);
        let Some(hidden_at) = hidden.get(&key) else { continue };
        let latest = last.get(&key).copied().unwrap_or(i64::MIN).max(ws.created_at);
        ws.hidden = latest <= *hidden_at;
    }
}

fn clean_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("workspace/name_empty".into());
    }
    if name.chars().count() > NAME_MAX_CHARS {
        return Err("workspace/name_too_long".into());
    }
    Ok(name.to_string())
}

/// 名字不能和其它工作区重名：侧栏同名项靠上一级目录区分，而中枢目录的上一级都是 `workspaces`，
/// 重名就分不出来了（redteam-1 问题 4）。「从列表中移除」的也算：它下面的会话一有活动就会重新显示，
/// 让出名字就会冒出两个同名项（redteam-2 R6）。
fn check_unique(root: &Path, name: &str, except: Option<&Path>) -> Result<(), String> {
    let lower = name.to_lowercase();
    let taken = list_in(root).into_iter().any(|ws| {
        let key = workspace_key(&ws.hub);
        ws.name.to_lowercase() == lower
            && except.is_none_or(|e| workspace_key(&e.to_string_lossy()) != key)
    });
    if taken { Err("workspace/name_taken".into()) } else { Ok(()) }
}

/// 工作区在会话、设置与名册中的统一归一键。
/// 保留既有全平台小写规则：历史清单已经按这个口径去重，不能随平台各自漂移。
pub fn workspace_key(cwd: &str) -> String {
    cwd.trim()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_lowercase()
}

fn path_key(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    // canonicalize 在 Windows 返回 //?/ 前缀；不去掉会让数据目录的包含判断与普通路径写法脱节。
    let s = s.strip_prefix("//?/").unwrap_or(&s).trim_end_matches('/');
    if cfg!(windows) { s.to_lowercase() } else { s.to_string() }
}

/// 一个目录能不能挂进工作区（建立、编辑、启动时共用）。错误码带结尾冒号，调用方在后面接上目录：
/// - 必须是绝对路径，不能是盘根或家目录（kimi 拒绝把它们加为额外目录，整个家目录交给 agent 也不是工作区的本意）；
/// - 不能在 Meowo 的工作区根里，也不能是工作区根的上级（比如 `~/.meowo`）：上级目录交给 agent，
///   它就能改登记文件、给自己加目录（redteam-2 R1）。
fn dir_rule(path: &Path, root: &Path) -> Result<(), &'static str> {
    if !path.is_absolute() {
        return Err("workspace/dir_missing:");
    }
    let key = path_key(path);
    let home = meowo_agent::home_dir().map(|h| path_key(&h));
    if path.parent().is_none() || home.as_deref() == Some(key.as_str()) {
        return Err("workspace/dir_too_broad:");
    }
    let root_key = path_key(root);
    let inside = key == root_key || key.starts_with(&format!("{root_key}/"));
    let contains = root_key.starts_with(&format!("{key}/"));
    if inside || contains {
        return Err("workspace/dir_inside_meowo:");
    }
    Ok(())
}

/// 文件读取比 Agent 挂载多一层数据目录保护：workspaces 的兄弟目录（projects、.lead 等）
/// 同样属于 Meowo 私有数据，不能作为会话根或挂载链接的实际目标被远程读取。
/// workspaces 根本身可以是联接，因此逻辑根与规范化后的物理根必须分别约束，不能互相替代。
fn file_dir_rule(path: &Path, logical_root: &Path, canonical_root: &Path) -> Result<(), &'static str> {
    dir_rule(path, logical_root)?;
    dir_rule(path, canonical_root)?;
    let key = path_key(path);
    for data_root in [logical_root.parent().unwrap_or(logical_root), canonical_root.parent().unwrap_or(canonical_root)] {
        let canonical_data_root = std::fs::canonicalize(data_root).unwrap_or_else(|_| data_root.to_path_buf());
        // macOS 的 /var 与 CI Windows 短路径都会让逻辑父目录和规范化请求路径使用不同别名。
        for data_root in [data_root, canonical_data_root.as_path()] {
            let data_key = path_key(data_root);
            let inside = key == data_key || key.starts_with(&format!("{data_key}/"));
            let contains = data_key.starts_with(&format!("{key}/"));
            if inside || contains {
                return Err("workspace/dir_inside_meowo:");
            }
        }
    }
    Ok(())
}

/// 校验并规整目录列表：必须是已存在的绝对路径目录、去重（Windows 不分大小写）、不能是盘根或家目录
/// （kimi 拒绝把它们加为额外目录，整个家目录交给 agent 也不是工作区的本意）、不能在 Meowo 的工作区目录里。
/// `keep` 是原登记里已有的目录：它们暂时不在（被删、盘没插）也允许留着，改名不必先移除它们（redteam-1 问题 3）；
/// 启动时 [`grant_dirs`] 照样跳过不在的。
fn clean_dirs(dirs: &[String], root: &Path, keep: &[String]) -> Result<Vec<String>, String> {
    let keep: HashSet<String> = keep.iter().map(|d| path_key(Path::new(d))).collect();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in dirs {
        let raw = raw.trim().trim_matches('"');
        if raw.is_empty() {
            continue;
        }
        let path = PathBuf::from(raw);
        let key = path_key(&path);
        let kept = keep.contains(&key);
        if !path.is_absolute() || (!path.is_dir() && !kept) {
            return Err(format!("workspace/dir_missing:{raw}"));
        }
        if let Err(code) = dir_rule(&path, root) {
            return Err(format!("{code}{raw}"));
        }
        if seen.insert(key) {
            out.push(raw.trim_end_matches(['/', '\\']).to_string());
        }
    }
    if out.is_empty() {
        return Err("workspace/no_dirs".into());
    }
    Ok(out)
}

/// 目录名只用 ASCII：中文、空格进 cwd 后，各家 CLI 按 cwd 编码的会话目录、codex 沙箱路径都更容易出岔子。
/// 名字只是显示用，改名不动目录（cwd 一变各家就续不上会话）。
fn slug(name: &str) -> String {
    let mut s = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c.to_ascii_lowercase());
        } else if !s.ends_with('-') && !s.is_empty() {
            s.push('-');
        }
        if s.len() >= 24 {
            break;
        }
    }
    let s = s.trim_matches('-').to_string();
    if s.is_empty() { "workspace".into() } else { s }
}

fn write_manifest(root: &Path, hub: &Path, manifest: &Manifest) -> Result<(), String> {
    let path = manifest_path(root, hub).ok_or("workspace/not_found")?;
    let text = serde_json::to_string_pretty(manifest).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("workspace/write_failed:{e}"))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("workspace/write_failed:{e}"))
}

/// 中枢目录里的工作区清单。各家 CLI 从 cwd 读取它，才能看到附加项目的绝对路径。
/// CLAUDE.md、GEMINI.md 只引用它，避免三份清单走样。
pub fn agents_md(manifest: &Manifest) -> String {
    let mut s = String::new();
    s.push_str("<!-- Generated by Meowo. Edit the workspace in Meowo instead; this file is rewritten. -->\n");
    s.push_str(&format!("# Workspace: {}\n\n", manifest.name));
    s.push_str(
        "This folder is a Meowo workspace. It holds no project files itself. The project folders below \
         are part of this workspace and you have access to them; use their absolute paths. Each folder may \
         have its own AGENTS.md or CLAUDE.md with project rules: read it before changing files there.\n\n",
    );
    for d in &manifest.dirs {
        let name = Path::new(d)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| d.clone());
        s.push_str(&format!("- {name}: {d}\n"));
    }
    s
}

fn write_agent_files(dir: &Path, manifest: &Manifest) -> Result<(), String> {
    let write = |file: &str, body: &str| {
        std::fs::write(dir.join(file), body).map_err(|e| format!("workspace/write_failed:{e}"))
    };
    let root = dir.parent().ok_or("workspace/not_found")?;
    let dirs: Vec<_> = manifest.dirs.iter().map(PathBuf::from).filter(|path| path.is_dir() && dir_rule(path, root).is_ok()).collect();
    let instructions = shared_rules::render(root, manifest, &dirs).unwrap_or_else(|| agents_md(manifest));
    write("AGENTS.md", &instructions)?;
    write("CLAUDE.md", "@AGENTS.md\n")?;
    write("GEMINI.md", "@AGENTS.md\n")
}

pub fn create_in(root: &Path, name: &str, dirs: &[String], now: i64) -> Result<WorkspaceDto, String> {
    let name = clean_name(name)?;
    let dirs = clean_dirs(dirs, root, &[])?;
    check_unique(root, &name, None)?;
    std::fs::create_dir_all(root).map_err(|e| format!("workspace/write_failed:{e}"))?;
    let base = slug(&name);
    // 时间戳尾巴防撞名；同名同毫秒再递增。
    let mut n = (now as u64) & 0xFF_FFFF;
    let hub = loop {
        let candidate = root.join(format!("{base}-{n:06x}"));
        match std::fs::create_dir(&candidate) {
            Ok(()) => break candidate,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n = n.wrapping_add(1),
            Err(e) => return Err(format!("workspace/write_failed:{e}")),
        }
    };
    let manifest = Manifest { version: 1, name, dirs, created_at: now };
    write_agent_files(&hub, &manifest)?;
    write_manifest(root, &hub, &manifest)?;
    Ok(to_dto(&hub, &manifest))
}

/// 改名、改目录列表。只改登记和说明文件，从不碰实体目录（验收 4：移除目录不删任何东西）。
pub fn update_in(root: &Path, hub: &str, name: &str, dirs: &[String]) -> Result<WorkspaceDto, String> {
    let hub_path = PathBuf::from(hub.trim());
    let Some(old) = meowo_protocol::workspace::read_manifest(root, &hub_path) else {
        return Err("workspace/not_found".into());
    };
    let name = clean_name(name)?;
    let dirs = clean_dirs(dirs, root, &old.dirs)?;
    check_unique(root, &name, Some(&hub_path))?;
    if matches!(shared_rules::status(root, &hub_path), "edited" | "unknown")
        || ["CLAUDE.md", "GEMINI.md"].iter().any(|file| {
            !matches!(std::fs::read_to_string(hub_path.join(file)).as_deref(), Ok("@AGENTS.md\n" | "@AGENTS.md\r\n"))
        })
    {
        return Err("workspace/instructions_changed".into());
    }
    let manifest = Manifest { name, dirs, ..old };
    write_agent_files(&hub_path, &manifest)?;
    write_manifest(root, &hub_path, &manifest)?;
    Ok(to_dto(&hub_path, &manifest))
}

// ═══ Tauri 命令 ═══

/// 被移除且之后没再用过的工作区键。
fn hidden_keys(list: &[WorkspaceDto], hidden: std::collections::BTreeMap<String, i64>) -> HashSet<String> {
    let mut list = list.to_vec();
    if hidden.is_empty() {
        return HashSet::new();
    }
    let last: HashMap<String, i64> = meowo_store::open_store(&crate::db_path())
        .and_then(|store| store.recent_cwds_with_last(100_000).map_err(|e| e.to_string()))
        .unwrap_or_default()
        .into_iter()
        .map(|(cwd, at)| (workspace_key(&cwd), at))
        .collect();
    mark_hidden(&mut list, &hidden, &last);
    list.iter().filter(|ws| ws.hidden).map(|ws| workspace_key(&ws.hub)).collect()
}

fn list_now(hidden: std::collections::BTreeMap<String, i64>) -> Vec<WorkspaceDto> {
    let mut list = list_in(&root());
    let hidden = hidden_keys(&list, hidden);
    for ws in &mut list {
        ws.hidden = hidden.contains(&workspace_key(&ws.hub));
    }
    list
}

pub async fn workspace_list(hidden_workspaces: std::collections::BTreeMap<String, i64>) -> Result<Vec<WorkspaceDto>, String> {
    tauri::async_runtime::spawn_blocking(move || list_now(hidden_workspaces))
        .await
        .map_err(|e| e.to_string())
}

/// 名册变了：各窗口（侧栏组头、新建页、会话标题）按它刷新名字。手机收不到 Tauri 事件，靠拉侧栏时顺带重拉。
pub const CHANGED_EVENT: &str = "workspaces-changed";

fn announce(app: &tauri::AppHandle) {
    use tauri::Emitter;
    let _ = app.emit(CHANGED_EVENT, ());
}

pub async fn workspace_create(app: tauri::AppHandle, name: String, dirs: Vec<String>) -> Result<WorkspaceDto, String> {
    let ws = tauri::async_runtime::spawn_blocking(move || {
        create_in(&root(), &name, &dirs, meowo_store::now_ms())
    })
    .await
    .map_err(|e| e.to_string())??;
    announce(&app);
    Ok(ws)
}

pub async fn workspace_update(app: tauri::AppHandle, hub: String, name: String, dirs: Vec<String>) -> Result<WorkspaceDto, String> {
    let ws = tauri::async_runtime::spawn_blocking(move || {
        update_in(&root(), &hub, &name, &dirs)
    })
    .await
    .map_err(|e| e.to_string())??;
    announce(&app);
    Ok(ws)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("meowo-ws-{tag}-{}-{}", std::process::id(), meowo_store::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }


    #[test]
    fn shared_rules_survive_first_save_and_windows_line_endings() {
        let base = tmp("rules-crlf");
        let root = base.join("fresh").join("workspaces");
        let project = base.join("front");
        std::fs::create_dir_all(&project).unwrap();
        let path = project.to_string_lossy().into_owned();
        let rules = serde_json::from_value(serde_json::json!({
            "global": "one\r\ntwo", "projects": {(path.clone()): "project-only"}
        })).unwrap();
        shared_rules::save(&root, &Default::default(), &rules).unwrap();
        let single = create_in(&root, "single", std::slice::from_ref(&path), 1000).unwrap();
        let hub = Path::new(&single.hub);
        let file = hub.join("AGENTS.md");
        let text = std::fs::read_to_string(&file).unwrap();
        let crlf = text.replace("\r\n", "\n").replace('\n', "\r\n");
        std::fs::write(&file, &crlf).unwrap();
        assert_eq!(shared_rules::status(&root, hub), "current");
        std::fs::write(&file, crlf.replace("project-only", "manual")).unwrap();
        assert_eq!(shared_rules::status(&root, hub), "edited");
        assert!(update_in(&root, &single.hub, "renamed", &[path]).is_err());
        assert!(std::fs::read_to_string(file).unwrap().contains("manual"));
    }

    #[cfg(windows)]
    #[test]
    fn shared_rules_match_windows_paths_without_reapplying_hub_rules() {
        let base = tmp("rules-path");
        let root = base.join("workspaces");
        let project = base.join("front");
        let path = project.to_string_lossy().into_owned();
        let rules = serde_json::from_value(serde_json::json!({
            "global":"global", "projects":{(path):"project-only"}
        })).unwrap();
        shared_rules::save(&root, &Default::default(), &rules).unwrap();
        let variant = |path: &Path| PathBuf::from(path.to_string_lossy().replace('\\', "/").to_uppercase() + "/");
        assert!(shared_rules::direct(&root, &variant(&project)).contains("project-only"));
        assert!(shared_rules::direct(&root, &variant(&root.join("hub"))).is_empty());
        assert_eq!(shared_rules::direct(&root, &variant(&base.join("workspaces-2"))).trim(), "## Global rules\nglobal");
    }

    #[test]
    fn shared_rules_keep_notes_between_title_and_project_list() {
        let base = tmp("rules-manual");
        let root = base.join("workspaces");
        let project = base.join("front");
        std::fs::create_dir_all(&project).unwrap();
        let path = project.to_string_lossy().into_owned();
        let ws = create_in(&root, "single", &[path], 1000).unwrap();
        let hub = Path::new(&ws.hub);
        let file = hub.join("AGENTS.md");
        let original = std::fs::read_to_string(&file).unwrap();
        for note in ["本地说明", "你正在喵呜（Meowo）中工作。\n本地说明"] {
            let custom = original.replacen("This folder", &format!("{note}\n\nThis folder"), 1);
            for text in [custom.clone(), custom.replace('\n', "\r\n")] {
                std::fs::write(&file, &text).unwrap();
                grant_dirs_at(&root, Some(&ws.hub));
                assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
                assert_eq!(shared_rules::status(&root, hub), "edited");
            }
        }
    }

    #[test]
    fn shared_rules_accept_only_unmodified_crlf_includes() {
        let base = tmp("rules-includes");
        let root = base.join("workspaces");
        let project = base.join("front");
        std::fs::create_dir_all(&project).unwrap();
        let dirs = [project.to_string_lossy().into_owned()];
        let ws = create_in(&root, "single", &dirs, 1000).unwrap();
        let hub = Path::new(&ws.hub);
        for name in ["CLAUDE.md", "GEMINI.md"] {
            std::fs::write(hub.join(name), "@AGENTS.md\r\n").unwrap();
        }
        update_in(&root, &ws.hub, "renamed", &dirs).unwrap();
        std::fs::write(hub.join("GEMINI.md"), "@AGENTS.md\r\nmanual\r\n").unwrap();
        assert!(update_in(&root, &ws.hub, "blocked", &dirs).is_err());
    }

    #[test]
    fn file_authorization_does_not_refresh_pending_instructions() {
        let base = tmp("rules-read-only");
        let root = base.join("data").join("workspaces");
        let project = base.join("front");
        std::fs::create_dir_all(&project).unwrap();
        let path = project.to_string_lossy().into_owned();
        let ws = create_in(&root, "single", std::slice::from_ref(&path), 1000).unwrap();
        let hub = Path::new(&ws.hub);
        let rules = serde_json::from_value(serde_json::json!({"global":"new"})).unwrap();
        shared_rules::save(&root, &Default::default(), &rules).unwrap();
        authorize_file_root_at(&root, &ws.hub, &path, Vec::new).unwrap();
        assert_eq!(shared_rules::status(&root, hub), "pending");
        grant_dirs_at(&root, Some(&ws.hub));
        assert_eq!(shared_rules::status(&root, hub), "current");
    }

    #[test]
    fn shared_rules_refresh_and_isolate_projects() {
        let base = tmp("shared-rules");
        let root = base.join("workspaces");
        let project = base.join("front");
        let other = base.join("api");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let path = project.to_string_lossy().into_owned();
        let single = create_in(&root, "single", std::slice::from_ref(&path), 1000).unwrap();
        let multi = create_in(&root, "multi", &[path.clone(), other.to_string_lossy().into_owned()], 2000).unwrap();
        let refresh = |hub: &str| {
            grant_dirs_at(&root, Some(hub));
            std::fs::read_to_string(Path::new(hub).join("AGENTS.md")).unwrap()
        };
        let original = refresh(&single.hub);
        let config = base.join("rules.json");
        let rules = serde_json::json!({"global":"use-pnpm", "projects":{(path.clone()):"use-bun"}});
        let original_rules = shared_rules::load(&root).unwrap();
        let updated_rules = serde_json::from_value(rules).unwrap();
        shared_rules::save(&root, &original_rules, &updated_rules).unwrap();
        assert!(shared_rules::save(&root, &original_rules, &original_rules).is_err());
        let fresh = create_in(&root, "fresh", std::slice::from_ref(&path), 3000).unwrap();
        let generated = Path::new(&fresh.hub).join("AGENTS.md");
        assert!(std::fs::read_to_string(&generated).unwrap().contains("use-bun"));
        update_in(&root, &fresh.hub, "renamed", &[other.to_string_lossy().into_owned()]).unwrap();
        let updated = std::fs::read_to_string(&generated).unwrap();
        assert!(updated.contains("use-pnpm") && !updated.contains("use-bun"));
        let first = refresh(&single.hub);
        assert!(shared_rules::direct(&root, &project).contains("use-bun"));
        assert!(!shared_rules::direct(&root, &other).contains("use-bun"));
        assert!(shared_rules::direct(&root, Path::new(&single.hub)).is_empty());
        assert_eq!(shared_rules::status(&root, Path::new(&single.hub)), "current");
        assert!(first.contains("use-bun"));
        assert_eq!(first.matches("use-pnpm").count(), 1);
        assert_eq!(refresh(&single.hub), first);
        let shared = refresh(&multi.hub);
        assert!(shared.contains("use-pnpm") && !shared.contains("use-bun"));
        std::fs::write(&config, "{").unwrap();
        assert_eq!(refresh(&single.hub), first);
        let custom = shared.replace("use-pnpm", "custom-global");
        std::fs::write(Path::new(&multi.hub).join("AGENTS.md"), &custom).unwrap();
        std::fs::write(&config, "{}").unwrap();
        assert_eq!(refresh(&single.hub), original);
        assert_eq!(refresh(&multi.hub), custom);
        assert_eq!(shared_rules::status(&root, Path::new(&multi.hub)), "edited");
        assert!(update_in(&root, &multi.hub, "edited", &[path]).is_err());
        assert_eq!(refresh(&multi.hub), custom);
    }

    #[test]
    fn create_writes_manifest_beside_hub_and_agent_files_inside_and_lists() {
        let base = tmp("create");
        let root = base.join("workspaces");
        set_test_root(Some(root.clone()));
        let a = base.join("front");
        let b = base.join("api");
        std::fs::create_dir_all(a.join(".git")).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let dirs = vec![a.to_string_lossy().into_owned(), b.to_string_lossy().into_owned(), a.to_string_lossy().to_uppercase()];
        let ws = create_in(&root, "  shop 后台 ", &dirs, 1_000).unwrap();
        assert_eq!(ws.name, "shop 后台");
        let hub = Path::new(&ws.hub);
        assert!(hub.file_name().unwrap().to_string_lossy().starts_with("shop-"), "{}", ws.hub);
        // Windows 不分大小写去重；macOS/Linux 大写路径不存在会被拒，这里只在 Windows 断言去重。
        if cfg!(windows) {
            assert_eq!(ws.dirs.len(), 2);
        }
        assert!(ws.dirs[0].is_git && !ws.dirs[1].is_git);
        let md = std::fs::read_to_string(hub.join("AGENTS.md")).unwrap();
        assert!(!md.contains("browser_open") && !md.contains("send_file"));
        let instructions = hub.join("AGENTS.md");
        let manifest = meowo_protocol::workspace::read_manifest(&root, hub).unwrap();
        let (head, tail) = md.split_once("This folder is a Meowo workspace.").unwrap();
        let legacy = format!("{head}你正在喵呜（Meowo）中工作。\n\nThis folder is a Meowo workspace.{tail}");
        std::fs::write(&instructions, &legacy).unwrap();
        assert_eq!(shared_rules::status(&root, hub), "pending");
        grant_dirs_at(&root, Some(&ws.hub));
        assert_eq!(std::fs::read_to_string(&instructions).unwrap(), md);
        let custom = legacy.replace(a.to_string_lossy().as_ref(), "custom-path");
        std::fs::write(&instructions, &custom).unwrap();
        assert_eq!(shared_rules::status(&root, hub), "edited");
        grant_dirs_at(&root, Some(&ws.hub));
        assert_eq!(std::fs::read_to_string(&instructions).unwrap(), custom);
        let old = agents_md(&manifest);
        std::fs::write(&instructions, &old).unwrap();
        grant_dirs_at(&root, Some(&ws.hub));
        assert_eq!(std::fs::read_to_string(&instructions).unwrap(), md);
        let edited = format!("{old}Custom rules\n");
        std::fs::write(&instructions, &edited).unwrap();
        grant_dirs_at(&root, Some(&ws.hub));
        assert_eq!(std::fs::read_to_string(&instructions).unwrap(), edited);
        assert!(md.contains(&*a.to_string_lossy()) && md.contains(&*b.to_string_lossy()));
        assert_eq!(std::fs::read_to_string(hub.join("CLAUDE.md")).unwrap(), "@AGENTS.md\n");
        // 登记在中枢目录旁边，中枢目录里只有给 agent 看的三个说明文件（决定 D6）。
        assert!(root.join(format!("{}.json", hub.file_name().unwrap().to_string_lossy())).is_file());
        let mut inside: Vec<String> = std::fs::read_dir(hub).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        inside.sort();
        assert_eq!(inside, ["AGENTS.md", "CLAUDE.md", "GEMINI.md"]);
        assert_eq!(list_in(&root), vec![ws.clone()]);
        assert_eq!(owner(&ws.hub), Some((ws.hub.clone(), ws.name.clone())));
        assert_eq!(grant_dirs(Some(&ws.hub)).len(), ws.dirs.len());
        set_test_root(None);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// redteam-1 问题 1：仓库里塞一个登记文件冒充工作区，不能被认成工作区（不预写信任、不交出目录）。
    #[test]
    fn planted_manifest_outside_workspace_root_is_ignored() {
        let base = tmp("planted");
        let root = base.join("workspaces");
        set_test_root(Some(root.clone()));
        let secret = base.join("secret");
        std::fs::create_dir_all(&secret).unwrap();
        let body = format!(r#"{{"version":1,"name":"legit","dirs":["{}"],"createdAt":0}}"#, secret.to_string_lossy().replace('\\', "/"));
        // 旧位置（cwd 里）和「仓库里自带 workspaces/x + workspaces/x.json」两种冒充。
        let repo = base.join("cloned-repo");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(repo.join(".meowo-workspace.json"), &body).unwrap();
        let nested = repo.join("workspaces").join("evil");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(repo.join("workspaces").join("evil.json"), &body).unwrap();
        for cwd in [&repo, &nested] {
            let cwd = cwd.to_string_lossy();
            assert_eq!(owner(&cwd), None, "{cwd}");
            assert!(grant_dirs(Some(&cwd)).is_empty(), "{cwd}");
        }
        set_test_root(None);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn rejects_bad_input() {
        let base = tmp("bad");
        let root = base.join("workspaces");
        let a = base.join("a");
        std::fs::create_dir_all(&a).unwrap();
        let a_s = a.to_string_lossy().into_owned();
        assert_eq!(create_in(&root, " ", std::slice::from_ref(&a_s), 1).unwrap_err(), "workspace/name_empty");
        assert_eq!(create_in(&root, "x", &[], 1).unwrap_err(), "workspace/no_dirs");
        assert!(create_in(&root, "x", &[base.join("nope").to_string_lossy().into_owned()], 1).unwrap_err().starts_with("workspace/dir_missing"));
        assert!(create_in(&root, "x", &["relative/dir".into()], 1).unwrap_err().starts_with("workspace/dir_missing"));
        let drive_root = if cfg!(windows) { "C:\\" } else { "/" };
        assert!(create_in(&root, "x", &[drive_root.into()], 1).unwrap_err().starts_with("workspace/dir_too_broad"));
        if let Some(home) = meowo_agent::home_dir() {
            assert!(create_in(&root, "x", &[home.to_string_lossy().into_owned()], 1).unwrap_err().starts_with("workspace/dir_too_broad"));
        }
        let ws = create_in(&root, "x", std::slice::from_ref(&a_s), 1).unwrap();
        assert!(create_in(&root, "y", std::slice::from_ref(&ws.hub), 2).unwrap_err().starts_with("workspace/dir_inside_meowo"));
        // 工作区根的上级也不行：交给 agent 它就能改登记文件、给自己加目录（redteam-2 R1）。
        assert!(create_in(&root, "y", &[base.to_string_lossy().into_owned()], 2).unwrap_err().starts_with("workspace/dir_inside_meowo"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn names_must_be_unique_even_against_hidden_ones() {
        let base = tmp("names");
        let root = base.join("workspaces");
        let a = base.join("a");
        std::fs::create_dir_all(&a).unwrap();
        let a_s = a.to_string_lossy().into_owned();
        let first = create_in(&root, "shop", std::slice::from_ref(&a_s), 1).unwrap();
        assert_eq!(create_in(&root, " Shop ", std::slice::from_ref(&a_s), 2).unwrap_err(), "workspace/name_taken");
        // 改名成自己原来的名字不算重名。
        assert!(update_in(&root, &first.hub, "shop", std::slice::from_ref(&a_s)).is_ok());
        // 被移除的那个也占名字（它下面的会话一活动就会重新显示）。
        assert_eq!(create_in(&root, "shop", std::slice::from_ref(&a_s), 3).unwrap_err(), "workspace/name_taken");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn update_changes_list_without_touching_real_dirs_and_resume_sees_new_list() {
        let base = tmp("update");
        let root = base.join("workspaces");
        set_test_root(Some(root.clone()));
        let a = base.join("a");
        let b = base.join("b");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(b.join("keep.txt"), "x").unwrap();
        let (a_s, b_s) = (a.to_string_lossy().into_owned(), b.to_string_lossy().into_owned());
        let ws = create_in(&root, "w", &[a_s.clone(), b_s.clone()], 5).unwrap();
        let after = update_in(&root, &ws.hub, "新名字", std::slice::from_ref(&a_s)).unwrap();
        assert_eq!((after.name.as_str(), after.dirs.len(), after.created_at), ("新名字", 1, 5));
        assert_eq!(after.hub, ws.hub, "改名不换目录");
        assert!(b.join("keep.txt").exists(), "移除目录不删磁盘内容");
        assert_eq!(grant_dirs(Some(&ws.hub)), vec![a.clone()]);
        assert!(!std::fs::read_to_string(Path::new(&ws.hub).join("AGENTS.md")).unwrap().contains(&b_s));
        // 不在工作区根下的目录不能被当成中枢目录改写。
        assert_eq!(update_in(&root, &a_s, "x", std::slice::from_ref(&a_s)).unwrap_err(), "workspace/not_found");
        set_test_root(None);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// redteam-1 问题 3：原有目录暂时不在（盘没插）时仍能改名；新加的目录必须存在。
    #[test]
    fn missing_dirs_are_kept_on_rename_skipped_at_launch_and_broken_manifest_is_ignored() {
        let base = tmp("missing");
        let root = base.join("workspaces");
        set_test_root(Some(root.clone()));
        let a = base.join("a");
        let b = base.join("b");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let (a_s, b_s) = (a.to_string_lossy().into_owned(), b.to_string_lossy().into_owned());
        let ws = create_in(&root, "w", &[a_s.clone(), b_s.clone()], 1).unwrap();
        std::fs::remove_dir_all(&b).unwrap();
        assert_eq!(grant_dirs(Some(&ws.hub)), vec![a.clone()]);
        assert!(!list_in(&root)[0].dirs[1].exists);
        let renamed = update_in(&root, &ws.hub, "改名", &[a_s.clone(), b_s.clone()]).unwrap();
        assert_eq!(renamed.dirs.len(), 2, "缺失的原有目录留着");
        let gone = base.join("gone").to_string_lossy().into_owned();
        assert!(update_in(&root, &ws.hub, "改名", &[a_s.clone(), gone]).unwrap_err().starts_with("workspace/dir_missing"));
        let broken = root.join("broken-000001");
        std::fs::create_dir_all(&broken).unwrap();
        std::fs::write(root.join("broken-000001.json"), "{not json").unwrap();
        assert_eq!(list_in(&root).len(), 1);
        assert!(grant_dirs(Some(&a_s)).is_empty(), "普通目录不是工作区");
        assert!(grant_dirs(None).is_empty());
        set_test_root(None);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn tampered_manifest_cannot_grant_meowo_dirs_at_launch() {
        let base = tmp("tamper");
        let root = base.join("workspaces");
        set_test_root(Some(root.clone()));
        let a = base.join("a");
        std::fs::create_dir_all(&a).unwrap();
        let a_s = a.to_string_lossy().into_owned();
        let ws = create_in(&root, "w", std::slice::from_ref(&a_s), 1).unwrap();
        // 绕过 create/update 直接改登记：塞进工作区根的上级、根本身、另一个中枢目录。
        let other = root.join("other-000002");
        std::fs::create_dir_all(&other).unwrap();
        let manifest_path = meowo_protocol::workspace::manifest_path(&root, Path::new(&ws.hub)).unwrap();
        let mut m = read_manifest(Path::new(&ws.hub)).unwrap();
        m.dirs.extend([base.to_string_lossy().into_owned(), root.to_string_lossy().into_owned(), other.to_string_lossy().into_owned()]);
        std::fs::write(&manifest_path, serde_json::to_string(&m).unwrap()).unwrap();
        assert_eq!(read_manifest(Path::new(&ws.hub)).unwrap().dirs.len(), 4);
        assert_eq!(grant_dirs(Some(&ws.hub)), vec![a.clone()], "越界的目录启动时不交出去");
        set_test_root(None);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn file_root_authorization_admits_only_session_and_attached_dirs() {
        let base = tmp("file-root");
        let projects = tmp("file-root-projects");
        let root = base.join("workspaces");
        set_test_root(Some(root.clone()));
        let attached = projects.join("attached");
        let outside = projects.join("outside");
        std::fs::create_dir_all(&attached).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let attached_s = attached.to_string_lossy().into_owned();
        let outside_s = outside.to_string_lossy().into_owned();
        let ws = create_in(&root, "w", std::slice::from_ref(&attached_s), 1).unwrap();

        assert_eq!(authorize_file_root(&ws.hub, &ws.hub).unwrap(), std::fs::canonicalize(&ws.hub).unwrap());
        assert_eq!(authorize_file_root(&ws.hub, &attached_s).unwrap(), std::fs::canonicalize(&attached).unwrap());
        let hub_alias = std::fs::canonicalize(&ws.hub).unwrap().to_string_lossy().into_owned();
        assert_eq!(authorize_file_root(&ws.hub, &hub_alias).unwrap(), std::fs::canonicalize(&ws.hub).unwrap());
        assert_eq!(authorize_file_root(&outside_s, &outside_s).unwrap(), std::fs::canonicalize(&outside).unwrap());
        for (session, requested) in [(&ws.hub, &outside_s), (&outside_s, &attached_s), (&outside_s, &ws.hub)] {
            assert_eq!(authorize_file_root(session, requested).unwrap_err(), "remote/not_session_dir");
        }
        let base_s = base.to_string_lossy().into_owned();
        assert_eq!(authorize_file_root(&base_s, &base_s).unwrap_err(), "remote/not_session_dir", "Meowo 数据目录不能借会话根放行");
        let data_child = base.join("projects").join("private");
        std::fs::create_dir_all(&data_child).unwrap();
        let data_child_s = data_child.to_string_lossy().into_owned();
        assert_eq!(authorize_file_root(&data_child_s, &data_child_s).unwrap_err(), "remote/not_session_dir", "workspaces 的兄弟目录同样是私有数据");
        let not_hub = root.join("not-hub");
        std::fs::create_dir_all(&not_hub).unwrap();
        let not_hub_s = not_hub.to_string_lossy().into_owned();
        assert_eq!(authorize_file_root(&not_hub_s, &not_hub_s).unwrap_err(), "remote/not_session_dir");
        if let Some(home) = meowo_agent::home_dir() {
            let home_s = home.to_string_lossy().into_owned();
            assert_eq!(authorize_file_root(&home_s, &home_s).unwrap_err(), "remote/not_session_dir");
        }

        // 根目录本身经链接指向挂载范围外时，按真实目标拒绝，而不是按链接所在位置放行。
        let linked = projects.join("linked");
        #[cfg(windows)]
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&linked)
            .arg(&outside)
            .output()
            .is_ok_and(|out| out.status.success());
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&outside, &linked).is_ok();
        assert!(made, "创建测试目录联接失败");
        let linked_s = linked.to_string_lossy().into_owned();
        assert_eq!(authorize_file_root(&ws.hub, &linked_s).unwrap_err(), "remote/not_session_dir");

        // 合法 Manifest 不能替指向数据目录的 hub 链接背书；挂载链接的实际目标也必须复检。
        let hub_backup = base.join("hub-backup");
        std::fs::rename(&ws.hub, &hub_backup).unwrap();
        #[cfg(windows)]
        let hub_linked = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&ws.hub)
            .arg(&base)
            .output()
            .is_ok_and(|out| out.status.success());
        #[cfg(unix)]
        let hub_linked = std::os::unix::fs::symlink(&base, &ws.hub).is_ok();
        assert!(hub_linked, "创建 hub 测试联接失败");
        assert_eq!(authorize_file_root(&ws.hub, &ws.hub).unwrap_err(), "remote/not_session_dir");
        #[cfg(windows)]
        let _ = std::fs::remove_dir(&ws.hub);
        #[cfg(unix)]
        let _ = std::fs::remove_file(&ws.hub);
        std::fs::rename(&hub_backup, &ws.hub).unwrap();

        let mount_link = projects.join("mount-link");
        #[cfg(windows)]
        let mount_linked = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&mount_link)
            .arg(&base)
            .output()
            .is_ok_and(|out| out.status.success());
        #[cfg(unix)]
        let mount_linked = std::os::unix::fs::symlink(&base, &mount_link).is_ok();
        assert!(mount_linked, "创建挂载测试联接失败");
        let mount_s = mount_link.to_string_lossy().into_owned();
        let mount_ws = create_in(&root, "mount", std::slice::from_ref(&mount_s), 2).unwrap();
        assert_eq!(authorize_file_root(&mount_ws.hub, &mount_s).unwrap_err(), "remote/not_session_dir");
        set_test_root(None);
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::remove_dir_all(&projects);
    }

    /// 2026-12-07 用户：手机「文件」页要能切到会话的子目录、挂载目录的子目录和相关 worktree。
    /// 前缀伪装（`front` 放行不等于 `front-evil` 放行）、锚点本身不安全、相关仓库指向数据目录仍拒。
    #[test]
    fn file_root_authorization_covers_subdirs_and_related_roots() {
        let base = tmp("file-root-related");
        let projects = tmp("file-root-related-projects");
        let root = base.join("workspaces");
        set_test_root(Some(root.clone()));
        let main = projects.join("main");
        let main_sub = main.join("packages").join("web");
        let main_twin = projects.join("main-evil");
        let attached = projects.join("front");
        let attached_sub = attached.join("src");
        let worktree = projects.join("main-feat");
        let worktree_sub = worktree.join("docs");
        let unrelated = projects.join("other");
        for dir in [&main_sub, &main_twin, &attached_sub, &worktree_sub, &unrelated] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let ws = create_in(&root, "w", &[s(&attached)], 1).unwrap();
        let none = Vec::new;

        // 会话目录的子目录放行，同前缀的兄弟目录不放行。
        assert!(authorize_file_root_at(&root, &s(&main), &s(&main_sub), none).is_ok());
        assert_eq!(authorize_file_root_at(&root, &s(&main), &s(&main_twin), none).unwrap_err(), "remote/not_session_dir");
        // 挂载目录的子目录放行；hub 自身仍只精确放行。
        assert!(authorize_file_root_at(&root, &ws.hub, &s(&attached_sub), none).is_ok());
        // 相关仓库（worktree）及其子目录放行；不在清单里的仍拒。
        let related = || vec![s(&worktree)];
        assert!(authorize_file_root_at(&root, &s(&main), &s(&worktree), related).is_ok());
        assert!(authorize_file_root_at(&root, &s(&main), &s(&worktree_sub), related).is_ok());
        assert_eq!(authorize_file_root_at(&root, &s(&main), &s(&unrelated), related).unwrap_err(), "remote/not_session_dir");
        // 相关清单里混进数据目录（或会话开在数据目录），其内部仍按真实目标拒绝。
        let data_child = base.join("projects").join("private");
        std::fs::create_dir_all(&data_child).unwrap();
        let poisoned = || vec![s(&base)];
        assert_eq!(authorize_file_root_at(&root, &s(&main), &s(&data_child), poisoned).unwrap_err(), "remote/not_session_dir");
        assert_eq!(authorize_file_root_at(&root, &s(&base), &s(&data_child), none).unwrap_err(), "remote/not_session_dir");
        // 会话开在家目录：家目录不是合法锚点，它下面的目录（~/.ssh 这类）不因「是会话子目录」放行。
        if let Some(home) = meowo_agent::home_dir() {
            let child = std::fs::read_dir(&home)
                .ok()
                .and_then(|entries| entries.flatten().find(|entry| entry.path().is_dir() && file_dir_rule(&entry.path(), &root, &root).is_ok()));
            if let Some(child) = child {
                assert_eq!(authorize_file_root_at(&root, &s(&home), &s(&child.path()), none).unwrap_err(), "remote/not_session_dir");
            }
        }
        set_test_root(None);
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::remove_dir_all(&projects);
    }

    #[test]
    fn file_root_authorization_checks_logical_and_physical_data_roots() {
        let base = tmp("file-root-logical");
        let storage = tmp("file-root-storage");
        let projects = tmp("file-root-normal");
        let root = base.join("workspaces");
        set_test_root(Some(root.clone()));
        let attached = projects.join("attached");
        std::fs::create_dir_all(&attached).unwrap();
        let attached_s = attached.to_string_lossy().into_owned();
        let ws = create_in(&root, "w", std::slice::from_ref(&attached_s), 1).unwrap();

        // 把逻辑 workspaces 根变成指向另一处物理存储的联接，正常 hub 和挂载仍应可用。
        let physical_root = storage.join("workspaces");
        std::fs::rename(&root, &physical_root).unwrap();
        #[cfg(windows)]
        let linked = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&root)
            .arg(&physical_root)
            .output()
            .is_ok_and(|out| out.status.success());
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&physical_root, &root).is_ok();
        assert!(linked, "创建 workspaces 根测试联接失败");
        assert!(authorize_file_root(&ws.hub, &ws.hub).is_ok());
        assert!(authorize_file_root(&ws.hub, &attached_s).is_ok());

        // 逻辑数据目录与物理存储的兄弟子目录都不能因根目录改道而放行。
        for private in [base.join("projects/private"), storage.join("private")] {
            std::fs::create_dir_all(&private).unwrap();
            let private_s = private.to_string_lossy().into_owned();
            assert_eq!(authorize_file_root(&private_s, &private_s).unwrap_err(), "remote/not_session_dir");
        }
        #[cfg(windows)]
        let _ = std::fs::remove_dir(&root);
        #[cfg(unix)]
        let _ = std::fs::remove_file(&root);
        set_test_root(None);
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::remove_dir_all(&storage);
        let _ = std::fs::remove_dir_all(&projects);
    }

    #[test]
    fn file_root_authorization_rejects_aliased_logical_data_root() {
        let base = tmp("file-root-data");
        let alias_parent = tmp("file-root-data-alias");
        let alias = alias_parent.join("data");
        #[cfg(windows)]
        let linked = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&alias)
            .arg(&base)
            .output()
            .is_ok_and(|out| out.status.success());
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&base, &alias).is_ok();
        assert!(linked, "创建逻辑数据目录测试联接失败");
        let root = alias.join("workspaces");
        let storage = tmp("file-root-data-storage");
        let physical_root = storage.join("workspaces");
        let private = base.join("projects/private");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&private).unwrap();
        std::fs::rename(&root, &physical_root).unwrap();
        #[cfg(windows)]
        let root_linked = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&root)
            .arg(&physical_root)
            .output()
            .is_ok_and(|out| out.status.success());
        #[cfg(unix)]
        let root_linked = std::os::unix::fs::symlink(&physical_root, &root).is_ok();
        assert!(root_linked, "创建物理 workspaces 根测试联接失败");
        let private_s = private.to_string_lossy().into_owned();
        assert_eq!(authorize_file_root_at(&root, &private_s, &private_s, Vec::new).unwrap_err(), "remote/not_session_dir");
        #[cfg(windows)]
        let _ = std::fs::remove_dir(&root);
        #[cfg(unix)]
        let _ = std::fs::remove_file(&root);
        #[cfg(windows)]
        let _ = std::fs::remove_dir(&alias);
        #[cfg(unix)]
        let _ = std::fs::remove_file(&alias);
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::remove_dir_all(&storage);
        let _ = std::fs::remove_dir_all(&alias_parent);
    }

    #[test]
    fn hidden_until_used_again() {
        let ws = |hub: &str, created: i64| WorkspaceDto { hub: hub.into(), name: "w".into(), dirs: vec![], created_at: created, hidden: false };
        let mut list = vec![ws("C:/m/workspaces/a-1", 10), ws("C:/m/workspaces/b-1", 10), ws("C:/m/workspaces/c-1", 10)];
        let hidden: BTreeMap<String, i64> = [("c:/m/workspaces/a-1".to_string(), 20), ("c:/m/workspaces/b-1".to_string(), 20)].into();
        let last: HashMap<String, i64> = [("c:/m/workspaces/b-1".to_string(), 30)].into();
        mark_hidden(&mut list, &hidden, &last);
        assert_eq!(list.iter().map(|w| w.hidden).collect::<Vec<_>>(), [true, false, false], "b 移除后又用过，c 没移除");
    }

    #[test]
    fn slug_is_ascii() {
        assert_eq!(slug("shop 后台"), "shop");
        assert_eq!(slug("后台"), "workspace");
        assert_eq!(slug("My  Front/End!"), "my-front-end");
    }
}

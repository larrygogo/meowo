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

pub(crate) use meowo_protocol::workspace::Manifest;

const NAME_MAX_CHARS: usize = 60;

#[cfg(test)]
thread_local! {
    static TEST_ROOT: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// 测试里把本线程的工作区根指到沙箱（不改进程环境变量，并行测试互不干扰）。
#[cfg(test)]
pub(crate) fn set_test_root(root: Option<PathBuf>) {
    TEST_ROOT.with(|r| *r.borrow_mut() = root);
}

/// 所有中枢目录的父目录，与数据库同级（`MEOWO_DB` 指到别处时跟着走）。
pub(crate) fn root() -> PathBuf {
    #[cfg(test)]
    if let Some(r) = TEST_ROOT.with(|r| r.borrow().clone()) {
        return r;
    }
    crate::db_path().with_file_name(meowo_protocol::workspace::ROOT_DIR)
}

pub(crate) fn read_manifest(hub: &Path) -> Option<Manifest> {
    meowo_protocol::workspace::read_manifest(&root(), hub)
}

/// 这个 cwd 属于哪个虚拟工作区：（中枢目录, 名字）。
pub(crate) fn owner(cwd: &str) -> Option<(String, String)> {
    meowo_protocol::workspace::owner(&root(), cwd)
}

/// 启动时要交给 agent 的实体目录：cwd 是中枢目录时，取登记里磁盘上还在的目录。
/// 新建与恢复都在启动时现读，编辑工作区后恢复旧会话就按新列表（验收 4）。
pub(crate) fn grant_dirs(cwd: Option<&str>) -> Vec<PathBuf> {
    let Some(cwd) = cwd.map(str::trim).filter(|c| !c.is_empty()) else {
        return Vec::new();
    };
    let Some(manifest) = read_manifest(Path::new(cwd)) else {
        return Vec::new();
    };
    // 启动时按建立时的同一套规则复核：登记文件万一被改（手动、或别的程序），越界的目录也不交出去、不预写信任。
    let root = root();
    manifest
        .dirs
        .iter()
        .map(PathBuf::from)
        .filter(|p| p.is_dir() && dir_rule(p, &root).is_ok())
        .collect()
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
pub(crate) fn list_in(root: &Path) -> Vec<WorkspaceDto> {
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
pub(crate) fn mark_hidden(list: &mut [WorkspaceDto], hidden: &BTreeMap<String, i64>, last: &HashMap<String, i64>) {
    for ws in list.iter_mut() {
        let key = crate::session_query::workspace_key(&ws.hub);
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
        let key = crate::session_query::workspace_key(&ws.hub);
        ws.name.to_lowercase() == lower
            && except.is_none_or(|e| crate::session_query::workspace_key(&e.to_string_lossy()) != key)
    });
    if taken { Err("workspace/name_taken".into()) } else { Ok(()) }
}

fn path_key(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let s = s.trim_end_matches('/');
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

/// 中枢目录里给 agent 看的说明。agent 从 cwd 读到它，才知道这些附加目录是这个工作区的项目
/// （codex 的可写根、opencode 的放行规则都不会告诉模型目录在哪）。英文写：不同语言的用户都会用，
/// 模型读英文指令最稳。CLAUDE.md、GEMINI.md 只引用它，免得三份内容走样。
pub(crate) fn agents_md(manifest: &Manifest) -> String {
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
    write("AGENTS.md", &agents_md(manifest))?;
    write("CLAUDE.md", "@AGENTS.md\n")?;
    write("GEMINI.md", "@AGENTS.md\n")
}

pub(crate) fn create_in(root: &Path, name: &str, dirs: &[String], now: i64) -> Result<WorkspaceDto, String> {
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
pub(crate) fn update_in(root: &Path, hub: &str, name: &str, dirs: &[String]) -> Result<WorkspaceDto, String> {
    let hub_path = PathBuf::from(hub.trim());
    let Some(old) = meowo_protocol::workspace::read_manifest(root, &hub_path) else {
        return Err("workspace/not_found".into());
    };
    let name = clean_name(name)?;
    let dirs = clean_dirs(dirs, root, &old.dirs)?;
    check_unique(root, &name, Some(&hub_path))?;
    let manifest = Manifest { name, dirs, ..old };
    write_agent_files(&hub_path, &manifest)?;
    write_manifest(root, &hub_path, &manifest)?;
    Ok(to_dto(&hub_path, &manifest))
}

// ═══ Tauri 命令 ═══

/// 被移除且之后没再用过的工作区键。
fn hidden_keys(list: &[WorkspaceDto]) -> HashSet<String> {
    let mut list = list.to_vec();
    let hidden = crate::settings::load_settings().hidden_workspaces;
    if hidden.is_empty() {
        return HashSet::new();
    }
    let last: HashMap<String, i64> = crate::open_store(&crate::db_path())
        .and_then(|store| store.recent_cwds_with_last(100_000).map_err(|e| e.to_string()))
        .unwrap_or_default()
        .into_iter()
        .map(|(cwd, at)| (crate::session_query::workspace_key(&cwd), at))
        .collect();
    mark_hidden(&mut list, &hidden, &last);
    list.iter().filter(|ws| ws.hidden).map(|ws| crate::session_query::workspace_key(&ws.hub)).collect()
}

fn list_now() -> Vec<WorkspaceDto> {
    let mut list = list_in(&root());
    let hidden = hidden_keys(&list);
    for ws in &mut list {
        ws.hidden = hidden.contains(&crate::session_query::workspace_key(&ws.hub));
    }
    list
}

#[tauri::command]
pub(crate) async fn workspace_list() -> Result<Vec<WorkspaceDto>, String> {
    tauri::async_runtime::spawn_blocking(list_now)
        .await
        .map_err(|e| e.to_string())
}

/// 名册变了：各窗口（侧栏组头、新建页、会话标题）按它刷新名字。手机收不到 Tauri 事件，靠拉侧栏时顺带重拉。
pub(crate) const CHANGED_EVENT: &str = "workspaces-changed";

fn announce(app: &tauri::AppHandle) {
    use tauri::Emitter;
    let _ = app.emit(CHANGED_EVENT, ());
}

#[tauri::command]
pub(crate) async fn workspace_create(app: tauri::AppHandle, name: String, dirs: Vec<String>) -> Result<WorkspaceDto, String> {
    let ws = tauri::async_runtime::spawn_blocking(move || {
        create_in(&root(), &name, &dirs, crate::now_ms())
    })
    .await
    .map_err(|e| e.to_string())??;
    announce(&app);
    Ok(ws)
}

#[tauri::command]
pub(crate) async fn workspace_update(app: tauri::AppHandle, hub: String, name: String, dirs: Vec<String>) -> Result<WorkspaceDto, String> {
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
        let dir = std::env::temp_dir().join(format!("meowo-ws-{tag}-{}-{}", std::process::id(), crate::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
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
        let ws = create_in(&root, "  xbot 后台 ", &dirs, 1_000).unwrap();
        assert_eq!(ws.name, "xbot 后台");
        let hub = Path::new(&ws.hub);
        assert!(hub.file_name().unwrap().to_string_lossy().starts_with("xbot-"), "{}", ws.hub);
        // Windows 不分大小写去重；macOS/Linux 大写路径不存在会被拒，这里只在 Windows 断言去重。
        if cfg!(windows) {
            assert_eq!(ws.dirs.len(), 2);
        }
        assert!(ws.dirs[0].is_git && !ws.dirs[1].is_git);
        let md = std::fs::read_to_string(hub.join("AGENTS.md")).unwrap();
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
        let first = create_in(&root, "xbot", std::slice::from_ref(&a_s), 1).unwrap();
        assert_eq!(create_in(&root, " XBot ", std::slice::from_ref(&a_s), 2).unwrap_err(), "workspace/name_taken");
        // 改名成自己原来的名字不算重名。
        assert!(update_in(&root, &first.hub, "xbot", std::slice::from_ref(&a_s)).is_ok());
        // 被移除的那个也占名字（它下面的会话一活动就会重新显示）。
        assert_eq!(create_in(&root, "xbot", std::slice::from_ref(&a_s), 3).unwrap_err(), "workspace/name_taken");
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
        assert_eq!(slug("xbot 后台"), "xbot");
        assert_eq!(slug("后台"), "workspace");
        assert_eq!(slug("My  Front/End!"), "my-front-end");
    }
}

//! 虚拟工作区（任务 20261205-virtual-workspace）：Meowo 里起的名字 + 一个或多个实体目录。
//!
//! 每个虚拟工作区在 `~/.meowo/workspaces/` 下有一个中枢目录，会话 cwd 就是它（决定 D2）。
//! 登记信息就放在中枢目录里的 `.meowo-workspace.json`，不进数据库：hook、导入、对话宿主、终端里手动
//! 起的会话只要 cwd 是中枢目录就自动归到这个工作区（决定 D3），也省掉一次 schema 迁移（dev 与安装版
//! 共用 `~/.meowo`，版本门控出过事）。
//!
//! 为什么不用 junction 把实体目录挂进中枢目录：实测 ripgrep 默认不跟随 junction（`rg needle` 返回 2，
//! 加 `--follow` 才命中），Claude Code 的 Grep/Glob 搜不到代码。改为各家 CLI 的附加目录机制
//! （见 [`grant_dirs`] 与 `lead_runtime::dir_grant`），中枢目录里写一份 AGENTS.md 告诉 agent 有哪些目录。

use meowo_protocol::workspace::{WorkspaceDirDto, WorkspaceDto};
use std::path::{Path, PathBuf};

pub(crate) use meowo_protocol::workspace::{read_manifest, Manifest, MANIFEST};

const NAME_MAX_CHARS: usize = 60;

/// 所有中枢目录的父目录，与数据库同级（`MEOWO_DB` 指到别处时跟着走，测试隔离靠它）。
pub(crate) fn root() -> PathBuf {
    crate::db_path().with_file_name("workspaces")
}

/// 启动时要交给 agent 的实体目录：cwd 是中枢目录或 worktree 层时，取登记里磁盘上还在的目录。
/// 新建与恢复都在启动时现读，编辑工作区后恢复旧会话就按新列表（验收 4）。
pub(crate) fn grant_dirs(cwd: Option<&str>) -> Vec<PathBuf> {
    let Some(cwd) = cwd.map(str::trim).filter(|c| !c.is_empty()) else {
        return Vec::new();
    };
    let Some(manifest) = read_manifest(Path::new(cwd)) else {
        return Vec::new();
    };
    manifest
        .dirs
        .iter()
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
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
    }
}

/// 全部虚拟工作区（只列中枢目录，不列 worktree 层），新建的在前。读坏的登记文件跳过，不让一个坏文件拖垮列表。
pub(crate) fn list_in(root: &Path) -> Vec<WorkspaceDto> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out: Vec<WorkspaceDto> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| {
            let dir = e.path();
            let manifest = read_manifest(&dir)?;
            manifest.hub.is_none().then(|| to_dto(&dir, &manifest))
        })
        .collect();
    out.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(a.name.cmp(&b.name)));
    out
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

fn path_key(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let s = s.trim_end_matches('/');
    if cfg!(windows) { s.to_lowercase() } else { s.to_string() }
}

/// 校验并规整目录列表：必须是已存在的绝对路径目录、去重（Windows 不分大小写）、不能是盘根或家目录
/// （kimi 拒绝把它们加为额外目录，整个家目录交给 agent 也不是工作区的本意）、不能在 Meowo 的工作区目录里。
fn clean_dirs(dirs: &[String], root: &Path) -> Result<Vec<String>, String> {
    let home = meowo_agent::home_dir().map(|h| path_key(&h));
    let root_key = path_key(root);
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for raw in dirs {
        let raw = raw.trim().trim_matches('"');
        if raw.is_empty() {
            continue;
        }
        let path = PathBuf::from(raw);
        if !path.is_absolute() || !path.is_dir() {
            return Err(format!("workspace/dir_missing:{raw}"));
        }
        let key = path_key(&path);
        if path.parent().is_none() || home.as_deref() == Some(key.as_str()) {
            return Err(format!("workspace/dir_too_broad:{raw}"));
        }
        if key == root_key || key.starts_with(&format!("{root_key}/")) {
            return Err(format!("workspace/dir_inside_meowo:{raw}"));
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

fn write_manifest(dir: &Path, manifest: &Manifest) -> Result<(), String> {
    let text = serde_json::to_string_pretty(manifest).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!("{MANIFEST}.tmp"));
    std::fs::write(&tmp, text).map_err(|e| format!("workspace/write_failed:{e}"))?;
    std::fs::rename(&tmp, dir.join(MANIFEST)).map_err(|e| format!("workspace/write_failed:{e}"))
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
    let dirs = clean_dirs(dirs, root)?;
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
    let manifest = Manifest { version: 1, name, dirs, hub: None, created_at: now };
    write_agent_files(&hub, &manifest)?;
    write_manifest(&hub, &manifest)?;
    Ok(to_dto(&hub, &manifest))
}

/// worktree 层（`~/.meowo/worktrees/<中枢目录名>/<用途>/`）的登记与说明：目录换成这一层里各仓库的
/// worktree，记下所属中枢目录。会话 cwd 在这一层时，归组、附加目录、更改面板都按它走（验收 7）。
pub(crate) fn write_layer(layer: &Path, hub: &Path, name: &str, dirs: Vec<String>, now: i64) -> Result<(), String> {
    let manifest = Manifest {
        version: 1,
        name: name.to_string(),
        dirs,
        hub: Some(hub.to_string_lossy().into_owned()),
        created_at: now,
    };
    write_agent_files(layer, &manifest)?;
    write_manifest(layer, &manifest)
}

/// 改名、改目录列表。只改登记和说明文件，从不碰实体目录（验收 4：移除目录不删任何东西）。
pub(crate) fn update_in(root: &Path, hub: &str, name: &str, dirs: &[String]) -> Result<WorkspaceDto, String> {
    let hub_path = PathBuf::from(hub.trim());
    let root_key = path_key(root);
    let parent_ok = hub_path.parent().is_some_and(|p| path_key(p) == root_key);
    let Some(old) = parent_ok.then(|| read_manifest(&hub_path)).flatten().filter(|m| m.hub.is_none()) else {
        return Err("workspace/not_found".into());
    };
    let manifest = Manifest {
        name: clean_name(name)?,
        dirs: clean_dirs(dirs, root)?,
        ..old
    };
    write_agent_files(&hub_path, &manifest)?;
    write_manifest(&hub_path, &manifest)?;
    Ok(to_dto(&hub_path, &manifest))
}

// ═══ Tauri 命令 ═══

#[tauri::command]
pub(crate) async fn workspace_list() -> Result<Vec<WorkspaceDto>, String> {
    tauri::async_runtime::spawn_blocking(|| list_in(&root()))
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
    let ws = tauri::async_runtime::spawn_blocking(move || create_in(&root(), &name, &dirs, crate::now_ms()))
        .await
        .map_err(|e| e.to_string())??;
    announce(&app);
    Ok(ws)
}

#[tauri::command]
pub(crate) async fn workspace_update(app: tauri::AppHandle, hub: String, name: String, dirs: Vec<String>) -> Result<WorkspaceDto, String> {
    let ws = tauri::async_runtime::spawn_blocking(move || update_in(&root(), &hub, &name, &dirs))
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
    fn create_writes_manifest_and_agent_files_and_lists() {
        let base = tmp("create");
        let root = base.join("workspaces");
        let a = base.join("front");
        let b = base.join("api");
        std::fs::create_dir_all(a.join(".git")).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let dirs = vec![a.to_string_lossy().into_owned(), b.to_string_lossy().into_owned(), a.to_string_lossy().to_uppercase()];
        let ws = create_in(&root, "  xbot 后台 ", &dirs, 1_000).unwrap();
        assert_eq!(ws.name, "xbot 后台");
        assert!(Path::new(&ws.hub).file_name().unwrap().to_string_lossy().starts_with("xbot-"), "{}", ws.hub);
        // Windows 不分大小写去重；macOS/Linux 大写路径不存在会被拒，这里只在 Windows 断言去重。
        if cfg!(windows) {
            assert_eq!(ws.dirs.len(), 2);
        }
        assert!(ws.dirs[0].is_git && !ws.dirs[1].is_git);
        let md = std::fs::read_to_string(Path::new(&ws.hub).join("AGENTS.md")).unwrap();
        assert!(md.contains(&*a.to_string_lossy()) && md.contains(&*b.to_string_lossy()));
        assert_eq!(std::fs::read_to_string(Path::new(&ws.hub).join("CLAUDE.md")).unwrap(), "@AGENTS.md\n");
        assert_eq!(list_in(&root), vec![ws.clone()]);
        assert_eq!(meowo_protocol::workspace::owner(&ws.hub), Some((ws.hub.clone(), ws.name.clone())));
        assert_eq!(grant_dirs(Some(&ws.hub)).len(), ws.dirs.len());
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
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn update_changes_list_without_touching_real_dirs_and_resume_sees_new_list() {
        let base = tmp("update");
        let root = base.join("workspaces");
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
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn missing_dirs_are_skipped_at_launch_and_broken_manifest_is_ignored() {
        let base = tmp("missing");
        let root = base.join("workspaces");
        let a = base.join("a");
        let b = base.join("b");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let ws = create_in(&root, "w", &[a.to_string_lossy().into_owned(), b.to_string_lossy().into_owned()], 1).unwrap();
        std::fs::remove_dir_all(&b).unwrap();
        assert_eq!(grant_dirs(Some(&ws.hub)), vec![a.clone()]);
        assert!(!list_in(&root)[0].dirs[1].exists);
        let broken = root.join("broken-000001");
        std::fs::create_dir_all(&broken).unwrap();
        std::fs::write(broken.join(MANIFEST), "{not json").unwrap();
        assert_eq!(list_in(&root).len(), 1);
        assert!(grant_dirs(Some(&a.to_string_lossy())).is_empty(), "普通目录不是工作区");
        assert!(grant_dirs(None).is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn slug_is_ascii() {
        assert_eq!(slug("xbot 后台"), "xbot");
        assert_eq!(slug("后台"), "workspace");
        assert_eq!(slug("My  Front/End!"), "my-front-end");
    }
}

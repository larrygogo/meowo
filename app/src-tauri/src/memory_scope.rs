//! 统一记忆第 1 阶段（任务 20261209-unified-memory-stage1）：单仓库 Meowo 工作区里的托管会话，自动记忆
//! 改用所属仓库那一份。
//!
//! 为什么：会话开在工作区中枢目录 `~/.meowo/workspaces/<id>`，它不在 git 仓库里，CLI 就按中枢目录另存一份
//! 记忆，读不到仓库攒下的（2026-12-08 实测：meowo 工作区的会话只看得到 1 条，meowo 仓库有 81 条）。
//!
//! 边界（方案「三层的边界」，用户 2026-12-09 按推荐拍板）：
//! - 只挂一个目录的工作区：记忆就是那个仓库的（项目层）。这里处理的就是这种。
//! - 挂多个目录的工作区：中枢目录那份就是工作区层，保持原样。
//! - 普通仓库目录、Lead 做空沙箱（不是工作区中枢）：不碰。沙箱是做空拉起真实 CLI 的测试场地，指回仓库会让
//!   测试会话往用户的真实记忆里写（decisions 2026-12-09 09:52）。
//! - 只有 Meowo 托管的会话（终端与对话界面）走这里；外部终端开的会话不受影响（拍板问题 4）。
//!
//! 第一次切换时，中枢目录里已有的记忆并进仓库那份（只复制、不删，见 meowo_agent::memory_scope）。
//! 合并失败就不切：切了而旧记忆没并过去，等于把它们藏起来。

use std::path::{Path, PathBuf};

/// 托管会话启动时追加的参数。不适用时为空。`argv` 是已经排好的启动参数（不含可执行文件），插件据此避开
/// 会把用户参数顶掉的情形。
pub(crate) fn launch_args(provider: &str, env: &[(String, String)], cwd: Option<&str>, argv: &[String]) -> Vec<String> {
    let (Some(plugin), Some(cwd)) = (meowo_agent::by_id(provider), trimmed(cwd)) else {
        return Vec::new();
    };
    let Some((target, args)) = redirect(plugin, env, cwd, argv) else {
        return Vec::new();
    };
    if let Some(source) = plugin.memory_dir(Path::new(cwd), env) {
        if let Err(e) = meowo_agent::memory_scope::merge_into(&source, &target) {
            eprintln!(
                "Meowo memory[{provider}]: 合并工作区记忆失败（{} → {}）: {e}，本次不切换",
                source.display(),
                target.display()
            );
            return Vec::new();
        }
    }
    args
}

/// 会话真正读写的记忆目录（记忆视图用）。和 [`launch_args`] 共用同一套判定，不另算一份：
/// 用户自己指定的目录 → 单仓库工作区改指的仓库目录 → CLI 的默认规则（cwd 所属仓库根，不是仓库就是 cwd 本身）。
/// None = 这家 CLI 没有按项目存的自动记忆。
///
/// 已经在跑的会话是按它启动那一刻的设置定的目录；这里按现在的设置算，两者只在中途改了启动参数或
/// 账号设置时才会不同。
pub(crate) fn effective_dir(provider: &str, env: &[(String, String)], cwd: Option<&str>, argv: &[String]) -> Option<PathBuf> {
    let plugin = meowo_agent::by_id(provider)?;
    let cwd = trimmed(cwd)?;
    if let Some(dir) = plugin.user_memory_dir(env, Some(Path::new(cwd)), argv) {
        return Some(dir);
    }
    if let Some((target, _)) = redirect(plugin, env, cwd, argv) {
        return Some(target);
    }
    let root = meowo_git::git::memory_project_root(cwd).unwrap_or_else(|| cwd.to_string());
    plugin.memory_dir(Path::new(&root), env)
}

/// 单仓库工作区：改指到所属仓库的记忆目录，以及对应的启动参数。不适用 → None。
fn redirect(
    plugin: &'static dyn meowo_agent::AgentPlugin,
    env: &[(String, String)],
    cwd: &str,
    argv: &[String],
) -> Option<(PathBuf, Vec<String>)> {
    // 用户自己指定了目录（启动参数、项目或用户设置）就不改指：追加的 --settings 优先级最高，会盖掉项目级的
    // 选择，记忆视图看到的（effective_dir 先认用户指定）就和会话实际用的不一致了。
    if plugin.user_memory_dir(env, Some(Path::new(cwd)), argv).is_some() {
        return None;
    }
    let dirs = crate::workspace::grant_dirs(Some(cwd));
    let [dir] = dirs.as_slice() else {
        return None;
    };
    let dir = dir.to_string_lossy().into_owned();
    let root = meowo_git::git::memory_project_root(&dir).unwrap_or(dir);
    let target = plugin.memory_dir(Path::new(&root), env)?;
    let args = plugin.memory_redirect_args(&target, env, argv)?;
    Some((target, args))
}

fn trimmed(cwd: Option<&str>) -> Option<&str> {
    cwd.map(str::trim).filter(|c| !c.is_empty())
}

/// 一个会话的记忆目录：按它的 Agent、目录、账号，以及这家现在的启动参数和环境变量算。
/// 会话的记忆目录，以及这个会话是不是关了自动记忆。
fn session_memory_dir(session_id: i64) -> Result<Option<(PathBuf, bool)>, String> {
    let store = crate::open_store(&crate::db_path())?;
    let provider = store
        .session_provider_opt(session_id)
        .map_err(|e| format!("memory/session: {e}"))?
        .ok_or_else(|| "memory/session_unknown".to_string())?;
    let Some(plugin) = meowo_agent::resolve(Some(&provider)) else {
        return Ok(None);
    };
    let cwd = store.session_cwd(session_id).map_err(|e| format!("memory/session: {e}"))?;
    let profile = store.session_profile(session_id).map_err(|e| format!("memory/session: {e}"))?;
    let env = crate::terminal::launch_env_for_exact_profile(plugin, profile.as_deref());
    let argv = crate::agent_launch::extra_args(plugin.id());
    let Some(dir) = effective_dir(plugin.id().as_str(), &env, cwd.as_deref(), &argv) else {
        return Ok(None);
    };
    let disabled = plugin.auto_memory_disabled(&env, trimmed(cwd.as_deref()).map(Path::new), &argv);
    Ok(Some((dir, disabled)))
}

/// 记忆视图：会话正在用的记忆列表。这家 Agent 没有自动记忆 → None（前端不显示入口）。
#[tauri::command]
pub(crate) async fn session_memory(session_id: i64) -> Result<Option<meowo_agent::memory_view::MemoryListDto>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        Ok(session_memory_dir(session_id)?.map(|(dir, disabled)| meowo_agent::memory_view::MemoryListDto {
            disabled,
            ..meowo_agent::memory_view::list(&dir)
        }))
    })
    .await
    .map_err(|e| format!("memory/join: {e}"))?
}

/// 记忆视图：一条记忆的正文。只读会话自己那份目录里的文件。
#[tauri::command]
pub(crate) async fn session_memory_entry(
    session_id: i64,
    file: String,
) -> Result<meowo_agent::memory_view::MemoryBodyDto, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (dir, _) = session_memory_dir(session_id)?.ok_or_else(|| "memory/unsupported".to_string())?;
        meowo_agent::memory_view::read(&dir, &file)
    })
    .await
    .map_err(|e| format!("memory/join: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("meowo-host-memscope-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 建一个工作区：根目录下 `<id>.json` 登记 + `<id>/` 中枢目录（与 meowo-git workspace 的布局一致）。
    fn workspace(root: &Path, id: &str, dirs: &[&Path]) -> std::path::PathBuf {
        let hub = root.join(id);
        std::fs::create_dir_all(&hub).unwrap();
        let manifest = serde_json::json!({
            "version": 1,
            "name": id,
            "dirs": dirs.iter().map(|d| d.to_string_lossy().into_owned()).collect::<Vec<_>>(),
            "createdAt": 1,
        });
        std::fs::write(root.join(format!("{id}.json")), manifest.to_string()).unwrap();
        hub
    }

    fn git_init(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        let ok = std::process::Command::new("git").arg("-C").arg(dir).args(["init", "-q"]).status().unwrap();
        assert!(ok.success());
    }

    /// M2/M3：单仓库工作区加参数并合并旧记忆；多仓库工作区、普通目录、别家 CLI 不加。
    /// 工作区根是进程级的测试钩子，四种情况放在同一个测试里顺序跑，免得并发测试互相改根。
    #[test]
    fn only_single_repo_workspaces_get_redirected() {
        let base = tmp("scope");
        let ws_root = base.join("workspaces");
        let config = base.join("claude-config");
        std::fs::create_dir_all(&config).unwrap();
        let env = vec![("CLAUDE_CONFIG_DIR".to_string(), config.to_string_lossy().into_owned())];
        let repo = base.join("repo");
        git_init(&repo);
        let other = base.join("other");
        git_init(&other);
        meowo_git::workspace::set_test_root(Some(ws_root.clone()));

        // 单仓库工作区：参数指向仓库的记忆目录，中枢里的旧记忆并过去。
        let hub = workspace(&ws_root, "one-abc123", &[&repo]);
        let hub_s = hub.to_string_lossy().into_owned();
        let hub_mem = meowo_agent::by_id("claude").unwrap().memory_dir(&hub, &env).unwrap();
        std::fs::create_dir_all(&hub_mem).unwrap();
        std::fs::write(hub_mem.join("MEMORY.md"), "- [旧](old.md) — 中枢里的旧记忆\n").unwrap();
        std::fs::write(hub_mem.join("old.md"), "OLD").unwrap();

        let args = launch_args("claude", &env, Some(&hub_s), &[]);
        assert_eq!(args.first().map(String::as_str), Some("--settings"), "{args:?}");
        let v: serde_json::Value = serde_json::from_str(&args[1]).unwrap();
        let target = std::path::PathBuf::from(v["autoMemoryDirectory"].as_str().unwrap());
        let root = meowo_git::git::memory_project_root(&repo.to_string_lossy()).unwrap();
        assert_eq!(target, meowo_agent::by_id("claude").unwrap().memory_dir(Path::new(&root), &env).unwrap());
        assert_eq!(std::fs::read_to_string(target.join("old.md")).unwrap(), "OLD");
        assert!(std::fs::read_to_string(target.join("MEMORY.md")).unwrap().contains("](old.md)"));
        assert!(hub_mem.join("old.md").exists(), "原文件保留");

        // 别家 CLI：没声明能力，不加。
        for other_provider in ["codex", "kimi", "opencode", "antigravity"] {
            assert!(launch_args(other_provider, &env, Some(&hub_s), &[]).is_empty(), "{other_provider}");
        }

        // 多仓库工作区：工作区层，保持原样。
        let multi = workspace(&ws_root, "multi-def456", &[&repo, &other]);
        assert!(launch_args("claude", &env, Some(&multi.to_string_lossy()), &[]).is_empty());

        // 普通仓库目录（不是中枢）：不加。
        assert!(launch_args("claude", &env, Some(&repo.to_string_lossy()), &[]).is_empty());

        // 记忆视图看到的目录和会话实际用的是同一份（effective_dir 与 launch_args 共用判定）。
        let claude = meowo_agent::by_id("claude").unwrap();
        let eff = |cwd: &Path, argv: &[String]| effective_dir("claude", &env, Some(&cwd.to_string_lossy()), argv);
        assert_eq!(eff(&hub, &[]), Some(target.clone()), "单仓库工作区：仓库那份");
        assert_eq!(eff(&multi, &[]), claude.memory_dir(&multi, &env), "多仓库工作区：中枢那份");
        assert_eq!(eff(&repo, &[]), Some(target.clone()), "普通仓库目录：仓库那份");
        let sub = repo.join("src");
        std::fs::create_dir_all(&sub).unwrap();
        assert_eq!(eff(&sub, &[]), Some(target.clone()), "仓库子目录：仍是仓库根那份");
        let wt = base.join("repo-wt");
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "init"])
            .status()
            .unwrap();
        assert!(ok.success());
        let ok = std::process::Command::new("git").arg("-C").arg(&repo).args(["worktree", "add", "-q"]).arg(&wt).status().unwrap();
        assert!(ok.success());
        assert_eq!(eff(&wt, &[]), Some(target.clone()), "worktree：和主仓库共用一份");
        let plain = base.join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        assert_eq!(eff(&plain, &[]), claude.memory_dir(&plain, &env), "不是仓库：目录本身");
        let mine = base.join("mine-mem");
        let flag = vec!["--settings".to_string(), serde_json::json!({ "autoMemoryDirectory": mine }).to_string()];
        assert_eq!(eff(&hub, &flag), Some(mine.clone()), "启动参数里自己指定的目录");
        assert!(effective_dir("codex", &env, Some(&hub_s), &[]).is_none(), "别家 CLI 没有这个能力");

        // 用户启动参数里有自己的 --settings：不加（claude 只认最后一个），也不合并。
        std::fs::write(hub_mem.join("later.md"), "L").unwrap();
        let user_settings = vec!["--settings".to_string(), r"C:\x\my.json".to_string()];
        assert!(launch_args("claude", &env, Some(&hub_s), &user_settings).is_empty());
        assert!(!target.join("later.md").exists());

        // 项目里（会话 cwd 的 .claude/settings*.json）设了记忆目录：同样不加，视图显示项目指定的那份。
        let proj_dir = base.join("proj-mem");
        std::fs::create_dir_all(hub.join(".claude")).unwrap();
        let proj_file = hub.join(".claude").join("settings.local.json");
        std::fs::write(&proj_file, serde_json::json!({ "autoMemoryDirectory": proj_dir }).to_string()).unwrap();
        assert!(launch_args("claude", &env, Some(&hub_s), &[]).is_empty());
        assert_eq!(eff(&hub, &[]), Some(proj_dir), "项目设置里指定的目录");
        std::fs::remove_file(&proj_file).unwrap();

        // 用户自己设过记忆目录：不加，也不合并。
        let user_dir = base.join("user-mem");
        std::fs::write(config.join("settings.json"), serde_json::json!({ "autoMemoryDirectory": user_dir }).to_string()).unwrap();
        assert!(launch_args("claude", &env, Some(&hub_s), &[]).is_empty());
        assert!(!target.join("later.md").exists());
        assert_eq!(eff(&hub, &[]), Some(user_dir), "settings.json 里自己指定的目录");

        meowo_git::workspace::set_test_root(None);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// 真机探针（ignored，会起真实 claude、花一次很小的调用）：沙箱里建一个只挂 `MEOWO_PROBE_REPO` 的工作区，
    /// 用本函数算出的参数，经 portable_pty 的 CommandBuilder（托管终端同一条拼命令行的路）在 PTY 里起
    /// `claude -p`，问它记忆目录。断言回答里有仓库记忆目录的编码名。中枢的记忆目录是空的，不会往真实记忆里写。
    ///
    /// `MEOWO_PROBE_REPO=C:\...\meowo cargo test -p meowo-app --lib memory_scope::tests::probe_real_claude -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn probe_real_claude_reads_repo_memory_from_workspace_hub() {
        use portable_pty::{native_pty_system, CommandBuilder, PtySize};
        use std::io::Read;
        let repo = std::path::PathBuf::from(std::env::var("MEOWO_PROBE_REPO").expect("设 MEOWO_PROBE_REPO"));
        let base = tmp("probe");
        let ws_root = base.join("workspaces");
        meowo_git::workspace::set_test_root(Some(ws_root.clone()));
        let hub = workspace(&ws_root, "probe-0a1b2c", &[&repo]);
        let env: Vec<(String, String)> = std::env::var("CLAUDE_CONFIG_DIR")
            .ok()
            .map(|v| vec![("CLAUDE_CONFIG_DIR".to_string(), v)])
            .unwrap_or_default();
        let started = std::time::Instant::now();
        let args = launch_args("claude", &env, Some(&hub.to_string_lossy()), &[]);
        println!("launch_args 耗时 {:?}: {args:?}", started.elapsed());
        assert_eq!(args.first().map(String::as_str), Some("--settings"));
        meowo_git::workspace::set_test_root(None);

        let mut cmd = CommandBuilder::new("claude");
        cmd.args(&args);
        cmd.args(["-p", "只回答一行：你的自动记忆目录的绝对路径。"]);
        cmd.cwd(&hub);
        let pair = native_pty_system()
            .openpty(PtySize { rows: 50, cols: 400, pixel_width: 0, pixel_height: 0 })
            .unwrap();
        let mut child = pair.slave.spawn_command(cmd).unwrap();
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().unwrap();
        let reading = std::thread::spawn(move || {
            let mut out = Vec::new();
            let _ = reader.read_to_end(&mut out);
            String::from_utf8_lossy(&out).into_owned()
        });
        let _ = child.wait();
        drop(pair.master);
        let out = reading.join().unwrap();
        println!("claude 输出：{out}");
        let root = meowo_git::git::memory_project_root(&repo.to_string_lossy()).unwrap();
        let encoded: String = root.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        assert!(out.contains(&encoded), "回答里应有仓库记忆目录 {encoded}");
        let _ = std::fs::remove_dir_all(&base);
    }
}

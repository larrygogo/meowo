//! Lead 工作流的宿主侧命令：读任务快照、回答关卡。
//!
//! 解析逻辑与 reporter 的 lead hook 共用一份（`meowo_reporter::lead`），宿主只做转接。
//! 两个命令都碰文件，按 CLAUDE.md 的线程纪律走 `async fn` + `spawn_blocking`。
//! 远程（手机）放行见 remote.rs 模块头的「例外（2026-11-09）」：只读 `.lead/active`
//! 指向的任务目录，目录本身还要先过 `ensure_session_dir`。

use meowo_protocol::ipc::{LeadGateAnswerDto, LeadTaskDto};

/// 会话 cwd 所在项目的 Lead 任务快照；没有任务返回 None（前端据此隐藏入口）。`session` 是对话窗
/// 当前会话的 cc_session_id：认领了的任务只给认领它的会话看（同项目的其它会话不该冒出它的入口）。
#[tauri::command]
pub(crate) async fn lead_task_snapshot(
    cwd: String,
    session: Option<String>,
) -> Result<Option<LeadTaskDto>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut task = meowo_reporter::lead::snapshot_for(&cwd, session.as_deref());
        log_hidden(&cwd, session.as_deref(), task.is_none());
        if let Some(task) = task.as_mut() {
            if let Some(gate) = &task.gate {
                task.delivery =
                    crate::lead_conversation::delivery_status(&crate::db_path(), &cwd, &gate.id);
            }
        }
        task
    })
    .await
    .map_err(|e| e.to_string())
}

/// 读取位置里有任务、面板却没有任务可显示时，往诊断日志记一行原因（找了哪些 `.lead`、各任务的阶段和归属）。此前什么都不记，
/// 用户报「看不到 lead 面板」时诊断包里一行相关记录都没有（2026-11-24）。前端每 4 秒轮询一次，
/// 同一会话只在原因变了时记，任务出现后清掉记录，之后再消失会重新记。
fn log_hidden(cwd: &str, session: Option<&str>, hidden: bool) {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static LAST: OnceLock<Mutex<HashMap<(String, String), String>>> = OnceLock::new();
    // 前端在拿到会话 id 之前也会查一次（session 为空），这种瞬时状态不记。
    let Some(sid) = session.filter(|s| !s.is_empty()) else { return };
    let key = (cwd.to_owned(), sid.to_owned());
    let mut last = LAST.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if !hidden {
        last.remove(&key);
        return;
    }
    let Some(reason) = meowo_reporter::lead::hidden_reason(cwd, Some(sid)) else { return };
    if last.get(&key) == Some(&reason) {
        return;
    }
    eprintln!("[lead] 面板没有任务可显示 · cwd={cwd} · session={sid} · {reason}");
    last.insert(key, reason);
}

/// leader 回答关卡。核对关卡 id 与状态后写入 answered；同一答案重复提交视为成功。
///
/// 优先使用归属会话支持的送达机制。仅当原生终端具备启动唤醒 hook 时才尝试恢复，
/// 不把对话会话转成终端。恢复失败不影响作答本身，答复已落盘。
// 参数即前端 invoke 的键（与 AnswerLeadGateArgs 一一对应），收进结构体会改变桥上的形状。
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub(crate) async fn answer_lead_gate(
    app: tauri::AppHandle,
    cwd: String,
    gate_id: String,
    choice: String,
    note: String,
    version: Option<String>,
    answers: Option<Vec<meowo_protocol::ipc::LeadQuestionAnswerDto>>,
    check_notes: Option<Vec<meowo_protocol::ipc::LeadCheckNoteDto>>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        // 按关卡 id 找任务：关卡可能挂在非 active 的旧任务里（做空审查 M4）
        let task = meowo_reporter::lead::task_of_gate_checked(&cwd, &gate_id)?;
        use tauri::Manager;
        let db = app.state::<crate::AppState>().db_path.clone();
        let managed = crate::lead_conversation::answer_and_deliver_checked(
            &db,
            &cwd,
            &gate_id,
            &LeadGateAnswerDto { choice, note, answers: answers.unwrap_or_default(), check_notes: check_notes.unwrap_or_default() },
            Some(app.clone()),
            version.as_deref(),
        )?;
        if !managed {
            if let Err(e) = resume_owner_if_gone(&app, &task) {
                eprintln!("Lead 关卡答复已保存，但恢复会话失败：{e}");
            }
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 关卡归属会话的 claude 进程不在了 → 以托管终端恢复它。托管终端还开着或外部终端里仍在跑 → 不动。
#[tauri::command]
pub(crate) async fn retry_lead_gate_delivery(
    app: tauri::AppHandle,
    cwd: String,
    gate_id: String,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Manager;
        let db = app.state::<crate::AppState>().db_path.clone();
        crate::lead_conversation::retry(&db, &cwd, &gate_id, Some(app))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn resume_owner_if_gone(app: &tauri::AppHandle, task: &std::path::Path) -> Result<(), String> {
    use tauri::Manager;
    let Ok(owner) = crate::lead_conversation::owner(task) else {
        return Ok(());
    };
    let state = app.state::<crate::AppState>();
    let store = crate::open_store(&state.db_path)?;
    let Some(sid) = store
        .find_session_id_pub(&owner)
        .map_err(|e| e.to_string())?
    else {
        return Ok(()); // 找不到会话：交给用户打开时注入
    };
    let provider = store.session_provider(sid).map_err(|e| e.to_string())?;
    if !auto_resume_on_answer(&provider) || crate::lead_conversation::chat_owner(&store, sid) {
        return Ok(()); // 答复已保存，面板提示打开会话后说一句继续
    }
    if state.ptys.is_managed(sid) || crate::terminal::session_agent_alive(&store, sid)? {
        return Ok(()); // 进程还在，后台 wait 会唤醒
    }
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        let session = store.get_session(sid).map_err(|e| e.to_string())?;
        if !crate::session_command::is_safe_id(&session.cc_session_id) {
            return Err("无效 session_id".into());
        }
        let cwd = store.session_cwd(sid).map_err(|e| e.to_string())?;
        crate::terminal::start_managed_resume_sized(
            app.clone(),
            state.ptys.clone(),
            sid,
            cwd,
            session.cc_session_id,
            provider,
            crate::pty::TerminalSize::new(120, 40),
            None,
        )
        .map(|_| ())
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (sid, provider);
        Ok(())
    }
}

/// 未声明 LeadCap 的也可能是完全没有 hook 的插件，只有能在恢复时主动唤醒的才可拉起。
pub(crate) fn auto_resume_on_answer(provider: &str) -> bool {
    meowo_agent::resolve(Some(provider)).is_some_and(|plugin| plugin.lead_wake_on_resume())
}

#[cfg(test)]
mod auto_resume_tests {
    /// 没有声明 LeadCap 的基础档同样不能靠重新打开终端自动唤醒。
    #[test]
    fn only_a_declared_wake_hook_can_resume_on_answer() {
        assert!(super::auto_resume_on_answer("claude"));
        assert!(super::auto_resume_on_answer(""));
        let eligible = meowo_agent::all()
            .iter()
            .map(|plugin| plugin.id().as_str())
            .filter(|id| super::auto_resume_on_answer(id))
            .collect::<Vec<_>>();
        assert_eq!(eligible, ["claude"]);
        assert!(!super::auto_resume_on_answer("nope"));
    }
}

// ---------------- 一键安装 / 卸载（设置 → Lead 工作流） ----------------

use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// 只有 Claude 版给 Write：审查报告落到任务目录 `agents/redteam-<序号>.md`，主会话只收路径和短结论，
/// 不让整份报告挤进主会话上下文。Write 只许写这一个报告文件由 REVIEW 正文约束。其他 provider 的审查角色
/// 保持只读（REVIEW 共用，写不了文件时把完整报告作为答复返回）。
const REDTEAM_HEADER: &str = "---\nname: lead-redteam\ndescription: 独立对照规格和证据验证交付，不修改源码。\ntools: Read, Grep, Glob, Bash, Write\n---\n\n";
/// 安装文件里的标记：卸载只删带它的文件，用户自己写的同名文件不碰。
pub(crate) use meowo_git::team::MANAGED_MARK;
/// wait（asyncRewake）最多挂 7 天，hook timeout 设得更长一点，交给 reporter 自己按时退出。
const WAIT_TIMEOUT_SECS: u64 = 8 * 24 * 3600;

/// lead 的 hook 条目：`"<reporter>" lead <mode>`。
fn lead_cmd(reporter: &str, mode: &str) -> String {
    format!("\"{reporter}\" lead {mode}")
}

/// 是不是 lead 工作流的 hook：本版（reporter 的 lead 子命令）或初版（~/.claude/lead/hook.py）。
/// 后者由新版接管——两套同时跑会双重拦截。
fn is_lead_hook(cmd: &str) -> bool {
    let c = cmd.replace('\\', "/");
    (c.contains("meowo-reporter") && (c.contains(" lead ") || c.trim_end().ends_with(" lead")))
        || c.contains(".claude/lead/hook.py")
}

/// 从 settings 的 hooks 里删掉所有 lead 条目；删空的分组和事件也一并清掉。
fn strip_lead_hooks(settings: &mut Value) {
    let Some(hooks) = settings.get_mut("hooks").and_then(Value::as_object_mut) else {
        return;
    };
    for groups in hooks.values_mut() {
        if let Some(arr) = groups.as_array_mut() {
            for g in arr.iter_mut() {
                if let Some(hs) = g.get_mut("hooks").and_then(Value::as_array_mut) {
                    hs.retain(|h| {
                        !h.get("command")
                            .and_then(Value::as_str)
                            .is_some_and(is_lead_hook)
                    });
                }
            }
            arr.retain(|g| {
                g.get("hooks")
                    .and_then(Value::as_array)
                    .is_none_or(|hs| !hs.is_empty())
            });
        }
    }
    hooks.retain(|_, groups| groups.as_array().is_none_or(|a| !a.is_empty()));
    if hooks.is_empty() {
        if let Some(obj) = settings.as_object_mut() {
            obj.remove("hooks");
        }
    }
}

fn push_group(settings: &mut Value, event: &str, group: Value) {
    if !settings["hooks"].is_object() {
        settings["hooks"] = json!({});
    }
    let mut groups = settings["hooks"][event]
        .as_array()
        .cloned()
        .unwrap_or_default();
    groups.push(group);
    settings["hooks"][event] = Value::Array(groups);
}

fn add_lead_hooks(settings: &mut Value, reporter: &str) {
    let h =
        |mode: &str| json!({"type": "command", "command": lead_cmd(reporter, mode), "timeout": 10});
    let wait = json!({"type": "command", "command": lead_cmd(reporter, "wait"), "asyncRewake": true, "timeout": WAIT_TIMEOUT_SECS});
    // SessionStart：注入规格与进度；会话恢复时若关卡已作答，wait 立刻唤醒模型。
    push_group(
        settings,
        "SessionStart",
        json!({"hooks": [h("session"), wait.clone()]}),
    );
    push_group(
        settings,
        "PostToolUse",
        json!({"matcher": "Write|Edit|MultiEdit|Bash|PowerShell", "hooks": [h("claim")]}),
    );
    // PreToolUse：lead-redteam 只许写任务目录 agents/ 下的审查报告（reporter lead/guard.rs）。
    // 不挂 Bash：每条命令都起一个进程太重，Bash 写文件由主会话前后对比 git status 事后核对。
    push_group(
        settings,
        "PreToolUse",
        json!({"matcher": "Write|Edit|NotebookEdit", "hooks": [h("guard")]}),
    );
    // Stop：实施阶段拦截；有挂起关卡时 wait 在后台等答复，答了就唤醒。
    push_group(settings, "Stop", json!({"hooks": [h("stop"), wait]}));
    // UserPromptSubmit：终端里没有关卡卡片，leader 直接打字回复（「通过」「驳回 理由」「选 2」）也算作答
    // （reporter lead/reply.rs）。只认用户输入的原话，agent 写不出来。
    push_group(settings, "UserPromptSubmit", json!({"hooks": [h("prompt")]}));
}

fn read_settings(path: &Path) -> Result<Value, String> {
    match std::fs::read_to_string(path) {
        Ok(text) if text.trim().is_empty() => Ok(json!({})),
        // 根节点必须是对象：数组之类的形态下面的 `settings["hooks"] = …` 会 panic（做空审查 L3）
        Ok(text) => match serde_json::from_str::<Value>(&text) {
            Ok(v) if v.is_object() => Ok(v),
            _ => Err("lead/settings_invalid".to_owned()),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(e.to_string()),
    }
}

/// 写 ~/.claude/settings.json：这是用户自己的文件，claude 也在同时读写它。
/// 原子写（唯一临时名 + fsync + rename，崩溃/并发都不会留半截），首次覆盖前留原件备份。
fn write_settings(path: &Path, v: &Value) -> Result<(), String> {
    let text = serde_json::to_string_pretty(v).map_err(|e| e.to_string())? + "\n";
    if path.exists() {
        meowo_agent::wiring::backup_once(path).map_err(|e| e.to_string())?;
    }
    meowo_agent::fsutil::write_atomic(path, &text).map_err(|e| e.to_string())
}

fn managed_file(path: &Path) -> bool {
    std::fs::read_to_string(path).is_ok_and(|t| t.contains(MANAGED_MARK))
}

/// 这个 skill 目录是不是 Meowo 托管的（Lead）。账号间共享 skill 时要跳过它：
/// 它由本模块给每个账号单独装，见 [`all_claude_dirs`]。
pub(crate) fn is_managed_skill_dir(dir: &Path) -> bool {
    managed_file(&dir.join("SKILL.md"))
}

/// 安装到 claude 配置目录：skill、做空子代理、hook。可重复执行（先删旧条目再加）。
/// 同名文件若是用户自己写的（没有托管标记），不覆盖，报错让用户先处理。
pub(crate) fn install_into(
    claude_dir: &Path,
    reporter: &str,
    registry: Option<&Path>,
) -> Result<(), String> {
    if !claude_dir.is_dir() {
        return Err("lead/claude_missing".into()); // 没装 Claude Code 不凭空造目录
    }
    let skill_body = meowo_agent::lead_install::skill_body(reporter)?;
    let skill = claude_dir.join("skills/lead/SKILL.md");
    let agent = claude_dir.join("agents/lead-redteam.md");
    // 初版（~/.claude/lead/hook.py 那套）留下的同名文件不带托管标记，但它就是要被接管的对象：
    // 先备份成 *.prototype-bak 再覆盖。不是初版的同名文件才算用户自己的，拒绝覆盖（做空审查 H3）。
    let prototype = claude_dir.join("lead/hook.py").exists();
    for p in [&skill, &agent] {
        if p.exists() && !managed_file(p) {
            if !prototype {
                return Err("lead/user_file_exists".into());
            }
            std::fs::copy(p, p.with_extension("md.prototype-bak")).map_err(|e| e.to_string())?;
        }
    }
    if prototype {
        if let Some(reg) = registry {
            migrate_prototype_registry(&claude_dir.join("lead/sessions.json"), reg);
        }
    }
    let settings_path = claude_dir.join("settings.json");
    let mut settings = read_settings(&settings_path)?;
    std::fs::create_dir_all(claude_dir.join("skills/lead")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(claude_dir.join("agents")).map_err(|e| e.to_string())?;
    write_if_changed(&skill, &skill_body)?;
    write_if_changed(&agent, &format!("{REDTEAM_HEADER}{}", meowo_agent::lead_install::REVIEW))?;
    // 每次启动 refresh_if_installed 都会走到这里：hook 已是目标状态就不重写 settings.json——
    // 否则每启动一次就改一次用户文件的 mtime、多一个与 claude 并发写同一文件的窗口。
    let before = settings.clone();
    strip_lead_hooks(&mut settings);
    add_lead_hooks(&mut settings, reporter);
    if settings == before {
        return Ok(());
    }
    write_settings(&settings_path, &settings)
}

/// 托管文件内容没变就不写（理由同 settings.json），变了走原子写：claude 可能正在读 skill。
fn write_if_changed(path: &Path, body: &str) -> Result<(), String> {
    if std::fs::read_to_string(path).is_ok_and(|t| t == body) {
        return Ok(());
    }
    meowo_agent::fsutil::write_atomic(path, body).map_err(|e| e.to_string())
}

/// 初版的「会话 → 任务」登记表并进新登记表（新表已有的会话不动），进行中的任务不必重新认领。
fn migrate_prototype_registry(old: &Path, new: &Path) {
    let Ok(text) = std::fs::read_to_string(old) else {
        return;
    };
    let Ok(Value::Object(old_map)) = serde_json::from_str::<Value>(&text) else {
        return;
    };
    let mut map = match std::fs::read_to_string(new)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
    {
        Some(Value::Object(m)) => m,
        _ => serde_json::Map::new(),
    };
    for (k, v) in old_map {
        map.entry(k).or_insert(v);
    }
    // 原子写：这张登记表 reporter（lead hook，每次一个进程）随时在读写，直接 write 先截断，
    // 并发读到空表再写回就把别的会话的认领冲掉（同 meowo-reporter lead.rs 认领处的做法）。
    let _ = meowo_agent::fsutil::write_atomic(new, &Value::Object(map).to_string());
}

/// 卸载：只删带托管标记的文件与 lead hook 条目，其余原样保留。
pub(crate) fn uninstall_from(claude_dir: &Path) -> Result<(), String> {
    let skill = claude_dir.join("skills/lead/SKILL.md");
    if managed_file(&skill) {
        std::fs::remove_file(&skill).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_dir(claude_dir.join("skills/lead")); // 空了才删得掉
    }
    let agent = claude_dir.join("agents/lead-redteam.md");
    if managed_file(&agent) {
        std::fs::remove_file(&agent).map_err(|e| e.to_string())?;
    }
    let settings_path = claude_dir.join("settings.json");
    if settings_path.exists() {
        let mut settings = read_settings(&settings_path)?;
        let before = settings.clone();
        strip_lead_hooks(&mut settings);
        if settings != before {
            write_settings(&settings_path, &settings)?;
        }
    }
    Ok(())
}

pub(crate) fn installed_in(claude_dir: &Path) -> bool {
    managed_file(&claude_dir.join("skills/lead/SKILL.md"))
}

/// 默认 Claude 配置目录（`~/.claude`）。团队开关的状态也以它为准。
pub(crate) fn default_claude_dir() -> Option<PathBuf> {
    claude_dir()
}

fn claude_dir() -> Option<PathBuf> {
    // 只在 debug 构建认的验收台开关：dev 实例的数据目录和各 CLI 目录都隔离了（MEOWO_DB 等），唯独这里
    // 跟着家目录走，在 dev 实例里点「Lead 工作流」「团队」就会改用户真实的 ~/.claude。改 USERPROFILE
    // 来隔离不行：WebView2 起不来调试端口（2026-11-25 验收台实测）。正式版不读它。
    if cfg!(debug_assertions) {
        if let Some(dir) = std::env::var_os("MEOWO_DEV_CLAUDE_HOME").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(dir));
        }
    }
    meowo_agent::home_dir().map(|h| h.join(".claude"))
}

/// Lead 要装进的所有 Claude 数据目录：默认目录在前，后面是每个已建的 Claude 账号目录。
///
/// 账号靠 `CLAUDE_CONFIG_DIR` 把整个数据目录搬走，Claude Code 只读那里的 skills/agents/
/// settings.json——只装默认目录的话，在新账号下开的会话既看不到 lead skill，也没有 lead hook，
/// 整个流程静默失效（用户报障：「你有 lead 模式吗」）。
pub(crate) fn all_claude_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = claude_dir().into_iter().collect();
    dirs.extend(crate::profile::existing_data_dirs(meowo_agent::id::CLAUDE.as_str()));
    dirs
}

/// 开关落到每个目录：`reporter = Some` 安装，`None` 卸载。`dirs[0]` 是默认目录。
///
/// 默认目录失败直接报：开关显示的就是它的状态（[`installed_in`] 只看默认目录）。
/// 账号目录失败只记日志、不报错：报了错前端会保持旧的开关状态，可默认目录已经改了，
/// 开关就和实际相反（做空审查问题 2）。常见原因是账号里有用户自己放的同名文件，不覆盖。
/// 登记表迁移只对默认目录做（初版只装在那里）。
fn apply_to_dirs(dirs: &[PathBuf], reporter: Option<&str>, registry: Option<&Path>) -> Result<(), String> {
    let Some((home, profiles)) = dirs.split_first() else { return Ok(()) };
    match reporter {
        Some(r) => install_into(home, r, registry)?,
        None => uninstall_from(home)?,
    }
    for dir in profiles {
        let result = match reporter {
            Some(r) => install_into(dir, r, None),
            None => uninstall_from(dir),
        };
        if let Err(e) = result {
            eprintln!("Lead 工作流（{}）: {e}", dir.display());
        }
    }
    Ok(())
}

/// 默认目录装着 Lead 时，把它也装进某个账号的数据目录（新建账号时调）。没装或 dev 构建 → 不动。
pub(crate) fn install_into_profile_if_enabled(profile_dir: &Path) {
    if !crate::setup::auto_wire_enabled() {
        return;
    }
    let (Some(home), Some(reporter)) = (claude_dir(), crate::setup::sibling_reporter()) else { return };
    if installed_in(&home) {
        if let Err(e) = install_into(profile_dir, &reporter, None) {
            eprintln!("Lead 工作流装进账号目录失败（{}）: {e}", profile_dir.display());
        }
        // 团队跟着默认目录走：默认目录装着才补装（team::refresh_dirs 自己判断）。
        crate::team::refresh_dirs(&[home, profile_dir.to_path_buf()], &reporter);
    }
}

/// reporter lead 子命令用的登记表（与 board.db 同目录，见 meowo-reporter main.rs）。
pub(crate) fn lead_registry() -> Option<PathBuf> {
    meowo_reporter::db_path().and_then(|p| p.parent().map(|d| d.join("lead-sessions.json")))
}

/// 启动时：装着 Lead 就重装一遍——reporter 路径变了（挪了 app、dev 与安装版混用）要跟着改，
/// 否则所有 lead hook 都会 127、拦截悄悄失效（做空审查 L2）；顺带把 skill 文本更新到本版本。
pub(crate) fn refresh_if_installed() {
    // 与 Meowo 自身 hook 同一道 dev 门：dev 构建一启动就把 lead hook 改指到 target/debug，
    // 挂着的 wait 会锁住那个 exe（cargo build 报 os error 5），cargo clean 后拦截与注入一起静默失效
    // （做空审查第二轮 M4）。
    if !crate::setup::auto_wire_enabled() {
        return;
    }
    let Some(reporter) = crate::setup::sibling_reporter() else {
        return;
    };
    // Claude 装着 Lead 才刷新它；账号目录也在这里对齐：开关打开之后才建的账号、以及老账号，都靠它补上（#173）。
    // 不能像 main 那样在 Claude 没装时提前 return：下面还要刷新 codex/kimi/antigravity/opencode 的 Lead。
    if claude_dir().is_some_and(|home| installed_in(&home)) {
        let dirs = all_claude_dirs();
        for dir in &dirs {
            if let Err(e) = install_into(dir, &reporter, None) {
                eprintln!("Lead 工作流启动时刷新失败（{}）: {e}", dir.display());
            }
        }
        // 团队是 Lead 的扩展，同一时机刷新：reporter 路径变了守卫 hook 要跟着改，否则守卫悄悄失效。
        crate::team::refresh_dirs(&dirs, &reporter);
    }
    let _guard = PROVIDER_INSTALL_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let settings = crate::settings::load_settings();
    for plugin in meowo_agent::all()
        .iter()
        .copied()
        .filter(|plugin| plugin.lead().is_some())
    {
        let cap = plugin.lead().expect("已由能力过滤");
        let mut installations = plugin.resolve().into_iter().collect::<Vec<_>>();
        for profile in settings
            .profiles
            .get(plugin.id().as_str())
            .into_iter()
            .flatten()
        {
            if let Ok((inst, _)) = known_provider_profile(plugin, Some(&profile.id)) {
                installations.push(inst);
            }
        }
        // 只有用户曾安装的独立目录才刷新，不把默认账号选择扩散到其他账号。
        for inst in installations
            .into_iter()
            .filter(|inst| meowo_agent::lead_install::managed_present(cap, inst))
        {
            let version = crate::probe_cli_version(plugin);
            if let Err(error) =
                meowo_agent::lead_install::install(cap, &inst, version.as_deref(), &reporter)
            {
                eprintln!("Lead 工作流刷新[{}]失败: {error}", plugin.id());
            }
        }
    }
}

/// 设置页读开关状态：以「是否真的装着」为准，不另存一份设置（两者不会不一致）。
#[tauri::command]
pub(crate) async fn lead_workflow_installed() -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(|| Ok(claude_dir().is_some_and(|d| installed_in(&d))))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn set_lead_workflow(enabled: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        claude_dir().ok_or("lead/claude_missing")?;
        let reporter = if enabled {
            Some(crate::setup::sibling_reporter().ok_or("lead/reporter_missing")?)
        } else {
            None
        };
        let dirs = all_claude_dirs();
        if reporter.is_none() {
            // 团队离不开 Lead 的任务目录和关卡：关 Lead 时一起卸，不留一套没人管的角色和守卫。
            crate::team::uninstall_dirs(&dirs);
        }
        apply_to_dirs(&dirs, reporter.as_deref(), lead_registry().as_deref())
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------------- 插件声明的原生安装（旧 Claude 开关保持独立） ----------------

// 查询与改动共享锁，防止较早开始的查询覆盖安装成功后刚更新的运行时缓存。
static PROVIDER_INSTALL_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn provider_installation_state(
    plugin: &dyn meowo_agent::AgentPlugin,
    installation: Option<&meowo_agent::Installation>,
    profile: Option<(&str, &str)>,
    version: Option<&str>,
    reporter: Option<&str>,
) -> meowo_protocol::ipc::LeadProviderInstallationDto {
    use meowo_agent::lead_install;
    // 仅支持 API 账号的插件共用默认目录；不能给这些账号单独安装，也不能借用默认账号的启用状态。
    let missing = match profile {
        None => "lead/provider_missing",
        Some(_) if plugin.profile().is_none() => "lead/shared_profile",
        Some(_) => "lead/profile_missing",
    };
    let mut dto = meowo_protocol::ipc::LeadProviderInstallationDto {
        provider: plugin.id().as_str().into(),
        profile_id: profile.map(|(id, _)| id.into()),
        profile_name: profile.map(|(_, name)| name.into()),
        name: plugin.display_name().into(),
        version: version.map(str::to_owned),
        configured: false,
        supported: false,
        managed: false,
        installed: false,
        assets_installed: false,
        hooks_installed: false,
        automatic_continue: false,
        notes: Vec::new(),
        reason: Some(missing.into()),
    };
    let Some(cap) = plugin.lead() else {
        dto.reason = Some("lead/provider_unsupported".into());
        return dto;
    };
    let Some(inst) = installation else { return dto };
    dto.configured = inst.data_dir.is_dir();
    let state = lead_install::inspect(cap, inst, version, reporter.unwrap_or(""));
    dto.supported = state.supported;
    dto.managed = lead_install::managed_present(cap, inst);
    dto.assets_installed = state.assets_present;
    dto.hooks_installed = state.hooks_present;
    dto.installed = state.installed;
    // 自动继续 = 本机 CLI 版本上插件声明的原生续跑机制成立（任务 .lead/20261113-lead-tui：
    // codex app-server / opencode HTTP / kimi·antigravity 会话内等待器）。托管会话路线已删除。
    dto.automatic_continue =
        dto.installed && lead_install::native_continue_for(cap, version).is_some();
    if dto.automatic_continue {
        dto.notes = cap.continue_notes().iter().map(|key| (*key).into()).collect();
    }
    // 身份策略仅是准入条件；模型等待、答复消费及离线恢复仍需各自闭环证据，不能从磁盘安装推导。
    dto.reason = if !dto.configured {
        Some(missing.into())
    } else if reporter.is_none() {
        Some("lead/reporter_missing".into())
    } else {
        state.reason
    };
    dto
}

fn known_provider_profile(
    plugin: &dyn meowo_agent::AgentPlugin,
    profile_id: Option<&str>,
) -> Result<(meowo_agent::Installation, Option<String>), String> {
    match profile_id {
        None => plugin
            .resolve()
            .map(|inst| (inst, None))
            .ok_or_else(|| "lead/provider_missing".into()),
        Some(id) => {
            // 账号名来自 IPC；即使设置文件被手工编辑，也不允许它变成跨目录路径。
            if id.is_empty()
                || !id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            {
                return Err("lead/profile_missing".into());
            }
            let settings = crate::settings::load_settings();
            let profile = settings
                .profiles
                .get(plugin.id().as_str())
                .and_then(|profiles| profiles.iter().find(|profile| profile.id == id))
                .ok_or("lead/profile_missing")?;
            if plugin.profile().is_none() {
                return Err("lead/shared_profile".into());
            }
            let root = crate::profile::profile_root(plugin.id().as_str(), id);
            if !root.is_dir() {
                return Err("lead/profile_missing".into());
            }
            plugin
                .installation_for_profile(&root)
                .map(|inst| (inst, Some(profile.name.clone())))
                .ok_or_else(|| "lead/profile_missing".into())
        }
    }
}

fn provider_installation_states_locked() -> Vec<meowo_protocol::ipc::LeadProviderInstallationDto> {
    let reporter = crate::setup::sibling_reporter();
    let settings = crate::settings::load_settings();
    let mut states = Vec::new();
    for plugin in meowo_agent::all()
        .iter()
        .copied()
        .filter(|plugin| plugin.lead().is_some())
    {
        let version = crate::probe_cli_version(plugin);
        let inst = plugin.resolve();
        states.push(provider_installation_state(
            plugin,
            inst.as_ref(),
            None,
            version.as_deref(),
            reporter.as_deref(),
        ));
        for profile in settings
            .profiles
            .get(plugin.id().as_str())
            .into_iter()
            .flatten()
        {
            let inst = known_provider_profile(plugin, Some(&profile.id))
                .ok()
                .map(|(inst, _)| inst);
            states.push(provider_installation_state(
                plugin,
                inst.as_ref(),
                Some((&profile.id, &profile.name)),
                version.as_deref(),
                reporter.as_deref(),
            ));
        }
    }
    states
}

pub(crate) fn provider_installation_states() -> Vec<meowo_protocol::ipc::LeadProviderInstallationDto>
{
    let _guard = PROVIDER_INSTALL_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let states = provider_installation_states_locked();
    crate::lead_runtime::replace_installations(&states);
    states
}

#[tauri::command]
pub(crate) async fn lead_provider_installations(
) -> Result<Vec<meowo_protocol::ipc::LeadProviderInstallationDto>, String> {
    tauri::async_runtime::spawn_blocking(|| Ok(provider_installation_states()))
        .await
        .map_err(|_| "lead/worker_failed".to_owned())?
}

#[tauri::command]
pub(crate) async fn set_lead_provider_enabled(
    args: meowo_protocol::ipc::SetLeadProviderEnabledArgs,
) -> Result<meowo_protocol::ipc::LeadProviderInstallationDto, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = PROVIDER_INSTALL_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let plugin = meowo_agent::by_id(&args.provider).ok_or("lead/provider_unsupported")?;
        let cap = plugin.lead().ok_or("lead/provider_unsupported")?;
        let (inst, profile_name) = known_provider_profile(plugin, args.profile_id.as_deref())?;
        let reporter = crate::setup::sibling_reporter();
        let version = crate::probe_cli_version(plugin);
        let result = if args.enabled {
            meowo_agent::lead_install::install(
                cap,
                &inst,
                version.as_deref(),
                reporter.as_deref().ok_or("lead/reporter_missing")?,
            )
            .map(|_| ())
        } else {
            // 卸载不受未知版本、缺少 reporter 影响，只处理该账号拥有托管标记的文件。
            meowo_agent::lead_install::uninstall(cap, &inst)
        };
        let state = provider_installation_state(
            plugin,
            Some(&inst),
            args.profile_id.as_deref().zip(profile_name.as_deref()),
            version.as_deref(),
            reporter.as_deref(),
        );
        // 出错后也按磁盘现状收回能力，不能让部分回滚留下旧的运行时启用状态。
        crate::lead_runtime::update_installation(&state);
        result?;
        Ok(state)
    })
    .await
    .map_err(|_| "lead/worker_failed".to_owned())?
}

// ---------------- 关卡巡检：看板「待拍板」+ 通知 ----------------

/// 巡检间隔。关卡由 agent 写文件发起，没有推送通道；读的是最近 20 个项目里的几个小文件。
const GATE_POLL: std::time::Duration = std::time::Duration::from_secs(10);

/// 有关卡挂起的会话按任务归属映射；同一次巡检处理已回答的托管投递。
/// 搬旧 `.lead` 的间隔（以关卡巡检轮数计，GATE_POLL=10s → 5 分钟）。
const MIGRATE_EVERY: u32 = 30;

/// 把最近会话所在项目里的旧 `.lead` 搬进 Meowo 数据目录（关卡 B-20261124-lead-migrate，leader 选「自动搬走」）。
/// 每个项目只在有旧目录时才动；结果写诊断日志，被 git 跟踪留在原处的也记一行，方便用户自己决定删不删。
fn migrate_legacy(store: &meowo_store::Store) {
    let Ok(cwds) = store.recent_cwds(50) else {
        return;
    };
    let Some(registry) = lead_registry() else {
        return;
    };
    // 归属会话还没结束的任务不搬：会话闲着等用户时文件不会变，只看修改时间会把它搬走（redteam-1 问题 2）。
    let live = store.unended_agent_session_ids().unwrap_or_default();
    let mut seen = std::collections::HashSet::new();
    for cwd in cwds {
        let cwd = std::path::Path::new(&cwd);
        let legacy = meowo_reporter::lead::migrate::legacy_dirs(cwd);
        if legacy.is_empty() || !seen.insert(legacy.clone()) {
            continue;
        }
        let tracked = |lead: &std::path::Path| {
            lead.parent()
                .is_some_and(|repo| crate::git::has_tracked_files(&repo.to_string_lossy(), ".lead"))
        };
        let Some(report) = meowo_reporter::lead::migrate::migrate(cwd, &registry, tracked, &live) else {
            continue;
        };
        if !report.moved.is_empty() || !report.skipped.is_empty() {
            let skipped: Vec<String> = report.skipped.iter().map(|(name, why)| format!("{name}({why})")).collect();
            eprintln!(
                "[lead] 迁移旧任务 · cwd={} · 搬走 {} 个 · 跳过 {}",
                cwd.display(),
                report.moved.len(),
                if skipped.is_empty() { "无".into() } else { skipped.join("、") }
            );
        }
        if let Some(kept) = report.kept_tracked {
            eprintln!("[lead] {} 被 git 跟踪，已复制到 Meowo 数据目录，原处保留未删", kept.display());
        }
    }
}

fn scan_gate_states(
    store: &meowo_store::Store,
    mut answered: impl FnMut(&Path),
) -> std::collections::HashSet<i64> {
    let mut out = std::collections::HashSet::new();
    let Ok(cwds) = store.recent_cwds(20) else {
        return out;
    };
    for cwd in cwds {
        // 项目里所有任务的关卡，不只 active 指向的那个（做空审查 M4）
        for (task, gate) in meowo_reporter::lead::project_gates(&cwd) {
            if gate.status == "answered" || (gate.kind == "C" && gate.review.is_some()) {
                answered(&task);
            }
            if gate.status != "pending" {
                continue;
            }
            let owner = std::fs::read_to_string(task.join(".owner")).unwrap_or_default();
            if let Ok(Some(sid)) = store.find_session_id_pub(owner.trim()) {
                out.insert(sid);
            }
        }
    }
    out
}

/// 归属会话已离线（进程退出、Meowo 重启后托管终端随之退出）时，看板标不上「待处理」，
/// watch.rs 的通知循环也会跳过它——leader 在手机上就完全不知道有关卡在等他（做空审查第二轮 H1）。
/// 这种情况直接推一次手机推送（Bark，用户配置过才会发），每个关卡只推一次。
fn notify_offline_gates(
    store: &meowo_store::Store,
    want: &std::collections::HashSet<i64>,
    pushed: &mut std::collections::HashSet<String>,
) {
    let settings = crate::settings::load_settings();
    let lang = crate::settings::ui_lang(&settings);
    let Ok(cwds) = store.recent_cwds(20) else {
        return;
    };
    for cwd in cwds {
        for (task, gate) in meowo_reporter::lead::project_gates(&cwd) {
            if gate.status != "pending" || pushed.contains(&gate.id) {
                continue;
            }
            let owner = std::fs::read_to_string(task.join(".owner")).unwrap_or_default();
            let Ok(Some(sid)) = store.find_session_id_pub(owner.trim()) else {
                continue;
            };
            // 在线的会话由看板标记 + watch.rs 的常规通知负责；只有标不上（离线）的才走这里。
            let marked = store.pending_review_of(sid).ok().flatten().as_deref() == Some("gate");
            if want.contains(&sid)
                && marked
                && crate::terminal::session_agent_alive(store, sid).unwrap_or(false)
            {
                continue;
            }
            pushed.insert(gate.id.clone());
            let project = std::path::Path::new(&cwd)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            crate::push::push_session(
                &settings,
                crate::push::PushMessage {
                    title: format!(
                        "{project} · {}",
                        crate::settings::tr(lang, "notify.pending.gate")
                    ),
                    body: gate.title.clone(),
                    session_id: sid,
                    urgent: true,
                },
            );
        }
    }
}

/// 关卡挂起 → 会话标成 pending_review=gate：看板/侧栏/托盘的「待处理」、桌面通知、手机推送都复用
/// 现有链路（watch.rs 按 pending_review 指纹发通知）。关卡答完或撤掉 → 清掉。reporter 处理 Stop 时会
/// 清 pending_review，所以每轮都按文件重新对齐，而不是只写一次。
pub(crate) fn spawn_gate_watcher(app: tauri::AppHandle) {
    use tauri::Manager;
    let spawned = std::thread::Builder::new()
        .name("lead-gates".into())
        .spawn(move || {
            refresh_if_installed();
            // dev 门只限制自动写配置；运行时缓存仍从实际文件建立，普通会话启动不再扫描。
            let _ = provider_installation_states();
            // 已经为哪些关卡推送过（每个关卡只推一次）。重启后会再推一次，可以接受。
            let mut pushed: std::collections::HashSet<String> = std::collections::HashSet::new();
            let mut tick: u32 = 0;
            loop {
                std::thread::sleep(GATE_POLL);
                let db_path = app.state::<crate::AppState>().db_path.clone();
                let Ok(store) = crate::open_store(&db_path) else {
                    continue;
                };
                // 首轮就搬一次，之后每 5 分钟一次：跳过的任务（在等答复、最近还在改）下一轮再搬。
                if tick.is_multiple_of(MIGRATE_EVERY) {
                    migrate_legacy(&store);
                }
                tick = tick.wrapping_add(1);
                let want = scan_gate_states(&store, |task| {
                    // 投递挪到独立线程：服务卡住时最坏要等几十秒，别拖住所有会话的待处理标记与推送（做空 R10）。
                    crate::lead_conversation::reconcile_task_detached(
                        db_path.clone(),
                        task.to_path_buf(),
                        Some(app.clone()),
                    );
                });
                let now = crate::now_ms();
                let mut changed = false;
                notify_offline_gates(&store, &want, &mut pushed);
                for sid in &want {
                    if store.pending_review_of(*sid).ok().flatten().is_none() {
                        // 只在空着时写：真有工具审批/提问在等时，不拿关卡盖掉它。会话已 ended 时写不进去
                        // （set_pending_review 的条件），以实际是否变成 gate 为准，避免每轮都刷看板（做空审查 M1）。
                        let _ =
                            store.set_pending_review(*sid, meowo_store::PendingReview::Gate, now);
                        changed |=
                            store.pending_review_of(*sid).ok().flatten().as_deref() == Some("gate");
                    }
                }
                // 以库为准清理：Meowo 重启后内存里没有上次标过谁，残留的 gate 标记也要清掉。
                for sid in store
                    .sessions_with_pending_review("gate")
                    .unwrap_or_default()
                {
                    if !want.contains(&sid) {
                        let _ = store.clear_pending_review_kind(
                            sid,
                            meowo_store::PendingReview::Gate,
                            now + 1,
                        );
                        changed |= store.pending_review_of(sid).ok().flatten().is_none();
                    }
                }
                if changed {
                    crate::watch::emit_board_changed(&app, "lead-gate");
                }
            }
        });
    if let Err(error) = spawned {
        eprintln!("Lead 关卡巡检线程启动失败: {error}");
    }
}

#[cfg(test)]
mod install_tests {
    use super::*;

    /// 测试用临时目录（app crate 不引 tempfile：现有测试一律 temp_dir + 唯一名）。
    struct Tmp(PathBuf);
    impl Tmp {
        fn new() -> Self {
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let p =
                std::env::temp_dir().join(format!("meowo-lead-install-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Tmp(p)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn settings_of(dir: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap()
    }

    fn lead_cmds(v: &Value) -> Vec<String> {
        let mut out = vec![];
        let Some(obj) = v["hooks"].as_object() else {
            return out;
        };
        for groups in obj.values() {
            for g in groups.as_array().into_iter().flatten() {
                for h in g["hooks"].as_array().into_iter().flatten() {
                    if let Some(c) = h["command"].as_str().filter(|c| is_lead_hook(c)) {
                        out.push(c.to_owned());
                    }
                }
            }
        }
        out
    }

    /// 用户报障「你有 lead 模式吗」：在新加的账号下开会话，lead skill 和 hook 都不在。
    /// 开关必须落到每个账号目录，关掉时也要一起卸。
    #[test]
    fn toggle_covers_every_profile_dir() {
        let tmp = Tmp::new();
        let home = tmp.path().join(".claude");
        let prof = tmp.path().join("profiles/claude/work");
        for d in [&home, &prof] {
            std::fs::create_dir_all(d).unwrap();
            write_settings(&d.join("settings.json"), &json!({})).unwrap();
        }
        let dirs = vec![home.clone(), prof.clone()];

        apply_to_dirs(&dirs, Some("C:/m/meowo-reporter.exe"), None).unwrap();
        for d in &dirs {
            assert!(installed_in(d), "{}", d.display());
            assert!(d.join("agents/lead-redteam.md").exists());
            assert!(lead_cmds(&settings_of(d)).iter().any(|c| c.ends_with(" lead stop")));
        }

        apply_to_dirs(&dirs, None, None).unwrap();
        for d in &dirs {
            assert!(!installed_in(d), "{}", d.display());
            assert!(lead_cmds(&settings_of(d)).is_empty());
        }

        // 账号里有用户自己的同名 skill：默认目录照装、整体不报错（开关状态跟默认目录走），
        // 用户的文件不被覆盖。
        std::fs::create_dir_all(prof.join("skills/lead")).unwrap();
        std::fs::write(prof.join("skills/lead/SKILL.md"), "我自己的 lead").unwrap();
        apply_to_dirs(&dirs, Some("C:/m/meowo-reporter.exe"), None).unwrap();
        assert!(installed_in(&home));
        assert_eq!(std::fs::read_to_string(prof.join("skills/lead/SKILL.md")).unwrap(), "我自己的 lead");
    }

    #[test]
    fn install_then_uninstall_restores_user_settings() {
        let tmp = Tmp::new();
        let dir = tmp.path().join(".claude");
        std::fs::create_dir_all(dir.join("skills/mine")).unwrap();
        std::fs::write(dir.join("skills/mine/SKILL.md"), "用户自己的 skill").unwrap();
        let original = json!({
            "model": "opus",
            "hooks": {
                "Stop": [{"hooks": [{"type": "command", "command": "\"C:/m/meowo-reporter.exe\""}]}],
                "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "my-guard.sh"}]}]
            }
        });
        write_settings(&dir.join("settings.json"), &original).unwrap();

        install_into(&dir, "C:/m/meowo-reporter.exe", None).unwrap();
        assert!(installed_in(&dir));
        assert_eq!(std::fs::read_to_string(dir.join("skills/lead/SKILL.md")).unwrap(), meowo_agent::lead_install::skill_body("C:/m/meowo-reporter.exe").unwrap());
        assert_eq!(std::fs::read_to_string(dir.join("agents/lead-redteam.md")).unwrap(), format!("{REDTEAM_HEADER}{}", meowo_agent::lead_install::REVIEW));
        let v = settings_of(&dir);
        let cmds = lead_cmds(&v);
        for mode in ["session", "claim", "stop", "wait", "guard", "prompt"] {
            assert!(
                cmds.iter().any(|c| c.ends_with(&format!(" lead {mode}"))),
                "{mode}: {cmds:?}"
            );
        }
        assert_eq!(v["model"], "opus");
        assert_eq!(v["hooks"]["Stop"][0], original["hooks"]["Stop"][0]);
        // 用户自己的 PreToolUse 组原样留在前面，guard 只追加一组、只挂写文件的工具（不挂 Bash）。
        let pre = v["hooks"]["PreToolUse"].as_array().unwrap();
        assert_eq!(pre.len(), 2);
        assert_eq!(pre[0], original["hooks"]["PreToolUse"][0]);
        assert_eq!(pre[1]["matcher"], "Write|Edit|NotebookEdit");
        assert!(pre[1]["hooks"][0]["command"].as_str().unwrap().ends_with(" lead guard"));
        let waits: Vec<&Value> = v["hooks"]["Stop"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|g| g["hooks"].as_array().unwrap().iter())
            .filter(|h| h["command"].as_str().unwrap().ends_with(" lead wait"))
            .collect();
        assert_eq!(waits.len(), 1);
        assert_eq!(waits[0]["asyncRewake"], true);
        assert!(waits[0]["timeout"].as_u64().unwrap() > 7 * 24 * 3600);
        // 终端里直接回复关卡：UserPromptSubmit 上挂 prompt（reporter lead/reply.rs）。
        assert!(v["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"].as_str().unwrap().ends_with(" lead prompt"));

        install_into(&dir, "C:/m/meowo-reporter.exe", None).unwrap();
        assert_eq!(
            lead_cmds(&settings_of(&dir)).len(),
            cmds.len(),
            "重复安装不重复追加"
        );

        uninstall_from(&dir).unwrap();
        assert_eq!(settings_of(&dir), original, "卸载后要与安装前 JSON 等价");
        assert!(!installed_in(&dir));
        assert!(!dir.join("skills/lead").exists() && !dir.join("agents/lead-redteam.md").exists());
        assert_eq!(
            std::fs::read_to_string(dir.join("skills/mine/SKILL.md")).unwrap(),
            "用户自己的 skill"
        );
    }

    /// 启动刷新（refresh_if_installed）每次都会走 install_into：内容没变就不能重写用户的
    /// settings.json（无谓改 mtime、和并行写 settings 的 claude 抢文件）；首次改写前要留原件备份。
    #[test]
    fn reinstall_with_same_content_does_not_rewrite_settings() {
        let tmp = Tmp::new();
        let dir = tmp.path().join(".claude");
        std::fs::create_dir_all(&dir).unwrap();
        let settings = dir.join("settings.json");
        let original = "{\n  \"model\": \"opus\"\n}\n";
        std::fs::write(&settings, original).unwrap();

        install_into(&dir, "C:/m/meowo-reporter.exe", None).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("settings.json.meowo-bak")).unwrap(),
            original
        );
        // 把 mtime 拨回很久以前：第二次只要发生了写入，mtime 必然变化，不受文件系统时间粒度影响。
        let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        let pin_mtime = |p: &Path| {
            std::fs::File::options()
                .write(true)
                .open(p)
                .unwrap()
                .set_modified(old)
                .unwrap()
        };
        let skill = dir.join("skills/lead/SKILL.md");
        let agent = dir.join("agents/lead-redteam.md");
        for p in [&settings, &skill, &agent] {
            pin_mtime(p);
        }
        let text = std::fs::read_to_string(&settings).unwrap();

        install_into(&dir, "C:/m/meowo-reporter.exe", None).unwrap();
        assert_eq!(std::fs::read_to_string(&settings).unwrap(), text);
        for p in [&settings, &skill, &agent] {
            assert_eq!(
                std::fs::metadata(p).unwrap().modified().unwrap(),
                old,
                "{} 被重写",
                p.display()
            );
        }
    }

    #[test]
    fn meowo_startup_rewire_keeps_lead_hooks() {
        // Meowo 每次启动都按 HookSpec 整理自己的条目并删掉重复项。lead 条目带参数（`lead stop`），
        // 认领规则要求余参恰好为空，所以它们应被当作「别人的 hook」原样保留。这里用与 claude 插件
        // 相同的命令形态构造 spec（plugins/claude/mod.rs 的 HOOKS），防止将来改认领规则时误删。
        use meowo_agent::{
            CommandSpec, ConfigFormat, EnsureOutcome, HookEvent, HookSpec, MissingConfig,
        };
        static EV: [HookEvent; 4] = [
            HookEvent::matched("SessionStart", "*"),
            HookEvent::matched("PreToolUse", "AskUserQuestion"),
            HookEvent::matched("PostToolUse", "*"),
            HookEvent::matched("Stop", "*"),
        ];
        static SPEC: HookSpec = HookSpec {
            config_rel: "settings.json",
            format: ConfigFormat::ClaudeJson,
            missing: MissingConfig::CreateFrom("{}"),
            events: &EV,
            command: CommandSpec {
                quote_exe: true,
                with_provider: false,
                ps_call_operator: false,
            },
        };
        let tmp = Tmp::new();
        let dir = tmp.path().join(".claude");
        std::fs::create_dir_all(&dir).unwrap();
        let reporter = "C:/m/meowo-reporter.exe";
        install_into(&dir, reporter, None).unwrap();
        let before = lead_cmds(&settings_of(&dir));
        let text = std::fs::read_to_string(dir.join("settings.json")).unwrap();
        let after_text = match SPEC.ensure_hooks(&text, reporter, "claude") {
            EnsureOutcome::Changed(t) => t,
            EnsureOutcome::Unchanged => text,
            EnsureOutcome::Abandon(r) => panic!("{r:?}"),
        };
        assert_eq!(
            lead_cmds(&serde_json::from_str(&after_text).unwrap()),
            before
        );
    }

    #[test]
    fn replaces_python_prototype_and_respects_user_files() {
        let tmp = Tmp::new();
        let dir = tmp.path().join(".claude");
        std::fs::create_dir_all(&dir).unwrap();
        let proto = json!({"hooks": {"Stop": [{"hooks": [
            {"type": "command", "command": "python \"C:/Users/x/.claude/lead/hook.py\" stop"}]}]}});
        write_settings(&dir.join("settings.json"), &proto).unwrap();
        install_into(&dir, "C:/m/meowo-reporter.exe", None).unwrap();
        assert!(
            !lead_cmds(&settings_of(&dir))
                .iter()
                .any(|c| c.contains("hook.py")),
            "初版 Python hook 要被接管"
        );
        assert_eq!(
            install_into(&tmp.path().join("nope"), "x", None),
            Err("lead/claude_missing".into())
        );
        let dir2 = tmp.path().join(".claude2");
        std::fs::create_dir_all(dir2.join("skills/lead")).unwrap();
        std::fs::write(dir2.join("skills/lead/SKILL.md"), "我自己的 lead").unwrap();
        assert_eq!(
            install_into(&dir2, "x", None),
            Err("lead/user_file_exists".into())
        );
        uninstall_from(&dir2).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir2.join("skills/lead/SKILL.md")).unwrap(),
            "我自己的 lead"
        );
    }

    #[test]
    fn takes_over_python_prototype_files_with_backup_and_migrates_registry() {
        // 做空审查 H3：作者机器上的真实情况——初版的 skill 和子代理文件都在、都没有托管标记，
        // 而且 ~/.claude/lead/hook.py 在。原来直接报 user_file_exists，接管落空。
        let tmp = Tmp::new();
        let dir = tmp.path().join(".claude");
        std::fs::create_dir_all(dir.join("skills/lead")).unwrap();
        std::fs::create_dir_all(dir.join("agents")).unwrap();
        std::fs::create_dir_all(dir.join("lead")).unwrap();
        std::fs::write(dir.join("skills/lead/SKILL.md"), "初版 skill").unwrap();
        std::fs::write(dir.join("agents/lead-redteam.md"), "初版做空").unwrap();
        std::fs::write(dir.join("lead/hook.py"), "# 初版").unwrap();
        std::fs::write(
            dir.join("lead/sessions.json"),
            r#"{"old-sid":"C:/p/.lead/t"}"#,
        )
        .unwrap();
        let reg = tmp.path().join("lead-sessions.json");
        std::fs::write(&reg, r#"{"new-sid":"C:/q/.lead/u"}"#).unwrap();

        install_into(&dir, "C:/m/meowo-reporter.exe", Some(&reg)).unwrap();
        assert!(installed_in(&dir));
        assert_eq!(
            std::fs::read_to_string(dir.join("skills/lead/SKILL.md.prototype-bak")).unwrap(),
            "初版 skill"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("agents/lead-redteam.md.prototype-bak")).unwrap(),
            "初版做空"
        );
        let merged: Value = serde_json::from_str(&std::fs::read_to_string(&reg).unwrap()).unwrap();
        assert_eq!(
            merged,
            json!({"new-sid": "C:/q/.lead/u", "old-sid": "C:/p/.lead/t"})
        );
    }

    #[test]
    fn refuses_non_object_settings() {
        // 做空审查 L3：根节点是数组时原来会 panic
        let tmp = Tmp::new();
        let dir = tmp.path().join(".claude");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("settings.json"), "[]").unwrap();
        assert_eq!(
            install_into(&dir, "x", None),
            Err("lead/settings_invalid".into())
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("settings.json")).unwrap(),
            "[]",
            "不改用户文件"
        );
    }
}

#[cfg(test)]
mod provider_install_tests {
    use super::*;
    use meowo_agent::AgentPlugin;
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let root = std::env::temp_dir().join(format!(
                "meowo-provider-host-install-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&root).unwrap();
            Self(root)
        }
        fn installation(
            &self,
            plugin: &dyn AgentPlugin,
            directory: &str,
        ) -> meowo_agent::Installation {
            let variant = &plugin.variants()[0];
            let data_dir = self.0.join(directory);
            std::fs::create_dir_all(&data_dir).unwrap();
            meowo_agent::Installation {
                id: plugin.id(),
                variant_tag: variant.tag,
                data_dir_from_env: false,
                data_dir,
                hooks: variant.hooks,
                auth: variant.auth,
                launch: None,
                launch_stem: variant.launch.stem,
                trust: None,
                profile: None,
            }
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn missing_cli_missing_account_and_shared_account_have_distinct_states() {
        let shared = meowo_agent::by_id("antigravity").unwrap();
        let isolated = meowo_agent::by_id("codex").unwrap();
        let account = Some(("work", "工作"));
        for (plugin, profile, reason) in [
            (shared, account, "lead/shared_profile"),
            (isolated, account, "lead/profile_missing"),
            (shared, None, "lead/provider_missing"),
            (isolated, None, "lead/provider_missing"),
        ] {
            let dto = provider_installation_state(plugin, None, profile, None, None);
            assert_eq!(dto.reason.as_deref(), Some(reason), "{}", plugin.id());
            assert_eq!(dto.profile_id.as_deref(), profile.map(|pair| pair.0));
            assert!(!dto.configured && !dto.supported && !dto.managed);
            assert!(!dto.installed && !dto.automatic_continue);
        }
    }

    #[test]
    fn provider_states_keep_asset_install_and_automatic_continuation_separate() {
        let fixture = Fixture::new();
        let providers: [(&dyn AgentPlugin, &str); 3] = [
            (&meowo_agent::plugins::codex::Codex, "0.167.2"),
            (&meowo_agent::plugins::kimi::Kimi, "2.5.3"),
            (&meowo_agent::plugins::opencode::Opencode, "1.19.3"),
        ];
        for (plugin, version) in providers {
            let inst = fixture.installation(plugin, plugin.id().as_str());
            let cap = plugin.lead().unwrap();
            let before = provider_installation_state(
                plugin,
                Some(&inst),
                None,
                Some(version),
                Some("meowo-reporter.exe"),
            );
            assert!(before.configured && before.supported);
            assert!(!before.managed && !before.installed && !before.automatic_continue);
            meowo_agent::lead_install::install(cap, &inst, Some(version), "meowo-reporter.exe")
                .unwrap();
            let installed = provider_installation_state(
                plugin,
                Some(&inst),
                None,
                Some(version),
                Some("meowo-reporter.exe"),
            );
            assert!(
                installed.installed
                    && installed.managed
                    && installed.assets_installed
                    && installed.hooks_installed
            );
            // 本机版本上原生续跑机制成立才算可自动继续（做空指出：此前写死 false，与真机闭环矛盾）。
            // kimi 2.5.3 低于会话内等待器的查证版本，只装 Lead、不自动继续。
            let expected = matches!(plugin.id().as_str(), "codex" | "opencode");
            assert_eq!(
                installed.automatic_continue,
                expected,
                "{}",
                plugin.id().as_str()
            );
            assert_eq!(
                meowo_agent::lead_install::native_continue_for(cap, Some(version)).is_some(),
                expected
            );
            let unknown = provider_installation_state(
                plugin,
                Some(&inst),
                None,
                None,
                Some("meowo-reporter.exe"),
            );
            assert!(!unknown.supported && unknown.managed && !unknown.automatic_continue);
            assert_eq!(unknown.reason.as_deref(), Some("lead/version_unsupported"));
            meowo_agent::lead_install::uninstall(cap, &inst).unwrap();
            assert!(
                !provider_installation_state(
                    plugin,
                    Some(&inst),
                    None,
                    Some(version),
                    Some("meowo-reporter.exe")
                )
                .managed
            );
        }
    }

    /// leader 在关卡 Q 接受的风险要写在设置页（原出自已移除的 gemini 插件：自动继续会在 /settings、登录对话框开着时
    /// 直接开新一轮；现役插件都没有说明）。
    /// 说明来自插件声明，只在本机版本上续跑成立时给；其余 CLI 与续跑不成立的版本没有说明。
    #[test]
    fn continue_notes_come_from_the_plugin_and_only_with_automatic_continue() {
        let fixture = Fixture::new();
        let providers: [(&dyn AgentPlugin, &str, &[&str]); 4] = [
            (&meowo_agent::plugins::kimi::Kimi, "2.6.0", &[]),
            (
                &meowo_agent::plugins::antigravity::Antigravity,
                "1.5.18",
                &["lead/note_waiter_needs_approval"],
            ),
            (&meowo_agent::plugins::codex::Codex, "0.167.2", &[]),
            (&meowo_agent::plugins::opencode::Opencode, "1.19.3", &[]),
        ];
        for (plugin, version, expected) in providers {
            let inst = fixture.installation(plugin, &format!("{}-{version}", plugin.id().as_str()));
            let cap = plugin.lead().unwrap();
            meowo_agent::lead_install::install(cap, &inst, Some(version), "meowo-reporter.exe")
                .unwrap();
            let state = provider_installation_state(
                plugin,
                Some(&inst),
                None,
                Some(version),
                Some("meowo-reporter.exe"),
            );
            assert_eq!(state.notes, expected.to_vec(), "{} {version}", plugin.id().as_str());
            if !expected.is_empty() {
                assert!(state.automatic_continue);
            }
        }
    }

    #[test]
    fn installing_one_account_never_installs_or_copies_auth_into_another() {
        let fixture = Fixture::new();
        let plugin = &meowo_agent::plugins::codex::Codex;
        let cap = plugin.lead().unwrap();
        let default = fixture.installation(plugin, "default");
        let work = fixture.installation(plugin, "work");
        std::fs::write(
            default.data_dir.join("auth.json"),
            "test-only credential fixture",
        )
        .unwrap();
        meowo_agent::lead_install::install(cap, &default, Some("0.167.2"), "meowo-reporter.exe")
            .unwrap();
        let pending = provider_installation_state(
            plugin,
            Some(&work),
            Some(("work", "工作")),
            Some("0.167.2"),
            Some("meowo-reporter.exe"),
        );
        assert!(!pending.managed);
        assert_eq!(pending.profile_id.as_deref(), Some("work"));
        meowo_agent::lead_install::install(cap, &work, Some("0.167.2"), "meowo-reporter.exe")
            .unwrap();
        assert!(!work.data_dir.join("auth.json").exists());
        meowo_agent::lead_install::uninstall(cap, &work).unwrap();
        assert!(
            provider_installation_state(
                plugin,
                Some(&default),
                None,
                Some("0.167.2"),
                Some("meowo-reporter.exe")
            )
            .installed
        );
        assert_eq!(
            std::fs::read_to_string(default.data_dir.join("auth.json")).unwrap(),
            "test-only credential fixture"
        );
    }
}

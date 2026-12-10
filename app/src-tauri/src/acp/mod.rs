//! 对话界面的后端：按家选结构化协议（decisions D5、D11）。
//! - [`session`]：ACP（Kimi、OpenCode、Antigravity）；
//! - [`claude`]：Claude 的 stream-json 控制协议；
//! - [`codex`]：`codex app-server`。
//!
//! 前端只认一组命令（`send_acp_prompt` 等），这里按会话属于哪个宿主分派。

pub mod claude;
pub mod codex;
pub mod kimi_journal;
pub mod kimi_kap;
pub mod ws_client;
pub mod acp_dialect;
pub mod acp_journal;
pub mod adapter;
pub mod claude_journal;
pub mod codex_journal;
pub mod timeline;
pub mod commands;
pub mod options;
pub mod failure;
pub mod peer;
pub mod requests;
pub mod session;
pub mod title;

/// ACP 权限请求在审批表里的 request_id 前缀：运行时作答据此放行（见 pty.rs runtime_request_kind）。
pub(crate) const REQUEST_PREFIX: &str = "acp-";

/// 旧日志里派子代理的工具卡（记子任务定位之前写的）：交给各家日志转换器认，各自只认自己写的条目 id 或字段格式。
pub(crate) fn legacy_subagent_locator(item_id: &str, input: Option<&str>) -> Option<meowo_protocol::journal::SubagentLocator> {
    claude_journal::legacy_subagent_locator(item_id).or_else(|| codex_journal::legacy_subagent_locator(input))
}

/// 重新打开已结束的对话会话时沿用原会话行：复活成等待、记新进程 pid。各宿主的 `reopen` 共用。
pub(crate) fn revive_row(sid: i64, pid: u32) -> Result<(), String> {
    let store = crate::open_store(&crate::db_path())?;
    let now = crate::now_ms();
    store.revive_for_resume(sid, now, None).map_err(|e| e.to_string())?;
    // 在 Meowo 的对话界面里重新打开过：之后关掉「显示外部会话」也不该把它藏起来。
    // 打标失败只记日志：不能为一个显示标记让重开本身失败。
    if let Err(e) = store.mark_created_in_meowo(sid) {
        eprintln!("记录 Meowo 打开标记失败（会话 {sid}）: {e}");
    }
    // revive_for_resume 只复活 ended / 没认领 pid 的行；写 pid 让存活判定认得新进程。
    store
        .set_session_shared_pid(sid, i64::from(pid), now)
        .map_err(|e| e.to_string())?;
    store
        .set_session_status(sid, meowo_store::SessionStatus::Waiting, now)
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// 重新打开时原会话没存下来、新开了一个：同一行改指新的原生会话 id。
pub(crate) fn rebind_row(sid: i64, new_id: &str) -> Result<(), String> {
    let store = crate::open_store(&crate::db_path())?;
    store.rebind_session_id(sid, new_id).map_err(|e| e.to_string())
}

/// 对话界面判版本用的 CLI 版本：有上次读到的就直接用，后台再刷新一次；没有才当场探测。
/// `--version` 慢的要近 1 秒（opencode 实测 910 ms），探测缓存过期后每个新对话会话都要等它。
/// 启动时预跑探测，见 [`prewarm_versions`]。刚升级 CLI 的那一次
/// 可能还按旧版本判，后台刷新后下一次就对。
pub(crate) fn chat_cli_version(agent: &'static dyn meowo_agent::AgentPlugin) -> Option<String> {
    let id = agent.id().as_str().to_string();
    let known = last_known_versions().lock().ok().and_then(|m| m.get(&id).cloned());
    match known {
        Some(version) => {
            let _ = std::thread::Builder::new()
                .name("chat-version-refresh".into())
                .spawn(move || remember_version(agent));
            version
        }
        None => remember_version(agent),
    }
}

fn last_known_versions() -> &'static std::sync::Mutex<std::collections::HashMap<String, Option<String>>> {
    static M: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, Option<String>>>> =
        std::sync::OnceLock::new();
    M.get_or_init(Default::default)
}

fn remember_version(agent: &'static dyn meowo_agent::AgentPlugin) -> Option<String> {
    let version = crate::probe_cli_version(agent);
    if let Ok(mut m) = last_known_versions().lock() {
        m.insert(agent.id().as_str().to_string(), version.clone());
    }
    version
}

/// App 启动时在后台探测设置里选了对话界面的那几家，第一次新建对话会话不用等。
pub(crate) fn prewarm_versions() {
    let _ = std::thread::Builder::new().name("chat-version-prewarm".into()).spawn(|| {
        let settings = crate::settings::load_settings();
        for agent in meowo_agent::registry::all() {
            if agent.chat_protocol().is_some() && session::surface_of(&settings, agent.id().as_str(), None) == "chat" {
                remember_version(*agent);
            }
        }
    });
}

/// App 退出时收掉所有对话界面进程，连同它们拉起的子进程（MCP、正在跑的命令）。不收的话它们靠 stdin
/// 断开才退，回合进行中会带着工具子进程在后台无人看着继续跑。Windows 上 Orca 同样在退出时杀整棵进程树。
/// 会话行写成已结束，下次打开对话页可以「恢复」回到对话。
pub(crate) fn retire_all() {
    let Ok(store) = crate::open_store(&crate::db_path()) else {
        return;
    };
    let live = store.live_session_liveness().unwrap_or_default();
    for (sid, pid, _) in live {
        if !is_active(sid) {
            continue;
        }
        if let Some(pid) = pid.and_then(|p| u32::try_from(p).ok()) {
            crate::proc::kill_descendants(pid);
        }
        let _ = stop(sid);
        let _ = store.end_session(sid, crate::now_ms());
    }
}

/// 这条会话是不是对话界面会话（不论哪种协议）。
pub(crate) fn is_active(session_id: i64) -> bool {
    adapter::of(session_id).is_some()
}

/// ACP 会话的 agent 侧记录（transcript）说主回合已结束：收掉 agent 自己开的回合。
pub(crate) fn settle_agent_turn(app: &tauri::AppHandle, session_id: i64, info: &meowo_agent::TranscriptInfo) {
    session::settle_agent_turn(app, session_id, info);
}

/// 这条会话的对话进程在跑或正在打开。拉托管终端前问这个，而不是只问 [`is_active`]。
/// 重新打开时进程先起、再花十几秒 session/resume|load 读完长会话，读完才登记、才把新 pid 写进会话行；
/// 这段时间 is_active 与按 pid 判活都说「没在跑」，终端一路放行，同一会话就同时跑着对话进程和终端
/// （实拍 kimi 会话 3591：对话进程 17:17:57 起、终端 17:17:58 起、第一句 17:18:18 才发出）。
pub(crate) fn owns_session(session_id: i64) -> bool {
    is_active(session_id) || opening().lock().is_ok_and(|ids| ids.contains(&session_id))
}

fn opening() -> &'static std::sync::Mutex<std::collections::HashSet<i64>> {
    static OPENING: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<i64>>> =
        std::sync::OnceLock::new();
    OPENING.get_or_init(Default::default)
}

/// 重新打开期间占住会话（见 [`owns_session`]），离开作用域（成功、出错、panic）时放开。
struct Opening(i64);

impl Opening {
    fn mark(session_id: i64) -> Self {
        opening().lock().unwrap_or_else(|e| e.into_inner()).insert(session_id);
        Self(session_id)
    }
}

impl Drop for Opening {
    fn drop(&mut self) {
        opening().lock().unwrap_or_else(|e| e.into_inner()).remove(&self.0);
    }
}

/// 本进程正在跑的对话界面会话（不论哪种协议）。
pub(crate) fn active_session_ids() -> Vec<i64> {
    adapter::live_ids()
}

/// 拉起对话界面会话（用户在设置里把这家切到了「对话」）。`argv` 是终端会话本来的 argv，
/// 各宿主取其程序、按需沿用其余参数；`selections` 是启动选择，权限档从它换算。
pub(crate) fn start(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    provider: &str,
    argv: &[String],
    cwd: &str,
    env: &[(String, String)],
    selections: &std::collections::HashMap<String, String>,
) -> Result<i64, String> {
    let agent = meowo_agent::registry::by_id(provider).ok_or("未知 agent")?;
    let protocol = agent.chat_protocol().ok_or("这个 agent 没有对话界面")?;
    let launch = adapter::Launch { app, broker, provider, options: agent.launch_options(), argv, cwd, env, selections };
    adapter::for_protocol(&protocol).start(&launch)
}

/// 对话会话进行中改了启动选择（权限档、计划、模型、思考档）。返回 `Ok(true)` = 已生效或下一条消息生效；
/// `Ok(false)` = 下次打开会话时生效（跟完全访问之间来回，要启动参数）；这家对话里切不了这一项返回 `Err`。
/// - 模型、思考档：三层都只存下，下一条消息前由宿主按协议写给 Agent（Claude 控制请求、Codex 的
///   turn/start、ACP 的 set_config_option，见 [`options`]）；
/// - Claude：权限档与计划都是 `--permission-mode`，用 `set_permission_mode` 当场切；
/// - Codex：计划、权限档每回合从存档读，下一句生效；
/// - ACP：权限档写 mode（configOption 或 set_mode）当场切；插件声明了计划选项的家（OpenCode），
///   计划下一条消息前写 mode 配置项。
///
/// 返回的第二项是调用方要写进存档的选择（Claude 权限栏里的「计划模式」改记成计划开关，见下）。
pub(crate) fn apply_selection_change(
    session_id: i64,
    provider: &str,
    before: &std::collections::HashMap<String, String>,
    modes: &std::collections::HashMap<String, String>,
    model: Option<&str>,
    effort: Option<&str>,
) -> Result<(bool, std::collections::HashMap<String, String>), String> {
    let mut modes = modes.clone();
    let live = live_switch(session_id, provider, before, &mut modes, model, effort)?;
    Ok((live, modes))
}

fn live_switch(
    session_id: i64,
    provider: &str,
    before: &std::collections::HashMap<String, String>,
    modes: &mut std::collections::HashMap<String, String>,
    model: Option<&str>,
    effort: Option<&str>,
) -> Result<bool, String> {
    use meowo_agent::acp::{acp_permission_tier, AcpTier, ChatProtocol};
    let Some(agent) = meowo_agent::registry::by_id(provider) else {
        return Ok(false);
    };
    let permission_option = agent
        .launch_options()
        .iter()
        .find(|o| o.id == "permission" || o.id == "approval")
        .map(|o| o.id);
    // stream-json 宿主：权限栏里选「计划模式」（终端 Shift+Tab 循环里的那一档）记成计划开关，权限档不动；
    // 在权限栏选了别的档就把计划关掉，免得下次打开又落回计划。两者都是 --permission-mode。
    if matches!(agent.chat_protocol(), Some(ChatProtocol::ClaudeStreamJson)) {
        fold_plan_into_work(agent.launch_options(), permission_option, modes);
    }
    let mut after = before.clone();
    after.extend(modes.clone());
    if let Some(model) = model {
        after.insert("model".into(), model.to_string());
    }
    if let Some(effort) = effort {
        after.insert("effort".into(), effort.to_string());
    }
    let after = &after;
    let changed: Vec<&str> = after
        .iter()
        // 计划从「没记过」变成显式关：不算改动。
        .filter(|(k, v)| before.get(*k) != Some(*v) && !(*k == "work" && *v == "default" && !before.contains_key("work")))
        .map(|(k, _)| k.as_str())
        // 模型、思考档三层都是下一条消息前写给 Agent，不看这里。
        .filter(|k| *k != "model" && *k != "effort")
        .collect();
    if changed.is_empty() {
        return Ok(true);
    }
    let only = |allowed: &[&str]| changed.iter().all(|k| allowed.contains(k) || Some(*k) == permission_option);
    let options = agent.launch_options();
    let (was, now) = (acp_permission_tier(options, before), acp_permission_tier(options, after));
    let entering_full_access = now == Some(AcpTier::FullAccess) && was != Some(AcpTier::FullAccess);
    match agent.chat_protocol() {
        // 计划、权限档每回合从存档读、带进 turn/start，下一句就生效；模型下次打开生效。
        Some(ChatProtocol::CodexAppServer) => Ok(only(&["collaboration"])),
        Some(ChatProtocol::ClaudeStreamJson) => {
            // 进完全访问要 --dangerously-skip-permissions 启动参数，下次打开生效；从完全访问收紧当场切。
            if !only(&["work"]) || entering_full_access {
                return Ok(false);
            }
            // 权限档的取值就是 --permission-mode 的值（含动态读到的 dontAsk），计划开着时以计划为准。
            // 「使用自己的设置」（own）或没选：没有对应的值，下次打开时按 CLI 配置走。
            const LIVE: &[&str] = &["default", "acceptEdits", "auto", "dontAsk", "plan"];
            let picked = permission_option.and_then(|id| after.get(id)).map(String::as_str);
            let mode = if after.get("work").map(String::as_str) == Some("plan") {
                Some("plan")
            } else {
                picked.filter(|p| LIVE.contains(p))
            };
            let Some(mode) = mode else { return Ok(false) };
            claude::set_permission_mode(session_id, mode).map(|_| true)
        }
        Some(ChatProtocol::KimiKap) => {
            if !only(&["work"]) {
                return Err(format!("{} 在对话里切不了这一项", agent.display_name()));
            }
            let permission = permission_option
                .filter(|id| changed.contains(id))
                .and_then(|id| after.get(id))
                .map(String::as_str);
            let plan = changed
                .contains(&"work")
                .then(|| after.get("work").map(String::as_str) == Some("plan"));
            kimi_kap::apply_profile(session_id, permission, plan, None, None).map(|_| true)
        }
        Some(ChatProtocol::Acp(spec)) => {
            // 权限档当场写 mode；插件声明的计划选项下一条消息前写 mode 配置项。别的启动选项
            // Agent 没有对应的配置项，照实说切不了，不写存档。
            let plan_only: Vec<&str> = spec.plan_option.into_iter().collect();
            if !only(&plan_only) {
                return Err(format!("{} 在对话里切不了这一项", agent.display_name()));
            }
            if changed.iter().all(|k| Some(*k) != permission_option) {
                return Ok(true);
            }
            // 完全访问带启动参数或由宿主代答的家（Antigravity），进出都要重开；只靠 mode 的家（Kimi）当场切。
            let full_access_involved = was == Some(AcpTier::FullAccess) || now == Some(AcpTier::FullAccess);
            if full_access_involved && (!spec.full_access_args.is_empty() || spec.full_access_answers_requests) {
                return Ok(false);
            }
            let Some(tier) = now else {
                // 切到「使用 X 自己的设置」：没有对应的 mode，下次打开时不设 mode。
                return Ok(false);
            };
            session::set_tier(session_id, spec, tier).map(|_| true)
        }
        None => Ok(false),
    }
}

/// 对话会话里切不了的栏：ACP 宿主按权限档设 mode，插件声明了计划选项的再写计划；其余会话中可切的栏
/// Agent 没有对应的配置项，对话里不生效。Claude、Codex 的宿主每回合或当场带上这些选择，没有切不了的栏。
pub(crate) fn fixed_modes(provider: &str) -> Vec<String> {
    use meowo_agent::acp::ChatProtocol;
    let Some(agent) = meowo_agent::registry::by_id(provider) else {
        return Vec::new();
    };
    let Some(ChatProtocol::Acp(spec)) = agent.chat_protocol() else {
        return Vec::new();
    };
    agent
        .launch_options()
        .iter()
        .filter(|o| o.id != "permission" && o.id != "approval" && o.id != "model" && Some(o.id) != spec.plan_option)
        .map(|o| o.id.to_string())
        .collect()
}

/// 对话里 `/fork`：同一家、同一目录起新的对话进程，从 `native_id`（Claude 会话 id、Codex thread id、
/// ACP 会话 id）分出一段新会话，返回新会话行 id。原会话不动。
#[allow(clippy::too_many_arguments)]
pub(crate) fn fork(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    provider: &str,
    argv: &[String],
    native_id: &str,
    cwd: &str,
    env: &[(String, String)],
    selections: &std::collections::HashMap<String, String>,
) -> Result<i64, String> {
    let agent = meowo_agent::registry::by_id(provider).ok_or("未知 agent")?;
    let protocol = agent.chat_protocol().ok_or("这个 agent 没有对话界面")?;
    let launch = adapter::Launch { app, broker, provider, options: agent.launch_options(), argv, cwd, env, selections };
    adapter::for_protocol(&protocol).fork(&launch, native_id)
}

/// 这条对话会话能不能 `/fork`：Claude、Codex 的协议都能分叉；ACP 看这家 `initialize` 声明了没有。
pub(crate) fn can_fork(session_id: i64) -> bool {
    let Some(adapter) = adapter::of(session_id) else { return false };
    match adapter.capabilities().fork {
        adapter::ForkSupport::Always => true,
        adapter::ForkSupport::Declared => adapter.forkable(session_id),
    }
}

/// 对话会话里 Agent 报的模型、思考档（见 [`options`]），当前值以存档里用户选的为准。
pub(crate) fn chat_options(
    session_id: i64,
    selections: &std::collections::HashMap<String, String>,
) -> Option<meowo_protocol::ipc::ChatOptionsDto> {
    if !is_active(session_id) {
        return None;
    }
    options::get(session_id).map(|o| options::with_selections(o, selections))
}

/// 权限栏选「计划模式」改记成计划开关（`work=plan`），选别的档则把计划关掉。没有计划栏的家不动。
fn fold_plan_into_work(
    options: &[meowo_agent::LaunchOption],
    permission_option: Option<&str>,
    modes: &mut std::collections::HashMap<String, String>,
) {
    let Some(id) = permission_option else { return };
    if !options.iter().any(|o| o.id == "work") {
        return;
    }
    if modes.get(id).map(String::as_str) == Some("plan") {
        modes.remove(id);
        modes.insert("work".into(), "plan".into());
    } else if modes.contains_key(id) && !modes.contains_key("work") {
        modes.insert("work".into(), "default".into());
    }
}

/// 重新打开已结束的对话会话（恢复回到对话），沿用原会话行 `sid` 与原生会话 id `prior_id`。
#[allow(clippy::too_many_arguments)]
pub(crate) fn reopen(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    sid: i64,
    provider: &str,
    argv: &[String],
    prior_id: &str,
    cwd: &str,
    env: &[(String, String)],
    selections: &std::collections::HashMap<String, String>,
) -> Result<(), String> {
    let agent = meowo_agent::registry::by_id(provider).ok_or("未知 agent")?;
    let _opening = Opening::mark(sid);
    failure::clear(sid);
    let protocol = agent.chat_protocol().ok_or("这个 agent 没有对话界面")?;
    let launch = adapter::Launch {
        app: app.clone(),
        broker,
        provider,
        options: agent.launch_options(),
        argv,
        cwd,
        env,
        selections,
    };
    let result = adapter::for_protocol(&protocol).reopen(&launch, sid, prior_id);
    crate::watch::emit_board_changed(&app, "chat-reopen");
    result
}

/// 对话会话里 Agent 自己报的命令目录（见 [`commands`]）。进程不在跑或还没报时为 None。
pub(crate) fn commands(session_id: i64) -> Option<Vec<meowo_protocol::ipc::ChatCommandDto>> {
    if !is_active(session_id) {
        return None;
    }
    commands::get(session_id)
}

fn prompt(app: tauri::AppHandle, session_id: i64, text: String) -> Result<(), String> {
    failure::clear(session_id);
    adapter::of(session_id).ok_or("对话界面会话已结束")?.prompt(app, session_id, text)
}

fn cancel(session_id: i64) -> Result<(), String> {
    adapter::of(session_id).ok_or("对话界面会话已结束")?.cancel(session_id)
}

pub(crate) fn stop(session_id: i64) -> Result<(), String> {
    adapter::of(session_id).ok_or("对话界面会话已结束")?.stop(session_id)
}

#[tauri::command]
pub(crate) async fn send_acp_prompt(app: tauri::AppHandle, session_id: i64, text: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        // 先判再写：CLI 收到这句就触发 UserPromptSubmit，答复得在那之前写好（同 write_managed_terminal）。
        send_prompt_blocking(app, session_id, text)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 后端自己替用户发一句（换账号前的压缩），和对话页发送同一条路。
pub(crate) fn send_prompt_blocking(app: tauri::AppHandle, session_id: i64, text: String) -> Result<(), String> {
    crate::typed_input::submitted(&crate::db_path(), session_id, &text);
    prompt(app, session_id, text)
}

#[tauri::command]
pub(crate) async fn cancel_acp_turn(session_id: i64) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || cancel(session_id))
        .await
        .map_err(|e| e.to_string())?
}

/// 结束对话界面的进程；会话行收尾后，对话页的「恢复」即在终端里接着这个会话。
/// `for_terminal`：「在终端继续」先过 [`check_continue_in_terminal`]，不过就报错、不关进程，
/// 免得恢复失败时对话也没了（先校验后动作，decisions D9）。
#[tauri::command]
pub(crate) async fn stop_acp_session(session_id: i64, for_terminal: Option<bool>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        if for_terminal == Some(true) {
            check_continue_in_terminal(session_id)?;
        }
        stop(session_id)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 「在终端继续」关进程前的校验。Orca 转终端前同样逐项核对（structured-chat-cli-fork.ts）：
/// 所属账号还在、这一轮没在跑、这家有恢复参数、CLI 存了可接续的会话。
/// 声明了 `fresh_session_args` 的（claude `--session-id`）没有会话文件也放行：终端那边按同一 id 新开
/// （同 Orca 对话重启的做法，见 terminal/restart.rs `swap_resume_without_transcript`）。
fn check_continue_in_terminal(session_id: i64) -> Result<(), String> {
    crate::terminal::ensure_resumable_profile(session_id)?;
    let store = crate::open_store(&crate::db_path())?;
    let header = store.session_header(session_id).map_err(|e| e.to_string())?;
    continue_in_terminal_verdict(
        &header.provider,
        &header.status,
        || {
            meowo_agent::by_id(&header.provider)
                .and_then(|agent| agent.telemetry())
                .and_then(|telemetry| telemetry.transcript())
                .and_then(|spec| spec.resolve_transcript_path(None, header.cwd.as_deref(), &header.cc_session_id))
                .is_some()
        },
    )
}

/// 纯判断（便于单测）：`has_saved` 只在需要时才去找会话文件。
fn continue_in_terminal_verdict(
    provider: &str,
    status: &str,
    has_saved: impl FnOnce() -> bool,
) -> Result<(), String> {
    if status == "running" {
        return Err("这一轮还在进行，等它结束或先点中断，再到终端继续".into());
    }
    let agent = meowo_agent::resolve(Some(provider)).ok_or("未知 agent")?;
    if agent.resume_args().is_empty() {
        return Err(format!("{} 不支持在终端恢复会话", agent.display_name()));
    }
    if agent.fresh_session_args().is_empty() && !has_saved() {
        return Err("这条对话还没有保存下来的内容，没法在终端接着；先在对话里发一句话".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::continue_in_terminal_verdict as verdict;

    #[test]
    fn continue_in_terminal_checks_before_stopping() {
        assert!(verdict("claude", "running", || true).unwrap_err().contains("还在进行"));
        assert!(verdict("codex", "waiting", || false).unwrap_err().contains("没有保存"));
        assert!(verdict("codex", "waiting", || true).is_ok());
        assert!(verdict("antigravity", "waiting", || true).is_ok());
        // Claude 没有会话文件也放行（终端改用 --session-id），而且不必去找文件。
        assert!(verdict("claude", "waiting", || panic!("不该查文件")).is_ok());
    }

    /// 重新打开期间（进程已起、还没登记）也算对话占着，出错返回或 panic 后放开。
    #[test]
    fn reopening_session_counts_as_chat_owned_until_done() {
        let sid = -0x5eed_3591;
        assert!(!super::owns_session(sid));
        {
            let _opening = super::Opening::mark(sid);
            assert!(super::owns_session(sid), "打开中的会话不许另起终端");
        }
        assert!(!super::owns_session(sid), "打开结束（不论成败）就放开");
        let _ = std::panic::catch_unwind(|| {
            let _opening = super::Opening::mark(sid);
            panic!("打开中途出错");
        });
        assert!(!super::owns_session(sid), "panic 也放开");
    }
}

#[cfg(test)]
mod selection_tests {
    use super::fold_plan_into_work;
    use std::collections::HashMap;

    fn modes(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    /// 对话里在权限栏选「计划模式」记成计划开关、权限档不动；切回别的档时计划一并关掉（redteam-4 N5）。
    #[test]
    fn plan_from_the_permission_menu_becomes_the_plan_switch() {
        let claude = meowo_agent::registry::by_id("claude").unwrap();
        let options = claude.launch_options();
        let mut picked = modes(&[("permission", "plan")]);
        fold_plan_into_work(options, Some("permission"), &mut picked);
        assert_eq!(picked, modes(&[("work", "plan")]));
        let mut picked = modes(&[("permission", "acceptEdits")]);
        fold_plan_into_work(options, Some("permission"), &mut picked);
        assert_eq!(picked, modes(&[("permission", "acceptEdits"), ("work", "default")]));
        // 没有计划栏的家原样不动。
        let mut picked = modes(&[("permission", "plan")]);
        fold_plan_into_work(&[], Some("permission"), &mut picked);
        assert_eq!(picked, modes(&[("permission", "plan")]));
    }
}

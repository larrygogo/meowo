//! 对话窗相关命令：恢复回对话、在对话中继续 / 在终端中继续、/clear、/fork。
//! 从 terminal.rs 按职责拆出（只搬不改）。

use super::*;

#[cfg(all(test, any(target_os = "windows", target_os = "macos")))]
mod profile_tests;

/// 存在 sessions.launch_args 里的对话会话标记。键名不和任何启动选项重名，翻译成参数时被忽略。
/// 对话界面新建时写入；这条会话在终端里恢复（含「在终端继续」）时删掉，之后就是终端会话。
pub(crate) const CHAT_SESSION_MARKER: &str = "meowo.ui";

/// 已结束的对话界面会话「恢复」回到对话：按会话存的启动选择重新拼 argv 与环境，交给这家的宿主
/// 用原会话 id 接上（Claude `--resume`、Codex `thread/resume`、ACP `session/resume|load`）。
/// 沿用原会话行，左侧仍是一行。这家已切回终端、或 CLI 版本不够时报错，由前端改走终端恢复。
#[tauri::command]
pub(crate) async fn reopen_chat_session(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    session_id: i64,
) -> Result<(), String> {
    let broker = state.ptys.clone();
    tauri::async_runtime::spawn_blocking(move || reopen_chat_session_blocking(app, broker, session_id))
        .await
        .map_err(|e| e.to_string())?
}

fn reopen_chat_session_blocking(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    sid: i64,
) -> Result<(), String> {
    // 正在换账号或换引擎：等那边开好，不能再起一个进程去接同一段对话。
    let _slot = ContinueInChatSlot::take(sid).ok_or("settings/source_busy")?;
    reopen_as_chat(app, broker, sid, false)
}

/// 这家能不能开对话会话：声明了结构化协议、CLI 版本够。
pub(super) fn chat_agent_ready(provider: &str) -> Result<&'static dyn meowo_agent::AgentPlugin, String> {
    let agent = meowo_agent::resolve(Some(provider)).ok_or("未知 agent")?;
    if agent.chat_protocol().is_none() {
        return Err(format!("{} 没有对话界面", agent.display_name()));
    }
    if !meowo_agent::acp::chat_version_ok(
        agent.chat_protocol().and_then(|p| p.min_version()),
        crate::acp::chat_cli_version(agent).as_deref(),
    ) {
        return Err(format!("{} 版本太低，用不了对话界面", agent.display_name()));
    }
    Ok(agent)
}

/// 用原会话行和原生会话 id 把会话接成对话会话。`adopt` = 这条会话原来是 CLI 会话（「在对话中继续」）：
/// 不要求它带对话标记，接上以后补写标记，之后恢复也回到对话。
pub(crate) fn reopen_as_chat(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    sid: i64,
    adopt: bool,
) -> Result<(), String> {
    reopen_checked_chat(app, broker, sid, adopt, None)
}

pub(crate) fn reopen_checked_chat(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    sid: i64,
    adopt: bool,
    intent: Option<&meowo_protocol::delegation::Delegation>,
) -> Result<(), String> {
    reopen_with_history(app, broker, sid, adopt, intent, ChatHistory::Continue)
}

/// 切换和回退都已确定账号。其他窗口可能刚改过全局默认账号，不能用它替换这条会话的选择。
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(super) fn reopen_after_switch(app: tauri::AppHandle, broker: crate::pty::PtyBroker, sid: i64) -> Result<(), String> {
    reopen_with_history(app, broker, sid, false, None, ChatHistory::Exact)
}

fn reopen_with_history(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    sid: i64,
    adopt: bool,
    intent: Option<&meowo_protocol::delegation::Delegation>,
    history: ChatHistory,
) -> Result<(), String> {
    if crate::acp::is_active(sid) {
        return if intent.is_none() { Ok(()) } else { Err("delegation/locked".into()) };
    }
    let store = open_store(&db_path())?;
    let worker_guard = crate::delegation::before_reopen(&store, sid, intent)?;
    let header = store.session_header(sid).map_err(|e| e.to_string())?;
    let mut selections = coordinator::selections(&store, sid)?;
    let pinned = crate::delegation::pinned(&store, sid)?;
    if let Some(d) = &pinned {
        selections.insert("model".into(), d.model.clone().ok_or("delegation/model")?);
        if d.child_id == Some(sid) {
            selections.insert("meowo.worker".into(), "1".into());
            selections.insert("meowo.workerWrite".into(), u8::from(d.workspace_write).to_string());
        }
    }
    coordinator::before_reopen(&store, sid, &header, &selections)?;
    let provider = header.provider.clone();
    let agent = chat_agent_ready(&provider)?;
    ensure_session_profile_available(&provider, &header.cc_session_id)?;
    if matches!(history, ChatHistory::Exact) && header.profile.as_deref().is_some_and(|id| !crate::profile::exists(&provider, id)) {
        return Err("settings/model_source_unavailable".into());
    }
    let dir = header
        .cwd
        .clone()
        .filter(|d| std::path::Path::new(d).is_dir())
        .ok_or("项目目录已不存在，无法在原位置恢复会话")?;
    // 只有对话里开的会话才回到对话。终端会话（包括「在终端继续」过的）这家即使改成了对话，
    // 恢复也还在终端里，不悄悄换通道（Claude 的对话走 -p，计费口径和终端不同）。用户在终端画面里
    // 明确点了「在对话中继续」（adopt）才转。
    if selections.remove(CHAT_SESSION_MARKER).as_deref() != Some("chat") && !adopt {
        return Err("这条会话是在终端里开的，恢复也在终端里".into());
    }
    let history = if pinned.is_some() || worker_guard.is_some() { ChatHistory::Exact } else { history };
    let ChatLaunch { profile, stale_model, env, argv } =
        prepare_chat_launch(agent, &header, &dir, &mut selections, history)?;
    crate::acp::reopen(app, broker, sid, &provider, &argv, &header.cc_session_id, &dir, &env, &selections)?;
    // Codex 跨服务商接力会绑定到新线程，旧线程 id 这时已经查不到原行。
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    let _ = store.set_session_profile(sid, profile.as_deref());
    if let Some(model) = stale_model.as_deref() {
        let _ = store.clear_launch_model_if(sid, model);
    }
    if adopt {
        // 接上了才补标记：失败时这条会话还是 CLI 会话，恢复照旧回终端。写不进去不致命。
        let mut stored = selections.clone();
        stored.insert(CHAT_SESSION_MARKER.into(), "chat".into());
        if let Ok(json) = serde_json::to_string(&stored) {
            let _ = store.set_session_launch_args(sid, &json);
        }
    }
    Ok(())
}

enum ChatHistory {
    Continue,
    Fresh,
    /// 由委派或切换流程指定了这条会话的账号和模型。
    Exact,
}

struct ChatLaunch {
    profile: Option<String>,
    stale_model: Option<String>,
    env: Vec<(String, String)>,
    argv: Vec<String>,
}

/// 启动进程要的环境变量和参数。
pub(super) type LaunchLine = (Vec<(String, String)>, Vec<String>);

/// 按会话头里写明的账号拼启动参数，不看全局活跃账号、不同步历史（换引擎新建原生会话用）。
pub(super) fn launch_as_given(
    agent: &'static dyn meowo_agent::AgentPlugin,
    header: &meowo_store::store::SessionHeader,
    dir: &str,
    selections: &mut std::collections::HashMap<String, String>,
) -> Result<LaunchLine, String> {
    let launch = prepare_chat_launch(agent, header, dir, selections, ChatHistory::Exact)?;
    Ok((launch.env, launch.argv))
}

/// 恢复、分叉、清空都可能是切号后的第一次启动。环境、参数和模型必须按同一个目标账号算。
fn prepare_chat_launch(
    agent: &'static dyn meowo_agent::AgentPlugin,
    header: &meowo_store::store::SessionHeader,
    dir: &str,
    selections: &mut std::collections::HashMap<String, String>,
    history: ChatHistory,
) -> Result<ChatLaunch, String> {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    let profile = match history {
        ChatHistory::Exact => header.profile.clone(),
        _ if coordinator::marked(selections) => header.profile.clone(),
        // /clear 不读旧历史。不能因为找不到旧 transcript 又切回旧中转，也不该复制旧对话。
        ChatHistory::Fresh if agent.supports_cross_account_resume() => crate::model_sources::pending_profile(agent, selections)?,
        _ => prepare_session_for_active_profile(&header.provider, &header.cc_session_id)?,
    };
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let profile = {
        let _ = history;
        header.profile.clone()
    };
    let stale_model = if matches!(history, ChatHistory::Exact) { None } else {prepare_resume_model(
        agent,
        header.profile.as_deref(),
        profile.as_deref(),
        Some(std::path::Path::new(dir)),
        selections,
    )};
    let env = super::account::launch_env_for_exact_profile(agent, profile.as_deref());
    let profile_env = crate::profile::env_of(agent.id(), profile.as_deref());
    crate::agent_launch::check_command(agent)?;
    let mut argv = crate::agent_launch::chat_session_argv(agent, selections);
    argv.extend(crate::session_settings::args_for_selections(
        agent,
        selections,
        &profile_env,
        Some(std::path::Path::new(dir)),
        false,
    ));
    let argv = crate::model_sources::launch_argv(agent, profile.as_deref(), selections, argv)?;
    Ok(ChatLaunch { profile, stale_model, env, argv })
}

/// CLI 会话「在对话中继续」：收掉终端里的 CLI 进程、确认它退出了，再用同一个原生会话 id 接成对话会话
/// （Claude `--resume`、Codex `thread/resume`、ACP `session/resume|load`）。会话行不变，左侧仍是一行；
/// 之前的对话由对话页首次打开时从 CLI 的会话文件导入。做法取自 Orca 的 Continue in chat：先确认终端退出
/// 再开对话，同一段对话不会有两个进程同时在写。
#[tauri::command]
pub(crate) async fn continue_in_chat(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    session_id: i64,
) -> Result<(), String> {
    let broker = state.ptys.clone();
    tauri::async_runtime::spawn_blocking(move || continue_in_chat_blocking(app, broker, session_id))
        .await
        .map_err(|e| e.to_string())?
}

/// 等终端进程退出的上限。stop 之后 waiter 有两级升级（杀进程树、强制收尾），正常 1 秒内就退。
pub(super) const CONTINUE_IN_CHAT_EXIT_WAIT: std::time::Duration = std::time::Duration::from_secs(15);

/// 正在「在对话中继续」的会话。同一会话同时只转一次（做法取自 Orca cli-chat-resume-run 的单次锁，MIT）：
/// 桌面和手机几乎同时点时，第二次如果也走进 reopen，会起两个对话进程去接同一个原生会话，先起的那个成了
/// 没人管、还在写同一份记录的孤儿（redteam-1 A5）。
static CONTINUING_IN_CHAT: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<i64>>> =
    std::sync::LazyLock::new(Default::default);

/// 占住一个会话的「在对话中继续」，离开作用域（成功、出错、panic）时放开。已被占住返回 None。
pub(crate) struct ContinueInChatSlot(i64);

impl ContinueInChatSlot {
    pub(crate) fn take(sid: i64) -> Option<Self> {
        let mut busy = CONTINUING_IN_CHAT.lock().unwrap_or_else(|e| e.into_inner());
        // 用 then（闭包）而不是 then_some：后者先把 Self 造出来，占不到时它在持锁状态下被丢弃，Drop 再拿同一把锁
        // 就死锁了，还会把别人占着的记录删掉。
        busy.insert(sid).then(|| Self(sid))
    }
}

impl Drop for ContinueInChatSlot {
    fn drop(&mut self) {
        CONTINUING_IN_CHAT.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.0);
    }
}

fn continue_in_chat_blocking(app: tauri::AppHandle, broker: crate::pty::PtyBroker, sid: i64) -> Result<(), String> {
    if crate::acp::is_active(sid) {
        return Ok(());
    }
    if sid <= 0 {
        return Err("会话还没启动完，稍后再转成对话".into());
    }
    let Some(_slot) = ContinueInChatSlot::take(sid) else {
        return Err("这条会话正在转成对话，稍等".into());
    };
    let store = open_store(&db_path())?;
    coordinator::reject(&store, sid)?;
    let header = store.session_header(sid).map_err(|e| e.to_string())?;
    if header.cc_session_id.trim().is_empty() {
        return Err("会话还没启动完，稍后再转成对话".into());
    }
    // 收终端之前，能查的都先查：这家能不能开对话、账号还在不在、目录还在不在、命令找不找得到。任何一项不行，
    // 终端照旧开着（redteam-1 A5：原先只查了第一项，后几项在收掉终端之后才失败，终端没了对话也没起来）。
    let agent = chat_agent_ready(&header.provider)?;
    ensure_session_profile_available(&header.provider, &header.cc_session_id)?;
    if !header.cwd.as_deref().is_some_and(|d| std::path::Path::new(d).is_dir()) {
        return Err("项目目录已不存在，无法在原位置恢复会话".into());
    }
    crate::agent_launch::check_command(agent)?;
    if broker.is_active(sid) {
        broker.stop(sid)?;
        let deadline = std::time::Instant::now() + CONTINUE_IN_CHAT_EXIT_WAIT;
        while broker.is_active(sid) {
            if std::time::Instant::now() > deadline {
                return Err("终端里的 CLI 没能退出，没有转成对话".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    } else if external_agent_alive(&store, sid) {
        // 在外部终端里跑的（不归 Meowo 管）：Meowo 收不掉它，两边同时写会把对话写乱。
        return Err("这条会话正在外部终端里运行，先在那边退出再转成对话".into());
    }
    // 走到这里终端已经收掉了。对话进程起不来（resume 被拒、登录失效等）时照实说，并告诉用户怎么回到终端：
    // 记录都在 CLI 的会话文件里，「恢复会话」会在终端里接上。
    reopen_as_chat(app, broker, sid, true)
        .map_err(|e| format!("终端已经收掉，但对话没能接上：{e}。可以在终端里恢复会话"))
}

/// 对话会话「在终端中继续」：收掉对话进程、确认它退出了，再用同一个原生会话 id 在终端里恢复
/// （恢复时去掉对话标记，见 drop_chat_marker）。会话行不变，与「在对话中继续」对称。
///
/// 早先这里每点一次就分叉出一条新会话、原对话留着，点几次就多几条，用户问「为什么每次点终端切换，
/// 就在原会话上开了一个新的分叉」（2026-12-04）。反方向本来就是同一条会话原地转，两边做成一样。
/// 要副本的照旧有会话菜单里的「分叉会话」。
#[tauri::command]
pub(crate) async fn continue_in_terminal(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    session_id: i64,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    let broker = state.ptys.clone();
    tauri::async_runtime::spawn_blocking(move || continue_in_terminal_blocking(app, broker, session_id, cols, rows))
        .await
        .map_err(|e| e.to_string())?
}

fn continue_in_terminal_blocking(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    sid: i64,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    if broker.is_active(sid) {
        return Ok(());
    }
    if sid <= 0 {
        return Err("会话还没启动完，稍后再转到终端".into());
    }
    // 和「在对话中继续」共用一把锁：同一会话同时只切一次，两个方向也不会撞在一起。
    let Some(_slot) = ContinueInChatSlot::take(sid) else {
        return Err("这条会话正在切换，稍等".into());
    };
    let store = open_store(&db_path())?;
    let header = store.session_header(sid).map_err(|e| e.to_string())?;
    if header.cc_session_id.trim().is_empty() {
        return Err("会话还没启动完，稍后再转到终端".into());
    }
    // 收对话进程之前能查的都先查，任何一项不行对话照旧开着。
    crate::delegation::reject_replacement(&store, sid)?;
    coordinator::reject(&store, sid)?;
    let agent = meowo_agent::resolve(Some(&header.provider)).ok_or("未知 agent")?;
    ensure_session_profile_available(&header.provider, &header.cc_session_id)?;
    if !header.cwd.as_deref().is_some_and(|d| std::path::Path::new(d).is_dir()) {
        return Err("项目目录已不存在，无法在原位置恢复会话".into());
    }
    crate::agent_launch::check_command(agent)?;
    if crate::acp::is_active(sid) {
        crate::acp::stop(sid)?;
        let deadline = std::time::Instant::now() + CONTINUE_IN_CHAT_EXIT_WAIT;
        while crate::acp::is_active(sid) {
            if std::time::Instant::now() > deadline {
                return Err("对话进程没能退出，没有转到终端".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        start_managed_resume_sized(
            app,
            broker,
            sid,
            header.cwd.clone(),
            header.cc_session_id.clone(),
            header.provider.clone(),
            crate::pty::TerminalSize::new(cols, rows),
            None,
        )
        .map(|_| ())
        .map_err(|e| format!("对话已经收掉，但终端没能接上：{e}。可以在对话中继续"))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (app, broker, cols, rows);
        Err("当前平台暂不支持托管终端".into())
    }
}

#[cfg(test)]
mod continue_in_chat_tests {
    use super::ContinueInChatSlot;

    /// 同一会话同时只转一次；转完（或出错、panic）放开，下次能再转；别的会话不受影响。
    #[test]
    fn one_continue_in_chat_per_session_at_a_time() {
        let first = ContinueInChatSlot::take(-9001).expect("第一次占得到");
        assert!(ContinueInChatSlot::take(-9001).is_none(), "第二次要被拦下");
        assert!(ContinueInChatSlot::take(-9002).is_some(), "别的会话不受影响");
        drop(first);
        assert!(ContinueInChatSlot::take(-9001).is_some(), "放开后能再转");
    }
}

fn external_agent_alive(store: &meowo_store::Store, sid: i64) -> bool {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        session_agent_alive(store, sid).unwrap_or(false)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (store, sid);
        false
    }
}

/// 对话会话里的 `/clear`：清空上下文。用同样的 agent、目录、账号和启动选择起一个新的对话会话，
/// 旧会话结束并由新会话接替（与终端里 `/clear` 换代同一条接续链：旧行从看板收起，对话页跟到新段，
/// 时间线头部写「由上一段会话接续」）。返回新会话 id。
#[tauri::command]
pub(crate) async fn clear_chat_context(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    session_id: i64,
) -> Result<i64, String> {
    let broker = state.ptys.clone();
    tauri::async_runtime::spawn_blocking(move || clear_chat_context_blocking(app, broker, session_id))
        .await
        .map_err(|e| e.to_string())?
}

/// `/clear`、`/fork` 起新对话会话时的启动计划。
struct ChatRelaunch {
    store: meowo_store::Store,
    header: meowo_store::store::SessionHeader,
    dir: String,
    /// 保留对话标记，去掉旧段的清空标记和不适用的模型。
    stored: std::collections::HashMap<String, String>,
    selections: std::collections::HashMap<String, String>,
    env: Vec<(String, String)>,
    argv: Vec<String>,
}

/// `/clear`、`/fork` 都是另起一个进程，不要求原会话的进程还在（应用重启后也能直接用）。
fn chat_relaunch(sid: i64, command: &str) -> Result<ChatRelaunch, String> {
    let store = open_store(&db_path())?;
    if command == "/clear" {
        crate::delegation::reject_replacement(&store, sid)?;
    } else {
        crate::delegation::reject_worker(&store, sid)?;
    }
    coordinator::reject(&store, sid)?;
    let header = store.session_header(sid).map_err(|e| e.to_string())?;
    if header.status == meowo_store::SessionStatus::Running.as_str() {
        return Err(format!("Agent 还在回复，这一轮结束后再用 {command}"));
    }
    let agent = meowo_agent::resolve(Some(&header.provider)).ok_or("未知 agent")?;
    ensure_session_profile_available(&header.provider, &header.cc_session_id)?;
    let dir = header
        .cwd
        .clone()
        .filter(|d| std::path::Path::new(d).is_dir())
        .ok_or("项目目录已不存在")?;
    let mut selections: std::collections::HashMap<String, String> = store
        .session_launch_args(sid)
        .ok()
        .flatten()
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default();
    selections.remove(CHAT_CLEARED_MARKER);
    // 里面记的是这条对话的日志位置，对新会话没有意义。
    selections.remove(crate::acp::handoff_context::KEY);
    let ui = selections.remove(CHAT_SESSION_MARKER);
    let history = if command == "/clear" { ChatHistory::Fresh } else { ChatHistory::Continue };
    let ChatLaunch { env, argv, .. } =
        prepare_chat_launch(agent, &header, &dir, &mut selections, history)?;
    let mut stored = selections.clone();
    if let Some(ui) = ui {
        stored.insert(CHAT_SESSION_MARKER.into(), ui);
    }
    Ok(ChatRelaunch { store, header, dir, stored, selections, env, argv })
}

/// 分叉失败是不是因为原会话的进程还占着它（ACP 家报「in use」）。
pub(super) fn fork_blocked_by_live_session(error: &str) -> bool {
    error.to_ascii_lowercase().contains("in use")
}

/// 存档里的标记：这一段是 `/clear` 接出来的（时间线分界线写「已清空上下文」）。
pub(crate) const CHAT_CLEARED_MARKER: &str = meowo_store::store::CONTEXT_CLEARED_KEY;

fn clear_chat_context_blocking(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    sid: i64,
) -> Result<i64, String> {
    let r = chat_relaunch(sid, "/clear")?;
    let mut selections = r.selections.clone();
    selections.insert(CHAT_SESSION_MARKER.into(), "chat".into());
    let new_sid = crate::acp::start(app.clone(), broker, &r.header.provider, &r.argv, &r.dir, &r.env, &selections)?;
    if let Err(error) = r.finish_clear(sid, new_sid) {
        // 打开新进程期间另一窗口可能刚完成委派。接续未生效时保留原进程。
        let _ = crate::acp::stop(new_sid);
        return Err(error);
    }
    let _ = crate::acp::stop(sid);
    crate::watch::emit_board_changed(&app, "chat-clear");
    Ok(new_sid)
}

impl ChatRelaunch {
    fn finish_clear(mut self, sid: i64, new_sid: i64) -> Result<(), String> {
        self.stored.insert(CHAT_CLEARED_MARKER.into(), "1".into());
        let args = serde_json::to_string(&self.stored).map_err(|e| e.to_string())?;
        self.store
            .supersede_session_with_args(sid, new_sid, crate::now_ms(), Some(&args))
            .map_err(|e| match e {
                meowo_store::StoreError::InvalidInput(s) if s == "delegation/active" => s,
                other => other.to_string(),
            })
    }
}

/// 对话会话里的 `/fork`：从最新的回复分出一个新的对话会话（Claude `--fork-session`、Codex
/// `thread/fork`、ACP `session/fork`），原会话照常留着。返回新会话 id。
#[tauri::command]
pub(crate) async fn fork_chat_session(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    session_id: i64,
) -> Result<i64, String> {
    let broker = state.ptys.clone();
    tauri::async_runtime::spawn_blocking(move || fork_chat_session_blocking(app, broker, session_id))
        .await
        .map_err(|e| e.to_string())?
}

fn fork_chat_session_blocking(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    sid: i64,
) -> Result<i64, String> {
    let r = chat_relaunch(sid, "/fork")?;
    let fork = || {
        crate::acp::fork(
            app.clone(),
            broker.clone(),
            &r.header.provider,
            &r.argv,
            &r.header.cc_session_id,
            &r.dir,
            &r.env,
            &r.stored,
        )
    };
    // ACP 家可能不许别的进程分叉一个还开着的会话（Kimi 2.8.1：「session is in use by another
    // instance」）。只在这种报错时停掉原会话的进程再分叉一次：原会话的内容不动，下次发消息时
    // 照常接着。别的失败原样报，不动原会话。
    let new_sid = match fork() {
        Ok(id) => id,
        Err(e) if fork_blocked_by_live_session(&e) && crate::acp::is_active(sid) => {
            let _ = crate::acp::stop(sid);
            fork()?
        }
        Err(e) => return Err(e),
    };
    if let Ok(json) = serde_json::to_string(&r.stored) {
        let _ = r.store.set_session_launch_args(new_sid, &json);
    }
    crate::watch::emit_board_changed(&app, "chat-fork");
    Ok(new_sid)
}

#[cfg(test)]
mod chat_fork_retry_tests {
    use super::fork_blocked_by_live_session;

    #[test]
    fn only_the_in_use_error_retries() {
        // 原文取自 Kimi 2.8.1 的 session/fork 报错（经 AcpError 格式化）。
        assert!(fork_blocked_by_live_session(
            "Kimi Code 分叉对话失败：ACP 错误 -32603：Internal error This session is in use by another Kimi Code CLI instance."
        ));
        assert!(!fork_blocked_by_live_session("这个 Agent 不支持分叉对话"));
        assert!(!fork_blocked_by_live_session("ACP 错误 -32603：Internal error"));
    }
}

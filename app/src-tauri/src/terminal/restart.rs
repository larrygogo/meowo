//! 重启、接管与恢复启动：托管 PTY 恢复（prepare_resume_launch / start_managed_resume_sized）、
//! 外部终端恢复、接管外部终端里的 Agent、就地重启（切账号/切模型）、结束原进程。
//! 从 terminal.rs 按职责拆出（只搬不改）。

#[cfg(all(test, target_os = "windows"))]
mod process_tests;

use super::*;

/// 把仍在外部终端中的 Agent 安全迁移到 Meowo：先验证 PID 与恢复计划，再结束旧进程，
/// 最后以同一个 session id 在托管 PTY 中恢复。前端会在执行前明确二次确认。
#[tauri::command]
pub(crate) async fn takeover_managed_terminal(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    session_id: i64,
    cols: u16,
    rows: u16,
    // 接管时可改启动选项（如把权限模式切成跳过）；None = 沿用会话存的选择。
    options: Option<std::collections::HashMap<String, String>>,
) -> Result<(), String> {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        let broker = state.ptys.clone();
        let db = state.db_path.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let store = open_store(&db)?;
            // 会话行的 pid 是对话进程时，下面会把它当外部进程杀掉，之后才在 start 里被拦，对话白白断掉。
            reject_chat_owned(session_id)?;
            coordinator::reject(&store, session_id)?;
            crate::delegation::reject_replacement(&store, session_id)?;
            coordinator::reject_options(options.as_ref())?;
            let session = store.get_session(session_id).map_err(|e| e.to_string())?;
            let provider = store
                .session_provider(session_id)
                .map_err(|e| e.to_string())?;
            let cwd = store.session_cwd(session_id).map_err(|e| e.to_string())?;
            // takeover 与 resume/start 的守卫互为镜像：那两条要求进程**已死**，这条专治
            // 进程**还活着**——先确认恢复计划有效，再结束旧进程。判活口径必须一致（直接
            // 复用 session_agent_alive，含 pid 归属校验——换代残留的 pid 属于别的会话，
            // 杀不得），否则同一会话可能两条路都放行，对同一个 session id 起出第二个 agent。
            let pid = if session_agent_alive(&store, session_id)? {
                store.session_pid(session_id).map_err(|e| e.to_string())?
            } else {
                None
            };

            ensure_session_profile_available(&provider, &session.cc_session_id)?;
            let (_, resume) =
                resolve_resume_plan(&session.cc_session_id, cwd.as_deref(), &provider);
            if resume.is_empty() {
                return Err("该 Agent 不支持恢复会话".into());
            }
            // 先做一次可恢复副本再结束外部进程；结束后 start_managed_resume_sized 会再同步
            // 最终增量。这样目标目录不可写/源文件缺失时不会先把用户仍可用的会话杀掉。
            prepare_session_for_active_profile(&provider, &session.cc_session_id)?;
            // 自定义命令失效也要在结束仍可用的旧进程之前拦住（redteam-3 N7）。
            if let Some(plugin) = meowo_agent::resolve(Some(&provider)) {
                crate::agent_launch::check_command(plugin)?;
            }
            if let Some(pid) = pid {
                terminate_agent_for_restart(pid)?;
            }
            start_managed_resume_sized(
                app,
                broker,
                session_id,
                cwd,
                session.cc_session_id,
                provider,
                crate::pty::TerminalSize::new(cols, rows),
                options,
            )
            .map(|_| ())
        })
        .await
        .map_err(|e| e.to_string())?
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (app, state, session_id, cols, rows, options);
        Err("当前平台不支持".into())
    }
}

/// 把单个托管会话就地重启（停 → 等收掉 → 按恢复计划接回同一会话）。`Ok(true)` = 真的重启了它；
/// `Ok(false)` = 没动它（恰在此刻自己退出了 / start 判重收敛）。
/// - 切账号：`overrides = None`，账号随恢复计划迁到活跃账号（该不该动由 `sessions_off_active_profile` 判）。
/// - 切模型 / 模式（session_settings 的 Restart 机制）：`overrides` 是要合并进启动选项的选择，
///   Kimi `-r <id> -m <alias>`（research-kimi-gemini §2.3）、Antigravity `--conversation <id> --model <id>`。
///
/// `before_stop` 在杀进程前一刻复核（从看屏到这里之间用户可能打了字、CLI 可能自己开了新回合，做空 N4）。
/// 复核不过就不杀、原样返回它的错误。
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) fn restart_session_checked(
    app: &tauri::AppHandle,
    broker: &crate::pty::PtyBroker,
    store: &meowo_store::Store,
    sid: i64,
    provider: &str,
    overrides: Option<std::collections::HashMap<String, String>>,
    before_stop: Option<&dyn Fn() -> Result<(), String>>,
) -> Result<bool, String> {
    // 对话通道的会话：停对话进程 → 等它退出 → 按活跃账号接回同一会话，仍留在对话里。
    crate::delegation::check_session_change(store, sid)?;
    coordinator::reject(store, sid)?;
    // 切模型 / 模式不走这里（对话里由 acp::apply_selection_change 当场切或下次打开生效），
    // 所以带 overrides 进来的不碰对话会话，照旧返回「没动它」。
    if crate::acp::is_active(sid) {
        if overrides.is_some() {
            return Ok(false);
        }
        if let Some(check) = before_stop {
            check()?;
        }
        if let Err(error) = crate::acp::stop(sid) {
            // 恰好自己退出了：没什么可重启的。
            if !crate::acp::is_active(sid) {
                return Ok(false);
            }
            return Err(error);
        }
        let deadline = std::time::Instant::now() + CONTINUE_IN_CHAT_EXIT_WAIT;
        while crate::acp::is_active(sid) {
            if std::time::Instant::now() > deadline {
                return Err("terminal/restart_stuck".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        reopen_as_chat(app.clone(), broker.clone(), sid, false)?;
        return Ok(true);
    }
    let session = store.get_session(sid).map_err(|e| e.to_string())?;
    let cwd = store.session_cwd(sid).map_err(|e| e.to_string())?;
    // 尺寸必须在杀之前取：PTY 记录一收走，grid 就只剩 (0,0)。取不到时退回与看板恢复
    // 同一个首帧占位——视图挂上来后前端会按真实容器 resize 纠正。
    let (cols, rows) = broker.grid(sid);
    let terminal_size = if cols == 0 || rows == 0 {
        crate::pty::TerminalSize::new(100, 30)
    } else {
        crate::pty::TerminalSize::new(cols, rows)
    };
    if let Some(check) = before_stop {
        check()?;
    }
    // 与「结束会话」同一条路（stop 会武装 waiter 的升级链——Windows 上 kill 恒报成功
    // 却未必真死，只发一刀会永远等不到收尾）。
    if let Err(error) = broker.stop(sid) {
        // 会话恰好在这一刻自己退出了（stop 只在 PTY 记录还在时成立）：它已经不在托管中，
        // 没什么可重启的，也不是失败——别拿一句「PTY 会话未运行」去污染切换结果。
        if !broker.is_active(sid) {
            return Ok(false);
        }
        return Err(error);
    }
    // 等 broker 收掉 PTY 记录再起：`start` 的判重只看 sessions 表，没等到就会按
    // 「重复启动」收敛成 Ok(false)——账号一个都没换，还什么都不报。
    if !wait_pty_released(broker, sid) {
        // 账号切换与切模型 / 模式都走这里，原文说「账号」不对、也没进 i18n（做空 M8）。
        return Err("terminal/restart_stuck".into());
    }
    let started = start_managed_resume_sized(
        app.clone(),
        broker.clone(),
        sid,
        cwd,
        session.cc_session_id,
        provider.to_string(),
        terminal_size,
        // 存的启动选项由 `prepare_resume_launch` 从 DB 取回；这里只带本次要改的。
        overrides,
    )?;
    if started {
        bump_pty_generation(sid);
        // 画面在对话窗/终端页，而这条重启是设置窗发起的——它们无从知道进程换了代。
        // 不发这条事件，新 PTY 从 0 起的输出会被旧偏移全判成「已写过」丢弃：终端定格在
        // 旧进程的最后一帧、打字没有回显（用户实拍「切完账号终端页不刷新」的直接原因）。
        use tauri::Emitter as _;
        let _ = app.emit(
            "pty-restarted",
            meowo_protocol::ipc::PtyRestartedEvent { session_id: sid },
        );
    }
    Ok(started)
}

/// 每个会话的托管进程被就地换过几次（只增不减，进程内有效）。`pending_interaction` 的轮询把它带给前端：
/// 手机页收不到 `pty-restarted` 事件，靠它知道进程换了代（见 PendingInteractionDto::pty_generation）。
static PTY_GENERATIONS: std::sync::Mutex<Option<std::collections::HashMap<i64, u64>>> =
    std::sync::Mutex::new(None);

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn bump_pty_generation(sid: i64) {
    let mut table = PTY_GENERATIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *table.get_or_insert_with(Default::default).entry(sid).or_insert(0) += 1;
}

pub(crate) fn pty_generation(sid: i64) -> u64 {
    PTY_GENERATIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&sid).copied())
        .unwrap_or(0)
}

/// 等 broker 把该会话的 PTY 记录收掉（waiter 的 finalize_exit）。`stop` 只负责发刀，
/// 收尾是异步的；升级链最迟在 3s 那档强制 finalize，10s 的上限留足了余量。
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) fn wait_pty_released(broker: &crate::pty::PtyBroker, sid: i64) -> bool {
    for _ in 0..200 {
        if !broker.is_active(sid) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    false
}

/// 外部终端偏好下的恢复：直接在用户选定的外部终端里裸起 resume 命令，进程归外部终端
/// 持有，Meowo 不参与它的生命周期。前置准备与托管恢复同一份（prepare_resume_launch），
/// 差别只在最后一步 spawn_in_terminal 而非 broker.start。
///
/// 外壳回执用于判断终端是否打开。启动设置还要等本次主会话的 hook。
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(super) fn start_external_resume(
    app: &tauri::AppHandle,
    sid: i64,
    cwd: Option<String>,
    session_id: String,
    provider: String,
) -> Result<(), String> {
    let mut plan = prepare_resume_launch(app, sid, cwd.as_deref(), &session_id, &provider, None)?;
    if !spawn_resume_in_terminal(
        &plan.argv,
        plan.cwd.as_deref(),
        &load_settings().resume_terminal,
        &plan.env,
        &plan.attempt,
    ) {
        rollback_resume_launch(&plan);
        emit_board_changed(app, "resume-failed");
        return Err("打开外部终端失败".into());
    }
    mark_resume_started(&mut plan, true);
    Ok(())
}

/// 【临时测试后门，测完删除】`MEOWO_TEST_EXTERNAL_RESUME=<cc_session_id>:<provider>` 时
/// 启动即直调 start_external_resume，免 UI 驱动整条外部恢复链路。
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) fn spawn_test_external_resume(app: &tauri::AppHandle) {
    let Ok(spec) = std::env::var("MEOWO_TEST_EXTERNAL_RESUME") else {
        return;
    };
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let Some((id, provider)) = spec.split_once(':') else {
            eprintln!("[TEST] bad spec: {spec}");
            return;
        };
        let result = (|| -> Result<(), String> {
            let store = open_store(&db_path())?;
            let sid = store
                .find_session_id_pub(id)
                .map_err(|e| e.to_string())?
                .ok_or("会话不存在")?;
            let cwd = store.session_cwd(sid).map_err(|e| e.to_string())?;
            start_external_resume(&app, sid, cwd, id.to_string(), provider.to_string())
        })();
        eprintln!("[TEST] start_external_resume => {result:?}");
    });
}

/// 从看板卡片恢复：会话此刻还没有任何视图，故成功后按设置把用户带过去。
/// 100x30 只是首帧占位尺寸——对话窗口/attach 客户端挂上来后会立即按真实容器发 resize。
/// 返回 true = 本次真的起了新进程；false = 判重命中（会话已在运行，仅聚焦已有视图）。
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(super) fn start_managed_resume(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    sid: i64,
    cwd: Option<String>,
    session_id: String,
    provider: String,
) -> Result<bool, String> {
    let started = start_managed_resume_sized(
        app.clone(),
        broker.clone(),
        sid,
        cwd,
        session_id,
        provider,
        crate::pty::TerminalSize::new(100, 30),
        None,
    )?;
    if started {
        reveal_session(&app, &broker, sid)?;
    } else {
        // 判重命中（PTY 已在跑，多半是上一次恢复刚起、卡片还没翻绿时又点了一次）：
        // 视图已经由第一次恢复建立/正在建立，只聚焦已有视图——reveal 再跑一遍会在
        // attach 客户端完成订阅前的窗口期里再开一个镜像标签。
        focus_existing_session_view(&app, &broker, sid)?;
    }
    Ok(started)
}

/// 恢复判重命中后的视图聚焦：绝不新开门窗。对话窗是单例（open_chat_window_impl 自去重），
/// 直接 reveal 安全；外部终端的 attach 客户端从 spawn 到订阅在线有秒级延迟（杀软扫描），
/// 轮询等它出现再聚焦——不等的话第一次恢复刚拉起的镜像还查不到，又会多开一扇。
/// 超时仍无在线视图才退化为正常 reveal（视图可能压根没开成，新开好过「点了没反应」）。
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn focus_existing_session_view(
    app: &tauri::AppHandle,
    broker: &crate::pty::PtyBroker,
    sid: i64,
) -> Result<(), String> {
    let settings = load_settings();
    if !prefers_external_terminal(&settings) || crate::acp::is_active(sid) {
        return reveal_session(app, broker, sid);
    }
    for _ in 0..50 {
        if let Some(result) = focus_online_external_viewer(broker, sid, &settings.resume_terminal) {
            return result;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    reveal_session(app, broker, sid)
}

/// 一次恢复启动的全部前置产物：托管（broker.start）与外部终端（spawn_in_terminal）两条
/// 路径共用同一份事实，只在「进程落在谁手里」上分道。
#[cfg(any(target_os = "windows", target_os = "macos"))]
struct ResumeLaunch {
    /// 完整恢复 argv（已回放启动选项与附加目录）。
    argv: Vec<String>,
    /// 解析后的工作目录（已过存在性校验）。
    cwd: Option<String>,
    /// 代理/中转/账号隔离环境变量（按实际恢复账号取）。
    env: Vec<(String, String)>,
    /// 乐观复活生效的会话 id；spawn 失败时凭它回滚（未复活的真连接会话不得误收尾）。
    revived: Option<i64>,
    attempt: meowo_reporter::resume::Attempt,
}

/// 恢复启动的共用前置：可判定失败的守卫 → 恢复计划 → 启动选项/附加目录回放 →
/// 跨账号资料迁移 → 乐观复活 → env。从 start_managed_resume_sized 抽出，供外部终端
/// 恢复路径复用同一份纪律（此前 restart_session_supported 各写一遍且漏了选项回放）。
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn prepare_resume_launch(
    app: &tauri::AppHandle,
    sid: i64,
    cwd: Option<&str>,
    session_id: &str,
    provider: &str,
    option_overrides: Option<&std::collections::HashMap<String, String>>,
) -> Result<ResumeLaunch, String> {
    {
        use tauri::Manager;
        let store = open_store(&app.state::<crate::AppState>().db_path)?;
        crate::delegation::reject_replacement(&store, sid)?;
        coordinator::reject(&store, sid)?;
        coordinator::reject_options(option_overrides)?;
        crate::managed_terminal::reject_retired_unbound(&store, sid)?;
    }
    ensure_session_profile_available(provider, session_id)?;
    let (resolved, mut resume) = resolve_resume_plan(session_id, cwd, provider);
    if resume.is_empty() {
        return Err("该 Agent 不支持恢复会话".into());
    }
    // 可判定的失败前置判定：CLI 被卸载 / 项目目录没了时，spawn 只会抛一句原始系统错误
    // （`os error 2` 之类），用户拿不到任何可执行的下一步。这两种失败都有明确修复动作，
    // 在做乐观复活/账号迁移等副作用之前就拦下（新建路径的 validate_new_session_cwd 同理，
    // 恢复路径此前漏了）。
    if let Some(plugin) = meowo_agent::resolve(Some(provider)) {
        if !plugin.is_installed() {
            return Err(format!(
                "{} 未安装或已被卸载，无法恢复会话。请到 设置 → Agent 重新安装",
                plugin.display_name()
            ));
        }
        // 设置里填的自定义命令找不到：同新建一样先报错（redteam-2 N2：.cmd 不存在时进程照样
        // 「起得来」，终端闪一下就退，Meowo 收不到失败）。
        crate::agent_launch::check_command(plugin)?;
    }
    if let Some(dir) = resolved.as_deref() {
        if !std::path::Path::new(dir).is_dir() {
            return Err(format!(
                "项目目录已不存在：{dir}。目录被移动或删除后无法在原位置恢复会话"
            ));
        }
    }
    // takeover 在调用前已经结束旧进程；普通 resume 的旧进程本就不在。此刻先对齐目标账号的
    // 共享目录（如 `projects/` 链接）并复制最后一帧 transcript，既不会与 Claude 追加写入竞争，
    // 也能让后续 `splice_stored_launch_args` / `swap_unsent_resume` 看到一致的目标账号与会话文件。
    let target_profile = prepare_session_for_active_profile(provider, session_id)?;
    // 预信任工作目录（按**实际**恢复账号，与下面的 env 同源）：resume/接管重启的进程同样会撞上
    // 信任屏——kimi 升级后旧信任记录像被清空一样重新弹提示（键算法换代，见 trust.rs）。
    // 没有 cwd 时也要确保实际目标账号完成一次共享配置同步（例如回退到非活跃账号时）。
    if let Some(dir) = resolved.as_deref() {
        prepare_launch_profile(provider, target_profile.as_deref(), dir);
    } else if let Some(id) = target_profile.as_deref() {
        crate::profile::sync_shared(provider, id);
    }
    // 回放会话的启动选项（权限模式等；接管时的改选合并写回），按实际恢复账号解析配置。
    let archive = splice_stored_launch_args(
        &mut resume,
        provider,
        sid,
        target_profile.as_deref(),
        option_overrides,
    )
    .filter(|p| p.session == session_id && p.provider == provider)
    .ok_or("terminal/resume_unconfirmed")?;
    let token = crate::remote::generate_token()?;
    // Meowo 记没记过用户发的话：会话文件找不到时据此区分「CLI 正常退出删掉了空文件」与「找不到但有内容」。
    let user_spoke = {
        use tauri::Manager;
        open_store(&app.state::<crate::AppState>().db_path)
            .ok()
            .and_then(|store| store.session_header(sid).ok())
            .is_none_or(|header| header.last_user_text.as_deref().is_some_and(|text| !text.trim().is_empty()))
    };
    swap_unsent_resume(&mut resume, provider, session_id, user_spoke);
    swap_resume_without_transcript(&mut resume, provider, sid, session_id);
    let revived = prepare_resume(app, session_id);
    // 一律按 prepare 算出的**实际**账号取 env，不再按 agent 身份分支重新推导。
    // target_profile 已经涵盖三种情形：跨账号迁移成功 → 活跃账号；声明了迁移但找不到
    // transcript（用户自设 config-home / 被清理策略删掉）→ 回退该会话原账号；未声明
    // 迁移 → 原账号。重新推导反而会丢掉中间那种回退，给出一个会话资料并不在那儿的账号。
    let mut env = launch_env_for_resume_target(provider, target_profile.as_deref());
    let attempt = meowo_reporter::resume::Attempt::register(archive, token, &mut env);
    // 参数与 env 同一个账号：API 账号的中转参数（Codex 的 `-c model_provider=…`）只能走 argv，
    // 漏了它恢复后就落到账号目录里没登录的默认 provider 上。
    let resume = match meowo_agent::resolve(Some(provider)) {
        Some(agent) => crate::model_sources::launch_argv(
            agent, target_profile.as_deref(), &crate::session_settings::stored_selections_of(sid), resume,
        )?,
        None => resume,
    };
    Ok(ResumeLaunch {
        argv: resume,
        cwd: resolved,
        env,
        revived,
        attempt,
    })
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn mark_resume_started(plan: &mut ResumeLaunch, external: bool) {
    match open_store(&db_path()) {
        Ok(store) => plan.attempt.launched(&store, external),
        Err(error) => eprintln!("保存恢复设置失败: {error}"),
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn rollback_resume_launch(plan: &ResumeLaunch) {
    if let Some(id) = plan.revived {
        rollback_failed_resume(id);
    }
}

/// 恢复会话到托管 PTY 的**唯一**实现。刻意不开窗：从对话窗口内发起的恢复
/// （start_managed_terminal / takeover）窗口已经在了，再调 open_chat_window 会触发
/// chat-session-changed，把用户正在编辑的输入连同 history 一起重置。
/// 返回 true = 本次真的启动了新进程；false = 判重收敛（PTY 已在跑，什么都没起）。
#[cfg(any(target_os = "windows", target_os = "macos"))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn start_managed_resume_sized(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    sid: i64,
    cwd: Option<String>,
    session_id: String,
    provider: String,
    terminal_size: crate::pty::TerminalSize,
    option_overrides: Option<std::collections::HashMap<String, String>>,
) -> Result<bool, String> {
    reject_chat_owned(sid)?;
    let mut plan = prepare_resume_launch(
        &app,
        sid,
        cwd.as_deref(),
        &session_id,
        &provider,
        option_overrides.as_ref(),
    )?;
    let started = match broker.start(
        app.clone(),
        sid,
        &plan.argv,
        plan.cwd.as_deref(),
        &plan.env,
        terminal_size,
        &provider,
    ) {
        Err(error) => {
            rollback_resume_launch(&plan);
            emit_board_changed(&app, "resume-failed");
            return Err(error);
        }
        Ok(started) => started,
    };
    if !started {
        // 判重收敛：PTY 已在跑，本次没起新进程——不跑秒退探测（它会拿既有输出/上一代
        // 退出快照当本次启动的结果误判），把判重事实冒泡给调用方：恢复入口据此只聚焦
        // 已有视图，而不是把 reveal 再跑一遍又开一个镜像标签。
        return Ok(false);
    }
    plan.attempt.spawned();
    // 托管 PTY 已接管：摘掉 bg 旁路条目。不摘的话快照分发仍能查到旁路的定格画面
    // （endOffset 是大数），会顶掉新 PTY 从 0 起的输出——前端把新输出全判成「已写过」
    // 丢弃，表现为恢复会话后终端打字无回显。try_state：测试环境没有 AppState 时跳过。
    {
        use tauri::Manager as _;
        if let Some(state) = app.try_state::<crate::AppState>() {
            state.bg_ptys.detach(sid);
        }
    }
    // 秒退探测：CLI 拒绝启动时（典型：resume 一个正被另一进程占用的会话，claude 直接报错
    // 退出），spawn 本身是成功的，错误只打印在 PTY 里就死了——不在这截获，用户看到的只有
    // 「点了没反应」。
    //
    // 有些 CLI 首次发言才发 hook。观察窗口结束时只要 PTY 还活着就让用户进入，
    // 但存档仍等主会话确认。等待期间包装器报告的非零退出也要交给用户。
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let startup_error = loop {
        std::thread::sleep(std::time::Duration::from_millis(25));
        if let Some((code, tail)) = broker.exit_info(sid) {
            let code = code.map_or_else(|| "?".into(), |c| c.to_string());
            break Some(if tail.is_empty() {
                format!("Agent 启动后立即退出（退出码 {code}）")
            } else {
                format!("Agent 启动后立即退出（退出码 {code}）：{tail}")
            });
        }
        let deadline_reached = std::time::Instant::now() >= deadline;
        if broker.startup_confirmed(sid) && (plan.attempt.connected() || deadline_reached) {
            break None;
        }
        if deadline_reached {
            break Some("terminal/resume_unconfirmed".into());
        }
    };
    if let Some(error) = startup_error {
        rollback_resume_launch(&plan);
        emit_board_changed(&app, "resume-failed");
        return Err(error);
    }
    mark_resume_started(&mut plan, false);
    Ok(true)
}

/// 对话进程在跑或正在打开的会话不再另起托管终端（见 acp::owns_session）。所有托管终端恢复都经
/// start_managed_resume_sized，守卫放在那里才挡得全；「在终端中继续」先收掉对话进程再起终端，不受影响。
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn reject_chat_owned(sid: i64) -> Result<(), String> {
    if crate::acp::owns_session(sid) {
        return Err("terminal/chat_session_live".into());
    }
    Ok(())
}

/// 会话的 agent 进程此刻是否真的还活着。
///
/// 刻意**不**复用 `session_connected`：那是**看板显示**语义，带 RESUME_GRACE_MS 宽限窗口，
/// 会把「刚乐观复活、进程尚未起来」的会话报成已连接。拿它当接管守卫会误拒用户，且它读的是
/// `session_query` 的缓存快照可能与实时进程表给出相反结论。守卫要的是进程事实，故实时查。
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) fn session_agent_alive(store: &meowo_store::Store, sid: i64) -> Result<bool, String> {
    let Some(pid) = store
        .session_pid(sid)
        .map_err(|e| e.to_string())?
        .filter(|&pid| pid > 0)
    else {
        return Ok(false);
    };
    if !pid_alive_agent_quick(pid) {
        return Ok(false);
    }
    // Meowo 为 Codex 原生 TUI 起的 app-server（hook 把它记成会话 pid）：以它的 TUI 死活为准。
    // TUI 一退服务就被收掉（不做离线续跑），收掉前的几秒不算「外部终端里的会话」（lead_native::codex_app_server）。
    if let Some(tui_alive) = crate::lead_native::codex_app_server::owned_server_tui_alive(pid) {
        return Ok(tui_alive);
    }
    // 进程活着还不够，pid 得仍归本会话：/clear 换代后旧行可能残留一个「活着但已被
    // 新会话认领」的 pid（end_session 清 pid 之前的存量数据）。拿它当「外部仍在运行」
    // 会误拒接管——而那个「外部终端」根本不存在；更糟的是 takeover 会照着它杀错新会话的进程。
    if meowo_reporter::proc::process_scope(pid as u32)
        != meowo_agent::registry::ProcessScope::Shared
        && store
            .pid_held_by_other_live(sid, pid)
            .map_err(|e| e.to_string())?
    {
        return Ok(false);
    }
    Ok(true)
}

/// Windows：`terminate_agent_for_restart` 用的已验证 agent 进程句柄。
/// 校验后立刻 OpenProcess 钉住进程身份：此后原进程退出、pid 被系统回收复用，
/// TerminateProcess 与退出等待都只作用于原进程对象（已退出则操作失败），绝不会落到
/// 复用该 pid 的无关进程上——闭合「DB 校验 pid 归属」与「kill」之间的 TOCTOU 窗口
/// （此前 sysinfo 先按快照复核进程名、kill 时再按 pid 重新 OpenProcess，两段之间可错杀）。
#[cfg(target_os = "windows")]
pub(super) struct AgentProcessHandle(windows_sys::Win32::Foundation::HANDLE);

/// [`AgentProcessHandle::open_verified`] 的结局分类：区分开「进程已自然退出」（不算失败，
/// 与函数顶部判活同一语义）和「pid 被非 agent 进程复用」（白名单拦截，什么都不杀）。
#[cfg(target_os = "windows")]
pub(super) enum AgentProcessOpen {
    Opened(AgentProcessHandle),
    Exited,
    NotAgent,
}

#[cfg(target_os = "windows")]
impl AgentProcessHandle {
    /// 打开 pid 并复核可执行名仍在 agent 白名单内。名字取自句柄钉住的进程对象本身
    /// （与 Toolhelp 快照同一套 is_agent_process 白名单，但不怕快照后 pid 复用）。
    pub(super) fn open_verified(pid: i64) -> AgentProcessOpen {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
            PROCESS_TERMINATE,
        };
        if !(1..=u32::MAX as i64).contains(&pid) {
            return AgentProcessOpen::Exited;
        }
        unsafe {
            let handle = OpenProcess(
                PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
                0,
                pid as u32,
            );
            // 打不开几乎总是「校验到 kill 的间隙内自然退出」；权限类失败由调用方
            // 再以判活复核兜底（见 terminate_agent_for_restart）。
            if handle.is_null() {
                return AgentProcessOpen::Exited;
            }
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            if QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len) == 0 {
                CloseHandle(handle);
                return AgentProcessOpen::Exited;
            }
            let path = String::from_utf16_lossy(&buf[..len as usize]);
            if !meowo_agent::is_agent_process(&path) {
                CloseHandle(handle);
                return AgentProcessOpen::NotAgent;
            }
            AgentProcessOpen::Opened(AgentProcessHandle(handle))
        }
    }

    fn terminate(&self) -> bool {
        unsafe { windows_sys::Win32::System::Threading::TerminateProcess(self.0, 1) != 0 }
    }

    /// 进程对象是否仍在运行（未 signaled）。句柄钉住身份，pid 复用不影响判断。
    fn alive(&self) -> bool {
        unsafe {
            windows_sys::Win32::System::Threading::WaitForSingleObject(self.0, 0)
                == windows_sys::Win32::Foundation::WAIT_TIMEOUT
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for AgentProcessHandle {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) fn terminate_agent_for_restart(pid: i64) -> Result<(), String> {
    // 确认弹窗停留期间进程可能已经自然结束；此时无需报错，直接进入恢复流程。
    if !pid_alive_agent_quick(pid) {
        return Ok(());
    }
    // Codex 0.167.2 默认 daemon 与 OpenCode server 可承载多个主会话；
    // 旧 DB 也必须现场核对命令行，不能按名字白名单把共享引擎整进程结束。
    if meowo_reporter::proc::process_scope(pid as u32)
        != meowo_agent::registry::ProcessScope::Exclusive
    {
        return Err("terminal/process_not_exclusive".into());
    }
    // Windows：校验后立刻持句柄钉住进程身份（见 AgentProcessHandle），之后的 terminate 与
    // 退出等待全走句柄、不按 pid 重开。进程名白名单复核不收反升：改在句柄钉住的进程对象上
    // 取镜像路径复核（open_verified）。
    #[cfg(target_os = "windows")]
    let proc_handle = match AgentProcessHandle::open_verified(pid) {
        AgentProcessOpen::Opened(h) => h,
        // 校验到 kill 的间隙内自然退出：与顶部判活同一语义，不算失败。但判活仍报活
        // （权限不足等打不开句柄的情形）必须拦下——否则恢复会拉起第二个进程。
        AgentProcessOpen::Exited if !pid_alive_agent_quick(pid) => return Ok(()),
        AgentProcessOpen::Exited => return Err("无法结束原会话进程".into()),
        // pid 被非 agent 进程复用：白名单拦截，什么都不杀。
        AgentProcessOpen::NotAgent => return Err("无法结束原会话进程".into()),
    };
    // 句柄钉住之后再查一次：检查命令行与 OpenProcess 之间 PID 可能已被新的共享服务复用。
    #[cfg(target_os = "windows")]
    if meowo_reporter::proc::process_scope(pid as u32)
        != meowo_agent::registry::ProcessScope::Exclusive
    {
        return Err("terminal/process_not_exclusive".into());
    }
    #[cfg(target_os = "windows")]
    let kill = |force: bool| {
        // Windows 只有 TerminateProcess 一档（与旧 sysinfo kill 相同），无 TERM/KILL 之分。
        let _ = force;
        proc_handle.terminate()
    };
    #[cfg(target_os = "windows")]
    let alive = || proc_handle.alive();
    // macOS 上 sysinfo 的进程可见性不稳定（判活本来也走 ps），直接以独立 argv 发送信号，不经 shell。
    #[cfg(target_os = "macos")]
    let kill = |force: bool| {
        let pid = pid.to_string();
        std::process::Command::new("kill")
            .args([if force { "-KILL" } else { "-TERM" }, pid.as_str()])
            .status()
            .is_ok_and(|s| s.success())
    };
    #[cfg(target_os = "macos")]
    let alive = || pid_alive_agent_quick(pid);

    if !kill(false) && alive() {
        return Err("无法结束原会话进程".into());
    }

    // 给 Agent 的退出清理/SessionEnd hook 留出时间；若仍存活再强制结束，避免恢复出双进程。
    for _ in 0..30 {
        if !alive() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    if alive() {
        if !kill(true) && alive() {
            return Err("原会话仍在运行，未重新打开".into());
        }
        for _ in 0..20 {
            if !alive() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        if alive() {
            return Err("原会话仍在运行，未重新打开".into());
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(150));
    Ok(())
}

/// 用户确认后结束“仍存活但无法定位终端”的原 Agent，并在设置中的受支持终端恢复同一会话。
/// PID 必须仍属于该 session，且进程名仍是受支持 Agent；两层校验避免 PID 复用或过期 UI 误杀进程。
#[tauri::command]
pub(crate) async fn restart_session_supported(
    app: tauri::AppHandle,
    pid: i64,
    cwd: Option<String>,
    session_id: String,
    provider: String,
) -> Result<(), String> {
    if pid <= 0 || !is_safe_id(&session_id) {
        return Err("无效会话".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let store = open_store(&db_path()).map_err(|e| e.to_string())?;
        let sid = store
            .find_session_id_pub(&session_id)
            .map_err(|e| e.to_string())?
            .ok_or("会话不存在")?;
        if store.session_pid(sid).map_err(|e| e.to_string())? != Some(pid) {
            // 界面拿着的进程号已过期（原进程退出或已被重开）。不自动换成新进程号重试：
            // 结束进程要用户对眼前这个进程确认（第三轮 #13：原文案叫人「刷新后重试」）。
            return Err("session/pid_changed".into());
        }
        coordinator::reject(&store, sid)?;
        crate::delegation::reject_replacement(&store, sid)?;

        // 先验证完整恢复计划，再动原进程；未知 provider/无恢复能力时必须保持原会话原样。
        let (_, resume) = resolve_resume_plan(&session_id, cwd.as_deref(), &provider);
        if resume.is_empty() {
            return Err("该 Agent 不支持恢复会话".into());
        }
        // 与托管接管一致：跨账号副本先落稳，再结束仍可用的外部进程。
        prepare_session_for_active_profile(&provider, &session_id)?;
        // 账号目录可能已被删除。必须在终止仍可用的原进程之前拦住，否则恢复失败还会顺手杀掉会话。
        ensure_session_profile_available(&provider, &session_id)?;
        if let Some(plugin) = meowo_agent::resolve(Some(&provider)) {
            crate::agent_launch::check_command(plugin)?;
        }
        terminate_agent_for_restart(pid)?;

        // 原进程确认结束后由共用前置复活 DB 状态并直接在外部终端拉起。收编进
        // start_external_resume 顺带修掉此前的缺口：这条路径不回放启动选项/附加目录，
        // 重启后权限模式等会静默重置成 CLI 默认。
        start_external_resume(&app, sid, cwd, session_id, provider)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 还没发过消息的会话：有的 CLI 退出时把会话文件删掉，按 id 恢复会报错（前科：已移除的 gemini 插件
/// 0.68 `Invalid session identifier`，research-kimi-gemini §3.3 e3-05）。插件声明了替代参数时（当时是
/// `--session-id <同一 uuid>`，E3-D 实测 id 不变；现役插件都不声明），找不到会话文件就换上它。找得到文件的照旧按 id 恢复。
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(super) fn swap_unsent_resume(resume: &mut [String], provider: &str, session_id: &str, user_spoke: bool) {
    let Some(plugin) = meowo_agent::resolve(Some(provider)) else {
        return;
    };
    let Some(meowo_agent::ModelSwitch::RestartResume {
        unsent_resume_args: Some(unsent_args),
        ..
    }) = plugin.model_switch()
    else {
        return;
    };
    // 按「会话里有没有消息」判断，不按「文件在不在」：Meowo 硬杀进程时 CLI 来不及删只有元数据的会话文件，
    // 见文件在就 resume 会报「No previous sessions found」（真机验证 G1，2026-11-14）。插件负责清掉那个
    // 空文件后再走 `unsent_resume_args`。
    // 找不到会话文件（None）：只有 Meowo 也没记过用户发的话时才当「没发过」（CLI 正常退出会删掉空文件，
    // e3-05）；记过的、或读不到记录的，照常 resume 交给 CLI 报错，不静默起一个同 id 的空会话（真机低 3）。
    let unsent = match plugin.prepare_unsent_resume(session_id) {
        Some(unsent) => unsent,
        None => !user_spoke,
    };
    if unsent {
        replace_resume_args(resume, plugin.resume_args(), unsent_args);
    }
}

/// 找不到 transcript 时按 id 恢复必败（没发过消息就结束的对话会话，CLI 从没写过文件）。插件声明了
/// `fresh_session_args`（claude `--session-id`）的，没有文件就换成它、接同一个 id 新开，左侧仍是同一行；
/// 有文件照旧恢复（`--session-id` 撞上已有会话也会失败）。
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn swap_resume_without_transcript(resume: &mut [String], provider: &str, sid: i64, session_id: &str) {
    let Some(plugin) = meowo_agent::resolve(Some(provider)) else {
        return;
    };
    let fresh = plugin.fresh_session_args();
    if fresh.is_empty() {
        return;
    }
    let cwd = open_store(&db_path())
        .ok()
        .and_then(|store| store.session_header(sid).ok())
        .and_then(|header| header.cwd);
    let found = plugin
        .telemetry()
        .and_then(|telemetry| telemetry.transcript())
        .and_then(|spec| spec.resolve_transcript_path(None, cwd.as_deref(), session_id))
        .is_some();
    if !found {
        replace_resume_args(resume, plugin.resume_args(), fresh);
    }
}

/// resume argv 末尾是「resume 子命令 + id」：把子命令换成另一组等长或不等长的参数（纯函数，便于单测）。
fn replace_resume_args(resume: &mut [String], from: &[&str], to: &[&str]) -> bool {
    let n = resume.len();
    if n < from.len() + 1 || from.len() != to.len() {
        return false;
    }
    let at = n - 1 - from.len();
    if resume[at..n - 1].iter().map(String::as_str).ne(from.iter().copied()) {
        return false;
    }
    for (offset, arg) in to.iter().enumerate() {
        resume[at + offset] = (*arg).to_string();
    }
    true
}

/// 还没建会话的新会话（临时负 id）带新的启动选项重开：停掉临时 PTY、等它收掉，按合并后的选择
/// 重新裸启动，返回新的临时 id（前端切过去，第一句话与草稿跟着走）。Kimi 2.6 首条消息前不建会话，
/// 这时重开不丢任何东西（research-kimi-gemini §2.3 p7）。
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) fn reopen_pending_with(
    app: &tauri::AppHandle,
    broker: &crate::pty::PtyBroker,
    temp_id: i64,
    overrides: &std::collections::HashMap<String, String>,
) -> Result<i64, String> {
    let launch = broker
        .pending_launch(temp_id)
        .ok_or("settings/session_gone")?;
    let agent = meowo_agent::resolve(Some(&launch.provider)).ok_or("未知 agent")?;
    let mut selections = broker.pending_selections(temp_id);
    selections.extend(overrides.clone());
    let active_profile = crate::profile::active_id(agent.id().as_str());
    let env = launch_env_for_profile(Some(&launch.provider), active_profile.as_deref());
    let profile_env = crate::profile::env_of(agent.id(), active_profile.as_deref());
    let mut argv = crate::agent_launch::session_argv(agent);
    argv.extend(crate::session_settings::terminal_args_for_selections(
        agent,
        &selections,
        &profile_env,
        launch.cwd.as_deref().map(std::path::Path::new),
        false,
    ));
    let argv = crate::profile::argv_of(agent.id(), active_profile.as_deref(), argv);
    let (cols, rows) = broker.grid(temp_id);
    let (cols, rows) = if cols == 0 || rows == 0 { (100, 30) } else { (cols, rows) };
    broker.stop(temp_id)?;
    if !wait_pty_released(broker, temp_id) {
        return Err("terminal/restart_stuck".into());
    }
    if let Some(dir) = launch.cwd.as_deref() {
        prepare_launch_profile(&launch.provider, active_profile.as_deref(), dir);
    }
    let new_id = broker.start_pending(
        app.clone(),
        &argv,
        launch.cwd.as_deref(),
        &env,
        cols,
        rows,
        &launch.provider,
        &selections,
        None,
    )?;
    emit_board_changed(app, "reopen");
    Ok(new_id)
}

#[cfg(test)]
mod settings_restart_tests {
    /// 没发过消息的会话换恢复参数（曾经的 gemini 插件 0.68：`--resume <id>` → `--session-id <id>`），
    /// 其余参数不动。机制是通用的，样例用中性的名字。
    #[test]
    fn unsent_resume_swaps_only_the_resume_subcommand() {
        let mut argv: Vec<String> = ["some-cli", "-m", "model-a", "--resume", "u-1"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert!(super::replace_resume_args(&mut argv, &["--resume"], &["--session-id"]));
        assert_eq!(argv, ["some-cli", "-m", "model-a", "--session-id", "u-1"]);
        let mut other: Vec<String> = ["kimi", "-r", "s"].iter().map(|s| s.to_string()).collect();
        assert!(!super::replace_resume_args(&mut other, &["--resume"], &["--session-id"]));
    }

    #[test]
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    fn failed_resume_restores_the_original_session_options() {
        const CHILD: &str = "MEOWO_TEST_FAILED_RESUME_ROLLBACK";
        if std::env::var_os(CHILD).is_none() {
            let root = tempfile::tempdir().unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "terminal::restart::settings_restart_tests::failed_resume_restores_the_original_session_options",
                    "--nocapture",
                ])
                .env(CHILD, root.path())
                .env("MEOWO_DB", root.path().join("board.db"))
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }

        let root = std::path::PathBuf::from(std::env::var_os(CHILD).unwrap());
        let cwd = root.to_str().unwrap();
        let sid = crate::acp::session::create_row("opencode", cwd, "rollback", 1, &[]).unwrap();
        let store = crate::open_store(&crate::db_path()).unwrap();
        let original = r#"{"meowo.ui":"chat","model":"old","permission":"ask"}"#;
        store.set_session_launch_args(sid, original).unwrap();
        let plan = |token: &str| {
            let mut archive = store.resume_archive(sid, None).unwrap();
            archive.next_args = Some(r#"{"model":"old","permission":"ask"}"#.into());
            let mut env = Vec::new();
            let attempt = meowo_reporter::resume::Attempt::register(archive, token.into(), &mut env);
            super::ResumeLaunch { argv: Vec::new(), cwd: None, env, revived: None, attempt }
        };
        let hook = |token: &str| {
            let db = crate::db_path();
            let body = serde_json::json!({
                "provider":"opencode", "db":db, "resumeToken":token,
                "payload":serde_json::json!({
                    "session_id":"rollback", "hook_event_name":"SessionStart", "cwd":cwd,
                }).to_string(),
            });
            let (code, _) = meowo_reporter::hook_http::serve(&db, &body.to_string(), 10);
            assert_eq!(code, 200);
        };
        let failed = plan("failed");
        hook("failed");
        super::rollback_resume_launch(&failed);
        drop(failed);
        hook("failed");
        assert_eq!(store.session_launch_args(sid).unwrap().as_deref(), Some(original));
        let mut normal = plan("normal");
        super::mark_resume_started(&mut normal, false);
        assert_eq!(store.session_launch_args(sid).unwrap().as_deref(), Some(original));
        hook("normal");
        assert_eq!(store.session_launch_args(sid).unwrap().as_deref(), Some(r#"{"model":"old","permission":"ask"}"#));

        let newer = r#"{"model":"parallel"}"#;
        let mut parallel = plan("parallel");
        super::mark_resume_started(&mut parallel, false);
        store.set_session_launch_args(sid, newer).unwrap();
        hook("parallel");
        assert_eq!(store.session_launch_args(sid).unwrap().as_deref(), Some(newer));
    }
}

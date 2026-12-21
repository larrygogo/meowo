//! 托管 PTY 与审批 broker 的薄 Tauri command 适配层。

use tauri::State;

/// 已停用的「Meowo 托管」会话没绑定过 CLI 自己的会话 id 时，cc_session_id 是 Meowo 起的占位 id
/// （meowo-managed-…），拿它 resume 只会让 CLI 报「找不到会话」或悄悄开个空会话。
/// 所有恢复入口（对话页打开、看板/侧栏恢复、外部终端恢复、切账号重启、关卡自动恢复）都经
/// terminal::prepare_resume_launch，守卫放在那里才挡得全（做空 R5：此前只挡了对话页一个入口）。
pub(crate) fn reject_retired_unbound(store: &meowo_store::Store, session_id: i64) -> Result<(), String> {
    if store
        .retired_managed(session_id)
        .map_err(|e| e.to_string())?
        .is_some_and(|retired| retired.native_session_id.is_none())
    {
        return Err("session/managed_retired_unbound".into());
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn start_managed_terminal(
    app: tauri::AppHandle,
    state: State<'_, super::AppState>,
    session_id: i64,
    cols: u16,
    rows: u16,
    // 恢复时可改启动选项（如把权限模式切成跳过）；None = 沿用会话存的选择。
    options: Option<std::collections::HashMap<String, String>>,
) -> Result<(), String> {
    let db_path = state.db_path.clone();
    let broker = state.ptys.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let store = super::open_store(&db_path)?;
        let session = store.get_session(session_id).map_err(|e| e.to_string())?;
        if !super::session_command::is_safe_id(&session.cc_session_id) {
            return Err("无效 session_id".into());
        }
        // 恢复的公共下游（prepare_resume_launch）也会再拦一次；这里先拦是为了不必走到外部终端判活等步骤。
        reject_retired_unbound(&store, session_id)?;
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        {
            if super::terminal::session_agent_alive(&store, session_id)? {
                return Err("会话仍在外部终端运行，不能重复接管".into());
            }
            let cwd = store.session_cwd(session_id).map_err(|e| e.to_string())?;
            // 目录被删了（worktree 清理掉等）：不然 PTY spawn 会报一个看不懂的系统错误
            // （Windows 上是「目录名称无效」），前端已有「项目目录不存在」的双语映射。
            if cwd
                .as_deref()
                .is_some_and(|c| !c.trim().is_empty() && !std::path::Path::new(c).is_dir())
            {
                return Err("目录不存在".into());
            }
            let provider = store
                .session_provider(session_id)
                .map_err(|e| e.to_string())?;
            super::terminal::start_managed_resume_sized(
                app,
                broker,
                session_id,
                cwd,
                session.cc_session_id,
                provider,
                super::pty::TerminalSize::new(cols, rows),
                options,
            )
            .map(|_| ())
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            let _ = (app, broker, session, cols, rows, options);
            Err("当前平台暂不支持托管终端".into())
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 屏幕检测的诊断输出：末屏文本 + 标题 + 已发布状态 + 现场重跑规则的命中结果。
/// 「这张卡片为什么显示这个状态」的排障入口（herdr `agent explain` 的最小版）——
/// 规则失准时先看这里的真实屏幕再改规则，不许凭想象改。
#[derive(serde::Serialize)]
pub(crate) struct ScreenDetectExplain {
    provider: String,
    /// 防抖后对外发布的状态（卡片显示的那个）。
    published: Option<&'static str>,
    /// 已发布状态的来源："osc7501"（CLI 自报）/ "rules"（认屏幕）/ "fallback"（无规则命中）。
    /// 离线快照恒为 None。
    published_source: Option<&'static str>,
    /// CLI 自报 blocked 时的原因（permission / question / auth）。
    blocked_kind: Option<&'static str>,
    /// CLI 经 OSC 7501 自报的情况：全部记录（根记录 id 为 ""，含来源 app 与最后更新时间）、
    /// 应答过几次探测、认屏幕压过自报的分歧。有根记录时它压过下面的规则判定（等人的框
    /// 除外）；离线快照为空。
    reported: crate::pty::ProgramDiagnosticsDto,
    /// 现场对当前屏重跑规则的原始判定（未过防抖）。
    raw_state: Option<&'static str>,
    matched_rule: &'static str,
    title: Option<String>,
    lines: Vec<String>,
}

/// 对一份快照跑规则并组装诊断结果。在线/离线两个入口共用，保证两者判定完全一致——
/// 离线复现出的结论若和线上不同，这个工具就没有意义了。
fn explain_snapshot(
    provider: String,
    snapshot: crate::detect::ScreenSnapshot,
    published: Option<crate::pty::ScreenSight>,
    reported: crate::pty::ProgramDiagnosticsDto,
) -> ScreenDetectExplain {
    let (raw_state, matched_rule) = match crate::detect::evaluate(&provider, &snapshot) {
        Some(crate::detect::Evaluation::Publish(det)) => (Some(det.state.as_str()), det.rule_id),
        Some(hold @ crate::detect::Evaluation::Hold { .. }) => (None, hold.rule_id()),
        None => (None, "provider_unsupported"),
    };
    ScreenDetectExplain {
        provider,
        published: published.map(|sight| sight.state),
        published_source: published.map(|sight| sight.source.as_str()),
        blocked_kind: published.and_then(|sight| sight.blocked_kind),
        reported,
        raw_state,
        matched_rule,
        title: snapshot.title,
        lines: snapshot.lines,
    }
}

#[tauri::command]
pub(crate) async fn screen_detect_explain(
    state: State<'_, super::AppState>,
    session_id: i64,
) -> Result<ScreenDetectExplain, String> {
    let ptys = state.ptys.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (snapshot, provider) = ptys
            .screen_probe_snapshot(session_id)
            .ok_or("该会话没有托管 PTY 屏幕状态")?;
        let published = ptys.screen_states().get(&session_id).copied();
        let reported = ptys.program_diagnostics(session_id);
        Ok(explain_snapshot(provider, snapshot, published, reported))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 离线版：直接对一段**末屏文本**跑规则，不需要活会话。
///
/// 规则匹配的是各 agent TUI 的界面文案，必然随对方改版腐坏；用户报「状态显示不对」时，
/// 在线 explain 要求复现现场——而现场往往一次性。有了这个入口，把当时的末屏文本存下来
/// （在线 explain 的 lines 直接可用，或从终端复制）就能反复验证：改一版规则跑一次，
/// 修完还能把它固化成 detect.rs 的单测。
///
/// `title` 是 OSC 0/2 设置的终端标题——claude 的 spinner/✳ 判定全在标题上，漏传它
/// 会得出与线上不同的结论，故显式作为参数而不是从文本里猜。
#[tauri::command]
pub(crate) fn screen_detect_explain_text(
    provider: String,
    text: String,
    title: Option<String>,
) -> ScreenDetectExplain {
    let lines = text.lines().map(str::to_string).collect();
    let snapshot = crate::detect::ScreenSnapshot::new(lines, title);
    // 离线快照没有「已发布状态」：那是防抖后的运行时产物，与单帧无关。
    explain_snapshot(provider, snapshot, None, Default::default())
}

#[cfg(test)]
mod screen_explain_tests {
    use super::*;

    /// 离线 explain 的价值全在「与线上同一套判定」：结论若与在线不同，拿它复现出的
    /// 结果就是误导。两个入口共用 explain_snapshot，这里钉住行为——含**标题参与判定**
    /// （claude 的 spinner/✳ 全在标题上，漏传会得出不同结论）。
    #[test]
    fn offline_explain_matches_the_live_rules() {
        // 审批 UI：与在线路径同样判 blocked，并给出命中的规则名。
        let blocked = screen_detect_explain_text(
            "claude".into(),
            " Bash command\n Do you want to proceed?\n \u{276F} 1. Yes\n   2. No\n".into(),
            None,
        );
        assert_eq!(blocked.raw_state, Some("blocked"));
        assert_eq!(blocked.matched_rule, "bash_permission_prompt");
        // 离线快照没有运行时的已发布状态。
        assert_eq!(blocked.published, None);

        // 同一屏幕，只是标题带了 spinner 帧 → working（标题规则优先级最高）。
        let working = screen_detect_explain_text(
            "claude".into(),
            " Do you want to proceed?\n".into(),
            Some("\u{280B} building".into()),
        );
        assert_eq!(working.raw_state, Some("working"));
        assert_eq!(working.matched_rule, "osc_title_working");

        // 无规则集的 provider 如实说明，而不是假装判了个 idle。用未注册的身份串——
        // 已注册的五家插件现在都声明了规则（这条断言本身在当时的 gemini 插件加规则时抓到过）。
        let unsupported =
            screen_detect_explain_text("not-an-agent".into(), "whatever".into(), None);
        assert_eq!(unsupported.raw_state, None);
        assert_eq!(unsupported.matched_rule, "provider_unsupported");
    }

    /// 在线诊断要能回答「这个状态是 CLI 自己说的还是认屏幕认出来的」：自报时同时给出
    /// 来源、等待原因与全部记录（含继承来的 app 和更新时间），屏幕重判结果照旧附上做对照。
    #[test]
    fn live_explain_shows_reported_records_and_source() {
        let snapshot = crate::detect::ScreenSnapshot::new(vec!["  working…".into()], None);
        let sight = crate::pty::ScreenSight {
            state: "blocked",
            fallback: false,
            retry: None,
            source: crate::detect::ScreenSource::Reported,
            blocked_kind: Some("permission"),
        };
        let records = crate::pty::ProgramDiagnosticsDto {
            records: vec![crate::pty::ProgramRecordDto {
            id: String::new(),
            state: "blocked",
            kind: Some("permission"),
            progress: None,
            app: Some("claude-code".into()),
            title: None,
            msg: Some("approve Write: a.txt".into()),
            updated_ms: 1_795_674_160_661,
            }],
            probe_replies: 1,
            last_probe_ms: Some(1_795_674_160_000),
            screen_override_rule: None,
            screen_overrides: 0,
            main_idle_rule: None,
        };
        let explain = explain_snapshot("claude".into(), snapshot, Some(sight), records);
        let json = serde_json::to_value(&explain).unwrap();
        assert_eq!(json["published"], "blocked");
        assert_eq!(json["published_source"], "osc7501");
        assert_eq!(json["blocked_kind"], "permission");
        assert_eq!(json["reported"]["records"][0]["app"], "claude-code");
        assert_eq!(json["reported"]["records"][0]["msg"], "approve Write: a.txt");
        assert_eq!(json["reported"]["records"][0]["updated_ms"], 1_795_674_160_661_i64);
        assert_eq!(json["reported"]["probe_replies"], 1);
        assert!(json["reported"]["main_idle_rule"].is_null());
        // 屏幕重判仍附上：两者不一致时一眼看出是谁在说话。
        assert!(json["matched_rule"].is_string());
    }
}

// snapshot/write/resize/stop 一律 async + spawn_blocking：同步命令跑在主线程，而这几条
// 都要抢 PTY 状态锁、拷 backlog（最多 1MiB）或触碰 ConPTY——任何一次卡顿都会冻住消息泵。
#[tauri::command]
pub(crate) async fn managed_terminal_snapshot(
    state: State<'_, super::AppState>,
    session_id: i64,
    since: Option<u64>,
) -> Result<super::pty::PtySnapshot, String> {
    let ptys = state.ptys.clone();
    let bg = state.bg_ptys.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let since = since.unwrap_or(0);
        // 托管 PTY 在跑时它是唯一真相，绝不让 bg 旁路遮蔽：resume 后若还按旁路的定格
        // 画面作答，它的大 endOffset 会把新 PTY 从 0 起的输出全变成「已写过」，前端
        // 整段丢弃——恢复会话后终端打字无回显就是这么来的。resume 成功时旁路条目
        // 已被 detach 摘除，这里的判定是并发窗口与残留条目的双保险。
        if ptys.is_managed(session_id) {
            return ptys.snapshot(session_id, since);
        }
        // 托管 PTY 不在：后台会话（claude FleetView）的画面走旁路 socket。它优先：
        // 接上了就说明用户正在这个窗口看它，托管表里那份必然是空壳。
        bg.snapshot(session_id, since)
            .unwrap_or_else(|| ptys.snapshot(session_id, since))
    })
    .await
    .map_err(|e| e.to_string())
}

/// 接上一个后台会话的画面。它的 PTY 在 claude 自己的守护进程手里，meowo 只能旁路连上去看
/// （读 + 改尺寸 + 结束），不能像托管会话那样重启或写入——键盘输入另有一道 attach 流程未通。
#[tauri::command]
pub(crate) async fn attach_background_session(
    state: State<'_, super::AppState>,
    session_id: i64,
) -> Result<(), String> {
    let db_path = state.db_path.clone();
    let bg = state.bg_ptys.clone();
    tauri::async_runtime::spawn_blocking(move || attach_background(&db_path, &bg, session_id))
        .await
        .map_err(|e| e.to_string())?
}

/// 向一个后台会话发消息。走 Agent 守护进程的控制通道，不经过 PTY——那条路对后台 worker
/// 无效（它不消费 stdin）。发出后 agent 就开始干活，回复照常落进 transcript，对话页照常显示。
#[tauri::command]
pub(crate) async fn send_background_prompt(
    state: State<'_, super::AppState>,
    session_id: i64,
    text: String,
) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("消息为空".into());
    }
    let db_path = state.db_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let control = background_endpoint(&db_path, session_id)?
            .control
            .ok_or("找不到 Agent 的控制通道，无法向后台会话发消息")?;
        super::bgpty::send_prompt(&control, &text)
    })
    .await
    .map_err(|e| e.to_string())?
    .inspect(|_| crate::device_context::record_input(session_id))
}

/// 查花名册拿这个会话的接入点。阻塞（读库 + 读文件），只在 spawn_blocking 里调。
fn background_endpoint(
    db_path: &std::path::Path,
    session_id: i64,
) -> Result<meowo_agent::BackgroundEndpoint, String> {
    let store = super::open_store(db_path)?;
    let session = store.get_session(session_id).map_err(|e| e.to_string())?;
    let provider = store
        .session_provider(session_id)
        .map_err(|e| e.to_string())?;
    meowo_agent::resolve(Some(&provider))
        .and_then(|agent| agent.runtime())
        .and_then(|runtime| runtime.background_endpoint(&session.cc_session_id))
        .ok_or_else(|| "后台会话已结束或被 Agent 收回".to_string())
}

/// 查花名册 → 连上去。阻塞（读文件 + 连 socket），只在 spawn_blocking 里调。
fn attach_background(
    db_path: &std::path::Path,
    bg: &super::bgpty::BgPtyRegistry,
    session_id: i64,
) -> Result<(), String> {
    bg.attach(session_id, &background_endpoint(db_path, session_id)?)
}

#[tauri::command]
pub(crate) fn managed_terminal_binding(
    state: State<'_, super::AppState>,
    session_id: i64,
) -> Option<i64> {
    state.ptys.binding(session_id)
}

#[tauri::command]
pub(crate) fn managed_terminal_pending_launch(
    state: State<'_, super::AppState>,
    session_id: i64,
) -> Option<meowo_protocol::ipc::PendingLaunchDto> {
    state
        .ptys
        .pending_launch(session_id)
        .map(|launch| meowo_protocol::ipc::PendingLaunchDto {
            provider: launch.provider,
            cwd: launch.cwd,
        })
}

/// 前端（终端按键、对话框、手机）往托管终端写输入。只有这条入口算 leader 亲手输入：按回车的行交给
/// typed_input 判断是不是在答 Lead 关卡；App 自己生成的文字（PR 唤醒等）走 [`write_pty`]，不算。
#[tauri::command]
pub(crate) async fn write_managed_terminal(
    state: State<'_, super::AppState>,
    session_id: i64,
    data: String,
) -> Result<(), String> {
    // 先判再写：hook 进程起来要几十毫秒，答复得在 Claude Code 收到这一行、触发 UserPromptSubmit 之前写好。
    let mut memory_input = None;
    if let Some(board) = state.ptys.board_id(session_id) {
        let db = state.db_path.clone();
        let typed = data.clone();
        let ptys = state.ptys.clone();
        // 按回车这一刻输入框里的草稿全文（还没把回车写进去，画面就是 leader 提交前看到的样子）。
        let composer = move |plugin: &'static dyn meowo_agent::AgentPlugin| {
            let spec = plugin.composer(None)?;
            let frame = ptys.screen_frame(session_id)?;
            let cursor = meowo_agent::composer::Cursor {
                row: frame.cursor_row as usize,
                col: frame.cursor_col as usize,
                visible: frame.cursor_visible,
                dim: frame.cursor_dim,
            };
            let read = meowo_agent::composer::read(&frame.lines, Some(cursor), &spec)?;
            // 折行的长句读出来是「不完整」（分不清是折行还是真截断），这时用画面文字比：真截断、粘贴占位
            // 都和按键还原对不上，照样不记（typed_input::same_text）。
            match read.draft {
                Some(meowo_agent::composer::Draft::Complete(text)) if !read.empty && read.alt_mode.is_none() => Some(text),
                Some(meowo_agent::composer::Draft::Incomplete(_)) if !read.empty && read.alt_mode.is_none() => Some(read.text),
                _ => None,
            }
        };
        memory_input = tauri::async_runtime::spawn_blocking(move || crate::typed_input::feed(&db, board, &typed, composer))
            .await.ok().flatten().map(|line| (board, line));
    }
    let submitted = crate::device_context::submitted(&data);
    write_pty(state.clone(), session_id, data).await?;
    if submitted {
        crate::device_context::record_input(session_id);
        if let Some(bound) = state.ptys.binding(session_id) {
            crate::device_context::rebind_input(session_id, bound);
        }
    }
    if let Some((board, line)) = memory_input {
        crate::shared_memory::remember(board, &line);
    }
    Ok(())
}

/// 往托管终端写输入，不记作用户输入。
pub(crate) async fn write_pty(
    state: State<'_, super::AppState>,
    session_id: i64,
    data: String,
) -> Result<(), String> {
    let ptys = state.ptys.clone();
    let bg = state.bg_ptys.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // 后台会话不消费 stdin，往它的 PTY 写按键石沉大海。与其静默吞掉（用户会以为
        // 打进去了），不如明说那条路在哪——送话走对话页，见 send_background_prompt。
        if !ptys.is_managed(session_id) && bg.is_active(session_id) {
            return Err("后台会话不接受终端按键，请在对话页发送消息".to_string());
        }
        ptys.write(session_id, data.as_bytes())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 取 PTY 当前生效的网格尺寸，`[cols, rows]`；未知（会话不在/后台旁路/尚未设过）为 `[0, 0]`。
///
/// 前端可见期每隔几秒查一次，与本地 fit 出的网格比对：不等就说明某次 resize 没落地
/// （撞上 PTY 那把有界锁、会话正在重启），补发一次把 PTY 拉齐。刻意不复用快照——
/// 那个要把整个 backlog（可达 1 MiB）编码重传一遍，不能拿来轮询。
#[tauri::command]
pub(crate) async fn managed_terminal_grid(
    state: State<'_, super::AppState>,
    session_id: i64,
) -> Result<[u16; 2], String> {
    let ptys = state.ptys.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (cols, rows) = ptys.grid(session_id);
        Ok([cols, rows])
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 取托管 PTY 当前的**渲染后**整屏文本（自上而下，去尾部空白）。None = 该会话无屏幕
/// 仿真（provider 无规则集时不建 parser，见 ScreenProbe）。
///
/// 对话页发送前收起 composer 草稿（issue #72）要判断「按下暂存键后草稿是否真的收走了」。
/// 增量输出字节做不到：claude 的渲染器按字符差分重绘，提示行不变时一个字节都不重发，
/// 变了也可能只重发局部（真机探针 tests/probe_draft_residual.rs）。只能看仿真后的画面。
#[tauri::command]
pub(crate) async fn managed_terminal_screen(
    state: State<'_, super::AppState>,
    session_id: i64,
) -> Result<Option<Vec<String>>, String> {
    let ptys = state.ptys.clone();
    tauri::async_runtime::spawn_blocking(move || {
        Ok(ptys
            .screen_probe_snapshot(session_id)
            .map(|(snapshot, _)| snapshot.lines))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn managed_terminal_frame(
    state: State<'_, super::AppState>,
    session_id: i64,
) -> Result<Option<meowo_protocol::ipc::TerminalScreenFrameDto>, String> {
    let ptys = state.ptys.clone();
    tauri::async_runtime::spawn_blocking(move || Ok(ptys.screen_frame(session_id)))
        .await
        .map_err(|e| e.to_string())?
}

/// 带颜色的整屏，给手机的 CLI 页画终端用；None = 这个会话没有屏幕仿真。
#[tauri::command]
pub(crate) async fn managed_terminal_painted(
    state: State<'_, super::AppState>,
    session_id: i64,
) -> Result<Option<meowo_protocol::ipc::TerminalPaintDto>, String> {
    let ptys = state.ptys.clone();
    tauri::async_runtime::spawn_blocking(move || Ok(ptys.screen_painted(session_id)))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn resize_managed_terminal(
    state: State<'_, super::AppState>,
    session_id: i64,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    let ptys = state.ptys.clone();
    let bg = state.bg_ptys.clone();
    let db_path = state.db_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // 手机正在看这个会话：终端按手机的宽度排版，这边的尺寸先记下，手机离开时恢复（见 RemoteFits）。
        if !remote_fits().desktop_resize(session_id, cols, rows, std::time::Instant::now()) {
            return Ok(());
        }
        if ptys.is_managed(session_id) {
            return ptys.resize(session_id, cols, rows);
        }
        if bg.is_active(session_id) {
            return bg.resize(session_id, cols, rows);
        }
        // 先按普通会话办，失败了再考虑后台会话那条路。顺序不能反：resize 在拖窗口时每 80ms
        // 就来一次，而 attach_background 要开一次 SQLite 再读一遍花名册——对着一屏普通会话
        // 反复付这个代价太亏。失败了才试后台，代价只落在真正需要它的那一次上。
        let Err(direct) = ptys.resize(session_id, cols, rows) else {
            return Ok(());
        };
        // 后台会话的画面可能还没接上：对话页发起 attach 与终端视图的首次 resize 在赛跑，
        // 输了就会报「PTY 会话未运行」——画面明明已经在显示了。
        // 接不上就把**普通会话那条错**还回去：对一个从来不是后台会话的 session 说
        //「已经不在 Agent 的花名册里了」，等于拿一个它没用过的功能来解释失败。
        if attach_background(&db_path, &bg, session_id).is_err() {
            return Err(direct);
        }
        bg.resize(session_id, cols, rows)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 手机看终端时占用尺寸的时长。手机每隔几秒续一次，页面关掉、手机锁屏后到期自动放开。
const REMOTE_FIT_TTL: std::time::Duration = std::time::Duration::from_secs(15);

/// 手机正在看哪些会话的终端，以及电脑最近一次要的尺寸。
///
/// 为什么要它：终端按电脑窗口宽度排版（一百多列），手机上把这样的画面当文字显示，每行都比屏幕宽，
/// 折成好几行，横线和输入框全乱了（2026-12-04 用户真机截图）。手机打开 CLI 会话时让终端按手机宽度
/// 排版；这期间电脑窗口还开着、还会按自己的宽度发 resize，不拦住就会两边来回重排。所以手机占着期间
/// 电脑的 resize 只记下不生效，手机放开时恢复电脑的尺寸；手机没放开就断了，到期后电脑下一次 resize 照常生效。
#[derive(Default)]
struct RemoteFits {
    leases: std::collections::HashMap<i64, std::time::Instant>,
    desktop: std::collections::HashMap<i64, (u16, u16)>,
}

impl RemoteFits {
    /// 电脑要改尺寸：记下来；手机占着时返回 false（这次不生效）。
    fn desktop_resize(&mut self, sid: i64, cols: u16, rows: u16, now: std::time::Instant) -> bool {
        self.desktop.insert(sid, (cols, rows));
        match self.leases.get(&sid) {
            Some(until) if *until > now => false,
            Some(_) => {
                self.leases.remove(&sid);
                true
            }
            None => true,
        }
    }

    fn take(&mut self, sid: i64, now: std::time::Instant) {
        self.leases.insert(sid, now + REMOTE_FIT_TTL);
    }

    /// 手机放开：返回要恢复的电脑尺寸（电脑这期间没开过这个终端就没有）。
    fn release(&mut self, sid: i64) -> Option<(u16, u16)> {
        self.leases.remove(&sid)?;
        self.desktop.get(&sid).copied()
    }
}

pub(crate) fn mobile_terminal_active(session: i64) -> bool {
    remote_fits().leases.get(&session).is_some_and(|until| *until > std::time::Instant::now())
}

fn remote_fits() -> std::sync::MutexGuard<'static, RemoteFits> {
    static FITS: std::sync::LazyLock<std::sync::Mutex<RemoteFits>> = std::sync::LazyLock::new(Default::default);
    FITS.lock().unwrap_or_else(|e| e.into_inner())
}

/// 手机打开 CLI 会话的终端画面：让终端按手机的列数、行数排版，并占住尺寸（每隔几秒再调一次续上）。
/// cols 或 rows 为 0 = 手机不看了，放开并恢复电脑的尺寸。只给手机桥用。
#[tauri::command]
pub(crate) async fn fit_remote_terminal(
    state: State<'_, super::AppState>,
    session_id: i64,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    let ptys = state.ptys.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if cols == 0 || rows == 0 {
            let restore = remote_fits().release(session_id);
            if let Some((c, r)) = restore {
                let _ = ptys.resize(session_id, c, r);
            }
            return Ok(());
        }
        remote_fits().take(session_id, std::time::Instant::now());
        ptys.resize(session_id, cols, rows)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod remote_fit_tests {
    use super::RemoteFits;
    use std::time::{Duration, Instant};

    #[test]
    fn phone_holds_the_size_until_it_lets_go_or_expires() {
        let now = Instant::now();
        let mut fits = RemoteFits::default();
        assert!(fits.desktop_resize(1, 120, 40, now), "手机没看时电脑照常改");
        fits.take(1, now);
        assert!(!fits.desktop_resize(1, 130, 40, now), "手机占着时电脑的 resize 不生效");
        assert!(fits.desktop_resize(2, 90, 30, now), "别的会话不受影响");
        assert_eq!(fits.release(1), Some((130, 40)), "放开时恢复电脑最近要的尺寸");
        assert!(fits.desktop_resize(1, 120, 40, now));
        fits.take(1, now);
        assert!(fits.desktop_resize(1, 120, 40, now + Duration::from_secs(60)), "手机断了，到期后电脑照常改");
        assert_eq!(fits.release(1), None, "已经到期放开的不再恢复");
    }
}

#[tauri::command]
pub(crate) async fn stop_managed_terminal(
    state: State<'_, super::AppState>,
    session_id: i64,
) -> Result<(), String> {
    let ptys = state.ptys.clone();
    let bg = state.bg_ptys.clone();
    let db_path = state.db_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // 托管 PTY 优先：那是我们自己 spawn 的进程，stop 一步到位。
        if ptys.is_managed(session_id) {
            return ptys.stop(session_id);
        }
        // 对话界面（ACP）会话没有 PTY：结束宿主持有的 `<cli> acp` 进程，会话行随进程退出收尾。
        // 之后对话页的「恢复」在终端里接着这个会话（kimi -r <id>）。
        if crate::acp::is_active(session_id) {
            return crate::acp::stop(session_id);
        }
        // 后台会话要走它自己的 kill 控制帧：对着 pid 下手会被 supervisor 按 respawnFlags
        // 原地拉回来，用户看到的是「点了结束，它又活了」。没接上就先接——用户从卡片菜单
        // 直接结束时，这个窗口可能从没打开过它的画面。
        //
        // 接不上就把**普通会话那条错**还回去。托管 PTY 恰好在这一刻退出是常事（结束按钮
        // 按历史轮询的 pty_managed 亮灭），那时该说「PTY 会话未运行」，而不是拿
        //「已经不在 Agent 的花名册里了」去解释一个用户根本没碰过的功能。
        //
        // 但有一种情形不能就这么报错：ConPTY 的 kill 静默无效（Windows 上恒 Ok 不保证
        // 进程死），升级链走完 broker 已把 PTY 记录收掉，进程却活着成了孤儿——此时
        // ptys.stop 只会撞「未运行」，而进程明明还能按 pid 杀。先试这条兜底。
        if !bg.is_active(session_id) && attach_background(&db_path, &bg, session_id).is_err() {
            if let Some(result) =
                stop_orphan_by_pid(&db_path, session_id, &crate::proc::agent_pids_snapshot())
            {
                return result;
            }
            return ptys.stop(session_id);
        }
        bg.kill(session_id)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 「标记完成」顺带结束会话（用户要求：做完一件事要勾掉也要关掉，两步合一）。托管 PTY
/// 和对话界面 ACP 都要走各自的主动停止入口，让进程收尾时知道这是用户结束，不能把正常的
/// 操作显示成「进程意外退出」。broker 没有记录但仍活着的普通会话再按 pid 收尾。后台会话
/// 不碰——它的 kill 要先 attach 画面，标记完成不该顺手接上一个用户没打开过的后台会话。
/// 会话本来就没在跑时什么都不做。返回 Err 只给调用方记日志：完成状态已落库，不因结束失败回滚。
pub(crate) fn end_session_for_done(
    ptys: &crate::pty::PtyBroker,
    db_path: &std::path::Path,
    session_id: i64,
) -> Result<(), String> {
    if ptys.is_managed(session_id) {
        return ptys.stop(session_id);
    }
    // ACP（Codex、Claude、Kimi、OpenCode）不登记在 PTY broker 里。必须先走 adapter 的
    // stop，让它设置 stopping 标记，再杀子进程；否则 on_closed 会把「标记完成」报成意外退出。
    if crate::acp::is_active(session_id) {
        return crate::acp::stop(session_id);
    }
    stop_orphan_by_pid(db_path, session_id, &crate::proc::agent_pids_snapshot()).unwrap_or(Ok(()))
}

/// broker 无 PTY 时的结束兜底（孤儿会话）：会话记录有 pid 且进程仍活着，按 pid 杀整棵树
/// 并落 ended。树杀复用 proc 的 kill_pid + kill_descendants——与升级链 escalate_stop
/// 同一套（kill_descendants 不含 root，root 由 kill_pid 负责，分工与 escalate_stop 里
/// child.kill() + kill_descendants 一致）。
///
/// 判活走 agent 白名单快照（调用方传入，与看板同一份进程表口径）：Windows 会复用 pid，
/// 只判「pid 存在」会把已结束的会话误判为活着、进而误杀无关进程。
/// 返回 None = 兜底不适用（无记录 / 无 pid / 进程已死），调用方回退 broker 的原报错。
pub(crate) fn stop_orphan_by_pid(
    db_path: &std::path::Path,
    session_id: i64,
    alive: &std::collections::HashSet<i64>,
) -> Option<Result<(), String>> {
    let store = super::open_store(db_path).ok()?;
    let pid = store.session_pid(session_id).ok()??;
    let pid = u32::try_from(pid).ok().filter(|p| *p > 0)?;
    if !alive.contains(&(pid as i64)) {
        return None;
    }
    crate::proc::kill_pid(pid);
    crate::proc::kill_descendants(pid);
    // 落 ended 用 end_session 而非 reaper 的 end_session_if_pid：这是用户明点的结束，
    // 不是快照推断，pid 墨迹没有保留价值（清 pid 的理由见 store.end_session 注释）。
    Some(
        store
            .end_session(session_id, super::now_ms())
            .map_err(|e| e.to_string()),
    )
}

/// 该会话待处理的审批 + AskUserQuestion 题面，一次取回（合并自两条独立轮询）。
/// push 事件是主路径；这条轮询兜底「事件在对话窗冷启动时打进虚空」（emit 不排队）。
/// 出口走 DTO 而非原始 ApprovalRequest：后者空 suggestions 会被 skip 掉字段，
/// 与 ts-rs 生成的前端类型（字段恒在）不符。缘由见 pty.rs 的 emit_approval。
/// 纯内存读（不访问磁盘或 CLI），同步命令合规。
#[tauri::command]
pub(crate) fn pending_interaction(
    state: State<'_, super::AppState>,
    session_id: i64,
) -> meowo_protocol::ipc::PendingInteractionDto {
    meowo_protocol::ipc::PendingInteractionDto {
        approval: state.ptys.pending_approval(session_id).map(Into::into),
        // 题面走带 answerable 的出口：broker 是否仍持有请求（可代答）由它动态计算。
        question: state.ptys.interactive_question_dto(session_id),
        runtime_request: state.ptys.runtime_question(session_id),
        runtime_requests: state.ptys.runtime_requests(session_id),
        pty_generation: crate::terminal::pty_generation(session_id),
    }
}

/// 前端收卡时撤下题面，避免轮询把已答过的题重新弹出来。broker 仍持有的提问不撤
/// （见 `dismiss_settled_interactive_question`）。只取内存锁；approvals 锁可能被入表时的
/// SQLite 写短暂占住，与 pending_interaction 轮询同一量级，同步命令可接受。
#[tauri::command]
pub(crate) fn dismiss_interactive_question(state: State<'_, super::AppState>, session_id: i64) {
    state.ptys.dismiss_settled_interactive_question(session_id);
}

/// 全部会话里「正在等用户」的清单（审批 + 同步题面），供远程端徽标轮询——push 事件
/// 到不了浏览器，非当前会话的审批只能靠周期扫描点亮侧栏徽标。数据源取 broker 实时
/// 事实（DB 的 pending_review 会在工具放行后滞留，不可用）。纯内存读，同步命令合规。
#[tauri::command]
pub(crate) fn awaiting_interaction_sessions(state: State<'_, super::AppState>) -> Vec<i64> {
    let mut ids = state.ptys.approval_session_ids();
    ids.extend(state.ptys.interactive_question_session_ids());
    let mut out: Vec<i64> = ids.into_iter().collect();
    out.sort_unstable();
    out
}

/// chat 窗终端视图声明「正在看」哪个会话——emitter 只对它推送 pty-output 实时帧
/// （见 PtyBroker::viewed_session）。纯原子写，同步命令合规。
#[tauri::command]
pub(crate) fn register_terminal_viewer(state: State<'_, super::AppState>, session_id: i64) {
    state.ptys.set_viewer(session_id);
}

/// 注销「正在看」（CAS，只清自己的注册，见 PtyBroker::clear_viewer）。
#[tauri::command]
pub(crate) fn unregister_terminal_viewer(state: State<'_, super::AppState>, session_id: i64) {
    state.ptys.clear_viewer(session_id);
}

#[tauri::command]
pub(crate) fn register_approval_consumer(
    state: State<'_, super::AppState>,
    session_id: i64,
    consumer_id: String,
) -> Result<(), String> {
    state
        .ptys
        .register_approval_consumer(session_id, consumer_id)
}

#[tauri::command]
pub(crate) fn unregister_approval_consumer(state: State<'_, super::AppState>, consumer_id: String) {
    state.ptys.unregister_approval_consumer(&consumer_id);
}

#[tauri::command]
pub(crate) async fn resolve_pending_approval(
    state: State<'_, super::AppState>,
    session_id: i64,
    request_id: String,
    choice: String,
) -> Result<(), String> {
    let ptys = state.ptys.clone();
    let db_path = state.db_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        ptys.resolve_approval_choice(session_id, &request_id, &choice)?;
        // app 侧兜底清理由 broker 所有权守卫：并存或稍后的请求不得被本次回答误清。
        // 「去终端作答」（pass）例外：用户还没答，提问仍悬着（表单即将转到终端），
        // 标记必须留着。
        if choice != "pass" {
            ptys.clear_pending_review_if_no_requests(&db_path, session_id);
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn respond_runtime_request(
    state: State<'_, super::AppState>,
    session_id: i64,
    request_id: String,
    choice: String,
) -> Result<(), String> {
    let ptys = state.ptys.clone();
    let db_path = state.db_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let outcome = ptys.respond_runtime_request(session_id, &request_id, &choice)?;
        if choice != "pass" && outcome == super::pty::RuntimeResponseOutcome::Delivered {
            ptys.clear_pending_review_if_no_requests(&db_path, session_id);
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn open_attached_terminal(
    state: State<'_, super::AppState>,
    session_id: i64,
) -> Result<(), String> {
    let broker = state.ptys.clone();
    tauri::async_runtime::spawn_blocking(move || {
        super::terminal::attach_in_external_terminal(&broker, session_id)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod retired_resume_tests {
    /// 做空 R5：没绑定原生 id 的停用会话在恢复的公共下游被拒，绑定过的与普通会话放行。
    #[test]
    fn retired_unbound_is_rejected_at_the_shared_resume_step() {
        let dir = std::env::temp_dir().join(format!(
            "meowo-retired-resume-{}",
            crate::remote::generate_token().unwrap()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("board.db");
        let store = crate::open_store(&db).unwrap();
        let project = store
            .upsert_project_by_root(&dir.to_string_lossy(), "retired", 1)
            .unwrap();
        let (bound, _) = store.start_session(project, "thread-bound", 1).unwrap();
        let (unbound, _) = store.start_session(project, "meowo-managed-1", 1).unwrap();
        let (plain, _) = store.start_session(project, "plain", 1).unwrap();
        // 本版本已没有写入口，按旧表结构插行模拟存量数据。
        let raw = rusqlite::Connection::open(&db).unwrap();
        for (id, native) in [(bound, Some("thread-bound")), (unbound, None)] {
            raw.execute(
                "INSERT INTO managed_conversations(session_id,provider,cwd,native_session_id,phase,created_at,updated_at) VALUES(?1,'codex',?2,?3,'failed',1,1)",
                rusqlite::params![id, dir.to_string_lossy(), native],
            )
            .unwrap();
        }
        drop(raw);
        assert_eq!(
            super::reject_retired_unbound(&store, unbound),
            Err("session/managed_retired_unbound".into())
        );
        assert_eq!(super::reject_retired_unbound(&store, bound), Ok(()));
        assert_eq!(super::reject_retired_unbound(&store, plain), Ok(()));
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 守卫必须在公共下游里、且在任何副作用（乐观复活、账号迁移）之前：看板/侧栏/外部终端恢复、
    /// 切账号重启、关卡自动恢复都只经过 prepare_resume_launch。
    #[test]
    fn every_resume_entry_passes_the_retired_guard() {
        let source = include_str!("terminal/restart.rs");
        let start = source.find("fn prepare_resume_launch(").unwrap();
        let body = &source[start..];
        let guard = body.find("reject_retired_unbound").expect("prepare_resume_launch 要调用守卫");
        let plan = body.find("resolve_resume_plan").unwrap();
        assert!(guard < plan, "守卫要在恢复计划与副作用之前");
    }
}

#[cfg(test)]
mod orphan_stop_tests {
    use super::*;

    /// 挑一个此刻几乎不可能存在的 pid（4 的倍数、远离真实进程号段）：kill_pid 对它
    /// OpenProcess 失败、kill_descendants 找不到子孙，都是无害 no-op——测试只断言
    /// 「是否走兜底 / DB 是否落 ended」，不依赖真杀到进程。
    const FAKE_PID: i64 = 4_199_996;

    fn temp_db(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("meowo-orphan-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("board.db");
        let _ = std::fs::remove_file(&db);
        db
    }

    fn start_session_with_pid(db: &std::path::Path, pid: Option<i64>) -> i64 {
        let store = meowo_store::Store::open(db).unwrap();
        let now = super::super::now_ms();
        let project = store
            .upsert_project_by_root("/tmp/orphan", "orphan", now)
            .unwrap();
        let (sid, _) = store.start_session(project, "cc-orphan", now).unwrap();
        if let Some(pid) = pid {
            store.set_session_pid(sid, pid, now).unwrap();
        }
        sid
    }

    /// 真机事故复盘：broker 已收掉 PTY 记录但进程活着（kill 静默无效）。兜底必须按 pid
    /// 收尾并把会话落 ended——否则进程在、结束入口却全灭（pty_managed 已翻 false）。
    #[test]
    fn orphan_with_live_pid_is_ended() {
        let db = temp_db("live");
        let sid = start_session_with_pid(&db, Some(FAKE_PID));
        let alive = std::collections::HashSet::from([FAKE_PID]);

        let result = stop_orphan_by_pid(&db, sid, &alive);
        assert!(
            matches!(result, Some(Ok(()))),
            "活 pid 的孤儿会话兜底必须生效"
        );

        let store = meowo_store::Store::open(&db).unwrap();
        let header = store.session_header(sid).unwrap();
        assert_eq!(header.status, "ended");
        assert_eq!(
            header.pid, None,
            "落 ended 必须清 pid（同 end_session 契约）"
        );
        let _ = std::fs::remove_file(&db);
    }

    /// 没有 pid 的会话兜底不适用——回退给 broker 的「PTY 会话未运行」。
    #[test]
    fn session_without_pid_is_not_applicable() {
        let db = temp_db("nopid");
        let sid = start_session_with_pid(&db, None);
        let alive = std::collections::HashSet::from([FAKE_PID]);

        assert_eq!(stop_orphan_by_pid(&db, sid, &alive), None);

        let store = meowo_store::Store::open(&db).unwrap();
        assert_eq!(store.session_header(sid).unwrap().status, "running");
        let _ = std::fs::remove_file(&db);
    }

    /// pid 已不在 agent 进程快照里（进程早死了 / pid 被复用成非 agent）：不动它、不落
    /// ended，交给 reaper / SessionEnd 的正常路径收尾。Windows pid 复用的防误杀全靠
    /// 这道白名单判活。
    #[test]
    fn dead_pid_is_not_applicable() {
        let db = temp_db("dead");
        let sid = start_session_with_pid(&db, Some(FAKE_PID));
        let alive = std::collections::HashSet::new();

        assert_eq!(stop_orphan_by_pid(&db, sid, &alive), None);

        let store = meowo_store::Store::open(&db).unwrap();
        let header = store.session_header(sid).unwrap();
        assert_eq!(header.status, "running");
        assert_eq!(header.pid, Some(FAKE_PID));
        let _ = std::fs::remove_file(&db);
    }

    /// 会话行不存在（比如外库聚合的偏移 id 漏禁了入口）：安静不适用，不报错不爆炸。
    #[test]
    fn unknown_session_is_not_applicable() {
        let db = temp_db("unknown");
        meowo_store::Store::open(&db).unwrap(); // 建库，不写会话
        let alive = std::collections::HashSet::from([FAKE_PID]);
        assert_eq!(stop_orphan_by_pid(&db, 424242, &alive), None);
        let _ = std::fs::remove_file(&db);
    }
}

#[cfg(test)]
mod dismiss_guard_tests {
    /// 桌面与手机的「收卡」都走 dismiss_interactive_question 命令；命令要用持有感知的版本，
    /// 改回无条件的 clear_interactive_question 就又能删掉挂起中的题面（独立审查指出命令层无守护）。
    /// 原在 pty 的单测里扫本文件源码；pty 拆进 meowo-pty 后挪回命令所在的这里。放在文件末尾：find 找的是
    /// 第一处，测试自己的字面量必须排在命令定义之后。
    #[test]
    fn dismiss_command_uses_the_hold_aware_path() {
        let source = include_str!("managed_terminal.rs");
        let start = source
            .find("fn dismiss_interactive_question(")
            .expect("命令还在");
        let body = &source[start..start + source[start..].find("\n}").unwrap()];
        assert!(body.contains("dismiss_settled_interactive_question(session_id)"));
        assert!(!body.contains("clear_interactive_question"));
    }
}

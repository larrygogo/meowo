//! 对话历史应用服务与它的薄 Tauri 适配层。
//!
//! command 只负责调度 blocking 工作。DB 读取、transcript 路径解析、文件增量解析、
//! 分页与 mtime 并发控制都住在这里——crate 根不再持有第二台对话状态机。

use meowo_protocol::ipc::{
    AgentModeDto, ChatHistoryDto as ChatHistory, PendingReviewKind, SubagentProbeDto,
};
use std::path::Path;
use std::sync::{Arc, Mutex};
use tauri::State;

mod history_model;

/// 每个会话的 transcript（mtime, path）：用来发现长度不变的重写，以及 transcript 在不同账号目录之间的搬迁。
#[derive(Default)]
pub(crate) struct ChatMtimes {
    entries: std::collections::HashMap<i64, ChatMtimeEntry>,
    tick: u64,
    /// transcript 采样的节流缓存:(采样时刻, 结果)。见 [`TRANSCRIPT_SAMPLE_MS`]。
    samples: std::collections::HashMap<i64, (i64, TranscriptSample)>,
}

/// 对话窗从同一次 transcript 分析中读取这些状态，避免轮询时分别扫描。
#[derive(Clone, Default)]
struct TranscriptSample {
    errored: bool,
    /// 还在跑的后台子任务数（见 ChatHistoryDto::busy_subagents）。
    busy_subagents: u32,
    /// 还在跑的后台命令数（见 ChatHistoryDto::busy_shells）。
    busy_shells: u32,
    /// agent 自己起的标题(claude 的 ai-title / custom-title)。None = 还没起或该 agent 不从
    /// transcript 取标题,此时顶栏用 DB 标题。
    title: Option<String>,
    last_reply_model: Option<String>,
    turn_model: Option<meowo_agent::transcript::TurnModel>,
    /// 累计 token 去向（见 ChatHistoryDto::token_usage）。
    tokens: Option<meowo_agent::TokenTotals>,
    /// 采样时 DB 里的标题。DB 标题一变(改名)缓存立刻作废:改名会往 transcript 追加
    /// custom-title,不作废的话顶栏要拿着旧 ai-title 再撑最多 5 秒,侧栏却已是新名。
    db_title: Option<String>,
}

#[derive(Clone)]
struct ChatMtimeEntry {
    mtime: std::time::SystemTime,
    version: u64,
    /// 上次解析的 transcript 路径。跨 profile 恢复会把会话文件复制到另一个数据目录，
    /// 路径解析随 mtime 切到新文件——字节偏移是对旧文件的记账，必须察觉切换并全量重读。
    path: std::path::PathBuf,
    /// 计划可能早于已加载的历史窗口，不能靠增量 items 在每次轮询里重新发现。
    plan: Option<String>,
}

impl ChatMtimes {
    const CAP: usize = 32;

    fn get(&self, session_id: i64) -> Option<ChatMtimeEntry> {
        self.entries.get(&session_id).cloned()
    }

    /// 比较后再交换：慢的那次读取不会把更新的观察结果覆盖掉。
    fn put_if_current(
        &mut self,
        session_id: i64,
        seen_version: Option<u64>,
        mtime: std::time::SystemTime,
        path: std::path::PathBuf,
        plan: Option<String>,
    ) {
        if self.entries.get(&session_id).map(|e| e.version) != seen_version {
            return;
        }
        self.put(session_id, mtime, path, plan);
    }

    fn put(
        &mut self,
        session_id: i64,
        mtime: std::time::SystemTime,
        path: std::path::PathBuf,
        plan: Option<String>,
    ) {
        self.tick += 1;
        let version = self.tick;
        self.entries.insert(
            session_id,
            ChatMtimeEntry {
                mtime,
                version,
                path,
                plan,
            },
        );
        if self.entries.len() > Self::CAP {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.version)
                .map(|(id, _)| *id);
            if let Some(id) = oldest {
                self.entries.remove(&id);
            }
        }
    }

    fn sample_cached(
        &self,
        session_id: i64,
        now_ms: i64,
        db_title: Option<&str>,
    ) -> Option<TranscriptSample> {
        self.samples
            .get(&session_id)
            .filter(|(sampled_at, _)| now_ms.saturating_sub(*sampled_at) < TRANSCRIPT_SAMPLE_MS)
            .filter(|(_, value)| value.db_title.as_deref() == db_title)
            .map(|(_, value)| value.clone())
    }

    fn put_sample(&mut self, session_id: i64, now_ms: i64, value: TranscriptSample) {
        self.samples.insert(session_id, (now_ms, value));
        if self.samples.len() > Self::CAP {
            let oldest = self
                .samples
                .iter()
                .min_by_key(|(_, (sampled_at, _))| *sampled_at)
                .map(|(id, _)| *id);
            if let Some(id) = oldest {
                self.samples.remove(&id);
            }
        }
    }
}

/// 远超一屏的量，同时让首次打开时的 IPC 与 DOM 开销有上限。
const FIRST_PAGE_ITEMS: usize = 200;

/// 存活信号,带进 [`load_chat_history`]:进程表快照(TTL 缓存,与看板共享)加该会话的
/// 托管 PTY 活性——hook 未认领 pid / 事件宽限过期时的存活兜底,与看板同口径。
/// owned:采样发生在 spawn_blocking 闭包内,持有权直接随值走,不做生命周期穿针。
struct LiveSignals {
    alive: std::sync::Arc<std::collections::HashSet<i64>>,
    pty_live: bool,
    /// broker 此刻还压着这个会话的普通审批(PtyBroker::pending_approval,排除挂起代答的提问,
    /// 与看板的 pending_approval_session_ids 同一判据)。用于 `pending_review` 的存活校正
    /// (见 session_query::live_view):hook 落库的那一位在权限已放行后仍会
    /// 滞留到 PostToolUse——被放行的工具跑 20 分钟,对话页就错挂 20 分钟「Agent 请求权限」。
    broker_approval: bool,
    /// agent 自建后台会话的索引(claude FleetView),与看板共享同一份 TTL 快照。
    runtimes: std::sync::Arc<super::session_query::SessionRuntimeIndex>,
    /// 托管 PTY 的屏幕检测结论(见 ChatHistoryDto.screen_state / screen_assumed /
    /// screen_blocked_kind),纯内存查表。是否采信(只认确凿的)由 session_query::live_view 统一裁。
    screen_sight: Option<crate::pty::ScreenSight>,
}

/// transcript 采样(错误徽标 + agent 起的标题)的重采样间隔:分析走共享 mtime 缓存,但 agent
/// 流式输出期间文件每轮都在变,每轮全采样等于对同一批新增字节做两遍解析(分析器 + 聊天增量
/// 各一遍),且解析在与侧栏共享的缓存锁内。错误徽标与 claude 首次起标题都容忍 ~5s 延迟,
/// 换掉数倍的重复解析;改名不吃这个延迟(见 TranscriptSample::db_title)。
const TRANSCRIPT_SAMPLE_MS: i64 = 5_000;

/// get_chat_history 的读取请求：尾部增量记账（offset）、整段读取（full，仅接续段历史等
/// 静态内容用）、向上翻页的上界（before = 当前已加载窗口首行的字节偏移）。
#[derive(Default, Clone, Copy)]
struct ChatRead {
    offset: u64,
    full: bool,
    before: Option<u64>,
}

/// 停用标记只在会话没有活着的进程时成立：「用官方 CLI 打开」后原生 PTY（或外部终端里的 CLI）在跑，
/// 它就是普通原生会话，再下发停用标记会让对话页一直显示「已停用」、+ 菜单置灰（做空 R4）。
/// `resumable` = 库里有停用记录时是否绑定过原生 id；None = 不是停用会话。
fn retired_marker(
    resumable: Option<bool>,
    running: bool,
) -> Option<meowo_protocol::ipc::RetiredManagedDto> {
    resumable
        .filter(|_| !running)
        .map(|resumable| meowo_protocol::ipc::RetiredManagedDto { resumable })
}

fn load_chat_history(
    db_path: &Path,
    chat_mtimes: &Mutex<ChatMtimes>,
    tx_cache: &Mutex<meowo_agent::TranscriptCache>,
    live: LiveSignals,
    session_id: i64,
    read: ChatRead,
) -> Result<ChatHistory, String> {
    let ChatRead {
        offset,
        full,
        before,
    } = read;
    let prev = chat_mtimes
        .lock()
        .ok()
        .and_then(|seen| seen.get(session_id));
    let prev_mtime = prev.as_ref().map(|entry| entry.mtime);
    let prev_version = prev.as_ref().map(|entry| entry.version);
    let store = super::open_store(db_path)?;
    let header = store
        .session_header(session_id)
        .map_err(|e| e.to_string())?;
    let context = store
        .session_context(&header.cc_session_id)
        .map_err(|e| e.to_string())?;
    // 提前算 background：history.background 与 endable 都吃它（后台会话的进程杀了会被
    // supervisor 拉回，结束入口不对它开放，与看板 session_endable 同口径）。
    let background = !live.pty_live
        && super::session_query::is_background(
            &live.runtimes,
            &header.provider,
            &header.cc_session_id,
        );
    // 在线判定与「待批准」的存活校正：与看板、角标、通知循环同一个 live_view。
    let view = super::session_query::live_view(
        super::session_query::SessionFacts {
            provider: &header.provider,
            status: &header.status,
            pid: header.pid,
            last_event_at: header.last_event_at,
            pending_review: header.pending_review.as_deref(),
        },
        super::session_query::LiveFacts {
            alive: &live.alive,
            pty_live: live.pty_live,
            broker_holds_approval: live.broker_approval,
            screen: live.screen_sight,
        },
        super::now_ms(),
    );
    let selections = crate::session_settings::stored_selections(&store, session_id);
    let mut history = ChatHistory {
        retired_managed: None,
        session_id,
        cc_session_id: header.cc_session_id.clone(),
        title: header
            .title
            .clone()
            .unwrap_or_else(|| "(未命名会话)".to_string()),
        status: header.status.clone(),
        provider: header.provider.clone(),
        cwd: header.cwd.clone(),
        supported: false,
        items: Vec::new(),
        plan: None,
        offset,
        reset: false,
        undone: false,
        pending_review: view.pending_review.and_then(PendingReviewKind::from_stored),
        model: context.model,
        effort: context.effort,
        agent_modes: Vec::new(),
        context_pct: context.used_pct,
        context_window: context.window_size,
        token_usage: None,
        profile: header.profile.clone(),
        current_activity: header.current_activity.clone(),
        // 与看板 tab_class 的地基同源（live_view）：DB 的 running 在进程死后、
        // reaper 收尾前是滞留值，直接展示会出现「假运行中」。
        connected: view.connected,
        screen_state: live.screen_sight.map(|sight| sight.state.to_string()),
        screen_assumed: live.screen_sight.is_some_and(|sight| sight.fallback),
        screen_blocked_kind: live
            .screen_sight
            .and_then(|sight| sight.blocked_kind)
            .map(str::to_string),
        // 待办由 hook 落库（快照式待办工具），与 transcript 解析无关，故所有 provider 都取。
        todos: store
            .task_id_of_session_pub(session_id)
            .and_then(|task_id| store.list_todos(task_id))
            .map(|todos| {
                todos
                    .into_iter()
                    .map(|todo| meowo_protocol::ipc::TodoDto {
                        content: todo.content,
                        status: todo.status.as_str().to_string(),
                        stale: todo.stale,
                    })
                    .collect()
            })
            .unwrap_or_default(),
        has_more: false,
        earliest: 0,
        errored: false,
        busy_subagents: 0,
        busy_shells: 0,
        pty_managed: live.pty_live,
        // 结束入口放宽到「进程仍存活」：broker 已收掉 PTY 记录但进程成孤儿（ConPTY kill
        // 静默无效的实拍事故）时，pty_managed 已翻 false，没有它用户将无任何结束入口。
        endable: super::session_query::session_endable(
            header.pid,
            &live.alive,
            live.pty_live,
            background,
        ),
        // 托管 PTY 在跑的会话绝不算后台：resume 后 claude 的新旧运行时索引会短暂并存
        // （旧 bg worker 还在刷新时间戳），此时误判为后台会让前端吞掉终端按键并把用户
        // 强制切回对话页。本 GUI 自己 spawn 的 PTY 是最强的「交互态」证据。
        background,
        external: super::session_query::is_external_session(
            view.pid_alive,
            live.pty_live,
            crate::acp::is_active(session_id),
            store.launched_by_meowo(session_id).unwrap_or(false),
        ),
        acp: crate::acp::is_active(session_id),
        acp_fixed_modes: if crate::acp::is_active(session_id) {
            Some(crate::acp::fixed_modes(&header.provider)).filter(|modes| !modes.is_empty())
        } else {
            None
        },
        acp_failure: crate::acp::failure::current(session_id),
        acp_commands: crate::acp::commands(session_id),
        acp_options: crate::acp::chat_options(session_id, &selections),
        acp_fork: crate::acp::can_fork(session_id),
        chat_mid_turn_input: crate::acp::adapter::capabilities(&header.provider)
            .is_some_and(|c| c.mid_turn_input),
        chat_undo: crate::acp::adapter::capabilities(&header.provider)
            .is_some_and(|c| c.undo_turn),
        chat_continue: crate::acp::adapter::capabilities(&header.provider)
            .is_some_and(|c| c.continue_turn),
        chat_takeover: crate::acp::adapter::capabilities(&header.provider)
            .is_some_and(|c| c.takeover),
        cleared_context: selections.contains_key(crate::terminal::CHAT_CLEARED_MARKER),
        chat_session: selections.get(crate::terminal::CHAT_SESSION_MARKER).is_some_and(|ui| ui == "chat"),
        journal: false,
        archived: header.archived,
        cwd_missing: false,
        origin_root: None,
        origin_continue: false,
        last_user_text: header.last_user_text.clone(),
        last_ai_text: header.last_ai_text.clone(),
        predecessor_id: header.predecessor_id,
        superseded_by: header.superseded_by,
    };
    // 已停用的「Meowo 托管」会话（PR #172 删除托管路线）：照常走原生记录读取——绑定过原生 id 的，
    // cc_session_id 就是 CLI 自己的会话 id，对话页能看到 CLI 落盘的记录；前端据此换门卡文案。
    let running = view.alive;
    // 目录已删除：只读回看（见 ChatHistoryDto::cwd_missing）。连着的会话不算，与侧栏同口径。
    if !history.connected && !running {
        if let Some(cwd) = header.cwd.as_deref().filter(|c| super::session_query::cwd_is_missing(Some(c))) {
            history.cwd_missing = true;
            let recorded = store.session_origin_root(session_id).ok().flatten();
            history.origin_root = crate::wtnew::origin::origin_for_missing(recorded.as_deref(), cwd);
            history.origin_continue =
                history.origin_root.is_some() && crate::terminal::can_resume_elsewhere(&header.provider);
        }
    }
    history.retired_managed = retired_marker(
        store
            .retired_managed(session_id)
            .map_err(|error| error.to_string())?
            .map(|retired| retired.native_session_id.is_some()),
        running,
    );
    // errored 与标题都和侧栏/贴纸走同一入口(session_query::analyze_transcript,同口径由代码保证)。
    // 5s 节流:agent 流式输出期间 transcript 每轮都在变,每轮全采样会对同一批新增字节
    // 做两遍解析(分析器 + 下面的聊天增量各一遍)且解析持共享缓存锁;错误徽标容忍 ~5s 延迟。
    {
        let now_ms = super::now_ms();
        let cached = chat_mtimes
            .lock()
            .ok()
            .and_then(|seen| seen.sample_cached(session_id, now_ms, header.title.as_deref()));
        let sample = match cached {
            Some(value) => value,
            None => {
                let info = super::session_query::analyze_transcript(
                    tx_cache,
                    &history.provider,
                    history.cwd.as_deref(),
                    &header.cc_session_id,
                );
                let value = TranscriptSample {
                    errored: info.as_ref().is_some_and(|info| info.error.is_some()),
                    busy_subagents: info.as_ref().map_or(0, |info| info.busy_subagents),
                    busy_shells: info.as_ref().map_or(0, |info| info.busy_shells),
                    tokens: info.as_ref().and_then(|info| info.tokens),
                    last_reply_model: info.as_ref().and_then(|info| info.last_reply_model.clone()),
                    turn_model: info.as_ref().and_then(|info| info.turn_model.clone()),
                    title: info
                        .and_then(|info| info.title)
                        .filter(|_| super::agent_resolves_transcript_title(&history.provider)),
                    db_title: header.title.clone(),
                };
                if let Ok(mut seen) = chat_mtimes.lock() {
                    seen.put_sample(session_id, now_ms, value.clone());
                }
                value
            }
        };
        history.errored = sample.errored;
        history.busy_subagents = sample.busy_subagents;
        history.busy_shells = sample.busy_shells;
        history_model::restore(&store, &mut history, sample.last_reply_model, sample.turn_model);
        history.token_usage = sample.tokens.map(|t| meowo_protocol::ipc::TokenUsageDto {
            input: t.input,
            cache_read: t.cache_read,
            cache_write: t.cache_write,
            output: t.output,
            last_prompt: t.last_prompt,
            last_call_ms: t.last_call_ms,
            cache_ttl_secs: t.cache_ttl_secs,
        });
        // 侧栏/看板列表显示的是 transcript 里 claude 起的标题(live_item 覆盖 task_title),
        // DB 要等这一回合的 Stop hook 才同步。顶栏只读 DB 时首回合内两边对不上
        // (2026-11-04 手机实拍:顶栏是首条 prompt,侧栏已是 ai-title)。
        if let Some(title) = sample.title {
            history.title = title;
        }
    }
    // 日志更新不改变 transcript 的 mtime，必须在缓存之外取当前宿主的后台任务数。
    crate::acp::adapter::background_counts(session_id).merge(&mut history.busy_shells, &mut history.busy_subagents);
    // CLI 会话（终端会话）的界面只有终端画面，轮询只要上面这些状态，不再读对话记录画对话页（2026-12-04 用户决定
    // 取消「终端会话套对话页」）。标题、出错徽标、后台子任务数上面已经取过（侧栏和看板要用）。整份读取（full）
    // 照旧：对话会话的接续链要把前面那段 CLI 会话的内容接在前面显示。只给终端画面的条件见 cli_terminal_only，
    // 其余 CLI 会话（目录已删、外部终端在跑、后台、已被接替、已停用托管）照旧读记录做只读回看。
    if !history.chat_session && !history.acp && !full && cli_terminal_only(&history) {
        return Ok(history);
    }
    let spec = meowo_agent::by_id(&history.provider)
        .and_then(|agent| agent.telemetry())
        .and_then(|telemetry| telemetry.transcript());
    let Some(spec) = spec.filter(|spec| spec.supports_chat()) else {
        return Ok(history);
    };
    history.supported = true;
    let locate = || session_transcript_path(spec, &header);
    // 对话会话、适配器写日志的：内容以日志为准（旧会话第一次打开时从会话文件导入一次）。
    if history.chat_session && writes_journal(&history.provider) {
        // 已有日志的不再定位会话文件（OpenCode、Antigravity 的定位就是一次数据库导出）。
        let path = (!crate::journal::imported(session_id)).then(locate).flatten();
        ensure_journal(session_id, spec, path.as_deref());
        if let Ok(cursor) = crate::journal::cursor(session_id) {
            history.journal = true;
            // offset 借来记日志游标：游标没动就不重发；动了整份重发（reset）——旧时间线的合并只会追加，
            // 更新过的条目只能整份换。长会话分页（6.14）：首读只给尾部一页，「加载更早」的 before 是
            // 日志 ord 的编码（见 encode_ord）；整份重发从已经翻到的下沿给起，翻出来的旧内容不被弹回去。
            let cursor_u = u64::try_from(cursor).unwrap_or(0);
            if let Some(before) = before {
                let batch = crate::journal::page(session_id, Some(decode_ord(before)))?;
                history.items = crate::journal::to_chat_items(&batch.items);
                window_edge(session_id, &batch, &mut history);
                history.offset = cursor_u;
            } else if cursor_u != offset {
                let floor = (offset > 0).then(|| journal_floor(session_id)).flatten();
                let batch = match floor {
                    Some(floor) => crate::journal::from_ord(session_id, floor)?,
                    None => crate::journal::page(session_id, None)?,
                };
                history.items = crate::journal::to_chat_items(&batch.items);
                window_edge(session_id, &batch, &mut history);
                history.reset = offset > 0;
                history.offset = u64::try_from(batch.cursor).unwrap_or(0);
            } else {
                history.offset = cursor_u;
            }
            // 底栏的模式值：用户选的优先，否则 CLI 报回的（适配器接口），不读会话文件。
            history.agent_modes = session_modes(session_id, &history.provider);
            return Ok(history);
        }
    }
    let Some(path) = locate() else {
        history.reset = offset > 0;
        return Ok(history);
    };
    // 「加载更早」向上翻页：before = 当前已加载窗口的首行字节（首读/上一屏响应里的
    // earliest）。只解析 [0, before) 这一段并取其尾部一屏，长会话反复上翻不再是
    // 整文件重读 × 页数。尾部增量的记账（offset/mtime）不在这条路径上动，轮询不受影响。
    // 导出缓存换代（antigravity /rewind 后整份重导到新文件）或跨账号恢复后，旧页的字节上界同样失效；不能先按before读取再检查路径。
    let path_changed = prev.as_ref().is_some_and(|entry| entry.path != path);
    if let Some(end) = before.filter(|_| !path_changed) {
        if let Some(mut window) = meowo_agent::read_chat_window(spec, &path, end, FIRST_PAGE_ITEMS) {
            crate::mcp_receipts::upgrade_chat_items(session_id, &mut window.items);
            history.items = window.items;
            history.has_more = window.has_more;
            history.earliest = window.start;
        }
        return Ok(history);
    }
    // 路径切换(跨 profile 恢复后解析到另一个数据目录里的延续文件):前端的字节偏移
    // 是对旧文件的记账,对新文件无意义——从头重读并向前端标记 reset,清空重灌。
    let (base_offset, base_mtime) = if path_changed {
        (0, None)
    } else {
        (offset, prev_mtime)
    };
    let mut delta = meowo_agent::read_chat_delta_paged(
        spec,
        &path,
        base_offset,
        base_mtime,
        if full { 0 } else { FIRST_PAGE_ITEMS },
    );
    if path_changed && (offset > 0 || before.is_some()) {
        delta.reset = true;
    }
    // 只有从头重读能判定「计划已不存在」；普通增量没带计划只表示没有新计划。
    let plan = if base_offset == 0 || delta.reset {
        delta.plan.clone()
    } else {
        delta
            .plan
            .clone()
            .or_else(|| prev.as_ref().and_then(|entry| entry.plan.clone()))
    };
    if let (Ok(mut seen), Some(mtime)) = (chat_mtimes.lock(), delta.mtime) {
        seen.put_if_current(session_id, prev_version, mtime, path.clone(), plan.clone());
    }
    history.offset = delta.offset;
    history.reset = delta.reset;
    history.undone = delta.undone;
    history.plan = plan;
    history.agent_modes = delta
        .agent_modes
        .into_iter()
        .map(|mode| AgentModeDto {
            dimension: mode.dimension,
            value: mode.value,
        })
        .collect();
    let mut items = delta.items;
    crate::mcp_receipts::upgrade_chat_items(session_id, &mut items);
    // hasMore/earliest 只在整读（首读或 reset 重读）里有意义：首屏被裁成尾部一屏时，
    // start 指向保留窗口的首行字节（>0 = 前面还有更早历史），它就是向上翻页的上界。
    // 增量响应里这两字段前端不采信（earliest 恒置 0 防误用）。
    let full_read = offset == 0 || delta.reset;
    history.has_more = full_read && delta.start > 0;
    history.earliest = if full_read { delta.start } else { 0 };
    history.items = items;
    Ok(history)
}

/// 日志 ord 借 `earliest`/`before`（u64，0 表示没有更早的）传给界面：加 2^40 变成正数。ord 从 1 往上记，
/// 导入时排到前面的会是 0 或负数，但远小于 2^40。
const ORD_BIAS: i64 = 1 << 40;

fn encode_ord(ord: i64) -> u64 {
    u64::try_from(ord.saturating_add(ORD_BIAS)).unwrap_or(1).max(1)
}

fn decode_ord(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX).saturating_sub(ORD_BIAS)
}

/// 各会话手机页已经翻到的窗口下沿（日志 ord）。几台手机开同一会话时取最低的那个：整份重发多给几条无妨。
fn journal_floors() -> &'static Mutex<std::collections::HashMap<i64, i64>> {
    static FLOORS: std::sync::OnceLock<Mutex<std::collections::HashMap<i64, i64>>> = std::sync::OnceLock::new();
    FLOORS.get_or_init(Default::default)
}

fn journal_floor(session_id: i64) -> Option<i64> {
    journal_floors().lock().ok()?.get(&session_id).copied()
}

/// 记下这一页的下沿，并把「还有没有更早的」和下沿编码写进返回值。首读（reset 的尾部页）重置下沿，
/// 往上翻的页只会把下沿往前推。
fn window_edge(session_id: i64, batch: &meowo_protocol::journal::JournalBatch, history: &mut ChatHistory) {
    history.has_more = batch.has_more;
    let first = batch.items.first().map(|item| item.ord);
    history.earliest = match (batch.has_more, first) {
        (true, Some(ord)) => encode_ord(ord),
        _ => 0,
    };
    if let Ok(mut floors) = journal_floors().lock() {
        match first {
            Some(ord) if batch.reset => {
                floors.insert(session_id, ord);
            }
            Some(ord) => {
                let slot = floors.entry(session_id).or_insert(ord);
                *slot = (*slot).min(ord);
            }
            None => {}
        }
    }
}

/// 这个 CLI 会话能不能只给终端画面（前端 `cliTerminalOnly` 是它的镜像，改一端要同步）：Meowo 正托管着它的终端，
/// 或者它已经停了、能在原目录恢复。目录已删、外部终端在跑、Agent 派出的后台会话、已被接替、已停用托管这几种，
/// 终端画面要么开不起来、要么恢复必然失败，照旧给只读回看和原来的出口（redteam-1：一律给终端时这几类都成了死路，
/// 目录已删的老会话历史在哪都看不到）。
/// 前端还多一条：窗口见过它被托管时，刚退出那几秒不算外部在跑（后端没有窗口记忆，那几秒会多读一次记录，无害）。
pub(crate) fn cli_terminal_only(history: &ChatHistory) -> bool {
    // 外部终端在跑：进程连着、库里还没记结束（刚退出的会话宽限期内 connected 仍为真，状态已是 ended）。
    let externally_running = history.connected && history.status != "ended";
    history.pty_managed
        || (!externally_running
            && !history.cwd_missing
            && !history.background
            && history.superseded_by.is_none()
            && history.retired_managed.is_none())
}

/// 对话日志会话的底栏模式值（合并规则见 `adapter::current_modes`）。
fn session_modes(session_id: i64, provider: &str) -> Vec<AgentModeDto> {
    let options = meowo_agent::registry::by_id(provider).map(|a| a.launch_options()).unwrap_or(&[]);
    let selections = crate::session_settings::stored_selections_of(session_id);
    crate::acp::adapter::current_modes(session_id, options, &selections)
        .into_iter()
        .map(|(dimension, value)| AgentModeDto { dimension, value })
        .collect()
}

/// 这家的对话适配器写不写对话日志（按协议的能力声明，不按名字）。
pub(crate) fn writes_journal(provider: &str) -> bool {
    crate::acp::adapter::writes_journal(provider)
}

/// 搜索和交接与对话页读同一份历史。终端会话切换过通道后，旧日志可能已经过时。
pub(crate) fn uses_journal_history(provider: &str, session_id: i64) -> bool {
    writes_journal(provider)
        && crate::journal::imported(session_id)
        && crate::session_settings::stored_selections_of(session_id)
            .get(crate::terminal::CHAT_SESSION_MARKER)
            .is_some_and(|ui| ui == "chat")
}

/// 还没有日志的对话会话：从 CLI 会话文件整份导入一次。没有会话文件（新会话）就不导，
/// 适配器写第一条时日志自然就有了。
pub(crate) fn ensure_journal(session_id: i64, spec: &dyn meowo_agent::TranscriptSpec, path: Option<&Path>) {
    if crate::journal::imported(session_id) {
        return;
    }
    let Some(path) = path else { return };
    let delta = meowo_agent::read_chat_delta_paged(spec, path, 0, None, 0);
    let rows = crate::journal::from_chat_items(&delta.items, super::now_ms());
    if let Err(e) = crate::journal::import_once(session_id, &path.to_string_lossy(), rows) {
        eprintln!("[journal] 导入会话 {session_id} 失败：{e}");
    }
}

/// 适配器发第一条之前调：按会话记录找到 CLI 会话文件，没导入过就先导入，免得新回合先占了日志、
/// 旧内容再也导不进来。
pub(crate) fn ensure_journal_for(session_id: i64) {
    if crate::journal::imported(session_id) {
        return;
    }
    let Ok(store) = super::open_store(&super::db_path()) else { return };
    let Ok(header) = store.session_header(session_id) else { return };
    let spec = meowo_agent::by_id(&header.provider)
        .and_then(|agent| agent.telemetry())
        .and_then(|telemetry| telemetry.transcript());
    let Some(spec) = spec.filter(|spec| spec.supports_chat()) else { return };
    let path = session_transcript_path(spec, &header);
    ensure_journal(session_id, spec, path.as_deref());
}

/// 跨账号恢复后同一原生 id 可以有多份记录。主链、导入、展开和探测要认同一份，不能按最近写入
/// 到另一个账号找委派。纯环境变量账号共享记录，沿用插件自己的定位。
fn session_transcript_path(
    spec: &dyn meowo_agent::TranscriptSpec,
    header: &meowo_store::store::SessionHeader,
) -> Option<std::path::PathBuf> {
    let agent = meowo_agent::by_id(&header.provider)?;
    let cwd = header.cwd.as_deref();
    if spec.subagents().is_none() || agent.profile().is_none() {
        return spec.resolve_transcript_path(None, cwd, &header.cc_session_id);
    }
    let profile = header.profile.as_deref();
    if profile.is_some_and(|id| crate::profile::slug(id) != id) {
        return None;
    }
    let inst = crate::account::installation_for_profile(agent.id(), profile)?;
    spec.resolve_transcript_for_installation(&inst, cwd, &header.cc_session_id)
}

/// 对话日志里「已中断」的后台子任务，去 CLI 会话文件里找它后来到达的完成通知，找到就把结局补回日志
/// （来由见 [`crate::journal::stranded_delegations`]）。对话页首开时在后台跑一次，改动照常推给界面。
///
/// 只读含这些调用 id 的行再交给插件解析，不整份解析；会话文件没变长就不重读（没找到结局的条目每次首开都还在）。
/// 认结局只看插件给出的子任务结局：`running == 0` 才是结局，派出时的回执是 `running == 1`。
pub(crate) fn reconcile_delegations(app: &tauri::AppHandle, session_id: i64) {
    use std::collections::{HashMap, HashSet};
    use std::sync::{Mutex, OnceLock};
    static SCANNED: OnceLock<Mutex<HashMap<i64, (std::path::PathBuf, u64)>>> = OnceLock::new();

    let (pending, has_running) = crate::journal::pending_delegations(session_id);
    let calls: HashSet<String> = pending.into_iter().collect();
    if calls.is_empty() {
        return;
    }
    let Ok(store) = super::open_store(&super::db_path()) else { return };
    let Ok(header) = store.session_header(session_id) else { return };
    let Some(spec) = meowo_agent::by_id(&header.provider)
        .and_then(|agent| agent.telemetry())
        .and_then(|telemetry| telemetry.transcript())
    else {
        return;
    };
    let Some(path) = session_transcript_path(spec, &header) else { return };
    let len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let scanned = SCANNED.get_or_init(Default::default);
    // 只有全是历史已中断委派时才按文件长度跳过重读；仍有运行中的后台委派时需实时检查侧车终态。
    if !has_running && scanned.lock().ok().is_some_and(|m| {
        m.get(&session_id).is_some_and(|(file, size)| *file == path && *size == len)
    }) {
        return;
    }
    let Ok(text) = std::fs::read(&path) else { return };
    let text = String::from_utf8_lossy(&text);
    let mut ends = delegation_ends(spec, &text, &calls);
    // 主会话里没有汇报通知的委派（例如未调用 send_message 直接结束的子代理），向侧车探测终态兜底。
    for call_id in &calls {
        if ends.contains_key(call_id) {
            continue;
        }
        if let Some(probe) = meowo_agent::transcript::probe_subagent_state(spec, &path, call_id) {
            let state = match probe.status.as_str() {
                "completed" => Some(meowo_protocol::journal::JournalToolState::Completed),
                "failed" => Some(meowo_protocol::journal::JournalToolState::Failed),
                _ => None,
            };
            if let Some(state) = state {
                ends.insert(call_id.clone(), crate::journal::DelegationEnd { state, text: String::new() });
            }
        }
    }
    if let Ok(mut m) = scanned.lock() {
        m.insert(session_id, (path, len));
    }
    if !ends.is_empty() {
        crate::journal::settle_delegations(app, session_id, &ends);
    }
}

/// 会话文件里这些委派的最后一个结局。
///
/// 被打断的子任务常被主 agent 用 SendMessage 续上（2026-12-09 实拍 4 个全是）：「被打断」的通知只带子代理 id，
/// 续跑段的结局通知挂在 SendMessage 那次调用下。所以先从派出回执里认出每个委派的子代理 id（插件给的
/// `task_id`），再把按调用 id 或子代理 id 挂上的结局都归给原委派，按出现顺序取最后一个。终端会话的界面
/// 按同一个 `task_id` 归属（见 claude 插件 task_notification_result）。
fn delegation_ends(
    spec: &dyn meowo_agent::transcript::TranscriptSpec,
    text: &str,
    calls: &std::collections::HashSet<String>,
) -> std::collections::HashMap<String, crate::journal::DelegationEnd> {
    use meowo_agent::transcript::TranscriptEvent;
    use meowo_protocol::journal::JournalToolState;
    let results = |keys: &dyn Fn(&str) -> bool| -> Vec<(String, String, meowo_protocol::ipc::SubagentOutcome)> {
        text.lines()
            .filter(|line| keys(line))
            .flat_map(|line| spec.parse_transcript_line(line))
            .filter_map(|event| match event {
                TranscriptEvent::ToolResult { tool_call_id: Some(call), text, subagent: Some(outcome), .. } => Some((call, text, outcome)),
                _ => None,
            })
            .collect()
    };
    // 子代理 id → 原委派的调用 id。
    let mut owner: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for (call, _, outcome) in results(&|line| calls.iter().any(|c| line.contains(c.as_str()))) {
        if let Some(task) = outcome.task_id.filter(|_| calls.contains(&call)) {
            owner.insert(task, call);
        }
    }
    let mut ends = std::collections::HashMap::new();
    let mentioned = |line: &str| calls.iter().chain(owner.keys()).any(|k| line.contains(k.as_str()));
    for (call, text, outcome) in results(&mentioned) {
        if outcome.running > 0 {
            continue;
        }
        let delegation = if calls.contains(&call) {
            call
        } else if let Some(c) = outcome.task_id.as_ref().and_then(|t| owner.get(t)) {
            c.clone()
        } else {
            continue;
        };
        let state = if outcome.failed > 0 {
            JournalToolState::Failed
        } else if outcome.interrupted {
            JournalToolState::Interrupted
        } else {
            JournalToolState::Completed
        };
        ends.insert(delegation, crate::journal::DelegationEnd { state, text });
    }
    // 最后仍是「被打断」的不用改：日志里本来就是已中断。
    ends.retain(|_, end| end.state != JournalToolState::Interrupted);
    ends
}

/// 不走 [`load_chat_history`] 的增量路径：侧车流是已经写完的独立文件，整读一次即可，
/// 也不该让历史轮询顺带承担它的成本。
fn load_subagent_transcript(
    db_path: &Path,
    session_id: i64,
    tool_use_id: &str,
) -> Result<Vec<meowo_protocol::ipc::SubagentRun>, String> {
    let store = super::open_store(db_path)?;
    let header = store
        .session_header(session_id)
        .map_err(|e| e.to_string())?;
    let spec = meowo_agent::by_id(&header.provider)
        .and_then(|agent| agent.telemetry())
        .and_then(|telemetry| telemetry.transcript())
        .ok_or("该 Agent 不提供结构化会话记录")?;
    let path = session_transcript_path(spec, &header);
    // 有独立账号目录时不能退回全局查找。只共享一个会话库的插件仍可仅凭子线程 id 定位。
    if path.is_none() && meowo_agent::by_id(&header.provider).and_then(|a| a.profile()).is_some() {
        return Err("找不到会话记录文件".into());
    }
    let locator = probe_locators(session_id, &[tool_use_id.to_owned()]).remove(tool_use_id).unwrap_or_default();
    // 子任务是独立的子会话（日志里记着子会话 id）：直接按 id 读，不回主会话文件里认委派。
    let runs = if !locator.threads.is_empty() {
        meowo_agent::transcript::read_subagent_delegation(spec, path.as_deref(), &locator.threads, locator.call_id.as_deref())
    } else {
        let path = path.ok_or("找不到会话记录文件")?;
        // 日志条目 id 和会话文件里的调用 id 不同时，定位里记着原始 id（不认的话对话会话里展开子任务
        // 一律「找不到该子任务的记录」，2026-12-04 实拍）；终端会话的卡片 id 本来就是原始 id。
        let call_id = locator.call_id.as_deref().unwrap_or(tool_use_id);
        meowo_agent::transcript::read_subagent_chat(spec, &path, call_id)
    };
    if runs.is_empty() {
        return Err("找不到该子任务的记录".into());
    }
    Ok(runs)
}

/// 委派的子会话 id 可能比调用晚到。只读上次游标之后的改动，避免反复读整段日志或永久缓存空定位。
fn probe_locators(
    session_id: i64,
    ids: &[String],
) -> std::collections::HashMap<String, meowo_protocol::journal::SubagentLocator> {
    if !crate::journal::imported(session_id) {
        return Default::default();
    }
    probe_locators_with(session_id, ids, |cursor| crate::journal::since(session_id, cursor))
}

fn probe_locators_with(
    session_id: i64,
    ids: &[String],
    load: impl FnOnce(i64) -> Result<meowo_protocol::journal::JournalBatch, String>,
) -> std::collections::HashMap<String, meowo_protocol::journal::SubagentLocator> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    type Cache = HashMap<i64, (i64, HashMap<String, meowo_protocol::journal::SubagentLocator>)>;
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let from = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&session_id).map_or(0, |c| c.0);
    // 读日志时不持定位锁。较慢的旧批次返回时不能覆盖更晚的结果。
    let Ok(batch) = load(from) else { return HashMap::new() };
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    let (cursor, locators) = guard.entry(session_id).or_default();
    if batch.cursor > *cursor {
        for item in batch.items {
            if let meowo_protocol::journal::JournalBody::ToolCall { subagent: Some(locator), .. } = item.body {
                locators.insert(item.id, locator);
            } else {
                locators.remove(&item.id);
            }
        }
        *cursor = batch.cursor;
    }
    ids.iter().filter_map(|id| Some((id.clone(), locators.get(id)?.clone()))).collect()
}

/// 实测若干条**未结**委派此刻的状态（用户展开进度面板时按需调用）。
///
/// 折叠状态下的进度只能来自主链回执，而并行委派的回执要等同一步里的工具全部跑完才
/// 一起写盘——整批跑完之前，先收工的子任务在主链上毫无痕迹，面板只能一律显示「在跑」
/// （实拍：4 个 explore 里 1 个已完成，面板仍是 0/4，四行耗时全按委派时刻起算）。
/// 侧车流自己带着终结标记，这里逐条读它的尾部补齐。
///
/// 与 [`load_subagent_transcript`] 同样**不进**历史轮询热路径：只在面板展开
/// 且确有在跑的委派时调用，读的也只是各侧车的尾部窗口。
///
/// 定位不到侧车、或该 provider 不留状态信号时，这条 id 直接缺席返回值——调用方维持
/// 原判即可，「读不到」不等于「已结束」。整个会话读不出来也返回空表而不是错误：这条
/// 路径每秒都会走一次，不该在界面上刷错误。
fn probe_subagents(
    db_path: &Path,
    session_id: i64,
    tool_use_ids: &[String],
) -> Result<std::collections::HashMap<String, SubagentProbeDto>, String> {
    let mut probes = std::collections::HashMap::new();
    if tool_use_ids.is_empty() {
        return Ok(probes);
    }
    let store = super::open_store(db_path)?;
    let header = store
        .session_header(session_id)
        .map_err(|e| e.to_string())?;
    let Some(spec) = meowo_agent::by_id(&header.provider)
        .and_then(|agent| agent.telemetry())
        .and_then(|telemetry| telemetry.transcript())
    else {
        return Ok(probes);
    };
    let path = session_transcript_path(spec, &header);
    if path.is_none() && meowo_agent::by_id(&header.provider).and_then(|a| a.profile()).is_some() {
        return Ok(probes);
    }
    let locators = probe_locators(session_id, tool_use_ids);
    for tool_use_id in tool_use_ids {
        // 定位同展开子任务（load_subagent_transcript）：记着子会话 id 的按 id 读，其余按调用 id 在主会话文件里认。
        let locator = locators.get(tool_use_id);
        let probe = match locator.filter(|l| !l.threads.is_empty()) {
            Some(l) => meowo_agent::transcript::probe_subagent_delegation(spec, path.as_deref(), &l.threads, l.call_id.as_deref()),
            None => {
                let call_id = locator.and_then(|l| l.call_id.as_deref()).unwrap_or(tool_use_id);
                path.as_deref().and_then(|p| meowo_agent::transcript::probe_subagent_state(spec, p, call_id))
            }
        };
        if let Some(probe) = probe {
            probes.insert(tool_use_id.clone(), probe);
        }
    }
    // 侧车实测发现已有后台子任务进入终态：异步回写日志（补齐状态与汇报正文），不阻塞本次探测返回。
    if probes.values().any(|p| matches!(p.status.as_str(), "completed" | "failed"))
        && crate::journal::imported(session_id)
    {
        if let Some(app) = crate::journal::app_handle() {
            tauri::async_runtime::spawn_blocking(move || reconcile_delegations(&app, session_id));
        }
    }
    Ok(probes)
}

/// 重读该会话当前的模型并落库。
///
/// 模型平时由 Stop hook 写入，但 `/model` 切换本身不产生 Stop——不发下一条消息就永远不刷新，
/// 对话页和贴纸都还挂着旧模型。GUI 驱动的切换完成后调一次即可：一次有界读，不进热路径。
fn refresh_model(db_path: &Path, session_id: i64) -> Result<Option<String>, String> {
    let store = super::open_store(db_path)?;
    let header = store
        .session_header(session_id)
        .map_err(|e| e.to_string())?;
    let out = meowo_agent::by_id(&header.provider)
        .and_then(|agent| agent.telemetry())
        .map(|telemetry| {
            telemetry.stop_outputs(&meowo_agent::caps::HookContext {
                session_id: &header.cc_session_id,
                transcript_path: None,
                last_assistant_message: None,
            })
        })
        .unwrap_or_default();
    if let Some(model) = out.model.as_deref() {
        store
            .set_session_context(
                &header.cc_session_id,
                None,
                None,
                Some(model),
                super::now_ms(),
            )
            .map_err(|e| e.to_string())?;
    }
    // 切思考程度同样不产生 Stop（kimi 的 /effort）：一并刷新，对话页的档位才跟得上。
    if let Some(effort) = out.effort.as_deref() {
        store
            .set_session_effort(&header.cc_session_id, Some(effort))
            .map_err(|e| e.to_string())?;
    }
    Ok(out.model)
}

#[tauri::command]
pub(crate) async fn refresh_session_model(
    state: State<'_, super::AppState>,
    session_id: i64,
) -> Result<Option<String>, String> {
    let db_path = state.db_path.clone();
    tauri::async_runtime::spawn_blocking(move || refresh_model(&db_path, session_id))
        .await
        .map_err(|e| e.to_string())?
}

/// 用会话日志里的待办快照重建 DB。
///
/// 待办平时由 hook 落库，但 hook 只在 meowo 在场时才捕获得到。以下几种情况 DB 会与
/// agent 的真实清单脱节，而日志里一直是对的：
/// - 中途才启动 meowo（agent 早就调过待办工具）；
/// - hook 曾漏接或写库失败；
/// - 早先的解析有误（如状态别名不认识，已完成项被降级成待办）。
///
/// 一次有界读 + 整份覆盖，不进历史轮询热路径；由前端在切换会话时调一次。
/// 覆盖在 store 层有保守口径（见 sync_todos_rebuild）：DB 现有行已全部标成「上一任务」
/// 残留、且重建快照与它们逐条相同时，说明日志里只有旧任务那一版——保留 stale 不洗白。
fn refresh_todos(db_path: &Path, session_id: i64) -> Result<usize, String> {
    let store = super::open_store(db_path)?;
    let header = store
        .session_header(session_id)
        .map_err(|e| e.to_string())?;
    let Some(todos) = meowo_agent::by_id(&header.provider)
        .and_then(|agent| agent.telemetry())
        .and_then(|telemetry| {
            telemetry.read_todos(&meowo_agent::caps::HookContext {
                session_id: &header.cc_session_id,
                transcript_path: None,
                last_assistant_message: None,
            })
        })
    else {
        // 该 agent 不从日志提供待办（如 claude 现版本用增量事件）——保持 DB 现状，
        // 不能拿「读不到」当成「清单已清空」去覆盖 hook 已经落好的数据。
        return Ok(0);
    };
    let inputs: Vec<meowo_store::TodoInput> = todos
        .into_iter()
        .map(|todo| meowo_store::TodoInput {
            content: todo.content,
            // 状态词归一化在这里做：插件如实带出 agent 写的词（kimi 是 done）。
            status: meowo_store::TodoStatus::from_str(&todo.status),
        })
        .collect();
    let count = inputs.len();
    store
        // 被动重建:不刷会话活跃时刻、不把 waiting 顶回 running(打开对话窗不是会话活动)。
        .sync_todos_rebuild(session_id, &inputs, super::now_ms())
        .map_err(|e| e.to_string())?;
    Ok(count)
}

#[tauri::command]
pub(crate) async fn refresh_session_todos(
    state: State<'_, super::AppState>,
    session_id: i64,
) -> Result<usize, String> {
    let db_path = state.db_path.clone();
    tauri::async_runtime::spawn_blocking(move || refresh_todos(&db_path, session_id))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn get_subagent_transcript(
    state: State<'_, super::AppState>,
    session_id: i64,
    tool_use_id: String,
) -> Result<Vec<meowo_protocol::ipc::SubagentRun>, String> {
    let db_path = state.db_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        load_subagent_transcript(&db_path, session_id, &tool_use_id)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn probe_subagent_states(
    state: State<'_, super::AppState>,
    session_id: i64,
    tool_use_ids: Vec<String>,
) -> Result<std::collections::HashMap<String, SubagentProbeDto>, String> {
    let db_path = state.db_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        probe_subagents(&db_path, session_id, &tool_use_ids)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn get_chat_history(
    state: State<'_, super::AppState>,
    session_id: i64,
    offset: u64,
    full: Option<bool>,
    before: Option<u64>,
) -> Result<ChatHistory, String> {
    let db_path = state.db_path.clone();
    let chat_mtimes: Arc<Mutex<ChatMtimes>> = state.chat_mtimes.clone();
    let tx_cache = state.tx_cache.clone();
    // 进程表采样(TTL 缓存,与看板共享)在 spawn_blocking 里做:冷采样 Windows 上要
    // 30-120ms,不能挂在 async-runtime 线程上。PTY 活性是纯内存查表,留在外面无妨。
    let snapshots = state.process_snapshots.clone();
    let runtimes = state.session_runtimes.clone();
    let pty_live = state.ptys.is_active(session_id);
    let broker_approval = state.ptys.pending_approval(session_id).is_some();
    let screen_sight = state.ptys.status_screen_states().get(&session_id).copied();
    tauri::async_runtime::spawn_blocking(move || {
        load_chat_history(
            &db_path,
            &chat_mtimes,
            &tx_cache,
            LiveSignals {
                alive: snapshots.snapshot(),
                pty_live,
                runtimes: runtimes.snapshot(),
                broker_approval,
                screen_sight,
            },
            session_id,
            ChatRead {
                offset,
                full: full.unwrap_or(false),
                before,
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 宿主自己读一次会话此刻的状态与模式（排队的切换在回合结束时由宿主执行，不依赖前端开着这个会话，
/// 做空复核 M3）。与 get_chat_history 同一组原料，只读不翻页。
pub(crate) fn session_snapshot(state: &super::AppState, session_id: i64) -> Option<ChatHistory> {
    let screen_sight = state.ptys.status_screen_states().get(&session_id).copied();
    load_chat_history(
        &state.db_path,
        &state.chat_mtimes,
        &state.tx_cache,
        LiveSignals {
            alive: state.process_snapshots.snapshot(),
            pty_live: state.ptys.is_active(session_id),
            runtimes: state.session_runtimes.snapshot(),
            broker_approval: state.ptys.pending_approval(session_id).is_some(),
            screen_sight,
        },
        session_id,
        ChatRead {
            offset: 0,
            full: false,
            before: None,
        },
    )
    .ok()
}

// 粘贴附件的单文件上限与目录约定统一取自 fsutil（与排队插话图片同源，勿再各写一份）。
use meowo_agent::fsutil::{paste_root, PASTE_MAX_BYTES};

/// 把粘贴进对话输入框的图片/文件落成临时文件，返回绝对路径接入现有附件流程。
///
/// 为什么要宿主代劳：webview 的剪贴板只给 File **内容**，拿不到源文件路径，而附件协议
/// 是「把路径列表交给 CLI 自己读」。落在系统临时目录的 meowo-paste 子目录，交给 OS 的
/// 临时清理策略回收——CLI 在发送后的下一个回合就会读走它。
/// 文件名只取 basename 并过滤路径分隔符（杜绝 `..\` 穿越），落进带时间戳的独立子目录，
/// 既避免同名互踩，附件条上又能显示原始文件名。扩展名过白名单（见
/// [`PASTE_EXT_ALLOWLIST`]）：名单外一律追加 `.bin`，杜绝可执行文件借「粘贴」落盘。
/// 附件缩略图能预览的图片扩展名（与前端 drafts.ts 的 IMAGE_EXTENSIONS 同一口径）。
const PREVIEW_IMAGE_EXTS: [&str; 9] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "avif", "ico"];

fn pasted_files_root() -> std::path::PathBuf {
    meowo_agent::images::images_root().map(|root| root.with_file_name("attachments")).unwrap_or_else(paste_root)
}

fn reserve_paste(root: &Path, size: u64) -> Result<(), String> {
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex};
    use std::time::Instant;
    type Usage = HashMap<std::path::PathBuf, (Instant, u64)>;
    static CACHE: LazyLock<Mutex<Usage>> = LazyLock::new(Mutex::default);
    let mut cache = CACHE.lock().map_err(|error| error.to_string())?;
    let mut used = match cache.get(root) {
        Some((stamp, used)) if stamp.elapsed().as_secs() < 300 => *used,
        _ => {
            std::fs::create_dir_all(root).map_err(|error| error.to_string())?;
            let mut total = 0;
            for folder in std::fs::read_dir(root).map_err(|error| error.to_string())?.flatten() {
                if folder.file_type().is_ok_and(|kind| kind.is_dir()) {
                    for file in std::fs::read_dir(folder.path()).into_iter().flatten().flatten() {
                        total += file.metadata().map_or(0, |meta| meta.len());
                    }
                }
            }
            cache.insert(root.to_owned(), (Instant::now(), total));
            total
        }
    };
    used += size;
    if used > 5 * 1024 * 1024 * 1024 {
        cache.remove(root);
        return Err("attachment/storage_full".into());
    }
    if let Some(entry) = cache.get_mut(root) {
        entry.1 = used;
    }
    Ok(())
}

fn pasted_images_root() -> std::path::PathBuf {
    meowo_agent::images::images_root().map(|root| root.join("pasted")).unwrap_or_else(paste_root)
}

/// 让这一张图能经 asset 协议预览：只放行这一个文件，不放开它所在的目录。
///
/// asset 协议的静态白名单只有粘贴临时目录和 CLI 的图片缓存（tauri.conf.json）；从桌面、下载目录
/// 拖进来或在文件对话框里选的图，读取被拒，附件条只剩文件名（2026-11-16 用户反馈「拖拽进来的图片
/// 看不到预览」）。缩略图第一次加载失败时由前端调这里，放行后重试一次。不是图片扩展名、不是
/// 存在的文件就不放行（返回 false，前端照旧显示文件名）。
/// 能不能给这条路径开预览：图片扩展名、是本机文件。UNC / 设备路径先按字符串拒——对它做
/// is_file 就会发起 SMB 连接（做空第二轮，见 meowo_agent::images::is_remote_path）。
fn preview_candidate(file: &std::path::Path) -> bool {
    if meowo_agent::images::is_remote(file) {
        return false;
    }
    let ext = file.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    PREVIEW_IMAGE_EXTS.contains(&ext.as_str()) && file.is_file()
}

#[tauri::command]
pub(crate) async fn allow_image_preview(app: tauri::AppHandle, path: String) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let file = std::path::Path::new(&path);
        if !preview_candidate(file) {
            return Ok(false);
        }
        use tauri::Manager;
        app.asset_protocol_scope().allow_file(file).map_err(|e| e.to_string())?;
        Ok(true)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn save_pasted_attachment(
    file_name: String,
    data_base64: String,
) -> Result<String, String> {
    // async + spawn_blocking：同步命令跑在主线程，而这里要解码最多 ~43MB 的 base64 再写
    // 最多 32MB 磁盘——粘贴大图/大文件会把消息泵冻住肉眼可见的一段时间。
    tauri::async_runtime::spawn_blocking(move || {
        save_pasted_attachment_blocking(file_name, data_base64)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 粘贴附件允许保留的扩展名（比较前先转小写）。粘贴进对话输入框的只可能是截图/图片
/// 或文本片段，不存在合法的「粘贴一个可执行文件」场景；而落盘路径会进 transcript、
/// 交给 CLI 读取，还能经 open_path_with 的 default 分支（explorer 系统关联）打开——
/// 若放行 .exe/.bat/.lnk 等扩展名，「粘贴」就成了任意代码落盘再拉起的第一跳。
/// 名单外（含无扩展名）不拒绝而是追加 `.bin`：内容原样保留、原始名字仍可辨认，
/// 但系统不再按危险类型关联执行。`bin` 本身在名单内，避免兜底名被二次追加。
const PASTE_EXT_ALLOWLIST: &[&str] = &[
    // 图片
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "avif", "heic", "heif", "ico",
    // 文本
    "txt", "md", "markdown", "log", "json", "jsonl", "csv", "tsv", "xml", "yaml", "yml", "toml",
    "ini", "patch", "diff", "bin",
];

/// 白名单外的扩展名（或没有扩展名）→ 追加 `.bin` 使其失去系统关联。大小写不敏感。
fn neutralize_paste_name(safe: String) -> String {
    let allowed = Path::new(&safe)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
        .is_some_and(|ext| PASTE_EXT_ALLOWLIST.contains(&ext.as_str()));
    if allowed {
        safe
    } else {
        format!("{safe}.bin")
    }
}

fn save_pasted_attachment_blocking(
    file_name: String,
    data_base64: String,
) -> Result<String, String> {
    use base64::Engine;
    // 编码后长度 ≈ 4/3 原始大小：先按编码长度挡住超大 payload，再解码。
    if data_base64.len() > PASTE_MAX_BYTES / 3 * 4 + 4 {
        return Err("附件过大（上限 32MB）".into());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data_base64.as_bytes())
        .map_err(|e| e.to_string())?;
    save_pasted_bytes_blocking(file_name, bytes)
}

pub(crate) fn save_pasted_bytes_blocking(file_name: String, bytes: Vec<u8>) -> Result<String, String> {
    if bytes.is_empty() {
        return Err("空附件".into());
    }
    if bytes.len() > PASTE_MAX_BYTES {
        return Err("附件过大（上限 32MB）".into());
    }
    let safe: String = Path::new(&file_name)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("")
        .chars()
        .filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .take(80)
        .collect();
    let safe = if safe.trim().is_empty() {
        "pasted.bin".to_string()
    } else {
        safe
    };
    // 扩展名白名单在 basename 化之后做：此刻名字已不含路径分隔符，判定的就是最终落盘名。
    let safe = neutralize_paste_name(safe);
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let extension = Path::new(&safe).extension().and_then(|ext| ext.to_str()).unwrap_or_default().to_ascii_lowercase();
    let root = if PREVIEW_IMAGE_EXTS.contains(&extension.as_str()) { pasted_images_root() } else { pasted_files_root() };
    reserve_paste(&root, bytes.len() as u64)?;
    let dir = root.join(format!("{}-{seq}", super::now_ms()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(safe);
    std::fs::write(&path, &bytes).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().into_owned())
}

/// meowo-paste 落盘的回收期限。「交给 OS 临时清理策略」在 Windows 上是空头支票——
/// 默认没人清 %TEMP%，不主动清就永久累积。取 30 天而不是更短：这里的文件会被回读——
/// `queued/` 下是 transcript 渲染的插话/用户消息图片（fsutil::persist_paste_bytes 的
/// 消费方），粘贴目录的路径也进了 transcript 正文供历史附件展示，删早了历史对话里
/// 的图就成了裂图。meowo-handoff 的交接文件没有回读方，但同为一次性临时落盘，
/// 复用同一期限一并回收，不再单独立一套规矩。
const PASTE_TTL: std::time::Duration = std::time::Duration::from_secs(30 * 24 * 60 * 60);

/// 启动时后台清理过期的粘贴/插话附件与交接文件。全程尽力而为：任何一步失败都静默跳过，
/// 绝不阻塞启动、不打扰用户。
pub(crate) fn spawn_paste_cleanup() {
    std::thread::spawn(|| {
        cleanup_expired_under(&meowo_agent::fsutil::handoff_root());
        // 顺带扫掉数据目录里原子写留下的 tmp 残渣（`*.tmp.<pid>.<序号>`）。挂这条线程
        // 而不是另起一条:同为「启动期一次性的盘面回收」,跑完即散。只扫 ~/.meowo
        // ——我们自己的目录;agent 自己的配置目录里也可能有残留,那是用户的地盘,不伸手。
        meowo_agent::fsutil::sweep_stale_temp_files(&crate::setup::meowo_dir());
    });
}

/// 按 mtime 清掉 `root` 下过期的条目：一次性目录（`{时间戳}-…`）整目录删，
/// 长期目录（paste 的 `queued/`）逐文件清。两个临时根的结构约定一致，共用这一份。
fn cleanup_expired_under(root: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let now = std::time::SystemTime::now();
    let expired = |meta: &std::fs::Metadata| {
        meta.modified()
            .ok()
            .and_then(|mtime| now.duration_since(mtime).ok())
            .is_some_and(|age| age > PASTE_TTL)
    };
    for entry in entries.flatten() {
        // queued/ 是长期目录（transcript 图片按内容名幂等复用，新旧文件混住）：
        // 按整目录 mtime 删会把仍在被回读的新图连坐，按单个文件逐个清。
        if entry.file_name() == "queued" {
            let Ok(files) = std::fs::read_dir(entry.path()) else {
                continue;
            };
            for file in files.flatten() {
                if file.metadata().is_ok_and(|meta| expired(&meta)) {
                    let _ = std::fs::remove_file(file.path());
                }
            }
            continue;
        }
        // 其余是 `{时间戳}-{序号}` 的一次性粘贴/交接目录：落盘后不再写入，
        // 目录 mtime 即落盘时间，过期整目录删。
        let Ok(meta) = entry.metadata() else { continue };
        if !expired(&meta) {
            continue;
        }
        if meta.is_dir() {
            let _ = std::fs::remove_dir_all(entry.path());
        } else {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// 原生图片附加的剪贴板快照。发送时逐张把附件写进系统剪贴板（Ctrl-V 让 TUI 自己读、
/// 走它的原生图片附加），这会顶掉用户剪贴板里原有的内容——首次写入前快照，发送结束
/// （成功/失败/回退）由 `clipboard_restore` 还原。发送路径串行，单槽足够。
struct ClipboardSnapshot {
    text: Option<String>,
    image: Option<arboard::ImageData<'static>>,
}
static CLIPBOARD_SNAPSHOT: std::sync::Mutex<Option<ClipboardSnapshot>> =
    std::sync::Mutex::new(None);

/// 剪贴板图片的输入上限。附件路径可以是对话框/拖拽选中的任意本地图片（见下），
/// 唯一能挡的是资源滥用：超大文件与解码炸弹（小 PNG 解出数 GB 位图）都在读盘/解码前拦下。
const CLIPBOARD_IMAGE_MAX_BYTES: u64 = 64 * 1024 * 1024;
const CLIPBOARD_IMAGE_MAX_PIXELS: u64 = 100_000_000;

/// 把本地图片文件写进系统剪贴板（供紧随其后的 Ctrl-V 原生附加）。首次写入前自动快照
/// 现有剪贴板内容。读文件/解码/写剪贴板任一步失败都报错——调用方据此回退指令文本，
/// 绝不能照常发 Ctrl-V（那会把剪贴板里别人的内容附给 agent）。
///
/// 路径不走 resolve_inside：附件可来自粘贴落盘（meowo-paste）、文件对话框或拖拽，
/// 后两者是用户显式选中的任意目录文件，没有可用的 cwd 前缀可校验。风险面有限：
/// 内容必须能按图片解码才会进剪贴板，且后端不提供把剪贴板图片读回渲染层的命令，
/// 构不成读任意文件的回传信道。这里只做尺寸/像素上限，防资源滥用。
#[tauri::command]
pub(crate) async fn clipboard_set_image(path: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let size = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
        if size > CLIPBOARD_IMAGE_MAX_BYTES {
            return Err("图片过大（上限 64MB）".into());
        }
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        // 先只读图片头取尺寸，不解码：挡住「小文件解出巨幅位图」的解码炸弹。
        let (width, height) = image::ImageReader::new(std::io::Cursor::new(&bytes))
            .with_guessed_format()
            .map_err(|e| e.to_string())?
            .into_dimensions()
            .map_err(|e| e.to_string())?;
        if u64::from(width) * u64::from(height) > CLIPBOARD_IMAGE_MAX_PIXELS {
            return Err("图片像素过多，无法写入剪贴板".into());
        }
        let rgba = image::load_from_memory(&bytes)
            .map_err(|e| e.to_string())?
            .to_rgba8();
        let (width, height) = rgba.dimensions();
        let mut clipboard = arboard::Clipboard::new().map_err(|e| e.to_string())?;
        {
            let mut slot = CLIPBOARD_SNAPSHOT.lock().map_err(|e| e.to_string())?;
            if slot.is_none() {
                *slot = Some(ClipboardSnapshot {
                    text: clipboard.get_text().ok().filter(|t| !t.is_empty()),
                    image: clipboard.get_image().ok().map(|img| arboard::ImageData {
                        width: img.width,
                        height: img.height,
                        bytes: std::borrow::Cow::Owned(img.bytes.into_owned()),
                    }),
                });
            }
        }
        clipboard
            .set_image(arboard::ImageData {
                width: width as usize,
                height: height as usize,
                bytes: std::borrow::Cow::Owned(rgba.into_raw()),
            })
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 截图等待的上限：系统截图层没有「用户按了 Esc」的信号可等，等不到新图就当放弃了。
#[cfg(target_os = "windows")]
const SCREEN_CAPTURE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(90);
/// 再点一次截图时让上一次还在等的那轮退出，不然两轮都等到同一张图会附两遍。
static SCREEN_CAPTURE_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 输入框的「截图」按钮：拉起系统的框选截图，用户截完把图落进粘贴目录，返回路径；
/// 取消、超时、被新一轮顶掉都回 None（对照 Kimi 桌面端的截图标注）。
///
/// Windows 走系统截图层 `ms-screenclip:`，它只会把结果放进剪贴板，所以记下剪贴板的
/// 序号、等它变了再读图。这和 clipboard_set_image 注释里「不把剪贴板图片读回渲染层」
/// 不冲突：只读用户这一次亲手截的那张，剪贴板原有内容（序号没变）一概不碰。
/// macOS 用 `screencapture -i`，它自己等用户框选，Esc 就不出文件。
#[tauri::command]
pub(crate) async fn capture_screen_region() -> Result<Option<String>, String> {
    let generation = SCREEN_CAPTURE_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    tauri::async_runtime::spawn_blocking(move || capture_screen_region_blocking(generation))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(target_os = "windows")]
fn capture_screen_region_blocking(generation: u64) -> Result<Option<String>, String> {
    use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;
    let before = unsafe { GetClipboardSequenceNumber() };
    std::process::Command::new("explorer.exe")
        .arg("ms-screenclip:")
        .spawn()
        .map_err(|e| format!("无法打开截图：{e}"))?;
    let started = std::time::Instant::now();
    while started.elapsed() < SCREEN_CAPTURE_TIMEOUT {
        std::thread::sleep(std::time::Duration::from_millis(250));
        if SCREEN_CAPTURE_GEN.load(std::sync::atomic::Ordering::SeqCst) != generation {
            return Ok(None);
        }
        if unsafe { GetClipboardSequenceNumber() } == before {
            continue;
        }
        // 截图层往剪贴板里分几次写格式，序号一变就读可能还没有位图：读不到接着等。
        let Ok(mut clipboard) = arboard::Clipboard::new() else {
            continue;
        };
        let Ok(image) = clipboard.get_image() else {
            continue;
        };
        return save_capture_png(
            image.width as u32,
            image.height as u32,
            image.bytes.into_owned(),
        )
        .map(Some);
    }
    Ok(None)
}

#[cfg(target_os = "macos")]
fn capture_screen_region_blocking(_generation: u64) -> Result<Option<String>, String> {
    let dir = pasted_images_root().join(format!("{}-capture", super::now_ms()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join("screenshot.png");
    // -i 交互框选，-x 不放快门声；用户按 Esc 时退出码 0 但不出文件。
    let status = std::process::Command::new("screencapture")
        .arg("-i")
        .arg("-x")
        .arg(&path)
        .status()
        .map_err(|e| format!("无法打开截图：{e}"))?;
    if status.success() && path.is_file() {
        if let Err(error) = reserve_paste(&pasted_images_root(), path.metadata().map_err(|error| error.to_string())?.len()) {
            let _ = std::fs::remove_file(&path);
            return Err(error);
        }
        Ok(Some(path.to_string_lossy().into_owned()))
    } else {
        let _ = std::fs::remove_dir(&dir);
        Ok(None)
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn capture_screen_region_blocking(_generation: u64) -> Result<Option<String>, String> {
    Err("当前系统不支持截图，可以截好后直接粘贴".into())
}

#[cfg(target_os = "windows")]
fn save_capture_png(width: u32, height: u32, rgba: Vec<u8>) -> Result<String, String> {
    let image = image::RgbaImage::from_raw(width, height, rgba).ok_or("截图数据不完整")?;
    let mut png = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    let dir = pasted_images_root().join(format!("{}-capture", super::now_ms()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join("screenshot.png");
    reserve_paste(&pasted_images_root(), png.len() as u64)?;
    std::fs::write(&path, png).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().into_owned())
}

/// 还原 `clipboard_set_image` 快照下来的剪贴板内容；没有快照时为空操作。
#[tauri::command]
pub(crate) async fn clipboard_restore() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(|| {
        let snapshot = CLIPBOARD_SNAPSHOT.lock().map_err(|e| e.to_string())?.take();
        let Some(snapshot) = snapshot else {
            return Ok(());
        };
        let mut clipboard = arboard::Clipboard::new().map_err(|e| e.to_string())?;
        if let Some(image) = snapshot.image {
            clipboard.set_image(image).map_err(|e| e.to_string())?;
        } else if let Some(text) = snapshot.text {
            clipboard.set_text(text).map_err(|e| e.to_string())?;
        } else {
            clipboard.clear().map_err(|e| e.to_string())?;
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}
/// 读剪贴板文本（终端右键粘贴用，见 ManagedTerminal 的 contextmenu 处理）。
/// navigator.clipboard.readText 在 WebView2 里要站点权限弹窗，走后端 arboard 零打扰；
/// 剪贴板无文本内容（空/图片）回 None，调用方静默跳过。
#[tauri::command]
pub(crate) async fn clipboard_text() -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let mut clipboard = arboard::Clipboard::new().map_err(|e| e.to_string())?;
        Ok(clipboard.get_text().ok().filter(|text| !text.is_empty()))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    #[test]
    fn parity_probe_refreshes_threads_arriving_after_the_call() {
        use meowo_protocol::journal::{JournalBatch, JournalItem};
        let probe = |seq, threads: Vec<&str>| {
            super::probe_locators_with(-371, &["entry".into()], |from| {
                assert_eq!(from, seq - 1);
                let body = serde_json::from_value(serde_json::json!({
                    "kind":"tool_call", "name":"task", "title":"检查构建", "state":"running",
                    "subagent":{"callId":"call_1","threads":threads}
                })).unwrap();
                let item = JournalItem {
                    id:"entry".into(), ord:1, seq, turn_id:None, created_at:0, updated_at:seq, body,
                };
                Ok(JournalBatch {
                    session_id:-371, from, cursor:seq, items:vec![item], turns:vec![], reset:false, has_more:false,
                })
            })
        };
        assert!(probe(1, vec![])["entry"].threads.is_empty());
        assert_eq!(probe(2, vec!["child"])["entry"].threads, ["child"]);
        assert_eq!(probe(3, vec!["child", "next"])["entry"].threads, ["child", "next"]);
    }

    /// 2026-12-09 实拍形状：后台派出 → 进程退出后补发 stopped（只带子代理 id）→ SendMessage 续上 →
    /// 续跑段完成（tool-use-id 指向 SendMessage 那次调用）。结局要归回原委派。
    #[test]
    fn delegation_end_follows_the_resumed_agent() {
        use meowo_protocol::journal::JournalToolState;
        let spec = meowo_agent::by_id("claude").and_then(|a| a.telemetry()).and_then(|t| t.transcript()).unwrap();
        let notify = |uuid: &str, tool: Option<&str>, status: &str, summary: &str| {
            let tool = tool.map(|t| format!("<tool-use-id>{t}</tool-use-id>\n")).unwrap_or_default();
            let content = format!("<task-notification>\n<task-id>a0ag</task-id>\n{tool}<status>{status}</status>\n<summary>{summary}</summary>\n</task-notification>");
            serde_json::json!({"type":"user","uuid":uuid,"isSidechain":false,"origin":{"kind":"task-notification"},
                "message":{"role":"user","content":content}}).to_string()
        };
        let launch = r#"{"type":"user","uuid":"l1","isSidechain":false,"message":{"role":"user","content":[{"tool_use_id":"toolu_orig","type":"tool_result","content":[{"type":"text","text":"Async agent launched successfully. (This tool result is internal metadata — never quote or paste any part of it, including the agentId below, into a user-facing reply.)\nagentId: a0ag (internal ID - do not mention to user.)"}]}]}}"#;
        let calls: std::collections::HashSet<String> = ["toolu_orig".to_string()].into();

        let stopped = [launch.to_string(), notify("n1", None, "stopped", "didn't finish")].join("\n");
        assert!(super::delegation_ends(spec, &stopped, &calls).is_empty(), "只被打断过的维持已中断");

        let resumed = [
            launch.to_string(),
            notify("n1", None, "stopped", "didn't finish"),
            notify("n2", Some("toolu_send"), "completed", "Agent \"拆分地图\" finished"),
        ]
        .join("\n");
        let ends = super::delegation_ends(spec, &resumed, &calls);
        let end = ends.get("toolu_orig").expect("续跑段的结局归回原委派");
        assert_eq!(end.state, JournalToolState::Completed);
        assert_eq!(end.text, "Agent \"拆分地图\" finished");

        // 别的子代理的通知不归过来。
        let other = [launch.to_string(), notify("n3", Some("toolu_x"), "completed", "x").replace("a0ag", "zz99")].join("\n");
        assert!(super::delegation_ends(spec, &other, &calls).is_empty());
    }

    #[test]
    fn journal_ord_survives_the_earliest_encoding() {
        for ord in [-5_i64, 0, 1, 3000] {
            assert_eq!(super::decode_ord(super::encode_ord(ord)), ord);
            assert!(super::encode_ord(ord) > 0, "0 留给「没有更早的」");
        }
    }

    /// 预览放行不对网络共享路径做任何文件系统操作（192.0.2.1 是文档保留地址，真去连要卡到超时）。
    #[test]
    fn preview_candidate_rejects_unc_without_touching_network() {
        for raw in [
            r"\\192.0.2.1\s\a.png",
            "//192.0.2.1/s/a.png",
            r"\??\UNC\192.0.2.1\s\a.png",
            r"\??/GLOBALROOT/Device/Mup/192.0.2.1/s/a.png",
        ] {
            let started = std::time::Instant::now();
            assert!(!preview_candidate(std::path::Path::new(raw)));
            assert!(started.elapsed() < std::time::Duration::from_millis(500), "{raw}");
        }
    }

    use super::*;

    /// 已停用的「Meowo 托管」会话：照常走原生读取，只多带一个停用标记；有没有原生 id 决定能否用官方 CLI 打开。
    #[test]
    fn retired_managed_session_reads_natively_and_reports_resumability() {
        let dir = std::env::temp_dir().join(format!(
            "meowo-retired-chat-{}",
            crate::remote::generate_token().unwrap()
        ));
        std::fs::create_dir(&dir).unwrap();
        let db = dir.join("board.db");
        let store = super::super::open_store(&db).unwrap();
        let project = store
            .upsert_project_by_root(&dir.to_string_lossy(), "retired", 1)
            .unwrap();
        let (bound, _) = store.start_session(project, "thread-bound", 1).unwrap();
        let (unbound, _) = store
            .start_session(project, "meowo-managed-0000", 1)
            .unwrap();
        let (plain, _) = store.start_session(project, "plain-native", 1).unwrap();
        // 旧版本写下的托管记录：本版本已没有写入口，直接按旧表结构插行模拟存量数据。
        let raw = rusqlite::Connection::open(&db).unwrap();
        for (id, native) in [(bound, Some("thread-bound")), (unbound, None)] {
            raw.execute(
                "INSERT INTO managed_conversations(session_id,provider,cwd,native_session_id,phase,created_at,updated_at) VALUES(?1,'codex',?2,?3,'failed',1,1)",
                rusqlite::params![id, dir.to_string_lossy(), native],
            )
            .unwrap();
        }
        drop(raw);
        let mtimes = Mutex::new(ChatMtimes::default());
        let cache = Mutex::new(meowo_agent::TranscriptCache::default());
        let read_with = |id, pty_live| {
            load_chat_history(
                &db,
                &mtimes,
                &cache,
                LiveSignals {
                    alive: Default::default(),
                    pty_live,
                    broker_approval: false,
                    runtimes: Default::default(),
                    screen_sight: None,
                },
                id,
                ChatRead::default(),
            )
            .unwrap()
        };
        let resumable = |id| read_with(id, false).retired_managed.map(|retired| retired.resumable);
        assert_eq!(resumable(bound), Some(true));
        assert_eq!(resumable(unbound), Some(false));
        assert_eq!(resumable(plain), None);
        // 做空 R4：用官方 CLI 恢复后原生 PTY 在跑，它就是普通原生会话，不再带停用标记。
        assert_eq!(read_with(bound, true).retired_managed, None);
        drop(store);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// CLI 会话（没有对话标记）的轮询只拿状态，不再按会话文件画对话页；整份读取照旧（接续链要用）。
    /// 修复前普通轮询也会把 supported 置真、去定位并解析会话文件。
    #[test]
    fn cli_session_polling_skips_the_transcript_but_full_reads_still_work() {
        let dir = std::env::temp_dir().join(format!(
            "meowo-cli-meta-{}",
            crate::remote::generate_token().unwrap()
        ));
        std::fs::create_dir(&dir).unwrap();
        let db = dir.join("board.db");
        let store = super::super::open_store(&db).unwrap();
        let project = store
            .upsert_project_by_root(&dir.to_string_lossy(), "cli", 1)
            .unwrap();
        let (cli, _) = store.start_session(project, "cli-native", 1).unwrap();
        store.set_session_provider(cli, "claude").unwrap();
        let mtimes = Mutex::new(ChatMtimes::default());
        let cache = Mutex::new(meowo_agent::TranscriptCache::default());
        let read = |full| {
            load_chat_history(
                &db,
                &mtimes,
                &cache,
                LiveSignals {
                    alive: Default::default(),
                    pty_live: true,
                    broker_approval: false,
                    runtimes: Default::default(),
                    screen_sight: None,
                },
                cli,
                ChatRead { offset: 0, full, before: None },
            )
            .unwrap()
        };
        let polled = read(false);
        assert!(!polled.chat_session);
        assert!(!polled.supported);
        assert!(polled.items.is_empty());
        assert!(read(true).supported);
        drop(store);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 目录已删的会话：对话页拿到 cwd_missing 与推出来的原项目（只读回看 + 「在原项目新开会话」）；
    /// 进程还在跑的不算，目录还在的不带原项目。修复前 DTO 里没有这两个字段，对话页只会给「恢复会话」。
    #[test]
    fn missing_folder_is_reported_with_origin_unless_the_process_runs() {
        let dir = std::env::temp_dir().join(format!(
            "meowo-gone-chat-{}",
            crate::remote::generate_token().unwrap()
        ));
        let origin = dir.join("app");
        std::fs::create_dir_all(origin.join(".git")).unwrap();
        let db = dir.join("board.db");
        let store = super::super::open_store(&db).unwrap();
        let project = store.upsert_project_by_root("/p", "p", 1).unwrap();
        let (gone, _) = store.start_session(project, "gone", 1).unwrap();
        let (here, _) = store.start_session(project, "here", 1).unwrap();
        store
            .set_session_cwd(gone, &dir.join("app-fix-1112").to_string_lossy(), 2)
            .unwrap();
        store.set_session_cwd(here, &origin.to_string_lossy(), 2).unwrap();
        store.end_session(gone, 3).unwrap();
        store.end_session(here, 3).unwrap();
        let mtimes = Mutex::new(ChatMtimes::default());
        let cache = Mutex::new(meowo_agent::TranscriptCache::default());
        let read_with = |id, pty_live| {
            load_chat_history(
                &db,
                &mtimes,
                &cache,
                LiveSignals {
                    alive: Default::default(),
                    pty_live,
                    broker_approval: false,
                    runtimes: Default::default(),
                    screen_sight: None,
                },
                id,
                ChatRead::default(),
            )
            .unwrap()
        };
        let history = read_with(gone, false);
        assert!(history.cwd_missing);
        // 目录已删的 CLI 会话恢复不了，轮询照旧读记录做只读回看（cli_terminal_only，redteam-1）。
        assert!(history.supported, "目录已删的 CLI 会话要读记录回看");
        assert_eq!(
            history.origin_root,
            Some(origin.to_string_lossy().replace('\\', "/"))
        );
        // 能不能「在原项目里继续」按插件声明：codex 实测能续，kimi 续不上（只给新开会话）。
        store.set_session_provider(gone, "codex").unwrap();
        assert!(read_with(gone, false).origin_continue, "codex 能在原项目续接");
        store.set_session_provider(gone, "kimi").unwrap();
        assert!(!read_with(gone, false).origin_continue, "kimi 续不上，不给继续按钮");
        let running = read_with(gone, true);
        assert!(!running.cwd_missing, "进程在跑时由它自己说了算");
        assert!(!running.origin_continue);
        let fine = read_with(here, false);
        assert!(!fine.cwd_missing);
        assert_eq!(fine.origin_root, None);
        assert!(!fine.origin_continue, "目录还在的照常恢复，不出继续按钮");
        drop(store);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pasted_attachment_roundtrip_keeps_name_and_content() {
        use base64::Engine;
        let data = base64::engine::general_purpose::STANDARD.encode(b"png-bytes");
        let path = save_pasted_attachment_blocking("shot.png".into(), data).unwrap();
        let path = std::path::PathBuf::from(path);
        assert_eq!(path.file_name().and_then(|n| n.to_str()), Some("shot.png"));
        assert!(path.starts_with(meowo_agent::images::images_root().unwrap().join("pasted")));
        assert_eq!(std::fs::read(&path).unwrap(), b"png-bytes");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn pasted_attachment_name_cannot_escape_the_paste_dir() {
        use base64::Engine;
        let data = base64::engine::general_purpose::STANDARD.encode(b"x");
        let path = save_pasted_attachment_blocking("..\\..\\evil.exe".into(), data).unwrap();
        let path = std::path::PathBuf::from(path);
        assert!(path.starts_with(super::pasted_files_root()));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn pasted_attachment_neutralizes_dangerous_extensions() {
        // 白名单外（可执行/脚本/快捷方式/无扩展名）一律追加 .bin，大小写不敏感；
        // 白名单内的图片/文本名原样保留。
        assert_eq!(neutralize_paste_name("pwn.exe".into()), "pwn.exe.bin");
        assert_eq!(neutralize_paste_name("pwn.EXE".into()), "pwn.EXE.bin");
        assert_eq!(neutralize_paste_name("run.bat".into()), "run.bat.bin");
        assert_eq!(neutralize_paste_name("evil.lnk".into()), "evil.lnk.bin");
        assert_eq!(neutralize_paste_name("noext".into()), "noext.bin");
        assert_eq!(neutralize_paste_name("shot.PNG".into()), "shot.PNG");
        assert_eq!(neutralize_paste_name("notes.md".into()), "notes.md");
        assert_eq!(neutralize_paste_name("pasted.bin".into()), "pasted.bin");
        // 全链路：落盘名与判定一致。
        use base64::Engine;
        let data = base64::engine::general_purpose::STANDARD.encode(b"MZ");
        let path = save_pasted_attachment_blocking("payload.exe".into(), data).unwrap();
        let path = std::path::PathBuf::from(path);
        assert_eq!(
            path.file_name().and_then(|n| n.to_str()),
            Some("payload.exe.bin")
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn pasted_attachment_rejects_oversize_and_empty() {
        // 编码长度粗筛：超过上限的 payload 不必真造 32MB，长度骗过第一道即可验证拒绝。
        let oversized = "A".repeat(PASTE_MAX_BYTES / 3 * 4 + 8);
        assert!(save_pasted_attachment_blocking("big.bin".into(), oversized).is_err());
        assert!(save_pasted_attachment_blocking("empty.bin".into(), String::new()).is_err());
    }

    /// 过期条目（mtime 早于 TTL）删除、新鲜条目保留——paste 与 handoff 两个根共用
    /// 这一份清理，规则本身与根无关，用独立临时目录测即可。
    #[test]
    fn cleanup_removes_expired_entries_and_keeps_fresh_ones() {
        let root = std::env::temp_dir().join(format!("meowo-cleanup-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        // 过期的一次性条目：mtime 拨到 TTL 之前。
        let stale = root.join("1000-1");
        std::fs::write(&stale, b"x").unwrap();
        let old = std::time::SystemTime::now() - PASTE_TTL - std::time::Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(&stale)
            .unwrap()
            .set_modified(old)
            .unwrap();
        // 新鲜的一次性目录。
        let fresh = root.join("9999-2");
        std::fs::create_dir_all(&fresh).unwrap();

        cleanup_expired_under(&root);

        assert!(!stale.exists(), "过期条目应被清掉");
        assert!(fresh.exists(), "新鲜条目不该被误删");
        let _ = std::fs::remove_dir_all(&root);
    }

    fn any_path() -> std::path::PathBuf {
        std::path::PathBuf::from("t.jsonl")
    }

    #[test]
    fn stale_mtime_observations_cannot_overwrite_newer_ones() {
        let base = std::time::SystemTime::UNIX_EPOCH;
        let newer = base + std::time::Duration::from_secs(10);
        let mut cache = ChatMtimes::default();
        cache.put(7, base, any_path(), Some("计划".into()));
        let version_a = cache.get(7).map(|entry| entry.version);
        let version_b = version_a;
        cache.put_if_current(7, version_b, newer, any_path(), Some("计划".into()));
        cache.put_if_current(7, version_a, base, any_path(), None);
        assert_eq!(cache.get(7).map(|entry| entry.mtime), Some(newer));
        assert_eq!(
            cache.get(7).and_then(|entry| entry.plan).as_deref(),
            Some("计划")
        );
    }

    /// 改名不该吃 5 秒节流：DB 标题一变，缓存里的旧 transcript 标题就得作废，
    /// 否则顶栏拿旧 ai-title 盖掉刚改的名字（PR #131 审查发现的回退）。
    #[test]
    fn transcript_sample_expires_on_time_or_when_db_title_changes() {
        let mut cache = ChatMtimes::default();
        let sample = TranscriptSample {
            title: Some("ai 起的".into()),
            db_title: Some("首条 prompt".into()),
            ..Default::default()
        };
        cache.put_sample(7, 1_000, sample);
        let hit = cache.sample_cached(7, 1_000 + TRANSCRIPT_SAMPLE_MS - 1, Some("首条 prompt"));
        assert_eq!(hit.and_then(|s| s.title).as_deref(), Some("ai 起的"));
        assert!(cache
            .sample_cached(7, 1_000 + TRANSCRIPT_SAMPLE_MS, Some("首条 prompt"))
            .is_none());
        assert!(cache.sample_cached(7, 1_001, Some("新名字")).is_none());
        assert!(cache.sample_cached(7, 1_001, None).is_none());
    }

    #[test]
    fn mtime_cache_evicts_the_stalest_entry_but_keeps_a_hot_session() {
        let base = std::time::SystemTime::UNIX_EPOCH;
        let mut cache = ChatMtimes::default();
        let hot = 1_i64;
        cache.put(hot, base, any_path(), None);
        for i in 0..(ChatMtimes::CAP as i64 + 5) {
            cache.put(100 + i, base, any_path(), None);
            cache.put(
                hot,
                base + std::time::Duration::from_secs(i as u64 + 1),
                any_path(),
                None,
            );
        }
        assert!(cache.entries.len() <= ChatMtimes::CAP);
        assert!(cache.get(hot).is_some());
        assert!(cache.get(100).is_none());
        assert!(cache.get(100 + ChatMtimes::CAP as i64 + 4).is_some());
    }

    #[test]
    fn mtime_cache_remembers_the_transcript_path_per_session() {
        let base = std::time::SystemTime::UNIX_EPOCH;
        let mut cache = ChatMtimes::default();
        cache.put(7, base, std::path::PathBuf::from("old.jsonl"), None);
        let prev = cache.get(7).expect("entry");
        // 模拟 load_chat_history 的路径切换判定:跨 profile 恢复后解析到的新文件
        // 必须被认作「换了文件」,触发从头重读,而不是沿用旧文件的字节偏移。
        assert!(prev.path != std::path::Path::new("new.jsonl"));
        cache.put_if_current(
            7,
            Some(prev.version),
            base,
            std::path::PathBuf::from("new.jsonl"),
            None,
        );
        assert_eq!(
            cache.get(7).map(|entry| entry.path),
            Some(std::path::PathBuf::from("new.jsonl"))
        );
    }
}

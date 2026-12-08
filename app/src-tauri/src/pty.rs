//! Meowo 持有的 PTY broker。结构化对话仍走 transcript；这里仅负责原始 ANSI 终端的双向镜像。

use base64::Engine;
use meowo_protocol::broker::{read_handshake, BrokerRequest, CURRENT_PROTOCOL_VERSION};
pub(crate) use meowo_protocol::broker::{ApprovalDecision, ApprovalRequest};
#[cfg(not(test))]
use meowo_protocol::broker::{BrokerDiscovery, APPROVAL_BROKER_FILE};
pub(crate) use meowo_protocol::ipc::ManagedTerminalSnapshotDto as PtySnapshot;
use meowo_protocol::ipc::{
    ExternalViewersEvent, PtyExitEvent as PtyExit, PtyOutputEvent as PtyOutput,
};
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use tauri::{Emitter, Manager};

/// 锁中毒(持锁线程 panic 过)对用户只有一个含义:内部坏了,重启才能恢复。
/// 具体哪把锁属于排障细节,不抛到界面;前端 errors.ts 按本串前缀做双语映射,改文案需同步。
const LOCK_POISONED: &str = "内部状态异常，请重启 Meowo";

const BACKLOG_LIMIT: usize = 1024 * 1024;

/// 屏幕检测的启动宽限：spawn 后头几秒是启动 splash / 首帧探测期，扫出来的多半是噪音
/// （herdr 同款纪律）。宽限内不发布任何状态，前端不显示角标。
const DETECT_STARTUP_GRACE: std::time::Duration = std::time::Duration::from_secs(3);

/// 屏幕检测节拍（herdr 对已识别 agent 同为 300ms）。防抖的 3 次确认在该节奏下约 600ms
/// 收敛，落在 700ms 时间上限之内，不需要单独的加密轮询档。
const DETECT_TICK: std::time::Duration = std::time::Duration::from_millis(300);

/// 待处理题面在 broker 侧的存活上限。取 150s：略早于前端题面卡自己的 180s 兜底过期，
/// 保证「卡还在但表里已空」而不是反过来（表里残留会让轮询把答过的题重新弹出来）。
const INTERACTIVE_QUESTION_TTL_MS: i64 = 150_000;

/// 同时处于**握手阶段**的 attach 连接数上限。10s 读超时只保证单个连接不永久占线程，
/// 挡不住超时窗口内的堆积；正常场景同时握手的连接是个位数，32 只挡失控/恶意建连。
const MAX_ATTACH_HANDSHAKES: usize = 32;

/// 一个已占用的握手名额：Drop 归还，handle_attach 的任何 return/panic 路径都不会漏还。
/// 只计握手阶段，认证后的长驻转发不占名额。None 形态留给单测直连。
struct HandshakeSlot(Arc<AtomicUsize>);

impl Drop for HandshakeSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// vt100 标题回调：OSC 0/2 设置的窗口标题是检测证据（claude 用盲文 spinner/✳ 前缀）。
/// 标题是不受信任的模型输出——过滤控制字符并限长；空 payload 视为清除。
#[derive(Default)]
struct ScreenTitle {
    title: Option<String>,
    /// OSC 9 的 payload（`ESC ] 9 ; …`）。ConEmu 系的进度序列 `9;4;<state>;<pct>` 走这里，
    /// agent 用它汇报「跑着 / 完成 / 出错」，是标题之外的第二个状态信号源。
    progress: Option<String>,
}

/// 标题与进度都是**不受信任的模型输出**：过滤控制字符并限长，避免它们污染判定
/// 或在诊断输出里注入转义序列。
fn sanitize_osc(raw: &[u8]) -> Option<String> {
    let text: String = String::from_utf8_lossy(raw)
        .chars()
        .filter(|ch| !ch.is_control())
        .take(256)
        .collect();
    let text = text.trim().to_string();
    (!text.is_empty()).then_some(text)
}

impl vt100::Callbacks for ScreenTitle {
    fn set_window_title(&mut self, _: &mut vt100::Screen, title: &[u8]) {
        self.title = sanitize_osc(title);
    }

    /// vt100 只内建处理 OSC 0/1/2/52，其余走这里。取 OSC 9 当进度信号；
    /// 空 payload 视为清除（与标题同一约定）。
    fn unhandled_osc(&mut self, _: &mut vt100::Screen, params: &[&[u8]]) {
        if let [b"9", rest @ ..] = params {
            // 参数已按 `;` 切开，重新拼回原始 payload 形态（规则按 `4;0` 这种前缀匹配）。
            let joined = rest
                .iter()
                .map(|part| String::from_utf8_lossy(part).into_owned())
                .collect::<Vec<_>>()
                .join(";");
            self.progress = sanitize_osc(joined.as_bytes());
        }
    }
}

/// 托管会话的屏幕检测状态，随 [`ManagedPty`] 生灭。
///
/// 检测的输入必须是**终端仿真后的末屏文本**而非 backlog 原始字节——规则匹配会被全屏
/// 重绘/光标定位序列打穿（herdr 调研的核心教训）。parser 由 reader 线程喂字节（纯内存，
/// 与 StartupProbeScanner 同量级），判定由独立的检测节拍线程按需读取。
struct ScreenProbe {
    /// `None` = 该 provider 没有规则集：**不建 parser**，reader 热路径上一个字节都不解析。
    /// 门必须设在生产端：只在 tick 里判 provider 的话，无规则的会话照样每 chunk 跑完整
    /// VT 状态机、常驻一份 grid，产出全部丢弃——开销在 reader，不在 ticker。
    parser: Option<Mutex<vt100::Parser<ScreenTitle>>>,
    /// 喂进 parser 的累计字节数，只在持 parser 锁时改。与 [`ManagedPty::output_end`] 是同一串字节
    /// （reader 把同一块数据先喂 parser 再追加 backlog），但 output_end 要等追加后才前进；
    /// 导出整屏时要的是「这一屏画到了哪」，只能在同一把锁里读这个数。
    fed: AtomicU64,
    debounce: Mutex<crate::detect::ScreenDebounce>,
    /// 最近一轮扫描认出的自动重试行（不防抖：它跟着屏幕走，消失即清）。
    retry: Mutex<Option<crate::detect::ScreenRetry>>,
    /// 上次扫描时的 output_end。无新输出且无待确认降级时整轮跳过——空闲会话零开销。
    scanned_end: AtomicU64,
    started_at: std::time::Instant,
    /// agent 标签（"claude" 等），由调用方从 DB 的 sessions.provider 传入（**不从 argv[0]
    /// 猜**，见 PtyBroker::start 的文档），决定用哪套规则。
    provider: String,
    /// CLI 经 OSC 7501 自报的状态记录（reader 线程写，检测节拍读）。有根记录时它就是
    /// 会话状态的结论，认屏幕规则只在没有报告时兜底。不依赖 parser：没有规则集的
    /// provider 只要发报告也照收。
    program: Mutex<meowo_agent::program_status::ProgramStatus>,
    /// reader 写入新报告后置位：报告可能是一个读块里唯一的内容（摘除后没有字节进
    /// backlog，output_end 不动），节拍不能只凭 output_end 判断有没有新东西。
    program_dirty: AtomicBool,
    /// 应答过的探测次数与最后一次的墙钟毫秒（诊断「为什么没报告」用）。
    probe_replies: AtomicU32,
    last_probe_ms: AtomicI64,
    /// 有自报、但自报不是 blocked 时，认屏幕规则确凿认出的等人框（规则 id）。
    /// 2026-11-26 实测：claude 2.1.332 打开自带的 /model、/permissions 选择框时只报 idle，
    /// 不报 blocked；这类框不经 hook、没有 pendingReview（ChatWindow 2026-11-16 实拍的
    /// LSP 插件推荐同类）。所以「等人」这一档认屏幕仍可压过自报：与改动前的判定一致，
    /// 只会让状态更偏向「等你」，不会漏掉。
    screen_blocked_rule: Mutex<Option<&'static str>>,
    /// 上面那种分歧出现过几次（进入次数）：一个版本的统计决定要不要继续保留这一档。
    /// 每次进入同时写一行运行日志（`[osc7501] screen-override`，安装版落 ~/.meowo/logs），
    /// 会话结束后照样可统计。
    screen_overrides: AtomicU32,
    /// 候选的等人框（规则 id, 首次看到的时刻）。只认带可见证据的规则，且同一个框要在屏幕
    /// 上停留满 [`SCREEN_OVERRIDE_HOLD`] 才生效：批准/拒绝审批框后，CLI 已改报 working/idle、
    /// 屏幕上的表单要到下一次重绘才擦掉，这种过渡帧不算分歧（redteam-2 P2：5 份审批录流
    /// 各被过渡帧误计 1 次）；真正等人的框会一直停在屏幕上。
    screen_blocked_candidate: Mutex<Option<(&'static str, std::time::Instant)>>,
    /// 自报 working、屏幕却说明主回合已停（只剩后台任务）时命中的规则，以及证据从屏幕上
    /// 消失的起点。结束行在渲染中途的半帧里时有时无，证据要连续消失满
    /// [`MAIN_IDLE_RELEASE`] 才撤销，否则主回合口径会在在跑/空闲之间闪。
    main_idle: Mutex<Option<(crate::detect::Detection, Option<std::time::Instant>)>>,
}

/// 主回合空闲的证据连续消失多久才撤销。
const MAIN_IDLE_RELEASE: std::time::Duration = std::time::Duration::from_secs(1);

/// 等人框在屏幕上停留多久才压过自报。
const SCREEN_OVERRIDE_HOLD: std::time::Duration = std::time::Duration::from_secs(2);

impl ScreenProbe {
    fn new(rows: u16, cols: u16, provider: String) -> Self {
        let parser = crate::detect::provider_supported(&provider).then(|| {
            Mutex::new(vt100::Parser::new_with_callbacks(
                rows,
                cols,
                0,
                ScreenTitle::default(),
            ))
        });
        Self {
            parser,
            fed: AtomicU64::new(0),
            debounce: Mutex::new(crate::detect::ScreenDebounce::default()),
            retry: Mutex::new(None),
            scanned_end: AtomicU64::new(0),
            started_at: std::time::Instant::now(),
            provider,
            program: Mutex::new(Default::default()),
            program_dirty: AtomicBool::new(false),
            probe_replies: AtomicU32::new(0),
            last_probe_ms: AtomicI64::new(0),
            screen_blocked_rule: Mutex::new(None),
            screen_overrides: AtomicU32::new(0),
            screen_blocked_candidate: Mutex::new(None),
            main_idle: Mutex::new(None),
        }
    }

    /// reader 线程：把一块输出里摘出的 7501 事件记下来。返回要写回 PTY 的探测应答个数。
    fn record_program_events(&self, events: Vec<meowo_agent::program_status::StreamEvent>) -> usize {
        use meowo_agent::program_status::StreamEvent;
        let mut probes = 0;
        let Ok(mut program) = self.program.lock() else {
            return 0;
        };
        for event in events {
            match event {
                StreamEvent::Probe => {
                    probes += 1;
                    self.probe_replies.fetch_add(1, Ordering::AcqRel);
                    self.last_probe_ms.store(crate::now_ms(), Ordering::Release);
                }
                StreamEvent::Report(report) => {
                    program.apply(report, crate::now_ms());
                    self.program_dirty.store(true, Ordering::Release);
                }
                StreamEvent::Reset => {
                    if !program.is_empty() {
                        program.reset();
                        self.program_dirty.store(true, Ordering::Release);
                    }
                }
            }
        }
        probes
    }

    /// 返回此刻生效的等人框规则（候选停留满 [`SCREEN_OVERRIDE_HOLD`] 才算）。
    /// 生效瞬间计数并写一行运行日志。
    fn confirm_screen_blocked(&self, now: std::time::Instant) -> Option<&'static str> {
        let confirmed = self
            .screen_blocked_candidate
            .lock()
            .ok()?
            .filter(|(_, since)| now.duration_since(*since) >= SCREEN_OVERRIDE_HOLD)
            .map(|(rule, _)| rule);
        let mut active = self.screen_blocked_rule.lock().ok()?;
        if active.is_none() {
            if let Some(rule) = confirmed {
                self.screen_overrides.fetch_add(1, Ordering::AcqRel);
                eprintln!(
                    "[osc7501] screen-override provider={} rule={}",
                    self.provider, rule
                );
            }
        }
        *active = confirmed;
        confirmed
    }

    /// CLI 自报的会话状态（根记录），无报告时 None。
    fn reported_state(
        &self,
    ) -> Option<(
        crate::detect::ScreenState,
        Option<meowo_agent::program_status::BlockedKind>,
    )> {
        self.program.lock().ok()?.session_state()
    }

    /// 诊断用：自报记录、探测应答与认屏幕分歧。
    fn program_diagnostics(&self) -> ProgramDiagnosticsDto {
        let last_probe_ms = self.last_probe_ms.load(Ordering::Acquire);
        ProgramDiagnosticsDto {
            records: self.program_records(),
            probe_replies: self.probe_replies.load(Ordering::Acquire),
            last_probe_ms: (last_probe_ms > 0).then_some(last_probe_ms),
            screen_override_rule: self.screen_blocked_rule.lock().ok().and_then(|rule| *rule),
            screen_overrides: self.screen_overrides.load(Ordering::Acquire),
            main_idle_rule: self
                .main_idle
                .lock()
                .ok()
                .and_then(|held| held.map(|(det, _)| det.rule_id)),
        }
    }

    /// 诊断用：全部自报记录。
    fn program_records(&self) -> Vec<ProgramRecordDto> {
        let Ok(program) = self.program.lock() else {
            return Vec::new();
        };
        program
            .records()
            .into_iter()
            .map(|(id, record)| ProgramRecordDto {
                id: id.to_string(),
                state: record.state.as_str(),
                kind: record.kind.map(|kind| kind.as_str()),
                progress: record.progress,
                app: program.app_of(id).map(str::to_string),
                title: record.title.clone(),
                msg: record.msg.clone(),
                updated_ms: record.updated_ms,
            })
            .collect()
    }

    /// 取末屏快照（行 + 标题）。锁内只做 grid 逐行导出，不跑规则。
    fn snapshot(&self) -> Option<crate::detect::ScreenSnapshot> {
        let parser = self.parser.as_ref()?.lock().ok()?;
        let screen = parser.screen();
        let (_, cols) = screen.size();
        let lines: Vec<String> = screen.rows(0, cols).collect();
        let callbacks = parser.callbacks();
        Some(
            crate::detect::ScreenSnapshot::new(lines, callbacks.title.clone())
                .with_progress(callbacks.progress.clone()),
        )
    }

    /// 只在发送守卫按需调用，不给 300ms 状态检测热路增加整屏导出。
    fn frame(&self) -> Option<meowo_protocol::ipc::TerminalScreenFrameDto> {
        let parser = self.parser.as_ref()?.lock().ok()?;
        let screen = parser.screen();
        let (rows, cols) = screen.size();
        let (cursor_row, cursor_col) = screen.cursor_position();
        Some(meowo_protocol::ipc::TerminalScreenFrameDto {
            lines: screen.rows(0, cols).collect(),
            cursor_row,
            cursor_col,
            cursor_visible: !screen.hide_cursor(),
            cursor_dim: screen
                .cell(cursor_row, cursor_col)
                .is_some_and(|cell| cell.dim() && !cell.contents().trim().is_empty()),
            cols,
            rows,
        })
    }

    /// 带样式的整屏（手机终端画面用，按需调用，不进检测节拍）。
    fn painted(&self) -> Option<meowo_protocol::ipc::TerminalPaintDto> {
        let parser = self.parser.as_ref()?.lock().ok()?;
        let screen = parser.screen();
        let (rows, cols) = screen.size();
        Some(meowo_protocol::ipc::TerminalPaintDto {
            cols,
            rows,
            data: String::from_utf8_lossy(&screen.contents_formatted()).into_owned(),
            end: self.fed.load(Ordering::Acquire),
        })
    }

    /// 跑一轮检测。`current_end` 是会话此刻的累计输出偏移（[`ManagedPty::output_end`]）。
    /// 返回 Some = 发布状态发生变化。
    fn tick(
        &self,
        current_end: u64,
        now: std::time::Instant,
    ) -> Option<crate::detect::ScreenState> {
        let program_changed = self.program_dirty.swap(false, Ordering::AcqRel);
        // CLI 自报优先（OSC 7501）：有根记录就以它为结论，不等启动宽限、不过防抖——宽限与
        // 防抖防的都是认屏幕的误读，自报没有这个问题。屏幕仍照常扫，只为自动重试行（它
        // 只在屏幕上，报告里没有）。
        if let Some((state, kind)) = self.reported_state() {
            if program_changed || self.scanned_end.load(Ordering::Acquire) != current_end {
                if let Some(snapshot) = self.snapshot() {
                    self.scanned_end.store(current_end, Ordering::Release);
                    if let Ok(mut retry) = self.retry.lock() {
                        *retry = crate::detect::retry_note(&self.provider, &snapshot);
                    }
                    let blocked_rule = if state == crate::detect::ScreenState::Blocked {
                        None
                    } else {
                        match crate::detect::evaluate(&self.provider, &snapshot) {
                            Some(crate::detect::Evaluation::Publish(det))
                                if det.state == crate::detect::ScreenState::Blocked
                                    && det.visible =>
                            {
                                Some(det.rule_id)
                            }
                            _ => None,
                        }
                    };
                    if let Ok(mut candidate) = self.screen_blocked_candidate.lock() {
                        *candidate = match (*candidate, blocked_rule) {
                            (Some((rule, since)), Some(seen)) if rule == seen => Some((rule, since)),
                            (_, seen) => seen.map(|rule| (rule, now)),
                        };
                    }
                    if let Ok(mut main_idle) = self.main_idle.lock() {
                        let seen = (state == crate::detect::ScreenState::Working)
                            .then(|| crate::detect::evaluate_reported_working(&self.provider, &snapshot))
                            .flatten();
                        *main_idle = match (*main_idle, seen) {
                            // 否决项命中：主回合确实在跑，立即撤销，不等迟滞。
                            (_, Some(det)) if det.state == crate::detect::ScreenState::Working => None,
                            (_, Some(det)) => Some((det, None)),
                            // 自报不再是 working：立即撤销（新回合开始或回合结束都由自报说了算）。
                            _ if state != crate::detect::ScreenState::Working => None,
                            (Some((det, None)), None) => Some((det, Some(now))),
                            (Some((det, Some(since))), None)
                                if now.duration_since(since) < MAIN_IDLE_RELEASE =>
                            {
                                Some((det, Some(since)))
                            }
                            _ => None,
                        };
                    }
                }
            }
            // 候选等人框停留够久才生效（屏幕没变就一直是同一个框）。
            let screen_blocked = self.confirm_screen_blocked(now);
            let main_idle = self.main_idle.lock().ok().and_then(|held| held.map(|(det, _)| det));
            let mut debounce = self.debounce.lock().ok()?;
            return match (screen_blocked, main_idle) {
                (Some(_), _) if state != crate::detect::ScreenState::Blocked => {
                    debounce.publish_screen_blocked()
                }
                (_, Some(det)) => {
                    let changed =
                        debounce.observe(&crate::detect::Evaluation::Publish(det), now);
                    if changed == Some(crate::detect::ScreenState::Idle) {
                        eprintln!(
                            "[osc7501] main-turn-idle provider={} rule={}",
                            self.provider, det.rule_id
                        );
                    }
                    changed
                }
                _ => debounce.publish_reported(state, kind),
            };
        }
        // 没有自报：分歧记号作废，规则照常全权判定。
        if let Ok(mut rule) = self.screen_blocked_rule.lock() {
            *rule = None;
        }
        if let Ok(mut candidate) = self.screen_blocked_candidate.lock() {
            *candidate = None;
        }
        if let Ok(mut main_idle) = self.main_idle.lock() {
            *main_idle = None;
        }
        // parser 为 None 即无规则集（门在构造时，见字段注释），snapshot() 会返回 None，
        // 这里不必再判 provider。
        if now.duration_since(self.started_at) < DETECT_STARTUP_GRACE {
            return None;
        }
        let pending = self
            .debounce
            .lock()
            .map(|debounce| debounce.pending())
            .unwrap_or(false);
        // program_changed 且走到这里 = CLI 刚把记录清空：发布值还挂着自报的结论，必须
        // 立刻按屏幕重判，不能等下一块输出。
        if !pending && !program_changed && self.scanned_end.load(Ordering::Acquire) == current_end {
            return None;
        }
        let snapshot = self.snapshot()?;
        self.scanned_end.store(current_end, Ordering::Release);
        if let Ok(mut retry) = self.retry.lock() {
            *retry = crate::detect::retry_note(&self.provider, &snapshot);
        }
        let eval = crate::detect::evaluate(&self.provider, &snapshot)?;
        self.debounce.lock().ok()?.observe(&eval, now)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct TerminalSize {
    pub(crate) cols: u16,
    pub(crate) rows: u16,
}

impl TerminalSize {
    pub(crate) const fn new(cols: u16, rows: u16) -> Self {
        Self { cols, rows }
    }
}

/// 首帧前光标位置探测的代答：TUI 只要一个基准值（见 StartupProbeScanner）。
const CURSOR_REPORT: &[u8] = b"\x1b[1;1R";

/// PTY reader 单趟流的前半段:分发与 backlog 之前对每个读块必须且只能做一次的事。
/// 抽成独立结构是为了让真机探针(tms 系列 ignored 测试)与生产走同一份代码。
///
/// 顺序有讲究:
/// 1. 先摘 OSC 7501(StatusFilter):探测的应答必须赶在前端 xterm 答 DA1(`ESC[c`,探测后
///    紧跟着发)之前到达,否则 CLI 判定终端不支持——这里在分发前就入队,天然更早;没有对话窗、
///    手机或外部终端挂着的后台会话照样有人答。报告记进 ScreenProbe,字节不外流。
/// 2. 私有模式开关:只在 TUI 启动时发一次,淘汰出 backlog 后任何基于快照的重扫都看不到。
/// 3. 首帧前的光标位置探测代答(StartupProbeScanner):任何基于快照/回放的重扫都可能把同一个
///    查询答第二遍,多出的应答会落进 agent 输入框。
/// 4. 喂屏幕状态机(纯内存解析,锁只与低频的检测节拍争用)。放在 backlog 之外:它不参与
///    偏移/回放语义,坏了也只影响状态角标。parser 为 None(provider 无规则集)时跳过。
struct ReaderFront {
    probe_scanner: StartupProbeScanner,
    mode_tracker: ModeTracker,
    status_filter: meowo_agent::program_status::StatusFilter,
    status_events: Vec<meowo_agent::program_status::StreamEvent>,
}

impl ReaderFront {
    fn new() -> Self {
        Self {
            probe_scanner: StartupProbeScanner::new(),
            mode_tracker: ModeTracker::new(),
            status_filter: meowo_agent::program_status::StatusFilter::new(),
            status_events: Vec::new(),
        }
    }

    /// 处理一个读块,返回要进 backlog 并分发的字节;None = 这块没有要分发的字节。
    /// 代答一律 try_send:不阻塞 reader;队列满(128 条积压)说明子进程根本不读输入,
    /// 丢一条代答无关大局——那种进程连首帧都不会有人等到。
    fn process<'a>(
        &mut self,
        managed: &ManagedPty,
        chunk: &'a [u8],
    ) -> Option<std::borrow::Cow<'a, [u8]>> {
        let raw = self.status_filter.feed(chunk, &mut self.status_events);
        if !self.status_events.is_empty() {
            let replies = managed
                .probe
                .record_program_events(std::mem::take(&mut self.status_events));
            for _ in 0..replies {
                let _ = managed
                    .input_tx
                    .try_send(meowo_agent::program_status::PROBE_REPLY.to_vec());
            }
        }
        if raw.is_empty() {
            return None;
        }
        self.mode_tracker.feed(&raw);
        managed.modes.store(self.mode_tracker.bits(), Ordering::Release);
        // 首帧前:扫描并把已代答的探测从流中摘除(下游 DsrFilter/xterm 看不到已答的查询就
        // 不可能再答第二遍),疑似探测前缀暂存到下一读。首帧后:零拷贝直通。
        let data = if self.probe_scanner.painted() {
            raw
        } else {
            let (cleaned, probes) = self.probe_scanner.feed(&raw);
            for _ in 0..probes {
                let _ = managed.input_tx.try_send(CURSOR_REPORT.to_vec());
            }
            std::borrow::Cow::Owned(cleaned)
        };
        if data.is_empty() {
            return None;
        }
        if let Some(parser) = managed.probe.parser.as_ref() {
            if let Ok(mut parser) = parser.lock() {
                parser.process(&data);
                managed.probe.fed.fetch_add(data.len() as u64, Ordering::Release);
            }
        }
        Some(data)
    }
}

struct ManagedPty {
    session_id: AtomicI64,
    /// Option 是给收尾用的：ClosePseudoConsole（drop）让 conhost 退出、释放资源。
    /// 注意它**不能**唤醒已阻塞的 reader（本机实证），所以收尾从不等 reader。None = 已关闭。
    master: Mutex<Option<Box<dyn MasterPty + Send>>>,
    /// 收尾只许跑一次：waiter（轮询到进程退出）与 reader（万一真的 EOF）都会尝试触发。
    finalized: AtomicBool,
    /// PTY 输入的有界队列入口；对 ConPTY 管道的阻塞写全部由独立 writer 线程承担。
    /// 子进程不读 stdin 时管道写会**无限期阻塞**，绝不能发生在 write() 的调用线程上
    /// （它可能是 IPC/blocking 池线程，历史上还是主线程——一次卡住就冻结整应用）。
    /// 队满由 write() 的有界等待兜住；writer 线程写失败即退出并丢弃 rx，之后 try_send
    /// 以 Disconnected 快速失败。
    input_tx: mpsc::SyncSender<Vec<u8>>,
    child: Mutex<Box<dyn portable_pty::Child + Send + Sync>>,
    /// spawn 后立刻捕获的子进程 pid。杀子孙树按它查快照——绝不能事后再 lock child 拿
    /// process_id：child 锁可能被卡死的收尾长持（历史死锁教训见 reap_child 注释）。
    child_pid: Option<u32>,
    /// 本会话的 ConPTY 宿主（conhost）pid：openpty 前后差集捕获（见 start_spawned），
    /// 非 Windows / 捕获失败为 None。升级链最后一档与退出清理的锤子——对僵死的 conhost
    /// 而言 ClosePseudoConsole 永不返回，直接 TerminateProcess 它才能解除挂在 ConPTY
    /// 内核管道上的等待（实拍等价于任务管理器手杀 conhost，agent 随之真正可杀）。
    conhost_pid: Option<u32>,
    /// 「结束会话」的请求时刻。waiter 据此升级强杀：TerminateProcess 对卡死在 ConPTY
    /// 内核 I/O 的进程会**静默无效**（portable-pty 0.9 的 kill 恒返回 Ok，不代表进程真死），
    /// 只等 try_wait 的话收尾永不触发，UI 永远「运行中」。只记首次，重复点击不重置计时。
    stop_requested_at: Mutex<Option<std::time::Instant>>,
    backlog: Mutex<VecDeque<u8>>,
    /// 自 PTY 启动以来累计输出的字节位置；与 backlog 锁内更新，供快照和实时帧去重排序。
    output_end: AtomicU64,
    subscribers: Mutex<Vec<AttachSubscriber>>,
    /// 屏幕检测状态（终端仿真 + 防抖）。见 [`ScreenProbe`]。
    probe: ScreenProbe,
    /// 最近一次生效的 PTY 尺寸（cols<<16|rows 打包，0 = 尚未设置）。resize 的同值短路用：
    /// 前端切换视图/多视图并存时会重复下发同一尺寸，不短路的话每次都是一发 SIGWINCH、
    /// TUI 整屏重排 + 屏幕状态机扫描位点清零。
    last_size: AtomicU32,
    /// 输出流里此刻开着的 DEC 私有模式位图（位序 = [`ModeTracker::TRACKED`] 下标），
    /// 由 reader 线程单趟维护，snapshot 无锁读取。用途见 DTO `modes` 字段注释。
    modes: AtomicU32,
}

/// 一个在线的外部同步终端（attach 客户端）。pid 是客户端上报的自身进程号，供查重
/// 路径反查宿主终端窗口做精确聚焦；旧 reporter 不上报 → None。
struct AttachSubscriber {
    id: u64,
    pid: Option<u32>,
    tx: mpsc::Sender<Vec<u8>>,
}

/// [`PtyBroker::external_viewer`] 的判定结果。在线判定与激活目标必须在同一次订阅表
/// 锁内取齐——拆成两次调用（先问在不在、再问 pid）时，detach 的 retain 可以恰好插在
/// 中间，把新 reporter 的会话误判成「有订阅但没 pid」的旧 reporter，走错兜底路径。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExternalViewer {
    /// 无在线外部视图（或会话不存在）。
    None,
    /// 有在线视图但都没上报 pid（旧 reporter）。
    Legacy,
    /// 最近注册且上报了 pid 的在线视图。
    Pid(u32),
}

/// [`PtyBroker::screen_states`] 的单条取值：已发布的屏幕状态 + 它是否来自无规则命中的
/// 回退（detect.rs `FALLBACK_RULE_ID`）。回退 idle 是「什么都没认出来」而不是「确认空闲」，
/// 活动态与 tab 判定都必须忽略这类回退，否则 CLI 改版就会把运行中的会话误认成等输入。
#[derive(Debug, Clone, Copy)]
pub(crate) struct ScreenSight {
    pub(crate) state: &'static str,
    pub(crate) fallback: bool,
    /// 屏幕上正挂着的自动重试（见 detect::retry_note）。与 state 同一轮扫描得出。
    pub(crate) retry: Option<crate::detect::ScreenRetry>,
    /// 这个结论从哪来：CLI 自报 / 认屏幕规则 / 回退。诊断与前端判断卡片时机用。
    pub(crate) source: crate::detect::ScreenSource,
    /// CLI 自报 blocked 时的原因（"permission" / "question" / "auth"），其余为 None。
    pub(crate) blocked_kind: Option<&'static str>,
}

/// 对话通道在线的会话，托管终端的画面不参与状态判定。同一会话同时挂着对话进程和托管终端时
/// （重复接管，实拍 kimi 会话 3591：ACP 回合跑了十几分钟，接回同一会话的终端一直停在输入框
/// 报 idle），画面说的是那个闲着的终端，不是在跑的对话进程；屏幕 idle 又压过库里的 running，
/// 侧栏就把在跑的会话显示成等你。对话会话的状态以宿主落库为准。
fn without_chat_hosted(
    mut states: HashMap<i64, ScreenSight>,
    chat_hosted: impl Fn(i64) -> bool,
) -> HashMap<i64, ScreenSight> {
    states.retain(|sid, _| !chat_hosted(*sid));
    states
}

/// 诊断用：OSC 7501 的整体情况（[`PtyBroker::program_diagnostics`]）。
#[derive(Debug, Clone, Default, serde::Serialize)]
pub(crate) struct ProgramDiagnosticsDto {
    pub(crate) records: Vec<ProgramRecordDto>,
    /// 应答过几次探测；为 0 而 CLI 版本又够新，说明探测没到 reader（排查起点）。
    pub(crate) probe_replies: u32,
    pub(crate) last_probe_ms: Option<i64>,
    /// 此刻认屏幕压过自报的规则（自报不是 blocked、屏幕上却确凿是等人的框）。
    pub(crate) screen_override_rule: Option<&'static str>,
    /// 这种分歧出现过几次。
    pub(crate) screen_overrides: u32,
    /// 此刻把自报 working 改判为主回合空闲的规则（只剩后台任务时）。发布来源是 rules 而自报
    /// 是 working 时，看它就知道是哪一档改的判（redteam-3：只有 eprintln 时诊断里看不出）。
    pub(crate) main_idle_rule: Option<&'static str>,
}

/// 诊断用：一条 OSC 7501 记录。
#[derive(Debug, Clone, serde::Serialize)]
pub(crate) struct ProgramRecordDto {
    /// "" = 根记录；否则是子记录路径（子代理等）。
    pub(crate) id: String,
    pub(crate) state: &'static str,
    pub(crate) kind: Option<&'static str>,
    pub(crate) progress: Option<u8>,
    /// 子记录没写时已按规范继承祖先。
    pub(crate) app: Option<String>,
    /// 子记录的说明（claude 子代理的任务名写在这里，如「在后台等待 40 秒」）。
    pub(crate) title: Option<String>,
    pub(crate) msg: Option<String>,
    pub(crate) updated_ms: i64,
}

impl ScreenSight {
    /// 回退来源保留给诊断，业务判定只消费确凿屏幕，避免把未知当成等待输入。
    pub(crate) fn confirmed_state(self) -> Option<&'static str> {
        (!self.fallback).then_some(self.state)
    }
}

/// 「运行中 → 空闲/阻塞」的降级转变判定（T-15 高优通道，见 start_screen_detect）。
/// blocked 与 idle 同属「agent 停下来等人」，都要即时上看板；升级（→ working）多由
/// 用户自己敲键盘触发，人就在现场，不值得绕过合流/节流。纯函数，便于单测。
fn is_downgrade(prev: Option<crate::detect::ScreenState>, new: crate::detect::ScreenState) -> bool {
    prev == Some(crate::detect::ScreenState::Working)
        && matches!(
            new,
            crate::detect::ScreenState::Idle | crate::detect::ScreenState::Blocked
        )
}

#[derive(Clone)]
struct CompletedPty {
    data: Vec<u8>,
    start_offset: u64,
    end_offset: u64,
    code: Option<u32>,
    /// 退出是用户要的（点了「结束会话」/ 升级链强制收尾 / Meowo 正在退出）。意外退出的判定
    /// 要排除这些（见 exit_report::is_unexpected_exit）。
    user_stopped: bool,
    /// 入表顺序，淘汰时取最小者。不能按 session id 淘汰：pending 启动失败的条目
    /// 是递减的负数 id，按 id 取 min 会恰好先扔掉最新的失败诊断。
    seq: u64,
}

/// [`CompletedPty::seq`] 的全局递增源。只求单调，跨 broker 共用无妨。
static COMPLETED_SEQ: AtomicU64 = AtomicU64::new(0);

impl AttachState {
    /// PTY 会话退出：吊销它（真实 id）和它那些临时 id 名下的 scoped token。对话宿主签的不在此列
    /// （见 [`AttachState::chat_tokens`]）：同一 id 此刻可能已由对话接手。锁序同
    /// [`PtyBroker::issue_chat_token`]：先 chat_tokens 再 scoped_tokens，签发不会插在两步之间。
    fn revoke_pty_tokens(&self, session_id: i64, temp_ids: &[i64]) {
        // chat 锁中毒也照样吊销终端自己的 token：持锁时只做集合增删，数据不会半截，宁可清干净。
        let chat = self.chat_tokens.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(mut tokens) = self.scoped_tokens.lock() {
            tokens.retain(|token, owner| {
                chat.contains(token) || (*owner != session_id && !temp_ids.contains(owner))
            });
        }
    }
}

struct AttachState {
    endpoint: Mutex<Option<SocketAddr>>,
    /// full token：完整权限凭据，只做两件事——attach（读写任意会话 PTY 帧）与兜底
    /// 所有 reporter 操作。它不出主进程的可信边界：attach 客户端经 discovery 文件
    /// （unix 0600）领取，agent 子进程环境拿的是下面的 scoped token。
    token: String,
    /// 注入 agent 子进程环境的 scoped reporter token（token → 签发时绑定的会话 id；
    /// start_pending 是负数临时 id，resume/重启是真实 id）。第二级凭据：只许认领自己
    /// 那次 launch、只许为自己的会话提交审批，不能 attach 读写 PTY 帧、不能碰其它
    /// 会话。agent 的后代进程（MCP server、postinstall 脚本等）天然继承环境变量，
    /// 泄露面的权限必须收敛到「reporter 为自己会话必须做的事」。PTY 退出即吊销。
    scoped_tokens: Mutex<HashMap<String, i64>>,
    /// 其中由对话宿主签发的那些（[`PtyBroker::issue_chat_token`]）：由签发它的宿主在进程退出时吊销，
    /// PTY 退出收尾不碰。否则「在对话中继续」时终端收尾晚于对话重开，按会话 id 批量清会把刚签给
    /// 对话的 token 一起删掉，工具照样列出、每次调用都认证失败（redteam-1 P1，2026-12-08）。
    chat_tokens: Mutex<HashSet<String>>,
    started: AtomicBool,
    next_subscriber: AtomicU64,
    next_pending: AtomicI64,
    pending: Mutex<HashMap<String, i64>>,
    /// 看板「正在启动」占位卡的原料：临时负 id → 启动元数据。存活期恰好是「PTY 已起、
    /// CLI 还没写库」这段窗口（codex 要到首个 turn 才认领）：start_pending 登记，
    /// 首次 claim 认领 / 启动失败 / PTY 退出三处摘除。session_query 据此把 pending
    /// 启动合成负 id 占位项合入看板查询（见 pending_placeholder_items）。
    pending_launches: Mutex<HashMap<i64, PendingLaunch>>,
    /// launch_token → 新建会话时的启动选项**选择 map**（option id → choice id）。
    /// claim 认领时写进 sessions.launch_args——权限模式等选项是启动参数，不落库的话
    /// resume/接管的重启进程会重置回 CLI 默认（实拍反馈）。
    pending_launch_args: Mutex<HashMap<String, HashMap<String, String>>>,
    /// launch_token → 被接替的旧会话 id（跨 provider 切换）。与 pending_launch_args
    /// 同构：会话行 claim 认领时才存在，接续链也只能在那一刻落库。CLI 起不来 / claim
    /// 不发生时这条暂存自然过期，旧会话**不会**被错误标记为已接替——这是切换失败的
    /// 关键防线（用户仍可 resume 回旧引擎）。
    pending_lineage: Mutex<HashMap<String, i64>>,
    bindings: Mutex<HashMap<i64, i64>>,
    approvals: Mutex<HashMap<String, PendingApproval>>,
    /// 显式注册的 GUI 审批消费者。窗口存在/可见不等于已经订阅了目标 session。
    /// 键分两族：桌面对话窗的租约（前端自取 id）与远程桥的 `remote:` 前缀租约
    /// （remote.rs 在服务端强制加前缀，两族互不可冒充）。远端租约带 TTL
    /// （[`REMOTE_CONSUMER_TTL_MS`]）：手机切后台/被杀不会走 unregister，残留
    /// 租约会压制桌面召唤并让审批静默空等 300s；桌面租约不设 TTL——窗口销毁
    /// 兜底（release_desktop_consumers）已覆盖它的残留形态，语义不动。
    approval_consumers: Mutex<HashMap<String, ConsumerLease>>,
    /// 已自动放行、等用户处理的 AskUserQuestion 题面（session_id → (题面, 入表时刻)）。
    ///
    /// `interactive-question` 事件是 fire-and-forget：对话窗冷启动要 1~2s，而 emit
    /// 在切窗后微秒级发出，此刻没有任何监听者，Tauri 的 emit **不排队不重放**——事件
    /// 就此消失，用户面对一扇没有题面卡的窗口。常规审批靠「入表 + 等消费者注册 + 前端
    /// 400ms 轮询」两道保险兜住同一问题；这条路径为了让 TUI 表单零延迟出现，刻意不等
    /// 消费者，那就更不能把入表也一起丢。
    interactive_questions: Mutex<HashMap<i64, (ApprovalRequest, i64)>>,
    /// RuntimeRequest 的短期回答收据：另一客户端重试同一回答时按成功处理，不再送进 Agent。
    runtime_request_receipts: Mutex<HashMap<String, RuntimeRequestReceipt>>,
    app: Mutex<Option<tauri::AppHandle>>,
}

struct PendingApproval {
    request: ApprovalRequest,
    response: mpsc::Sender<ApprovalDecision>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RuntimeResponseOutcome {
    Delivered,
    ReceiptReplay,
}

#[derive(Clone)]
struct RuntimeRequestReceipt {
    request: ApprovalRequest,
    choice: Option<String>,
    status: meowo_protocol::runtime_request::RuntimeRequestStatus,
    reason: String,
    at: i64,
}

const RUNTIME_REQUEST_RECEIPT_TTL_MS: i64 = 600_000;
const RUNTIME_REQUEST_RECEIPT_LIMIT: usize = 64;

fn approval_decision_for_choice(
    request: &ApprovalRequest,
    choice: &str,
) -> Result<ApprovalDecision, String> {
    match choice {
        "allow_once" => Ok(ApprovalDecision::Allow),
        "deny" => Ok(ApprovalDecision::Deny),
        value if value.starts_with("deny:") => {
            let reason = value["deny:".len()..].trim();
            Ok(if reason.is_empty() {
                ApprovalDecision::Deny
            } else {
                ApprovalDecision::DenyWith(reason.to_string())
            })
        }
        value if value.starts_with("suggestion:") => {
            let index = value["suggestion:".len()..]
                .parse::<usize>()
                .map_err(|_| "无效的审批选项")?;
            let suggestion = request
                .permission_suggestions
                .get(index)
                .cloned()
                .ok_or("审批选项已失效")?;
            Ok(ApprovalDecision::AllowWithPermissions(vec![suggestion]))
        }
        "pass" if request.tool_name == "AskUserQuestion" => Ok(ApprovalDecision::Pass),
        value if value.starts_with("answers:") => {
            if request.tool_name != "AskUserQuestion" {
                return Err("无效的审批选项".into());
            }
            let answers = serde_json::from_str::<serde_json::Value>(&value["answers:".len()..])
                .ok()
                .and_then(|v| v.as_object().cloned())
                .filter(|answers| answers_match_questions(&request.input, answers))
                .ok_or("无效的审批选项")?;
            Ok(ApprovalDecision::Answer(answers))
        }
        _ => Err("无效的审批选项".into()),
    }
}

fn runtime_request_kind(
    request: &ApprovalRequest,
) -> Option<meowo_protocol::runtime_request::RuntimeRequestKind> {
    use meowo_protocol::runtime_request::RuntimeRequestKind;
    // ACP 的权限请求（acp/session.rs）由宿主自己持有回复通道，不依赖插件的 broker 声明：
    // kimi 走 hook 时没有 broker_approval，但对话界面下的权限卡必须能答。
    if request.request_id.starts_with(crate::acp::REQUEST_PREFIX) {
        return Some(RuntimeRequestKind::Approval);
    }
    let plugin = meowo_agent::registry::by_id(&request.provider)?;
    if request.tool_name == "AskUserQuestion" {
        plugin.broker_question().map(|_| RuntimeRequestKind::Question)
    } else {
        plugin.broker_approval().map(|_| RuntimeRequestKind::Approval)
    }
}

fn runtime_request_supported(request: &ApprovalRequest) -> bool {
    runtime_request_kind(request).is_some()
}

fn runtime_request_dto(
    request: ApprovalRequest,
    broker_live: bool,
) -> Option<meowo_protocol::runtime_request::RuntimeRequestDto> {
    use meowo_protocol::runtime_request::{RuntimeRequestDto, RuntimeRequestKind};
    match runtime_request_kind(&request)? {
        RuntimeRequestKind::Question => Some(RuntimeRequestDto::broker_question(request, broker_live)),
        RuntimeRequestKind::Approval => Some(RuntimeRequestDto::broker_approval(request, broker_live)),
        // Prompt 只由前端屏幕识别构造；broker 的 ApprovalRequest 没有这条来源。
        RuntimeRequestKind::Prompt => None,
    }
}

/// 一次 pending 启动的占位元数据（见 [`AttachState::pending_launches`]）。看板占位卡
/// 只画得出 provider 图标与工作目录，故只留这三样；started_at 兼作卡片的排序时间。
#[derive(Debug, Clone)]
pub(crate) struct PendingLaunch {
    pub(crate) provider: String,
    pub(crate) cwd: Option<String>,
    pub(crate) started_at: i64,
}

/// broker 凭据级别。鉴权一律 default-deny：[`PtyBroker::token_level`] 解不出级别的
/// token（未知、锁中毒）在所有入口都被拒绝，不存在「级别缺失按全权限放行」的路径。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokenLevel {
    /// 进程内持有的完整凭据：attach（读写任意会话 PTY 帧）与一切 reporter 操作。
    Full,
    /// 注入 agent 环境的 reporter 凭据，值为签发时绑定的会话 id（临时负 id 或真实 id）。
    /// 只允许 Claim 自己那次 launch、为自己会话提交 Approval。
    Scoped(i64),
}

/// 远端审批消费者租约的保鲜期。手机端（useApprovalChannel 远程模式）每 20s 重注册
/// 续约，60s = 三个续约周期都缺席才判死——网络抖动不误杀，锁屏/关页 1 分钟内桌面
/// 召唤恢复。
const REMOTE_CONSUMER_TTL_MS: i64 = 60_000;

/// 远端消费者的 id 前缀。由 remote.rs 的桥接臂在**服务端**强制添加：桌面端无法
/// 伪造远端身份，远端也无法冒充桌面租约。
pub(crate) const REMOTE_CONSUMER_PREFIX: &str = "remote:";

/// 审批消费者租约：哪条会话 + 最近一次注册/续约时刻。
struct ConsumerLease {
    session_id: i64,
    seen_ms: i64,
}

fn is_remote_consumer(consumer_id: &str) -> bool {
    consumer_id.starts_with(REMOTE_CONSUMER_PREFIX)
}

/// 租约是否仍然有效：桌面租约恒新鲜（无 TTL），远端租约按 TTL 判定。纯函数供单测。
fn consumer_lease_fresh(consumer_id: &str, seen_ms: i64, now_ms: i64) -> bool {
    !is_remote_consumer(consumer_id) || now_ms.saturating_sub(seen_ms) <= REMOTE_CONSUMER_TTL_MS
}

/// 「此刻正被注视」比「租约还有效」严格得多。远端心跳 20s 一发,租约 60s 才过期——
/// 这段差是**给审批领卡留的宽限**(手机锁屏 60s 内切回仍能批),但拿去抑制桌面 toast
/// 就错了:手机装兜里 20-60s,人根本没在看,桌面却被压着不弹「等你回复」。故 viewed
/// 信号用 1.5×心跳(30s)判活:漏一次心跳就不再算「在看」,jitter 不误伤活跃手机。
const REMOTE_CONSUMER_VIEWING_MS: i64 = 30_000;

fn consumer_lease_viewing(consumer_id: &str, seen_ms: i64, now_ms: i64) -> bool {
    !is_remote_consumer(consumer_id) || now_ms.saturating_sub(seen_ms) <= REMOTE_CONSUMER_VIEWING_MS
}

#[derive(Clone)]
pub(crate) struct PtyBroker {
    sessions: Arc<Mutex<HashMap<i64, Arc<ManagedPty>>>>,
    /// chat 窗此刻正在展示终端视图的会话 id（0 = 没有）。emitter 只对它做 base64 + emit：
    /// pty-output 只有一个消费者（chat 窗的 ManagedTerminal，单实例），其余托管会话的
    /// 实时帧发出去也只是在 JS 侧被 sessionId 过滤丢弃——N 个并发会话齐跑时，白付的
    /// 编码与 WebView2 IPC 正好是压垮前端的那部分。切换会话由前端重新注册 + 快照全量
    /// 补齐（rearm 的既有机制），不漏字节。
    viewed_session: Arc<AtomicI64>,
    /// 已登记、但还在锁外 openpty+spawn 的会话（纯集合，值无语义）。冷启动叠加杀软扫描时
    /// spawn 可达数秒，绝不能用 sessions 锁跨过它——snapshot/write/resize/stop 都是主线程
    /// 上的同步 Tauri 命令，持锁期间它们全部排队，一个会话冷启动卡顿就冻结整应用。
    /// 占位只承担「防重复启动」语义：读路径把它当作尚未运行——snapshot 回 inactive 空帧
    /// （与启动前一致，前端本就在等 start 返回），write/resize/stop 按「未运行」快速失败。
    starting: Arc<Mutex<HashSet<i64>>>,
    /// GUI 退出时置位。shutdown 先置位再抢 sessions 锁 drain；start 登记前在同一把锁内
    /// 复核它——「spawn 完成时 shutdown 已 drain 完」的会话必须当场杀掉，不能塞回表里孤儿化。
    shutting_down: Arc<AtomicBool>,
    completed: Arc<Mutex<HashMap<i64, CompletedPty>>>,
    attach: Arc<AttachState>,
    /// 屏幕检测节拍线程只起一次（幂等门）。
    detect_started: Arc<AtomicBool>,
}

impl PtyBroker {
    /// 生产构造：token 生成 fail-closed——OS RNG 不可用时返回错误，由调用方拒绝启动
    /// （见 [`random_token`]）。测试走 [`Default`]（测试环境 RNG 恒可用）。
    pub(crate) fn new() -> Result<Self, String> {
        Ok(Self::with_token(random_token()?))
    }

    fn with_token(token: String) -> Self {
        Self {
            sessions: Arc::new(Mutex::new(HashMap::new())),
            viewed_session: Arc::new(AtomicI64::new(0)),
            starting: Arc::new(Mutex::new(HashSet::new())),
            shutting_down: Arc::new(AtomicBool::new(false)),
            completed: Arc::new(Mutex::new(HashMap::new())),
            detect_started: Arc::new(AtomicBool::new(false)),
            attach: Arc::new(AttachState {
                endpoint: Mutex::new(None),
                token,
                scoped_tokens: Mutex::new(HashMap::new()),
                chat_tokens: Mutex::new(HashSet::new()),
                started: AtomicBool::new(false),
                next_subscriber: AtomicU64::new(1),
                next_pending: AtomicI64::new(-1),
                pending: Mutex::new(HashMap::new()),
                pending_launches: Mutex::new(HashMap::new()),
                pending_launch_args: Mutex::new(HashMap::new()),
                pending_lineage: Mutex::new(HashMap::new()),
                bindings: Mutex::new(HashMap::new()),
                approvals: Mutex::new(HashMap::new()),
                approval_consumers: Mutex::new(HashMap::new()),
                interactive_questions: Mutex::new(HashMap::new()),
                runtime_request_receipts: Mutex::new(HashMap::new()),
                app: Mutex::new(None),
            }),
        }
    }
}

impl Default for PtyBroker {
    fn default() -> Self {
        // 测试便利构造；生产路径走 new() —— token 生成失败必须能向上报错拒绝启动，
        // 而 Default 无法返回 Result。这里同样不做弱随机回退：直接 panic。
        Self::with_token(
            random_token()
                .unwrap_or_else(|e| panic!("PTY broker token 生成失败（OS RNG 不可用）: {e}")),
        )
    }
}

/// `start` 的 panic 兜底：armed 状态下 Drop 摘掉 starting 占位（背景见 `start` 调用点注释）。
/// 锁中毒按全仓统一策略 into_inner 恢复——占位清理是幂等收尾，中毒不该连它一起带走。
struct StartPlaceholderGuard<'a> {
    broker: &'a PtyBroker,
    session_id: i64,
    armed: bool,
}

impl Drop for StartPlaceholderGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            let mut starting = self
                .broker
                .starting
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            starting.remove(&self.session_id);
        }
    }
}

/// 从 ANSI 输出流里提取人能读的尾部文本：剥掉 CSI/OSC 转义与控制字符，
/// 取非空行的最后一段，限长 `max_chars`。给「Agent 秒退」的报错信息用。
fn readable_tail(data: &[u8], max_chars: usize) -> String {
    // 先按字节剥转义（UTF-8 多字节原样保留，最后统一解码——逐字节转 char 会把中文拆成乱码）。
    let mut bytes: Vec<u8> = Vec::with_capacity(data.len().min(4096));
    let mut i = 0;
    while i < data.len() {
        let byte = data[i];
        if byte == 0x1b {
            i += 1;
            match data.get(i) {
                Some(b'[') => {
                    i += 1;
                    while i < data.len() && !(0x40..=0x7e).contains(&data[i]) {
                        i += 1;
                    }
                }
                Some(b']') => {
                    i += 1;
                    while i < data.len() && data[i] != 0x07 && data[i] != 0x1b {
                        i += 1;
                    }
                }
                _ => {}
            }
            i += 1;
            continue;
        }
        if byte == b'\n' || byte >= 0x20 && byte != 0x7f || byte >= 0x80 {
            bytes.push(byte);
        }
        i += 1;
    }
    // GBK 三级解码（严格 UTF-8 → GBK → lossy）：中文 Windows 的 agent/工具输出常见 GBK，
    // 无脑 lossy 会把秒退原因整屏刷成 U+FFFD。与文件查看器同一份口径（fsutil::decode_text_bytes）。
    let text = crate::fsutil::decode_text_bytes(&bytes);
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let tail = lines
        .into_iter()
        .rev()
        .take(3)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join(" · ");
    let mut out: String = tail.chars().take(max_chars).collect();
    if out.len() < tail.len() {
        out.push('…');
    }
    out
}

/// 收尸：拿 exit code，进程还活着就先杀。**不许无条件阻塞 wait**——EOF 触发的收尾里
/// 子进程可能并没退出（conhost 先死而 agent 卡死），阻塞 wait 会拿着 child 锁永久不还，
/// stop()/shutdown() 全在这把锁上排队，表现为「结束会话」点了没反应、退出应用卡住。
/// EOF 后终端流已死，画面与输入都永远回不来，还活着的子进程只是僵尸，杀掉是唯一出路。
fn reap_child(child: &mut (dyn portable_pty::Child + Send + Sync)) -> Option<u32> {
    reap_child_within(
        child,
        std::time::Duration::from_millis(500),
        std::time::Duration::from_secs(2),
    )
}

/// `grace`：EOF 与退出之间的正常宽限；`kill_wait`：kill 后等退出码的上限。
/// kill 后**绝不调无限阻塞的 wait()**——TerminateProcess 对卡死在 ConPTY 内核 I/O 的进程
/// 会静默无效（portable-pty 0.9 的 kill 恒返回 Ok），wait 会拿着 child 锁永久不还，
/// stop()/shutdown() 全在这把锁上排队。超时拿不到退出码就返回 None：
/// 一个退出码不值得拿整个收尾路径陪葬。
fn reap_child_within(
    child: &mut (dyn portable_pty::Child + Send + Sync),
    grace: std::time::Duration,
    kill_wait: std::time::Duration,
) -> Option<u32> {
    // EOF 与进程退出之间存在正常的毫秒级窗口（unix 上关掉 tty 的进程还在收尾）：
    // 先宽限轮询一小段，能等到就拿真实退出码。waiter 路径 try_wait 确认过退出，首轮即返回。
    let deadline = std::time::Instant::now() + grace;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status.exit_code()),
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            // 宽限到点还活着（或 try_wait 出错拿不到结论）：kill 后有限轮询收尸。
            // 正常被杀的进程毫秒级就能等到退出码；等不到的是内核态僵尸，放弃。
            _ => {
                let _ = child.kill();
                let kill_deadline = std::time::Instant::now() + kill_wait;
                loop {
                    match child.try_wait() {
                        Ok(Some(status)) => return Some(status.exit_code()),
                        _ if std::time::Instant::now() >= kill_deadline => return None,
                        _ => std::thread::sleep(std::time::Duration::from_millis(10)),
                    }
                }
            }
        }
    }
}

/// [`offer_with_deadline`] 的结果：调用方要区分「等不到位」与「接收端已死」——
/// write() 对前者报「输入已积压」、对后者报「通道已关闭」；reader 对两者都只是丢帧。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Offer {
    Sent,
    TimedOut,
    Disconnected,
}

/// 有界等待入队：队满时最多等 `wait`，到点放弃。**绝不阻塞 send**——有界通道的
/// 阻塞 send 会把接收端的停滞原样反压到调用线程（输入侧的教训见 ManagedPty::input_tx，
/// 输出侧的教训见 reader 的 emit 投递点）。
fn offer_with_deadline<T>(tx: &mpsc::SyncSender<T>, item: T, wait: std::time::Duration) -> Offer {
    let deadline = std::time::Instant::now() + wait;
    let mut item = item;
    loop {
        item = match tx.try_send(item) {
            Ok(()) => return Offer::Sent,
            Err(mpsc::TrySendError::Disconnected(_)) => return Offer::Disconnected,
            Err(mpsc::TrySendError::Full(item)) => item,
        };
        if std::time::Instant::now() >= deadline {
            return Offer::TimedOut;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
}

/// [`PtyBroker::write`] 的输入积压错误（有界等待超时）。attach 输入循环靠它区分
/// 「临时积压」与「会话真没了」：前者丢帧继续转发，后者才断开镜像连接。
pub(crate) const INPUT_BACKLOGGED: &str = "Agent 未在读取输入，输入已积压，请稍后重试";

/// [`PtyBroker::resize`] 的尺寸通道忙错误（master 锁有界等待超时）。与积压同理属临时
/// 状态，attach 循环对它同样只跳过本帧。
pub(crate) const RESIZE_BUSY: &str = "PTY 尺寸通道忙（可能已僵死），本次调整跳过";

/// 「结束会话」的升级档位。时间轴：stop 请求 → [`STOP_KILL_TREE_AFTER`] 仍活 →
/// 杀子孙树 + 关伪终端 → 共 [`STOP_FORCE_FINALIZE_AFTER`] 仍活 → 强制收尾。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StopStage {
    Wait,
    KillTree,
    ForceFinalize,
}

const STOP_KILL_TREE_AFTER: std::time::Duration = std::time::Duration::from_secs(1);
const STOP_FORCE_FINALIZE_AFTER: std::time::Duration = std::time::Duration::from_secs(3);

/// 纯谓词，时间点由调用方注入（waiter 传真实 now，测试传构造的时刻）。
fn stop_stage(stop_requested_at: Option<std::time::Instant>, now: std::time::Instant) -> StopStage {
    let Some(at) = stop_requested_at else {
        return StopStage::Wait;
    };
    let elapsed = now.saturating_duration_since(at);
    if elapsed >= STOP_FORCE_FINALIZE_AFTER {
        StopStage::ForceFinalize
    } else if elapsed >= STOP_KILL_TREE_AFTER {
        StopStage::KillTree
    } else {
        StopStage::Wait
    }
}

/// 有界拿锁：try_lock 轮询到 deadline，拿不到返回 None；中毒锁按全仓策略恢复
/// （确认框同款 into_inner，见 confirm.rs）。
///
/// **保证路径（waiter 升级链、finalize、shutdown）绝不允许无界 `lock()`**——`master`
/// 锁的持有者可能正卡死在 ConPTY syscall 里：conhost 僵死时 ResizePseudoConsole /
/// ClosePseudoConsole 都会永不返回（实拍：外部 attach 的握手 resize 先卡死持锁，
/// 「结束会话」的升级链再无界等锁，waiter 线程陪葬，ForceFinalize 永远轮不到——
/// 0.5.13 仍「结束不了」的直接根因）。
fn lock_within<T>(
    mutex: &Mutex<T>,
    wait: std::time::Duration,
) -> Option<std::sync::MutexGuard<'_, T>> {
    let deadline = std::time::Instant::now() + wait;
    loop {
        match mutex.try_lock() {
            Ok(guard) => return Some(guard),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => return Some(poisoned.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => {}
        }
        if std::time::Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// stop 升级第二档：补刀 + 杀子孙树 + 关伪终端。child 锁只包 kill 那一下，杀树在锁外
/// （按 spawn 时捕获的 child_pid 查即时快照，root 此刻还活着，子孙表可信）。
/// drop master（ClosePseudoConsole）让 conhost 退出——这是解除「卡死在 ConPTY 内核
/// I/O」的唯一杠杆：conhost 一死，挂在管道上的内核等待多半随之解除，TerminateProcess
/// 才能真正生效。
///
/// 本函数在 waiter 线程上同步调用，而 waiter 还要负责推进 ForceFinalize 档，故这里
/// **一步都不许阻塞**：锁全部有界（持有者可能卡死在 ConPTY syscall，见 lock_within），
/// ClosePseudoConsole 丢牺牲线程——conhost 僵死时它同样永不返回，让那根线程带着句柄
/// 躺着（与 reader/writer 同一纪律），换 waiter 的 3s 兜底必定触发。锁拿不到时放弃的
/// 只是「关伪终端」这根杠杆，收尾与 UI 解锁由 ForceFinalize 无条件保证。
fn escalate_stop(managed: &Arc<ManagedPty>) {
    if let Some(mut child) = lock_within(&managed.child, std::time::Duration::from_millis(500)) {
        let _ = child.kill();
    }
    if let Some(pid) = managed.child_pid {
        crate::proc::kill_descendants(pid);
    }
    let cleanup = managed.clone();
    std::thread::spawn(move || {
        if let Some(mut master) = lock_within(&cleanup.master, std::time::Duration::from_secs(5)) {
            drop(master.take());
        }
    });
}

/// PTY 会话的唯一收尾路径：写库、通知看板与对话窗、掐断 attach、释放伪终端。
/// 幂等（finalized 原子门），由两处触发——waiter 轮询到进程退出（主力：Windows ConPTY
/// 在子进程退出后**不会**给 reader EOF，本机实证连 drop master 都唤不醒阻塞中的 read），
/// 以及 reader 万一真读到 EOF。收尾**从不等待 reader**；它若永远阻塞，就带着句柄躺着。
/// 同理**从不无界等锁**：这是「结束必定生效」的最后一档，completed/sessions/emit/写库
/// 必须无条件执行——锁有界、可能卡死的 ConPTY 释放丢牺牲线程（见 lock_within 的实拍）。
/// `forced`：升级链末档的强制收尾（kill 静默无效、等不到真实退出）——事件里带给前端，
/// 让它把「已强制结束，进程可能仍在」与正常退出区分开。
fn finalize_exit(
    broker: &PtyBroker,
    app: &tauri::AppHandle,
    managed: &Arc<ManagedPty>,
    forced: bool,
) {
    if managed.finalized.swap(true, Ordering::AcqRel) {
        return;
    }
    // reap 本身有界（宽限 + kill 后限时收尸，见 reap_child），锁也必须有界：child 锁的
    // 持有者理论上都短持，但保证路径不赌这个——拿不到就放弃退出码，一个退出码不值得
    // 拿整个收尾陪葬（与 reap 内部的原则一脉相承）。
    let code = lock_within(&managed.child, std::time::Duration::from_millis(500))
        .and_then(|mut child| reap_child(child.as_mut()));
    // 是不是用户要的退出：结束会话会先落 stop_requested_at（就地重启也走 stop，另由下面
    // 3s 后是否又被托管兜住），强制收尾只发生在结束会话的升级链末档，退出 Meowo 先置 shutting_down。
    let user_stopped = forced
        || broker.shutting_down.load(Ordering::Acquire)
        || managed
            .stop_requested_at
            .lock()
            .map(|at| at.is_some())
            .unwrap_or(true);
    // 释放伪终端让 conhost 退出。它救不了阻塞的 reader，但能停掉资源。牺牲线程 + 有界
    // 拿锁：conhost 僵死时 ClosePseudoConsole 永不返回，锁的持有者（卡死的 resize）也
    // 永不放手——两种形态都不许把收尾拖死在这一步。
    let cleanup = managed.clone();
    std::thread::spawn(move || {
        if let Some(mut master) = lock_within(&cleanup.master, std::time::Duration::from_secs(5)) {
            drop(master.take());
        }
    });
    let session_id = managed.session_id.load(Ordering::Acquire);
    let final_data = managed
        .backlog
        .lock()
        .map(|backlog| backlog.iter().copied().collect::<Vec<_>>())
        .unwrap_or_default();
    let end_offset = managed.output_end.load(Ordering::Acquire);
    let start_offset = end_offset.saturating_sub(final_data.len() as u64);
    if let Ok(mut completed) = broker.completed.lock() {
        // 退出输出只为诊断与终端回放保留；限制条数，避免长期运行无限增长。
        // 按入表顺序淘汰最旧的一条（见 CompletedPty::seq 注释）。
        if completed.len() >= 24 {
            if let Some(oldest) = completed
                .iter()
                .min_by_key(|(_, entry)| entry.seq)
                .map(|(id, _)| *id)
            {
                completed.remove(&oldest);
            }
        }
        completed.insert(
            session_id,
            CompletedPty {
                data: final_data,
                start_offset,
                end_offset,
                code,
                user_stopped,
                seq: COMPLETED_SEQ.fetch_add(1, Ordering::Relaxed),
            },
        );
    }
    if let Ok(mut sessions) = broker.sessions.lock() {
        if sessions
            .get(&session_id)
            .is_some_and(|current| Arc::ptr_eq(current, managed))
        {
            sessions.remove(&session_id);
        }
    }
    // 必须显式掐断订阅，不能指望「subscribers 随 ManagedPty 一起 drop」：attach 的
    // 服务线程自己持有这个 Arc（等客户端输入），tx 又在 Arc 里——彼此等对方先死，
    // 谁都死不了。结果是外部同步终端在会话结束后永远定格在一片静止画面上。
    // 清掉 tx → 转发线程 rx 断开并关 socket → 客户端收到 EOF 正常退出。
    if let Ok(mut subscribers) = managed.subscribers.lock() {
        subscribers.clear();
    }
    // 会话结束，面板里它开的终端和浏览器一起关（用户要求）。等一会儿再判：就地重启
    // （切模型、接管换参数）也会先走这里退出，紧接着起新进程——那种不算结束，
    // 不能把用户的 dev server 一并杀掉。没认领的临时会话（负 id）一样要关：在信任页
    // 就退出、CLI 秒退时，它名下的面板没有别的地方会收。
    //
    // 同一个 3s 窗口也用来判「CLI 意外退出」（二期 #7）：重启窗口内又被托管上的不算，用户结束的
    // 不算，退出码为 0 或拿不到的不算。临时会话（负 id）没有库行、对话页也认不出它，不报。
    let watcher = broker.clone();
    let panel_app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(3));
        let restarted = watcher.is_managed(session_id);
        if !restarted {
            crate::browser_agent::close_session_panels(&panel_app, session_id);
        }
        if session_id > 0 && crate::exit_report::is_unexpected_exit(code, user_stopped, restarted) {
            if let Some(code) = code {
                crate::exit_report::notify_unexpected_exit(&panel_app, session_id, code);
            }
        }
    });
    if session_id < 0 {
        if let Ok(mut pending) = broker.attach.pending.lock() {
            pending.retain(|_, id| *id != session_id);
        }
        // 占位卡同步撤下：启动中的 CLI 退了，「正在启动」不能赖在看板上。
        if let Ok(mut map) = broker.attach.pending_launches.lock() {
            map.remove(&session_id);
        }
        // 未认领的临时会话也签发过 scoped token，随启动失败一起吊销。
        if let Ok(mut tokens) = broker.attach.scoped_tokens.lock() {
            tokens.retain(|_, owner| *owner != session_id);
        }
        // 负 id（未认领的临时会话）没有库写入，直接发退出事件。app 级 emit：
        // 事件不绑窗口 label（PTY 事件解耦），监听方按 session_id 自行过滤。
        let _ = app.emit(
            "pty-exit",
            PtyExit {
                session_id,
                code,
                forced,
            },
        );
    } else {
        // 托管 PTY 是这个 agent 进程的唯一持有者——它退出，会话就真的结束了。必须主动
        // 收尾：resume 路径已经乐观复活过 DB（prepare_resume），没人回滚的话卡片会一直
        // 假显示「已连接」，直到 pid 判活的宽限窗口过期才自愈。这同时覆盖了「PTY 起来了
        // 但 CLI 秒退（不在 PATH）」——那种情况 start() 返回 Ok，调用方的回滚够不着。
        // 写失败时卡片会假显示「已连接」，靠 pid 判活的宽限窗口自愈；留一条日志方便定位。
        //
        // pty-exit 先于写库发出：对话窗的解锁（按钮卸载、退出遮罩）只看这个事件，而
        // end_session 在库忙（busy_timeout 3s，双实例并发写时是常态）时会把 emit 拖到
        // 秒级——「结束会话」的 UI 反馈没有理由等一笔迟早会自愈的库写入。
        // app 级 emit：不绑窗口 label，监听方按 session_id 过滤。
        let _ = app.emit(
            "pty-exit",
            PtyExit {
                session_id,
                code,
                forced,
            },
        );
        match crate::open_store(&crate::db_path()) {
            Ok(store) => {
                if let Err(error) = store.end_session(session_id, crate::now_ms()) {
                    eprintln!("PTY 退出后回写会话结束状态失败（等待 pid 宽限窗口自愈）: {error}");
                }
            }
            Err(error) => {
                eprintln!("PTY 退出后打开数据库失败（等待 pid 宽限窗口自愈）: {error}");
            }
        }
        // launch token 存续到 PTY 退出（/clear 换代要拿它重认领），此刻随绑定一起清：
        // 先收集本会话名下的临时 id，再按值反查摘掉 pending 里对应的 token。
        let mut temp_ids: Vec<i64> = Vec::new();
        if let Ok(mut bindings) = broker.attach.bindings.lock() {
            bindings.retain(|temp, real| {
                if *real == session_id {
                    temp_ids.push(*temp);
                    return false;
                }
                true
            });
        }
        if !temp_ids.is_empty() {
            if let Ok(mut pending) = broker.attach.pending.lock() {
                pending.retain(|_, id| !temp_ids.contains(id));
            }
        }
        // scoped reporter token 随会话吊销：agent 已退出，凭据不再有任何合法持有者。
        // resume/重启路径的 owner 是真实 id（session_id 本身），start_pending 路径是
        // 上面收集的临时 id，两类一起清。
        broker.attach.revoke_pty_tokens(session_id, &temp_ids);
        crate::watch::emit_board_changed(app, "pty-exit");
    }
}

/// 换代认领是否为嵌套 agent 的误认领（真 → 拒绝换绑，见 [`PtyBroker::handle_reclaim`]）。
/// 仅当「旧行记了 pid + 认领方是别的进程 + 旧进程还活着」三条同时成立才拦；旧行没记 pid
/// 时无从比对，放行维持旧行为。`old_alive` 须同时校验进程名仍是 agent——Windows 会复用
/// pid，无名校验会把「旧会话已死、pid 被无关进程接走」误判成活着而错杀真换代。
/// 认领的会话 id 在本库里查不到（打不开库按「查得到」算，不拦）。单测不碰用户的真库：
/// 用 MISSING_FOR_TEST 指定哪些 id 算查不到。
#[cfg(not(test))]
fn session_missing(session_id: i64) -> bool {
    crate::open_store(&crate::db_path())
        .map(|store| store.session_header(session_id).is_err())
        .unwrap_or(false)
}

#[cfg(test)]
static MISSING_FOR_TEST: std::sync::Mutex<Vec<i64>> = std::sync::Mutex::new(Vec::new());

#[cfg(test)]
fn session_missing(session_id: i64) -> bool {
    MISSING_FOR_TEST
        .lock()
        .is_ok_and(|ids| ids.contains(&session_id))
}

fn nested_claim_hijacks_reclaim(
    claim_pid: u32,
    old_pid: Option<i64>,
    old_alive: impl FnOnce(i64) -> bool,
) -> bool {
    match old_pid {
        Some(old) => i64::from(claim_pid) != old && old_alive(old),
        None => false,
    }
}

/// 旧会话的 transcript 是否声明已接续到新会话（见 `TranscriptSpec::continued_in`）。
/// 两段必须同一 agent；任一环节读不到都按「没有声明」处理，回到 pid 守卫的原判定。
fn agent_declared_continuation(old_sid: i64, new_sid: i64) -> bool {
    let Ok(store) = crate::open_store(&crate::db_path()) else {
        return false;
    };
    let (Ok(old), Ok(new)) = (store.session_header(old_sid), store.session_header(new_sid)) else {
        return false;
    };
    if old.provider != new.provider {
        return false;
    }
    let Some(spec) = meowo_agent::by_id(&old.provider)
        .and_then(|agent| agent.telemetry())
        .and_then(|telemetry| telemetry.transcript())
    else {
        return false;
    };
    spec.resolve_transcript_path(None, old.cwd.as_deref(), &old.cc_session_id)
        .and_then(|path| spec.continued_in(&path))
        .is_some_and(|id| id == new.cc_session_id)
}

/// 认领方是否在旧 PTY 的进程树**之外**（真 → 拒绝换绑，见 [`PtyBroker::handle_reclaim`]）。
/// 合法的换代只可能来自 PTY 子进程本身（/clear 原地换代）或它的后代（壳里手动重启 agent）。
/// 树外进程能拿到 launch token，只能是继承了环境变量后又脱离了进程树——claude 2.1.311
/// 会在会话中途拉起 `claude daemon`（经 WMI 启动，父进程是 WmiPrvSE），由它派生的
/// 后台会话带着同一个 token 来认领，把托管终端从原会话抢走：原会话的对话页变成
/// 「在外部终端运行」，中断也失效（2026-10-27 实拍）。这道判定只看 meowo 自己 spawn 的
/// child_pid，与 DB 里记的 pid 无关；DB 的 pid 是 hook 写的，不一定可靠。
/// agent 在 transcript 里声明了接续的那一个新会话不走这道判定（见 [`agent_declared_continuation`]）。
/// 向上走父链而不是展开子孙：链短、不扫全表。父链断掉（中间进程已退出）按树外处理，
/// 因为合法认领方在 SessionStart 时其祖先必然都还活着。
fn claim_outside_pty_tree(claim_pid: u32, child_pid: u32, parent_of: &HashMap<u32, u32>) -> bool {
    let mut cur = claim_pid;
    // 层数上限兼防 pid 复用造成的伪环。
    for _ in 0..32 {
        if cur == child_pid {
            return false;
        }
        match parent_of.get(&cur) {
            Some(&parent) if parent != 0 && parent != cur => cur = parent,
            _ => return true,
        }
    }
    true
}

/// broker/launch token 与 remote.rs 同一口径：OS RNG 不可用即失败，拒绝弱随机回退。
/// attach 服务虽只听 loopback，token 却是本机任意进程都能来试的唯一门闩——
/// pid+时间戳可预测，回退等于把门闩换成摆设。
fn random_token() -> Result<String, String> {
    crate::remote::generate_token()
}

mod screen;
use screen::*;

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        rows: rows.clamp(2, 500),
        cols: cols.clamp(2, 500),
        pixel_width: 0,
        pixel_height: 0,
    }
}

/// cols/rows 打包进一个 u32（resize 同值短路的原子比较用）。0 保留为「尚未设置」。
fn pack_size(cols: u16, rows: u16) -> u32 {
    (u32::from(cols) << 16) | u32::from(rows)
}

/// [`pack_size`] 的逆运算。0（尚未设置）解回 (0, 0)，快照侧以 0 表达「未知」。
fn unpack_size(packed: u32) -> (u16, u16) {
    ((packed >> 16) as u16, (packed & 0xffff) as u16)
}

impl PtyBroker {
    pub(crate) fn set_app_handle(&self, app: tauri::AppHandle) {
        if let Ok(mut current) = self.attach.app.lock() {
            *current = Some(app);
        }
    }

    /// 发给前端的必须是 [`PendingApprovalDto`]（GUI 边界的稳定形态），**不能**是原始
    /// [`ApprovalRequest`]：后者是 reporter↔app 的线路结构，`permission_suggestions` 空时
    /// 会被 `skip_serializing_if` 整个略去——而前端类型（ts-rs 从 DTO 生成）承诺该字段恒在，
    /// 拿到瘦负载就在 `.map` 上崩整个 ChatWindow。codex 的审批从不带 suggestions，必踩。
    fn emit_approval(&self, event: &str, request: &ApprovalRequest) {
        if let Some(app) = self.attach.app.lock().ok().and_then(|app| app.clone()) {
            let _ = app.emit(
                event,
                meowo_protocol::ipc::PendingApprovalDto::from(request.clone()),
            );
        }
    }

    /// 外部审批了结：同 `pending-approval-cleared`，另带 `endedStatus`（cancelled / expired），
    /// 卡片还挂着就被收走时前端据此说清原因（用户中断回合 ≠ 在别处处理）。作答了结的不带。
    fn emit_approval_ended(
        &self,
        request: &ApprovalRequest,
        status: meowo_protocol::runtime_request::RuntimeRequestStatus,
    ) {
        use meowo_protocol::runtime_request::RuntimeRequestStatus;
        let ended = match status {
            RuntimeRequestStatus::Cancelled => Some("cancelled"),
            RuntimeRequestStatus::Expired => Some("expired"),
            _ => None,
        };
        let Some(app) = self.attach.app.lock().ok().and_then(|app| app.clone()) else {
            return;
        };
        let mut payload = serde_json::to_value(meowo_protocol::ipc::PendingApprovalDto::from(request.clone()))
            .unwrap_or_default();
        if let (Some(ended), Some(obj)) = (ended, payload.as_object_mut()) {
            obj.insert("endedStatus".into(), serde_json::Value::from(ended));
        }
        let _ = app.emit("pending-approval-cleared", payload);
    }

    /// 新前端从同一事件取得 RuntimeRequest；旧前端忽略新增字段，仍读原有审批题面。
    fn emit_pending_approval(&self, request: &ApprovalRequest) {
        if let Some(app) = self.attach.app.lock().ok().and_then(|app| app.clone()) {
            if let Some(dto) = runtime_request_dto(request.clone(), true) {
                let _ = app.emit("pending-approval", dto);
            } else {
                let _ = app.emit(
                    "pending-approval",
                    meowo_protocol::ipc::PendingApprovalDto::from(request.clone()),
                );
            }
        }
    }

    /// interactive-question 的 emit：与 [`Self::emit_approval`] 同一 DTO 纪律，另带
    /// answerable（PreToolUse 挂起代答=true；自动放行的展示题面=false）。
    fn emit_question(&self, request: &ApprovalRequest, answerable: bool) {
        if let Some(app) = self.attach.app.lock().ok().and_then(|app| app.clone()) {
            if runtime_request_supported(request) {
                let dto = meowo_protocol::runtime_request::RuntimeRequestDto::broker_question(
                    request.clone(),
                    answerable,
                );
                let _ = app.emit("interactive-question", dto);
            } else {
                let mut dto = meowo_protocol::ipc::PendingApprovalDto::from(request.clone());
                dto.answerable = answerable;
                let _ = app.emit("interactive-question", dto);
            }
        }
    }

    /// 审批 broker 只有在对应对话窗确实可用时才能接管请求。外部终端启动的 agent 也能从
    /// discovery 文件发现 broker，但那不代表此刻有 GUI 消费者；若直接入队，会让原 TUI
    /// 无提示等满五分钟。
    ///
    /// 召唤策略（[`approval_summon_action`]，第三回摆锤后的落点）：
    /// - 用户正盯着**别的会话**（窗口在眼前且有消费者租约）：不切窗——正在 A 会话里
    ///   阅读/打字被瞬间拽到 B 是夺屏（实拍反馈，第二回）。改为徽标 + 任务栏闪烁召唤，
    ///   并返回 true 让请求**整个等待期（300s）保持可领取**：用户点过去的瞬间，消费者
    ///   注册 + 轮询就能取到卡片；claude 的 TUI 权限框与 hook 竞速，终端里也照常可答。
    ///   这与「只闪不切 + 10s 撤回」的第一代不同：撤回窗口是按 WebView2 冷启动量的，
    ///   而这里请求不撤回，人有充分的反应时间，审批不会悄悄回落。
    /// - 窗口不在眼前（隐藏/最小化/未创建）：没有进行中的注视可打断，照旧切到该会话
    ///   并安静唤醒，等消费者注册。
    ///
    /// 切会话召唤的分支只做**有界**等待，等不到就返回 false 让调用方撤回请求并答
    /// `pass`，提示回落到 agent 自己的审批界面——窗口起不来时 hook 不该压着 TUI
    /// 盲等满 300s。
    fn ensure_approval_window(&self, session_id: i64) -> ApprovalHold {
        match approval_gate(self.has_fresh_remote_consumer(session_id)) {
            // 手机端正看着这条会话：请求直接可领取（手机 400ms 轮询取卡），桌面窗
            // 一概不动——人在手机上，切窗/闪烁都是对空椅子表演。
            ApprovalGate::Claimable => return ApprovalHold::RemoteClaimable,
            // 2026-11-20 起没有轻量模式（leader 决定），原「对话功能关闭 → 回落 TUI」分支随之删除：
            // 对话窗恒为合法消费者，手机不在场就走桌面召唤。
            ApprovalGate::Desktop => {}
        }
        let Some(app) = self.attach.app.lock().ok().and_then(|app| app.clone()) else {
            return ApprovalHold::Reject;
        };
        match approval_summon_action(
            self.has_approval_consumer(session_id),
            self.has_any_approval_consumer(),
            crate::window::chat_window_in_view(&app),
        ) {
            SummonAction::Ready => return ApprovalHold::Desktop,
            SummonAction::Hold => {
                // 不切窗只召唤：请求已由调用方先入表，pending-approval 事件让前端
                // 点亮侧栏徽标（approvalAwaitingIds），闪烁提醒有事发生。
                if let Some(window) = app.get_window("chat") {
                    let _ = window.request_user_attention(Some(tauri::UserAttentionType::Critical));
                }
                return ApprovalHold::Desktop;
            }
            SummonAction::Summon => {}
        }
        // 切会话召唤：注册审批消费者的是对话页那套 useEffect，只有会话切过去了才会注册。
        //
        // quiet：唤醒不抢焦点——用户可能正在外部终端里打字（实拍反馈），召唤注意力
        // 交给下面的任务栏闪烁；卡片可答性不依赖焦点（请求在表里，注册后轮询可取）。
        crate::window::open_chat_window_quiet(app.clone(), session_id);
        if let Some(window) = app.get_window("chat") {
            let _ = window.request_user_attention(Some(tauri::UserAttentionType::Critical));
        }
        // 等前端完成 session 切换并显式注册。窗口可见只能证明 WebView 存在，不能证明它已监听
        // pending-approval；以消费者租约为准，避免请求落在两个 useEffect 之间。
        // 期限 10s：首次 WebView2 冷启动（内核初始化 + bundle 加载 + React 挂载 + 注册 IPC）
        // 实测可超 2s；等待期间请求已在 approvals 表里，注册完成的窗口靠轮询也能立刻取到，
        // 不会出现「窗口弹出却空无一物」。占的是本连接自己的 handler 线程，不挤别人。
        for _ in 0..400 {
            if self.has_approval_consumer(session_id) {
                return ApprovalHold::Desktop;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        ApprovalHold::Reject
    }

    /// `provider` 是 agent id（"claude"/"codex"/"kimi"），决定屏幕检测用哪套规则。
    /// 由调用方从 DB 的 `sessions.provider` 传入——**不从 argv[0] 猜**：包装启动
    /// （npx/bunx/fnm shim/中转脚本）下 argv[0] 根本不是 agent 名，猜错就整条会话
    /// 没有状态检测，且失败是静默的。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start(
        &self,
        app: tauri::AppHandle,
        session_id: i64,
        argv: &[String],
        cwd: Option<&str>,
        env: &[(String, String)],
        terminal_size: TerminalSize,
        provider: &str,
    ) -> Result<bool, String> {
        if argv.is_empty() {
            return Err("该 Agent 不支持恢复会话".into());
        }
        // 锁内只做「查重 + 登记启动占位」便立即放锁，openpty+spawn 移到锁外：冷启动叠加
        // 杀软扫描时 spawn 可达数秒，而 snapshot/write/resize/stop 都是主线程上的同步
        // Tauri 命令，持锁跨过 spawn 会让它们全部排队——一个会话冷启动卡顿就冻结整应用。
        // 已在运行或已有占位（另一个 start 正在锁外 spawn）→ 按重复启动收敛，与原先
        // 持锁排队后看到 contains 的语义一致。判重结果以 Ok(false) 冒泡给调用方：
        // 恢复路径靠它区分「真启动了（要秒退探测/开视图）」与「已在跑（只聚焦已有视图）」，
        // 否则重复恢复会把 reveal 再跑一遍、又开一个镜像标签。
        if !self.begin_start(session_id)? {
            return Ok(false);
        }
        // panic 兜底：start_spawned 内含 portable-pty 原生调用，它一旦 panic 展开，下面的
        // is_err 分支执行不到——占位靠 guard 的 Drop 摘掉，否则该会话到进程重启都无法再起，
        // 且全程无报错。正常返回后 disarm，成败仍走既有分支。
        let mut guard = StartPlaceholderGuard {
            broker: self,
            session_id,
            armed: true,
        };
        let result = self.start_spawned(app, session_id, argv, cwd, env, terminal_size, provider);
        guard.armed = false;
        if result.is_err() {
            // 启动失败清占位，重试才进得来；completed 快照已在 begin_start 摘掉，与旧行为一致。
            self.end_start(session_id);
        }
        // Ok 统一映射成 true（本次调用真的启动了进程）；判重的 Ok(false) 在上面已提前返回。
        result.map(|_| true)
    }

    /// 登记「启动中」占位。contains 检查与占位插入在同一锁程内原子完成，两个并发 start
    /// 只有一个拿得到占位。锁序约定：**starting → sessions → completed**。
    ///
    /// 另一处嵌套持锁是 `screen_states`/`external_viewer`（sessions → 会话内部锁），
    /// 与本处不共享除 sessions 外的任何锁，且都是单向获取（没有「先拿会话内部锁再拿
    /// sessions」的反向路径），构成不了 ABBA。新增跨表持锁前请先核对这两条锁序。
    /// 不变量：本函数返回后 completed[sid] 必为空，之后出现的条目一定来自本次调用之后的
    /// finalize。判重提前返回的分支同样要摘：start 按 Ok 收敛后调用方照常跑秒退探测（只凭
    /// completed 判断「起没起来」），上一代退出的定格快照会被误读成本次启动秒退——当前
    /// 这一代（运行中/启动中）尚未 finalize，completed 里的任何条目对该探测都是噪音。
    fn begin_start(&self, session_id: i64) -> Result<bool, String> {
        let mut starting = self.starting.lock().map_err(|_| LOCK_POISONED)?;
        let sessions = self.sessions.lock().map_err(|_| LOCK_POISONED)?;
        let duplicate = sessions.contains_key(&session_id) || !starting.insert(session_id);
        if let Ok(mut completed) = self.completed.lock() {
            completed.remove(&session_id);
        }
        Ok(!duplicate)
    }

    /// 摘掉启动占位（成功在登记入表之后、失败在收尾之后调用）。
    fn end_start(&self, session_id: i64) {
        if let Ok(mut starting) = self.starting.lock() {
            starting.remove(&session_id);
        }
    }

    /// spawn 完成后的登记。shutdown 先置 `shutting_down` 再抢同一把锁 drain，故在锁内复核：
    /// 复核看到的若是已置位，说明 drain 已结束，登记进去就是没人收尾的孤儿——调用方当场收尾。
    fn register_spawned(&self, session_id: i64, managed: &Arc<ManagedPty>) -> Result<(), String> {
        let mut sessions = self.sessions.lock().map_err(|_| LOCK_POISONED)?;
        if self.shutting_down.load(Ordering::Acquire) {
            return Err("应用正在退出，放弃登记新会话".into());
        }
        sessions.insert(session_id, managed.clone());
        Ok(())
    }

    /// start 的锁外段：openpty → spawn → 登记 → 起 waiter/reader 线程。
    /// 调用方持有 starting 占位；本函数任一步失败都由调用方清占位。
    #[allow(clippy::too_many_arguments)]
    fn start_spawned(
        &self,
        app: tauri::AppHandle,
        session_id: i64,
        argv: &[String],
        cwd: Option<&str>,
        env: &[(String, String)],
        terminal_size: TerminalSize,
        provider: &str,
    ) -> Result<(), String> {
        let pty_size = size(terminal_size.cols, terminal_size.rows);
        // conhost 捕获：CreatePseudoConsole 以本进程为父 spawn 宿主进程却不暴露它的 pid，
        // openpty 前后对直接子进程里的宿主取差集锁定它（用途见 ManagedPty::conhost_pid）。
        // 进程级锁把「快照 → openpty → 快照」串行化，并发 start 的差集才不会混入对方的
        // 宿主；锁内只有毫秒级的 openpty 与两次只读快照，不含秒级的 spawn_command。
        let (pair, conhost_pid) = {
            static OPENPTY_LOCK: Mutex<()> = Mutex::new(());
            let _guard = OPENPTY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let before = crate::proc::conhost_children();
            let pair = native_pty_system()
                .openpty(pty_size)
                .map_err(|e| e.to_string())?;
            let conhost = crate::proc::conhost_children()
                .difference(&before)
                .next()
                .copied();
            (pair, conhost)
        };
        // Lead 原生续跑（OpenCode）：TUI 开放带密码的本机服务端口，关卡答复经它送进同一会话
        // （lead_native::opencode_http）。
        let lead_plan = crate::lead_native::opencode_http::launch_plan(provider, argv, env);
        // .cmd/.bat（用户填的包装脚本、npm shim）换成 `cmd /d /c call …` 拉起，见 batch_safe_argv。
        let spawn_argv = crate::agent_launch::batch_safe_argv(argv);
        let mut command = CommandBuilder::new(&spawn_argv[0]);
        // 先剥离父进程继承的外层 Agent 会话标记与隔离目录变量，再叠加本次会话的目标 env：
        // 避免从外层 Claude 会话启动 Meowo 时透传 CLAUDE_CODE_CHILD_SESSION 导致 transcript 不落盘，
        // 也避免选「系统默认」账号时被父进程 CLAUDE_CONFIG_DIR 劫持（Item #21）。
        crate::clean_env::strip_inherited_agent_env_pty(&mut command, true);
        command.args(&spawn_argv[1..]);
        if let Some(plan) = &lead_plan {
            command.args(&plan.args);
            for (key, value) in &plan.env {
                command.env(key, value);
            }
        }
        if let Some(cwd) = cwd.filter(|c| !c.trim().is_empty()) {
            command.cwd(cwd);
        }
        for (key, value) in env {
            command.env(key, value);
        }
        // hook 事件服务（hook_server.rs）：hook 子进程据此把落库交给本 App。先清掉从外层继承来的
        // 同名变量（比如 Meowo 本身是从另一个托管终端里起的），服务没起来时就不给，hook 退回本地。
        command.env_remove(meowo_reporter::hook_http::ENV_PORT);
        command.env_remove(meowo_reporter::hook_http::ENV_TOKEN);
        for (key, value) in crate::hook_server::pty_env() {
            command.env(key, value);
        }
        // 所有托管会话（新建和恢复）都必须把本机鉴权通道传给 hook 子进程；此前只有
        // start_pending 注入，导致历史会话恢复后 PermissionRequest 无法抵达 GUI。
        // 已签发但未随成功 spawn 交付的 scoped token，失败路径必须吊销（见下方）。
        let mut issued_scoped: Option<String> = None;
        let mut issued_endpoint: Option<String> = None;
        {
            let endpoint = self.attach.endpoint.lock().map_err(|_| LOCK_POISONED)?;
            if let Some(endpoint) = *endpoint {
                // 凭据分级：agent 环境只拿按会话签发的 scoped reporter token（只许认领
                // 自己/为自己会话递审批），full token 不出主进程——agent 的后代进程
                // （MCP server、postinstall 等）天然继承环境变量，继承来的凭据必须是最小
                // 权限。每次启动换发新 token 并吊销同会话旧 token；生成/登记失败拒绝启动
                // （fail-closed，与 random_token 同一口径）。
                let scoped = random_token()?;
                {
                    // 对话宿主签的不吊销（见 AttachState::chat_tokens），锁序同 issue_chat_token。
                    let chat = self.attach.chat_tokens.lock().map_err(|_| LOCK_POISONED)?;
                    let mut tokens = self
                        .attach
                        .scoped_tokens
                        .lock()
                        .map_err(|_| LOCK_POISONED)?;
                    tokens.retain(|token, owner| chat.contains(token) || *owner != session_id);
                    tokens.insert(scoped.clone(), session_id);
                }
                command.env("MEOWO_PTY_ENDPOINT", endpoint.to_string());
                command.env("MEOWO_PTY_TOKEN", &scoped);
                command.env("MEOWO_PTY_PROTOCOL", CURRENT_PROTOCOL_VERSION.to_string());
                issued_endpoint = Some(endpoint.to_string());
                issued_scoped = Some(scoped);
            }
        }
        // 必须在换发 scoped token 后生成 MCP 参数：共享引擎不会继承后来 TUI 的新环境。
        // ConfigFileArg 沿用独占 CLI 的环境通道；TomlOverride 把绑定显式放进本 thread 的配置。
        let mcp_session = issued_endpoint
            .as_deref()
            .zip(issued_scoped.as_deref())
            .map(|(endpoint, token)| crate::browser_agent::McpSessionEnv {
                endpoint,
                token,
                protocol: CURRENT_PROTOCOL_VERSION,
            });
        command.args(crate::browser_agent::launch_args(provider, mcp_session));
        // 走环境变量交 MCP 的 agent（opencode）：与中转用的同名变量合并后覆盖上面设的值。
        // Lead 目录的放行规则（opencode 也走这个变量）叠在浏览器 MCP 合并好的内容上。
        let mut extra_env = crate::browser_agent::launch_env(provider, env);
        let lead_dir_args = crate::lead_runtime::dir_grant(provider, env, cwd, &mut extra_env);
        for (key, value) in extra_env {
            command.env(key, value);
        }
        command.args(crate::lead_runtime::launch_args(provider, env, mcp_session));
        command.args(lead_dir_args);
        // 终端归一化:GUI 的托管 PTY 是给人看的全彩 xterm.js 渲染面,颜色必须可用。TERM
        // 之外还得管颜色开关——meowo 常从设了 NO_COLOR 的上游派生(典型:被某个 agent 的
        // "捕获输出用"子环境启动,那里为拿干净输出会置 NO_COLOR=1),CommandBuilder 默认
        // 继承整份父环境,这个 no-color.org 的业界停用信号就一路带进子 agent,Claude Code
        // 等 CLI 见之即把颜色全数剥掉。显式摘掉继承来的 NO_COLOR,再补上正向信号,让托管
        // 终端的着色只由这里说了算,不受外部环境摆布。FORCE_COLOR 兜住 ConPTY 上 isatty
        // 偶发探测不到 tty 的情况;真实色深由 COLORTERM/TERM 抬到 truecolor。
        command.env_remove("NO_COLOR");
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        command.env("FORCE_COLOR", "1");
        // Lead 原生续跑（Codex）：在环境与 MCP 参数都定稿后，把配置覆盖交给每会话 app-server、
        // TUI 改以 --remote 连它；条件不满足时原样内嵌启动（见 lead_native::codex_app_server）。
        let codex_remote = crate::lead_native::codex_app_server::prepare_launch(
            session_id,
            provider,
            env,
            &mut command,
        );

        // token 必须先于 spawn 登记（子进程一起来就可能 claim，reporter 不重试）；
        // 因此失败路径要反向吊销，不留「已登记但从未交付」的凭据。
        let child = match pair.slave.spawn_command(command) {
            Ok(child) => child,
            Err(error) => {
                if let Some(scoped) = &issued_scoped {
                    self.revoke_scoped_token(scoped);
                }
                if let Some(launch) = codex_remote {
                    crate::lead_native::codex_app_server::abort(launch);
                }
                return Err(error.to_string());
            }
        };
        let child_pid = child.process_id();
        if let Some(launch) = codex_remote {
            crate::lead_native::codex_app_server::bind_tui(launch, child_pid);
        }
        if let Some(plan) = lead_plan {
            plan.launched(child_pid);
        }
        let pair_result = pair
            .master
            .try_clone_reader()
            .and_then(|reader| pair.master.take_writer().map(|writer| (reader, writer)));
        let (mut reader, mut writer) = match pair_result {
            Ok(parts) => parts,
            Err(error) => {
                if let Some(scoped) = &issued_scoped {
                    self.revoke_scoped_token(scoped);
                }
                return Err(error.to_string());
            }
        };
        drop(pair.slave);
        // 容量 128 × 单次 ≤64KB：正常按键/粘贴远用不满；持续塞满只可能是子进程长时间不读 stdin。
        let (input_tx, input_rx) = mpsc::sync_channel::<Vec<u8>>(128);
        let managed = Arc::new(ManagedPty {
            session_id: AtomicI64::new(session_id),
            master: Mutex::new(Some(pair.master)),
            input_tx,
            child: Mutex::new(child),
            child_pid,
            conhost_pid,
            stop_requested_at: Mutex::new(None),
            backlog: Mutex::new(VecDeque::new()),
            output_end: AtomicU64::new(0),
            subscribers: Mutex::new(Vec::new()),
            finalized: AtomicBool::new(false),
            probe: ScreenProbe::new(pty_size.rows, pty_size.cols, provider.to_string()),
            last_size: AtomicU32::new(pack_size(pty_size.cols, pty_size.rows)),
            modes: AtomicU32::new(0),
        });
        // writer 线程：唯一直接触碰 ConPTY 输入管道的地方。写失败（管道断）即退出；
        // ManagedPty 被收尾丢弃后 tx 断开，recv 出错线程随之结束。它若卡死在一次
        // write 上，就与 reader 同等待遇——带着句柄躺着，收尾从不等它。
        std::thread::spawn(move || {
            while let Ok(chunk) = input_rx.recv() {
                if writer
                    .write_all(&chunk)
                    .and_then(|_| writer.flush())
                    .is_err()
                {
                    return;
                }
            }
        });
        if let Err(error) = self.register_spawned(session_id, &managed) {
            // 应用正在退出：shutdown 的 drain 已结束，这个会话塞进去也没人收尾——当场按
            // drain 的同等待遇杀掉子进程并释放伪终端（否则 Windows 上 conhost 孤儿化）。
            if let Ok(mut child) = managed.child.lock() {
                let _ = child.kill();
            }
            if let Ok(mut master) = managed.master.lock() {
                drop(master.take());
            }
            if let Some(scoped) = &issued_scoped {
                self.revoke_scoped_token(scoped);
            }
            return Err(error);
        }
        // 先入表、再摘占位：两步之间不留「既不在表也无占位」的空窗，并发 start 漏不进来。
        self.end_start(session_id);

        // waiter：收尾的主触发器。Windows ConPTY 在子进程退出后不给 reader EOF（本机实证，
        // 连 drop master 都唤不醒阻塞中的 read），所以收尾绝不能挂在 reader 上——这里轮询
        // try_wait，进程一退就直接执行 finalize_exit。
        // 轮询而非阻塞 wait：wait 要一直握着 child 锁，stop() 的 kill 会和它死锁。
        let waiter = managed.clone();
        let waiter_broker = self.clone();
        let waiter_app = app.clone();
        std::thread::spawn(move || {
            let mut tree_killed = false;
            loop {
                std::thread::sleep(std::time::Duration::from_millis(200));
                if waiter.finalized.load(Ordering::Acquire) {
                    return;
                }
                let exited = waiter
                    .child
                    .lock()
                    .ok()
                    .and_then(|mut child| child.try_wait().ok())
                    .flatten()
                    .is_some();
                if exited {
                    finalize_exit(&waiter_broker, &waiter_app, &waiter, false);
                    return;
                }
                // 「结束会话」的升级链。stop() 只发 TerminateProcess，对卡死在 ConPTY 内核
                // I/O 的进程它会静默无效（kill 恒返回 Ok 是谎报）——只等 try_wait 的话这里
                // 永远转下去，UI 永远「运行中」。到点就加码，保证结束必定发生。
                let stop_requested_at = waiter.stop_requested_at.lock().ok().and_then(|at| *at);
                match stop_stage(stop_requested_at, std::time::Instant::now()) {
                    StopStage::Wait => {}
                    StopStage::KillTree => {
                        if !tree_killed {
                            escalate_stop(&waiter);
                            tree_killed = true;
                        }
                    }
                    StopStage::ForceFinalize => {
                        // 最后一把锤子：直接 TerminateProcess conhost。走到这一档说明
                        // TerminateProcess 对 agent 静默无效（卡死在 ConPTY 内核 I/O）、
                        // ClosePseudoConsole 也没能奏效（牺牲线程可能正卡在里面）——杀掉
                        // conhost 会解除挂在管道上的全部内核等待（实拍等价于任务管理器
                        // 手杀），agent 随之真正可杀，finalize 的有界收尸多半还能等到
                        // 退出码。纯句柄操作不碰任何锁，永不阻塞 waiter。
                        if let Some(pid) = waiter.conhost_pid {
                            crate::proc::kill_pid(pid);
                        }
                        // 强制收尾把会话从 UI 摘除（finalize 会 emit pty-exit + 移出
                        // sessions，前端两条感知路径都解锁）；万一 conhost 也杀不掉，
                        // zombie 带着句柄躺在系统里——forced=true 让前端如实区分文案，
                        // 不把「可能还活着」显示成「已结束」。
                        finalize_exit(&waiter_broker, &waiter_app, &waiter, true);
                        return;
                    }
                }
            }
        });

        // pty-output 合帧：reader 每读 16KB 就直发一条事件的话，构建/日志刷屏时每秒数百次
        // 「序列化 → 主线程事件循环 → WebView2 IPC → JS」会把整个界面拖卡。专职 emitter
        // 线程把一帧（16ms）内到达的 chunk 聚成一条事件再发；交互场景（距上次 emit 已超过
        // 一帧）走快路径立即发出，不给按键回显加可感知延迟。
        // 有界通道 + 阻塞 send：宁可反压 reader（等效于子进程输出慢一点），不丢终端字节——
        // 前端 xterm 按 offset 对齐增量渲染，事件流缺一段就得等 snapshot 重对齐。
        let (emit_tx, emit_rx) = mpsc::sync_channel::<(u64, Vec<u8>)>(64);
        let emitter_app = app.clone();
        let emitter_managed = managed.clone();
        let emitter_viewed = self.viewed_session.clone();
        std::thread::spawn(move || {
            const FRAME: std::time::Duration = std::time::Duration::from_millis(16);
            // 单帧上限：重输出时一帧最多聚 256KB，base64 后 ~341KB，别让单条事件无限膨胀。
            const MAX_FRAME_BYTES: usize = 256 * 1024;
            let mut last_emit = std::time::Instant::now() - FRAME;
            // 聚合中撞上偏移不连续的 chunk 时暂存于此，作为下一帧的开头。
            let mut pending: Option<(u64, Vec<u8>)> = None;
            loop {
                let (offset, mut frame) = match pending.take() {
                    Some(head) => head,
                    None => match emit_rx.recv() {
                        Ok(head) => head,
                        Err(_) => return,
                    },
                };
                // 距上次 emit 不足一帧才聚合，聚合帧以首 chunk 的 offset 对齐。
                // 连续性校验：reader 超时丢帧后偏移必有洞，洞是前端重对齐的唯一信号，
                // 合帧绝不能把洞两侧拼成「看似连续」的一帧把它抹平——不连续就先发
                // 手头这帧，下一帧从洞后重新对齐。
                let frame_end = last_emit + FRAME;
                while frame.len() < MAX_FRAME_BYTES {
                    let now = std::time::Instant::now();
                    if now >= frame_end {
                        break;
                    }
                    // Timeout/Disconnected 都先把手头的发出去；断开由下轮 recv 收尾退出。
                    match emit_rx.recv_timeout(frame_end - now) {
                        Ok((next_offset, more)) => {
                            if next_offset != offset + frame.len() as u64 {
                                pending = Some((next_offset, more));
                                break;
                            }
                            frame.extend_from_slice(&more);
                        }
                        Err(_) => break,
                    }
                }
                // 只喂 chat 窗正在看的会话（viewed_session）：pty-output 只有那一个消费者，
                // 别的托管会话的帧发出去也只是被 JS 按 sessionId 过滤丢弃——N 个会话齐跑时
                // 这些白付的 base64 + WebView2 IPC 正是压垮前端的那部分。不是它就整帧跳过。
                // 错过的字节由前端切会话时的快照全量补齐。chat 窗关闭时 viewed_session 由
                // 关窗钩子清零（window.rs 的 release_desktop_consumers 同处），此处不必再查
                // 窗口存在性；事件本身 app 级 emit，不绑窗口 label。
                let session_id = emitter_managed.session_id.load(Ordering::Acquire);
                if emitter_viewed.load(Ordering::Acquire) == session_id {
                    let payload = PtyOutput {
                        session_id,
                        offset,
                        data: base64::engine::general_purpose::STANDARD.encode(&frame),
                    };
                    let _ = emitter_app.emit("pty-output", &payload);
                }
                last_emit = std::time::Instant::now();
            }
        });

        let broker = self.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 16 * 1024];
            let mut front = ReaderFront::new();
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        // 摘除/代答/模式跟踪/喂屏幕状态机,见 ReaderFront。整块都被摘除或
                        // 暂存(如恰好只有一条探测)时没有字节要分发。
                        let Some(data) = front.process(&managed, &buf[..n]) else {
                            continue;
                        };
                        // 分发必须发生在追加 backlog 的同一把锁内：handle_attach 在一个
                        // backlog→subscribers 临界区里「回放 + 注册订阅者」，若这里先放掉
                        // backlog 锁再单独锁 subscribers，恰在缝隙注册的订阅者会把同一个
                        // chunk 从回放和通道各收一次——外部终端上屏重复的原始 ANSI。
                        // send 是无界通道的非阻塞投递，双锁临界区不会久持。
                        let send_chunk = |data: &[u8]| {
                            if let Ok(mut subscribers) = managed.subscribers.lock() {
                                // 绝大多数会话没有外部 attach 客户端：先判空再拷贝，
                                // 否则构建刷屏时每个 chunk 都白付一次 to_vec。
                                if subscribers.is_empty() {
                                    return;
                                }
                                let chunk = data.to_vec();
                                subscribers
                                    .retain(|subscriber| subscriber.tx.send(chunk.clone()).is_ok());
                            }
                        };
                        let offset = if let Ok(mut backlog) = managed.backlog.lock() {
                            let offset = managed.output_end.load(Ordering::Relaxed);
                            backlog.extend(data.iter().copied());
                            // drain 一次成段移除：逐字节 pop_front 在缓冲满后每个 16KB chunk
                            // 要做上万次，且发生在与 snapshot() 相争的同一把锁内。
                            let excess = backlog.len().saturating_sub(BACKLOG_LIMIT);
                            if excess > 0 {
                                backlog.drain(..excess);
                            }
                            managed
                                .output_end
                                .store(offset + data.len() as u64, Ordering::Release);
                            send_chunk(&data);
                            offset
                        } else {
                            let offset = managed
                                .output_end
                                .fetch_add(data.len() as u64, Ordering::AcqRel);
                            send_chunk(&data);
                            offset
                        };
                        // 对话窗的实时帧交 emitter 合帧后发出（见上），backlog/订阅者不受影响。
                        // 有界等待而非阻塞 send：emitter/UI 卡住时反压会一路传导——reader
                        // 停读 → conhost 输出缓冲满 → 子进程写 stdout 阻塞 → 不再读 stdin，
                        // 整个 agent 表现为挂死（「输入已积压」正是这么来的）。超时就丢这帧：
                        // backlog/订阅者在上面已无损喂过，丢的只是对话窗实时帧；emitter 的
                        // 连续性校验会把偏移洞暴露给前端，前端按缺口拉 snapshot 重对齐。
                        let _ = offer_with_deadline(
                            &emit_tx,
                            (offset, data.into_owned()),
                            std::time::Duration::from_secs(2),
                        );
                    }
                }
            }
            // reader 退出（EOF/出错）时 emit_tx 随闭包 drop，emitter 发完残余后自行结束。
            finalize_exit(&broker, &app, &managed, false);
        });
        Ok(())
    }

    /// 在真实 agent session id 尚未产生前启动 PTY。hook 继承的一次性 token 会在首次落库后
    /// 通过 loopback 服务把这个负数临时 id 原子替换成数据库 id。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start_pending(
        &self,
        app: tauri::AppHandle,
        argv: &[String],
        cwd: Option<&str>,
        env: &[(String, String)],
        cols: u16,
        rows: u16,
        provider: &str,
        launch_selections: &HashMap<String, String>,
        // 跨 provider 切换时 = 被接替的旧会话 id；普通新建传 None。claim 认领时落接续链。
        predecessor: Option<i64>,
    ) -> Result<i64, String> {
        let endpoint = self
            .attach
            .endpoint
            .lock()
            .map_err(|_| LOCK_POISONED)?
            .ok_or("attach 服务未启动")?;
        let launch_token = random_token()?;
        let temp_id = self.attach.next_pending.fetch_sub(1, Ordering::Relaxed);
        self.attach
            .pending
            .lock()
            .map_err(|_| LOCK_POISONED)?
            .insert(launch_token.clone(), temp_id);
        // 占位卡元数据与 token 登记同生：看板从下一次刷新起就能把这次启动画成占位卡。
        if let Ok(mut map) = self.attach.pending_launches.lock() {
            map.insert(
                temp_id,
                PendingLaunch {
                    provider: provider.to_string(),
                    cwd: cwd.map(str::to_string),
                    started_at: crate::now_ms(),
                },
            );
        }
        // 启动选项随 token 暂存：会话行此刻还不存在（hook 认领时才建），claim 落库。
        if !launch_selections.is_empty() {
            if let Ok(mut map) = self.attach.pending_launch_args.lock() {
                map.insert(launch_token.clone(), launch_selections.clone());
            }
        }
        if let Some(old_sid) = predecessor {
            if let Ok(mut map) = self.attach.pending_lineage.lock() {
                map.insert(launch_token.clone(), old_sid);
            }
        }
        let mut launch_env = env.to_vec();
        // MEOWO_PTY_TOKEN 刻意不在这里注入：start_spawned 统一换发 scoped reporter token
        // （凭据分级，见那里的注释），这里只补 launch 专用的认领凭据。
        launch_env.extend([
            ("MEOWO_PTY_ENDPOINT".into(), endpoint.to_string()),
            ("MEOWO_PTY_LAUNCH".into(), launch_token.clone()),
            (
                "MEOWO_PTY_PROTOCOL".into(),
                CURRENT_PROTOCOL_VERSION.to_string(),
            ),
            // broker 自己的库：reporter 落库用的不是它（会话内跑的测试、探针用 MEOWO_DB 指开了
            // 临时库）时，那边的会话 id 在这里毫无意义，reporter 据此不认领（见 notify_claim）。
            (
                "MEOWO_PTY_DB".into(),
                crate::db_path().to_string_lossy().into_owned(),
            ),
        ]);
        if let Err(error) = self.start(
            app,
            temp_id,
            argv,
            cwd,
            &launch_env,
            TerminalSize::new(cols, rows),
            provider,
        ) {
            if let Ok(mut pending) = self.attach.pending.lock() {
                pending.remove(&launch_token);
            }
            if let Ok(mut map) = self.attach.pending_launches.lock() {
                map.remove(&temp_id);
            }
            if let Ok(mut tokens) = self.attach.scoped_tokens.lock() {
                tokens.retain(|_, owner| *owner != temp_id);
            }
            if let Ok(mut map) = self.attach.pending_launch_args.lock() {
                map.remove(&launch_token);
            }
            if let Ok(mut map) = self.attach.pending_lineage.lock() {
                map.remove(&launch_token);
            }
            return Err(error);
        }
        // 不接 hook 的 agent（基础档）没有 SessionStart 来认领：由宿主当场建会话行并认领，
        // 名单上立刻是一张真卡。失败只记日志，PTY 照常可用（留作占位卡）。
        if meowo_agent::resolve(Some(provider)).is_some_and(|a| !a.reports_via_hooks()) {
            if let Err(e) = self.adopt_hookless(&launch_token, provider, cwd) {
                eprintln!("基础档会话落库失败（{provider}）: {e}");
            }
        }
        Ok(temp_id)
    }

    /// 基础档会话的建行 + 认领。会话 id 用 `meowo-<launch token>`：这类 agent 没有自己的会话 id，
    /// 也不支持恢复，id 只需在本库唯一。pid 不写：拉起的可能是 npm 的 .cmd 外壳，按进程名判活会把
    /// 活会话误收尾；托管中的会话本就不参与「无事件收尾」，PTY 退出时由收尾流程结束这一行。
    fn adopt_hookless(
        &self,
        launch_token: &str,
        provider: &str,
        cwd: Option<&str>,
    ) -> Result<i64, String> {
        let cwd = cwd.ok_or("缺工作目录")?;
        let store = crate::open_store(&crate::db_path())?;
        let now = crate::now_ms();
        let (root, name) = meowo_reporter::dispatch::project_root_and_name_pub(cwd);
        let project = store
            .upsert_project_by_root(&root, &name, now)
            .map_err(|e| e.to_string())?;
        let cc_session_id = format!("meowo-{launch_token}");
        let (sid, _) = store
            .start_session(project, &cc_session_id, now)
            .map_err(|e| e.to_string())?;
        store
            .set_session_provider(sid, provider)
            .map_err(|e| e.to_string())?;
        store
            .set_session_cwd(sid, cwd, now)
            .map_err(|e| e.to_string())?;
        drop(store);
        let token = self.attach.token.clone();
        self.handle_claim(&token, launch_token, sid, None)?;
        Ok(sid)
    }

    /// 按 id 取登记中的 PTY——直查落空时用绑定表翻译一次再取。`Ok(None)` = 确实没有
    /// 这个会话；`Err` = 锁中毒（与「没有」不是一回事，调用方照旧区分对待）。
    ///
    /// 临时负 id 在 SessionStart 认领时被 [`Self::try_claim_rebind`] 换成真实 id——同一个
    /// PTY，只换映射键——而对话窗要等 250ms 的 binding 轮询才跟上。那段窗口里按的键、拉的
    /// 快照都还带着旧 id：不翻译就会对着一个活得好好的终端报「PTY 会话未运行」，而画面
    /// 照旧留在屏上（未知会话的快照返回空增量，前端不清屏），用户看到的就是「终端明明在，
    /// 却说没在运行」。实拍过：新建会话后立刻打字，认领落地那一瞬的按键全数报错。
    /// attach 握手早有同款翻译（见 [`Self::handle_attach`]），这里补齐其余入口。
    ///
    /// 直查优先：换绑窗口罕见，每次按键、每轮快照不为它多拿一把 bindings 锁。
    fn lookup(&self, session_id: i64) -> Result<Option<Arc<ManagedPty>>, String> {
        let direct = self
            .sessions
            .lock()
            .map_err(|_| LOCK_POISONED)?
            .get(&session_id)
            .cloned();
        if direct.is_some() {
            return Ok(direct);
        }
        let Some(real_id) = self.binding(session_id) else {
            return Ok(None);
        };
        Ok(self
            .sessions
            .lock()
            .map_err(|_| LOCK_POISONED)?
            .get(&real_id)
            .cloned())
    }

    pub(crate) fn write(&self, session_id: i64, data: &[u8]) -> Result<(), String> {
        if data.len() > 64 * 1024 {
            return Err("单次 PTY 输入过大".into());
        }
        let session = self.lookup(session_id)?.ok_or("PTY 会话未运行")?;
        // 有界等待入队，绝不直接写管道（理由见 ManagedPty::input_tx）。到点仍满说明
        // 子进程长时间不读 stdin（挂死/被暂停），报错比无限阻塞调用线程诚实。
        match offer_with_deadline(
            &session.input_tx,
            data.to_vec(),
            std::time::Duration::from_secs(2),
        ) {
            Offer::Sent => Ok(()),
            Offer::Disconnected => Err("PTY 输入通道已关闭".into()),
            Offer::TimedOut => Err(INPUT_BACKLOGGED.into()),
        }
    }

    /// PTY **真正生效**的网格尺寸（`last_size` 只在 `master.resize` 成功后才更新）。
    /// 会话不在、或还没设过尺寸时返回 (0, 0)。
    ///
    /// 前端拿它做可见期的网格自愈：resize 是由容器尺寸变化驱动的，一旦某次没落地
    /// （撞上下面那把有界锁、会话正在重启），就没有「下一次」把它纠回来——TUI 按窄
    /// 网格重绘、xterm 按宽网格显示，画面错位重叠，底部那行输入框被挤出可视区。
    /// 快照里也带同一个值，但快照要把整个 backlog 编码重传，不能拿来轮询。
    pub(crate) fn grid(&self, session_id: i64) -> (u16, u16) {
        let packed = self
            .lookup(session_id)
            .ok()
            .flatten()
            .map_or(0, |session| session.last_size.load(Ordering::Acquire));
        unpack_size(packed)
    }

    pub(crate) fn resize(&self, session_id: i64, cols: u16, rows: u16) -> Result<(), String> {
        let session = self.lookup(session_id)?.ok_or("PTY 会话未运行")?;
        let clamped = size(cols, rows);
        // 同值短路：前端切视图/attach 客户端并存时会重复下发同一尺寸，每次都过
        // master.resize = 一发 SIGWINCH（TUI 整屏重排）+ 扫描位点清零，纯浪费还闪屏。
        let packed = pack_size(clamped.cols, clamped.rows);
        if session.last_size.load(Ordering::Acquire) == packed {
            return Ok(());
        }
        // 有界拿锁：ResizePseudoConsole 在 conhost 僵死时**永不返回**，第一个撞上的调用
        // 会握着 master 锁卡死在 syscall 里（牺牲掉自己所在的 IPC/attach 线程）。后来者
        // 必须在这里快速失败，不能一个个排进同一把锁把线程池搭光；升级链/收尾同样等着
        // 这把锁的有界让路（见 escalate_stop / finalize_exit）。
        let result = lock_within(&session.master, std::time::Duration::from_millis(500))
            .ok_or(RESIZE_BUSY)?
            .as_ref()
            .ok_or("PTY 已结束")?
            .resize(clamped)
            .map_err(|e| e.to_string());
        // 屏幕状态机与 PTY 同尺寸，否则 TUI 按新宽度重排后 grid 里全是错位文本。
        // 同时清掉扫描位点：新尺寸下 grid 重排，即便字节数没变也该重判一次
        //（正常路径上 SIGWINCH 会触发 TUI 重绘、字节数自然会变，这里是兜底）。
        if result.is_ok() {
            session.last_size.store(packed, Ordering::Release);
            if let Some(parser) = session.probe.parser.as_ref() {
                if let Ok(mut parser) = parser.lock() {
                    parser.screen_mut().set_size(clamped.rows, clamped.cols);
                }
                session.probe.scanned_end.store(0, Ordering::Release);
            }
        }
        result
    }

    /// 取会话输出快照。`since` 是调用方已持有的输出末尾偏移（首次传 0）——只返回它之后的
    /// 新字节，避免每次轮询都把整个 backlog（上限 1 MiB）拷贝 + base64 + 过 IPC 传一遍。
    ///
    /// `since` 落在 backlog 起点之前（被裁剪掉了）时返回现存的全部 backlog；晚于当前末尾
    /// （会话换了/被重置）时退化为空增量，**不会**自动回退成全量。调用方一律按响应里的
    /// start_offset/end_offset 对齐，并在重启 PTY 后把自己的 since 归零。
    pub(crate) fn snapshot(&self, session_id: i64, since: u64) -> PtySnapshot {
        let session = self.lookup(session_id).ok().flatten();
        let active = session.as_ref().and_then(|s| {
            // 临界区内只做区间计算与切片拷贝：逐字节遍历整个 ring 会阻塞 PTY reader 线程写入。
            s.backlog.lock().ok().map(|b| {
                let end = s.output_end.load(Ordering::Acquire);
                let start = end.saturating_sub(b.len() as u64);
                let skip = since.saturating_sub(start).min(b.len() as u64) as usize;
                // since 超前于 end（会话被重置）时 skip 会被夹到 len，退化为空增量；
                // 此时 start_offset == end_offset，前端据此识别并重新对齐。
                // as_slices + extend_from_slice 确定走 memcpy——iter().skip().collect()
                // 是否被特化成块拷贝取决于 std 版本，不赌。
                let (front, back) = b.as_slices();
                let mut data: Vec<u8> = Vec::with_capacity(b.len() - skip);
                if skip < front.len() {
                    data.extend_from_slice(&front[skip..]);
                    data.extend_from_slice(back);
                } else {
                    data.extend_from_slice(&back[skip - front.len()..]);
                }
                (data, start + skip as u64, end)
            })
        });
        let completed = if session.is_none() {
            self.completed
                .lock()
                .ok()
                .and_then(|items| items.get(&session_id).cloned())
        } else {
            None
        };
        // 隐藏态的前端要拿它把 xterm 网格钉到 PTY 真实尺寸（0 = 未知，前端跳过）。
        // 已退出的定格快照不再有新帧，尺寸没有对齐价值，维持 0。
        let (cols, rows) = unpack_size(
            session
                .as_ref()
                .map_or(0, |s| s.last_size.load(Ordering::Acquire)),
        );
        let (data, start_offset, end_offset) = if let Some(item) = completed.as_ref() {
            // 已退出的会话：completed 是定格快照，同样按 since 裁剪。
            let skip = since
                .saturating_sub(item.start_offset)
                .min(item.data.len() as u64);
            (
                item.data[skip as usize..].to_vec(),
                item.start_offset + skip,
                item.end_offset,
            )
        } else if let Some((data, start, end)) = active {
            (data, start, end)
        } else {
            (Vec::new(), 0, 0)
        };
        // 外部同步终端（attach 客户端）在线与否随快照带给对话页：这是重开窗口/重对齐时
        // 的初始值，实时增删由 handle_attach 在订阅表写点上发 pty-external-viewers 事件。
        let external_viewers = session
            .as_ref()
            .and_then(|s| s.subscribers.lock().ok())
            .is_some_and(|subscribers| !subscribers.is_empty());
        PtySnapshot {
            session_id,
            active: session.is_some(),
            // 本 GUI 托管的 PTY:活着才算「托管中」。已退出的定格快照不许再让前端把它
            // 当可写终端(恢复流程按 managed 判断要不要真正拉起新进程)。
            managed: session.is_some(),
            data: base64::engine::general_purpose::STANDARD.encode(data),
            start_offset,
            end_offset,
            exited: completed.is_some(),
            exit_code: completed.as_ref().and_then(|item| item.code),
            // CLI 拒绝启动的原因只打在 PTY 输出里：尾部可读文本随快照带给对话页
            // （秒退探测只盖启动后第 1 秒，之后退出的失败否则只剩一句「退出码 X」）。
            exit_tail: completed
                .as_ref()
                .map(|item| readable_tail(&item.data, 240)),
            // 定格快照只在会话不再被托管时返回，重启窗口天然排除在外。
            exit_unexpected: completed.as_ref().is_some_and(|item| {
                crate::exit_report::is_unexpected_exit(item.code, item.user_stopped, false)
            }),
            cols,
            rows,
            // 已退出的定格快照不补基线:进程退出时 TUI 自己已经 ?1049l/?1000l 收尾,
            // 定格画面就该停在主屏。
            modes: session
                .as_ref()
                .map(|s| ModeTracker::modes_of(s.modes.load(Ordering::Acquire)))
                .unwrap_or_default(),
            external_viewers,
        }
    }

    /// 当前有活跃托管 PTY 的会话集合。存活校正用:hook 尚未认领 pid(如 codex 首回合前)
    /// 或 120s 事件宽限过期时,meowo 自己 spawn 的 agent 也必须算「已连接」——PTY 在即进程在。
    /// 不含 starting 占位(与 snapshot 的 active 口径一致:spawn 完成前按未运行处理)。
    pub(crate) fn active_session_ids(&self) -> HashSet<i64> {
        self.sessions
            .lock()
            .map(|sessions| sessions.keys().copied().collect())
            .unwrap_or_default()
    }

    /// 看板「正在启动」占位卡的原料快照：仍是 pending（已起 PTY、CLI 未写库）的启动
    /// 及其元数据（临时负 id → provider/cwd/启动时刻）。登记/摘除口径见
    /// [`AttachState::pending_launches`]——锁中毒按空集降级（占位卡只是增强反馈，
    /// 不能拖垮看板查询）。
    pub(crate) fn pending_launches(&self) -> Vec<(i64, PendingLaunch)> {
        self.attach
            .pending_launches
            .lock()
            .map(|map| map.iter().map(|(id, info)| (*id, info.clone())).collect())
            .unwrap_or_default()
    }

    /// 临时会话启动时的选择 map（按临时 id 反查 launch token）。带新参数重开时在它上面合并改选，
    /// 免得把新建时选的权限档等丢掉。
    pub(crate) fn pending_selections(&self, temp_id: i64) -> HashMap<String, String> {
        let token = self.attach.pending.lock().ok().and_then(|pending| {
            pending
                .iter()
                .find(|(_, id)| **id == temp_id)
                .map(|(token, _)| token.clone())
        });
        token
            .and_then(|token| {
                self.attach
                    .pending_launch_args
                    .lock()
                    .ok()
                    .and_then(|map| map.get(&token).cloned())
            })
            .unwrap_or_default()
    }

    /// 单条版 [`Self::pending_launches`](对话窗按临时 id 取,不必整表拷贝)。
    pub(crate) fn pending_launch(&self, temp_id: i64) -> Option<PendingLaunch> {
        self.attach
            .pending_launches
            .lock()
            .ok()
            .and_then(|map| map.get(&temp_id).cloned())
    }

    /// 单会话版 [`Self::active_session_ids`](对话窗轮询按会话取,不必整表拷贝)。
    pub(crate) fn is_active(&self, session_id: i64) -> bool {
        self.sessions
            .lock()
            .map(|sessions| sessions.contains_key(&session_id))
            .unwrap_or(false)
    }

    pub(crate) fn stop(&self, session_id: i64) -> Result<(), String> {
        let session = self.lookup(session_id)?.ok_or("PTY 会话未运行")?;
        // 先落时间戳再 kill：即使 kill 无效（见下），waiter 的升级链也已武装，收尾有保证。
        // get_or_insert：重复点击不重置计时，否则连点会把升级一直往后推。
        if let Ok(mut at) = session.stop_requested_at.lock() {
            at.get_or_insert_with(std::time::Instant::now);
        }
        // kill 的结果不上抛：Windows 上 portable-pty 0.9 恒返回 Ok（返回值判断反了又被
        // .ok() 吞掉），本就不代表进程真死；而报错会让前端退回可点的「结束会话」按钮，
        // 与「升级链已在推进」的实际状态脱节。真正的保证在 waiter：T1 仍活 → 杀树 +
        // ClosePseudoConsole；T2 仍活 → 强制 finalize_exit。
        if let Ok(mut child) = session.child.lock() {
            let _ = child.kill();
        }
        // kill 生效的正常路径下，收尾由 waiter 在 ~200ms 内接手（finalize_exit）。
        Ok(())
    }

    /// 启动仅监听 loopback 的 attach 服务。协议不暴露到 LAN，且握手必须携带 256-bit token。
    pub(crate) fn start_attach_server(&self) -> Result<(), String> {
        if self.attach.started.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        let listener = match TcpListener::bind(("127.0.0.1", 0)) {
            Ok(listener) => listener,
            Err(error) => {
                self.attach.started.store(false, Ordering::Release);
                return Err(error.to_string());
            }
        };
        let endpoint = listener.local_addr().map_err(|e| e.to_string())?;
        *self.attach.endpoint.lock().map_err(|_| LOCK_POISONED)? = Some(endpoint);
        // 外部终端没有托管 PTY 注入的环境变量。把仅监听 loopback 的端点和随机 token
        // 登记到当前用户的数据目录，让同一用户启动的 reporter 也能把审批转交 GUI。
        // 这里登记的是 full token：attach 客户端（用户显式 `meowo attach` 打开的同步
        // 终端）必须能读写 PTY 帧，这是该通道的用途本身。它与注入 agent 环境的 scoped
        // token 是两级凭据（见 AttachState::scoped_tokens）——后者的泄露面是「agent
        // 的全部后代进程」，这里的泄露面是「能读此数据目录的同用户进程」，预存风险，
        // 由文件权限（unix 0600）与 pid 判活收敛。
        // `pid` 是这份登记的有效性凭据：正常退出时 `shutdown` 会删文件，但崩溃时删不掉，
        // 而端口可能已被无关进程回收——reporter 必须靠 pid 判活来识别陈旧文件（见 attach.rs）。
        #[cfg(not(test))]
        if let Some(dir) = crate::db_path().parent() {
            let discovery = BrokerDiscovery {
                endpoint: endpoint.to_string(),
                token: self.attach.token.clone(),
                pid: std::process::id(),
                protocol_version: CURRENT_PROTOCOL_VERSION,
            };
            if let Ok(json) = serde_json::to_string(&discovery) {
                let _ = std::fs::create_dir_all(dir);
                let path = dir.join(APPROVAL_BROKER_FILE);
                // 原子写：reporter（每个 hook 一个进程）随时在读这份文件，直接 write 先截断再写，
                // 读到空/半截 JSON 就把审批静默回落 TUI。token 等于 PTY 完全接管权：secure 版的
                // 临时文件从创建起就是 0600（unix），rename 后不存在「先宽后收紧」的暴露窗口，
                // 取代原先写完再 chmod 的纵深防御。
                // 写失败要留痕：agent 侧的表现只是「审批默默回到 TUI」，没有日志根本查不到磁盘满/无权限。
                if let Err(error) = meowo_agent::fsutil::write_atomic_secure(&path, &json) {
                    eprintln!(
                        "审批 broker discovery 文件写入失败（外部终端的审批将回落 TUI）: {error}"
                    );
                }
            }
        }
        let broker = self.clone();
        std::thread::spawn(move || {
            // 线程 per 连接且鉴权在 spawn 之后：loopback 上任何本地进程都能 connect，
            // 10s 握手读超时只保证单个连接不永久占线程，挡不住窗口内的无界堆积——
            // 失控进程反复建连即可耗尽线程数。名额封顶，超了直接关连接（正常客户端会重试）。
            let inflight = Arc::new(AtomicUsize::new(0));
            for stream in listener.incoming() {
                let Ok(stream) = stream else {
                    // accept 出错（句柄耗尽等）多为持续状态，裸 continue 会热旋占满一个核。
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    continue;
                };
                // 单 accept 线程，load 后再 add 无竞争窗口。
                if inflight.load(Ordering::Acquire) >= MAX_ATTACH_HANDSHAKES {
                    drop(stream);
                    continue;
                }
                inflight.fetch_add(1, Ordering::AcqRel);
                let slot = HandshakeSlot(inflight.clone());
                let broker = broker.clone();
                std::thread::spawn(move || {
                    let _ = broker.handle_attach(stream, Some(slot));
                });
            }
        });
        Ok(())
    }

    /// GUI 退出时的清理。不做的话：(1) discovery 文件残留，下一个 reporter 会连向一个
    /// 早已不属于我们的端口；(2) 托管 PTY 的子进程被孤儿化（Windows 上 conhost 一并残留）。
    pub(crate) fn shutdown(&self) {
        // 先置位再抢锁 drain：登记路径（register_spawned）在同一把锁内复核这个标志，
        // 置位之后完成的 spawn 会被拒并当场收尾，drain 之后不会有新会话混进表里。
        // Release：纯 store 不能用 AcqRel（那是给读改写的）。这里要的正是「置位对随后
        // 拿到同一把锁的线程可见」，Release 与登记路径的 Acquire 读配对即可。
        self.shutting_down.store(true, Ordering::Release);
        #[cfg(not(test))]
        if let Some(dir) = crate::db_path().parent() {
            let _ = std::fs::remove_file(dir.join(APPROVAL_BROKER_FILE));
        }
        if let Ok(mut sessions) = self.sessions.lock() {
            // ClosePseudoConsole 对僵死的 conhost 永不返回，退出路径同样不许被它拖死
            //（表现为窗口没了、进程残留）：句柄批量取出丢牺牲线程。正常情况毫秒级关完、
            // 赶在进程退出前生效；僵死情况同步关也一样关不掉，不欠新的孤儿。
            let mut masters = Vec::new();
            for (_, managed) in sessions.drain() {
                // 锁有界（保证路径纪律，见 lock_within）：拿不到 child 锁时 kill_descendants
                // 仍按 pid 兜杀，直接子进程随后被杀树/句柄回收覆盖。
                if let Some(mut child) =
                    lock_within(&managed.child, std::time::Duration::from_millis(500))
                {
                    let _ = child.kill();
                }
                // kill 只及直接子进程（portable-pty 不建 Job Object）：agent 拉起的
                // MCP server 等孙进程要按快照兜杀，否则应用退出后残留在系统里。
                if let Some(pid) = managed.child_pid {
                    crate::proc::kill_descendants(pid);
                }
                // conhost 先杀再关句柄：僵死的 conhost 会让下面牺牲线程里的
                // ClosePseudoConsole 永不返回、孤儿常驻；先 TerminateProcess 它，
                // 句柄关闭立即完成，agent 若还挂在内核等待上也随之解除。
                // 反正整个会话都在退出，强杀与优雅关闭殊途同归。
                if let Some(pid) = managed.conhost_pid {
                    crate::proc::kill_pid(pid);
                }
                // 同 stop：不关伪终端的话 conhost 会作为孤儿留在系统里。
                if let Some(mut master) =
                    lock_within(&managed.master, std::time::Duration::from_millis(500))
                {
                    masters.push(master.take());
                }
            }
            if !masters.is_empty() {
                std::thread::spawn(move || drop(masters));
            }
        }
    }

    /// chat 窗终端视图声明「正在看」的会话（register_terminal_viewer 命令）。
    /// emitter 只对它推送实时帧，见 [`Self::viewed_session`]。
    pub(crate) fn set_viewer(&self, session_id: i64) {
        self.viewed_session.store(session_id, Ordering::Release);
    }

    /// 注销「正在看」，带 CAS 语义：只在 viewed 仍是自己时清零——React 重挂时旧实例的
    /// cleanup 可能晚于新实例的注册落地，无条件清零会把新注册抹掉，实时流就此断掉
    /// （只剩快照兜底，表现为终端每 80ms 一跳的卡顿画面）。
    pub(crate) fn clear_viewer(&self, session_id: i64) {
        let _ = self.viewed_session.compare_exchange(
            session_id,
            0,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }

    /// 关窗兜底的无条件清零：chat 窗销毁后它名下的注册整体失效（无 CAS 竞态——新窗
    /// 的注册只可能发生在新窗挂载之后，先于它的清零抹不掉）。漏清会让 emitter 对一
    /// 个已不存在的消费者白做 base64 + emit（pty-output 改 app 级 emit 后，emit 侧
    /// 不再有「窗口不存在」这道闸，清口只能落在关窗这里）。
    pub(crate) fn reset_viewer(&self) {
        self.viewed_session.store(0, Ordering::Release);
    }

    /// 该会话此刻是否由 Meowo 的 PTY 持有。
    /// 前端拿来写输入的 id（可能是建会话时的临时 id）对应的看板会话 id。
    pub(crate) fn board_id(&self, session_id: i64) -> Option<i64> {
        let session = self.lookup(session_id).ok().flatten()?;
        Some(session.session_id.load(Ordering::Acquire))
    }

    pub(crate) fn is_managed(&self, session_id: i64) -> bool {
        self.sessions
            .lock()
            .is_ok_and(|sessions| sessions.contains_key(&session_id))
    }

    /// 托管会话的 PTY 子进程 pid（Lead 原生续跑按它找该 TUI 开放的本机服务端口）。
    pub(crate) fn child_pid(&self, session_id: i64) -> Option<u32> {
        self.sessions
            .lock()
            .ok()?
            .get(&session_id)
            .and_then(|managed| managed.child_pid)
    }

    /// 会话已退出时，取退出码与输出尾部的可读文本（诊断用）。仍在运行/从未运行 → None。
    /// CLI 拒绝启动（如 resume 一个正被占用的会话）时，原因只存在于这段输出里。
    pub(crate) fn exit_info(&self, session_id: i64) -> Option<(Option<u32>, String)> {
        let completed = self.completed.lock().ok()?.get(&session_id).cloned()?;
        Some((completed.code, readable_tail(&completed.data, 240)))
    }

    /// 该会话累计产出的输出字节数（仍在运行时）。读一个原子量，可用于高频轮询。
    /// 秒退探测用它当「进程确实活起来了」的信号，好提前结束等待。
    pub(crate) fn output_len(&self, session_id: i64) -> u64 {
        self.sessions
            .lock()
            .ok()
            .and_then(|sessions| {
                sessions
                    .get(&session_id)
                    .map(|s| s.output_end.load(Ordering::Acquire))
            })
            .unwrap_or(0)
    }

    /// 临时 id → 真实会话 id 的绑定结果。**只读不消费**：对话窗口以 250ms 轮询它，前端
    /// 重绑终端（临时 id → 真实 id 的平滑切换）也会再查一次确认同一 PTY；一次性消费会
    /// 让其中一方永远等不到真实 id。绑定表随 PTY 退出清理（见 reader 线程），不会无限增长。
    pub(crate) fn binding(&self, temp_id: i64) -> Option<i64> {
        self.attach
            .bindings
            .lock()
            .ok()
            .and_then(|bindings| bindings.get(&temp_id).copied())
    }

    /// 外部同步终端（attach 客户端）在线状态推送（`pty-external-viewers` 事件）。
    /// 对话页据此提示「输入可能交错」（T-14：双视图同写同一 PTY 无互斥）。桌面端
    /// 快照不是常开轮询通道，订阅表增删那一刻必须主动推；初始值由快照的
    /// `external_viewers` 字段承担。调用点与订阅表写点同函数（handle_attach），
    /// 判定与表严格同步。app 级 emit，不绑窗口 label（PTY 事件解耦）：chat 窗不在
    /// （未开/已关）时事件落空，它再开时会先取快照。
    fn emit_external_viewers(&self, session: &ManagedPty, online: bool) {
        let Some(app) = self.attach.app.lock().ok().and_then(|app| app.clone()) else {
            return;
        };
        let _ = app.emit(
            "pty-external-viewers",
            ExternalViewersEvent {
                session_id: session.session_id.load(Ordering::Acquire),
                online,
            },
        );
    }

    /// 该会话此刻的外部同步终端（attach 客户端）状态，在线判定与激活目标一次锁内取齐
    /// （拆开取会被 detach 竞态穿插，见 [`ExternalViewer`]）。
    ///
    /// 订阅表只在 handle_attach 里增删：客户端断开（外部终端窗口被关）时 read 循环 EOF、
    /// 同一函数尾部立即摘除订阅——判定与「确有活的外部视图」严格同步，可作「再点卡片该
    /// 聚焦已有窗口还是新开一个」的判据。对话窗口不经 socket 订阅，不计入。激活目标取
    /// 最近一个上报 pid 的订阅者，供反查实际宿主，绝不看「恢复终端」设置——设置与视图
    /// 实际所在的应用可能不一致。
    ///
    /// Windows/macOS 的 attach 查重共用（见 attach_in_external_terminal）；
    /// 逻辑平台无关，留在 cfg 外全平台编译与单测。
    #[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
    pub(crate) fn external_viewer(&self, session_id: i64) -> ExternalViewer {
        let Some(session) = self
            .sessions
            .lock()
            .ok()
            .and_then(|sessions| sessions.get(&session_id).cloned())
        else {
            return ExternalViewer::None;
        };
        let Ok(subscribers) = session.subscribers.lock() else {
            return ExternalViewer::None;
        };
        if subscribers.is_empty() {
            return ExternalViewer::None;
        }
        match subscribers
            .iter()
            .rev()
            .find_map(|subscriber| subscriber.pid)
        {
            Some(pid) => ExternalViewer::Pid(pid),
            None => ExternalViewer::Legacy,
        }
    }

    /// 所有托管会话已发布的屏幕状态（sid → [`ScreenSight`]）。
    /// 只含仍在运行且已过启动宽限、有规则集的会话。状态判定用 [`Self::status_screen_states`]。
    pub(crate) fn screen_states(&self) -> HashMap<i64, ScreenSight> {
        self.sessions
            .lock()
            .map(|sessions| {
                sessions
                    .iter()
                    .filter_map(|(sid, managed)| {
                        let debounce = managed.probe.debounce.lock().ok()?;
                        let state = debounce.published()?;
                        let source = debounce.source();
                        // CLI 刚清空记录、节拍还没按屏幕重判（≤ 一个节拍）：自报的旧结论
                        // 已没人担保，宁可暂缺（消费方退回 DB 状态）也不报过期值。
                        if source == crate::detect::ScreenSource::Reported
                            && managed.probe.reported_state().is_none()
                        {
                            return None;
                        }
                        let retry = managed.probe.retry.lock().ok().and_then(|retry| *retry);
                        Some((
                            *sid,
                            ScreenSight {
                                state: state.as_str(),
                                fallback: debounce.published_is_fallback(),
                                retry,
                                source,
                                blocked_kind: debounce.blocked_kind().map(|kind| kind.as_str()),
                            },
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// 参与状态判定的屏幕状态：[`Self::screen_states`] 去掉对话界面会话（`acp::is_active`）。
    /// 列表、角标、对话页、通知都取这一份；诊断（screen_detect_explain）仍看原始画面。
    pub(crate) fn status_screen_states(&self) -> HashMap<i64, ScreenSight> {
        without_chat_hosted(self.screen_states(), crate::acp::is_active)
    }

    /// 诊断用：某会话的末屏快照与 provider 标签（explain 命令现场重跑规则）。
    pub(crate) fn screen_probe_snapshot(
        &self,
        session_id: i64,
    ) -> Option<(crate::detect::ScreenSnapshot, String)> {
        // 走 lookup 解析临时 id → 真 id 的绑定:对话页在认领前后都可能持临时 id 读屏
        // (managed_terminal_screen,issue #72),直接查表会在这窗口里恒 None,与 write 不对称。
        let managed = self.lookup(session_id).ok().flatten()?;
        let snapshot = managed.probe.snapshot()?;
        Some((snapshot, managed.probe.provider.clone()))
    }

    /// 诊断用：某会话此刻的 OSC 7501 情况（临时 id 同样经 lookup 解析）。
    pub(crate) fn program_diagnostics(&self, session_id: i64) -> ProgramDiagnosticsDto {
        self.lookup(session_id)
            .ok()
            .flatten()
            .map(|managed| managed.probe.program_diagnostics())
            .unwrap_or_default()
    }

    pub(crate) fn screen_frame(
        &self,
        session_id: i64,
    ) -> Option<meowo_protocol::ipc::TerminalScreenFrameDto> {
        // 与写入共用临时 sid 的绑定解析，认领前后不能读到不同会话的光标。
        self.lookup(session_id).ok().flatten()?.probe.frame()
    }

    pub(crate) fn screen_painted(
        &self,
        session_id: i64,
    ) -> Option<meowo_protocol::ipc::TerminalPaintDto> {
        self.lookup(session_id).ok().flatten()?.probe.painted()
    }

    /// 启动屏幕检测节拍线程（幂等）。每 [`DETECT_TICK`] 过一遍所有托管会话：
    /// 无新输出且无待确认降级的会话整轮跳过，空闲时近乎零开销。任何会话状态变化
    /// 都合流成一次看板刷新（emit_board_changed 自带 300ms 合并窗口）。
    ///
    /// 例外是「运行中 → 空闲/阻塞」的**降级**转变（T-15）：检测节拍（300ms）+ 防抖
    /// 确认（≤700ms）之后，再叠 board 合流（300ms）与前端刷新节流（400ms），最坏
    /// ~1.7s 才落看板——而「agent 停下来等你」恰是角标最该即时的转变。降级转变在
    /// 合流之外直发 `board-urgent`（前端绕过节流立即重拉），合流的 board-changed
    /// 照发（侧栏等其它消费者与回声兜底）。
    pub(crate) fn start_screen_detect(&self) {
        if self.detect_started.swap(true, Ordering::AcqRel) {
            return;
        }
        let broker = self.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(DETECT_TICK);
            if broker.shutting_down.load(Ordering::Acquire) {
                return;
            }
            let sessions: Vec<(i64, Arc<ManagedPty>)> = broker
                .sessions
                .lock()
                .map(|sessions| {
                    sessions
                        .iter()
                        .map(|(sid, managed)| (*sid, managed.clone()))
                        .collect()
                })
                .unwrap_or_default();
            let now = std::time::Instant::now();
            let mut changed = false;
            let mut downgraded: Vec<(i64, crate::detect::ScreenState)> = Vec::new();
            for (sid, managed) in &sessions {
                // tick 之前的已发布值：判断这次变化是升级还是降级（tick 返回的仅是转变后状态）。
                let prev = managed
                    .probe
                    .debounce
                    .lock()
                    .ok()
                    .and_then(|debounce| debounce.published());
                let end = managed.output_end.load(Ordering::Acquire);
                if let Some(new) = managed.probe.tick(end, now) {
                    changed = true;
                    if is_downgrade(prev, new) {
                        downgraded.push((*sid, new));
                    }
                }
            }
            if changed {
                if let Some(app) = broker.attach.app.lock().ok().and_then(|app| app.clone()) {
                    // 高优通道：绕过 BOARD_TX 合流直接 emit（语义见函数文档）。
                    for (sid, state) in &downgraded {
                        let _ = app.emit(
                            "board-urgent",
                            meowo_protocol::ipc::BoardUrgentEvent {
                                session_id: *sid,
                                state: state.as_str().to_string(),
                            },
                        );
                    }
                    crate::watch::emit_board_changed(&app, "screen-state");
                }
            }
        });
    }

    /// attach 前置校验：会话确实由本进程的 PTY 持有，且 attach 服务已在监听。
    /// 刻意不返回 endpoint/token——它们经 discovery 文件（unix 下 0600）交给客户端，
    /// 不进外部终端的进程参数（argv 对同机其他进程可见，token 等于 PTY 完全接管权）。
    pub(crate) fn ensure_attachable(&self, session_id: i64) -> Result<(), String> {
        if !self
            .sessions
            .lock()
            .map_err(|_| LOCK_POISONED)?
            .contains_key(&session_id)
        {
            return Err("该会话尚未由 Meowo 接管".into());
        }
        self.attach
            .endpoint
            .lock()
            .map_err(|_| LOCK_POISONED)?
            .ok_or("attach 服务未启动")?;
        Ok(())
    }

    /// 此刻 broker 手里还压着审批请求的会话（批量版，供看板/角标一次取齐）。
    ///
    /// 这是「agent 真的在等你批」的**实时**事实源：`PermissionRequest` hook 阻塞期间请求挂在
    /// 这儿，hook 一返回（放行 / 拒绝 / 交还终端）就没了。DB 里的 `pending_review` 则要等到
    /// 下一个 hook 事件（PostToolUse/Stop）才清——被放行的工具跑多久，那个标记就滞留多久。
    pub(crate) fn approval_session_ids(&self) -> HashSet<i64> {
        self.attach
            .approvals
            .lock()
            .map(|approvals| {
                approvals
                    .values()
                    .map(|pending| pending.request.session_id)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn pending_approval(&self, session_id: i64) -> Option<ApprovalRequest> {
        self.attach
            .approvals
            .lock()
            .ok()?
            .values()
            // 挂起代答的提问也在 approvals 表里，但它属于题面卡（interactive_question
            // 出口），不能被当成普通审批吐出去——否则前端同一次提问双卡（审批卡+题面卡）。
            .find(|pending| {
                pending.request.session_id == session_id
                    && pending.request.tool_name != "AskUserQuestion"
            })
            .map(|pending| pending.request.clone())
    }

    /// 此刻挂着同步题面(AskUserQuestion)的会话(批量版,供远程徽标扫描)。
    /// 与 [`Self::interactive_question`] 同一 TTL 口径（共用 pruned_interactive_questions，
    /// 挂起代答中的题面不过期）:过期条目就地清掉,不点亮徽标。
    pub(crate) fn interactive_question_session_ids(&self) -> HashSet<i64> {
        self.pruned_interactive_questions()
            .map(|questions| questions.keys().copied().collect())
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub(crate) fn resolve_approval(
        &self,
        session_id: i64,
        request_id: &str,
        decision: ApprovalDecision,
    ) -> Result<(), String> {
        let mut approvals = self.attach.approvals.lock().map_err(|_| LOCK_POISONED)?;
        if approvals
            .get(request_id)
            .ok_or("审批请求已结束")?
            .request
            .session_id
            != session_id
        {
            return Err("审批请求不属于该会话".into());
        }
        let pending = approvals.remove(request_id).expect("刚验证存在的审批请求");
        drop(approvals);
        pending
            .response
            .send(decision)
            .map_err(|_| "审批请求已结束".into())
    }

    pub(crate) fn resolve_approval_choice(
        &self,
        session_id: i64,
        request_id: &str,
        choice: &str,
    ) -> Result<(), String> {
        let mut approvals = self.attach.approvals.lock().map_err(|_| LOCK_POISONED)?;
        let pending = approvals.get(request_id).ok_or("审批请求已结束")?;
        if pending.request.session_id != session_id {
            return Err("审批请求不属于该会话".into());
        }
        let decision = approval_decision_for_choice(&pending.request, choice)?;
        let pending = approvals.remove(request_id).expect("刚验证存在的审批请求");
        drop(approvals);
        pending
            .response
            .send(decision)
            .map_err(|_| "审批请求已结束".into())
    }

    /// 该会话待处理的 AskUserQuestion 题面（前端轮询用，补 emit 丢失的事件）。
    ///
    /// 超过 [`INTERACTIVE_QUESTION_TTL_MS`] 的条目视为过期并顺手清掉：题面卡的去留最终由
    /// 前端的收卡信号决定（作答/取消后 transcript 增长或回合结束），后端无从得知用户
    /// 何时答完，只能靠 TTL 兜底——与前端的 180s 兜底同一量级，早于它过期即可。
    pub(crate) fn interactive_question(&self, session_id: i64) -> Option<ApprovalRequest> {
        self.pruned_interactive_questions()?
            .get(&session_id)
            .map(|(request, _)| request.clone())
    }

    /// 按 TTL 清掉过期题面后返回题面表（已加锁）。所有读题面表的出口都必须经这里，
    /// TTL 口径只有这一份。
    ///
    /// 挂起代答中的题面（request_id 仍在 approvals 表）豁免 TTL：代答不限时，远比 TTL 长，
    /// 不豁免的话挂起中途题面就被清掉、轮询丢卡。2026-11-20 实拍：手机徽标扫描
    /// （interactive_question_session_ids）曾自带一份不豁免的 TTL，提问挂了 9 小时后手机一打开
    /// 就把题面删了，只剩答不了的兜底卡。
    /// 先取 approvals 快照再锁 questions，两把锁不嵌套。
    fn pruned_interactive_questions(
        &self,
    ) -> Option<std::sync::MutexGuard<'_, HashMap<i64, (ApprovalRequest, i64)>>> {
        let held: HashSet<String> = self
            .attach
            .approvals
            .lock()
            .map(|approvals| approvals.keys().cloned().collect())
            .unwrap_or_default();
        let mut questions = self.attach.interactive_questions.lock().ok()?;
        let now = crate::now_ms();
        questions.retain(|_, (request, at)| {
            held.contains(&request.request_id)
                || now.saturating_sub(*at) < INTERACTIVE_QUESTION_TTL_MS
        });
        Some(questions)
    }

    /// 题面的 GUI 出口：answerable = broker 此刻仍持有该请求（挂起中，可 resolve 代答）。
    /// 挂起结算/超时后 approvals 出表，下一拍轮询这里自然翻 false，前端卡片随之降级为
    /// 纯展示——不需要额外的 cleared 事件。
    pub(crate) fn interactive_question_dto(
        &self,
        session_id: i64,
    ) -> Option<meowo_protocol::ipc::PendingApprovalDto> {
        let request = self.interactive_question(session_id)?;
        let answerable = self
            .attach
            .approvals
            .lock()
            .is_ok_and(|approvals| approvals.contains_key(&request.request_id));
        let mut dto = meowo_protocol::ipc::PendingApprovalDto::from(request);
        dto.answerable = answerable;
        Some(dto)
    }

    pub(crate) fn runtime_question(
        &self,
        session_id: i64,
    ) -> Option<meowo_protocol::runtime_request::RuntimeRequestDto> {
        if let Some(request) = self.interactive_question(session_id) {
            if !runtime_request_supported(&request) {
                return None;
            }
            let broker_live = self
                .attach
                .approvals
                .lock()
                .is_ok_and(|approvals| approvals.contains_key(&request.request_id));
            if !broker_live {
                if let Some(terminal) = self.terminal_runtime_request(&request.request_id) {
                    return Some(terminal);
                }
            }
            return runtime_request_dto(request, broker_live);
        }
        self.latest_terminal_runtime_request(
            session_id,
            meowo_protocol::runtime_request::RuntimeRequestKind::Question,
        )
    }

    pub(crate) fn runtime_approval(
        &self,
        session_id: i64,
    ) -> Option<meowo_protocol::runtime_request::RuntimeRequestDto> {
        if let Some(request) = self.pending_approval(session_id) {
            return runtime_request_dto(request, true);
        }
        self.latest_terminal_runtime_request(
            session_id,
            meowo_protocol::runtime_request::RuntimeRequestKind::Approval,
        )
    }

    /// 一次查询同时给出审批与提问；两者拥有独立终态，不能共用一个可选字段互相覆盖。
    pub(crate) fn runtime_requests(
        &self,
        session_id: i64,
    ) -> Vec<meowo_protocol::runtime_request::RuntimeRequestDto> {
        [self.runtime_approval(session_id), self.runtime_question(session_id)]
            .into_iter()
            .flatten()
            .collect()
    }

    fn terminal_runtime_request(
        &self,
        request_id: &str,
    ) -> Option<meowo_protocol::runtime_request::RuntimeRequestDto> {
        let receipt = self
            .attach
            .runtime_request_receipts
            .lock()
            .ok()?
            .get(request_id)?
            .clone();
        runtime_request_dto(receipt.request, false)
            .map(|dto| dto.with_terminal_state(receipt.status, receipt.reason))
    }

    fn latest_terminal_runtime_request(
        &self,
        session_id: i64,
        kind: meowo_protocol::runtime_request::RuntimeRequestKind,
    ) -> Option<meowo_protocol::runtime_request::RuntimeRequestDto> {
        let request_id = self
            .attach
            .runtime_request_receipts
            .lock()
            .ok()?
            .iter()
            .filter(|(_, receipt)| {
                receipt.request.session_id == session_id
                    && runtime_request_kind(&receipt.request) == Some(kind)
            })
            .max_by_key(|(_, receipt)| receipt.at)
            .map(|(id, _)| id.clone())?;
        self.terminal_runtime_request(&request_id)
    }

    /// 入表后重新声明这条请求的等待状态。reporter 的首次落库发生在入表之前；与另一请求
    /// 的结算清理交错时，这把锁保证「入表 + 重申」与「确认无其他请求 + 清理」不会交叉。
    fn insert_pending_approval(
        &self,
        request: &ApprovalRequest,
        response: mpsc::Sender<ApprovalDecision>,
        db_path: &std::path::Path,
    ) -> Result<(), String> {
        let mut approvals = self.attach.approvals.lock().map_err(|_| LOCK_POISONED)?;
        approvals.insert(
            request.request_id.clone(),
            PendingApproval {
                request: request.clone(),
                response,
            },
        );
        if let Ok(store) = crate::open_store(db_path) {
            let kind = match request.tool_name.as_str() {
                "AskUserQuestion" => meowo_store::PendingReview::Question,
                "ExitPlanMode" => meowo_store::PendingReview::Plan,
                _ => meowo_store::PendingReview::Approval,
            };
            let _ = store.set_pending_review(request.session_id, kind, crate::now_ms());
        }
        Ok(())
    }

    /// 不经 reporter 长连接的审批来源（ACP 的 `session/request_permission`，见 acp/session.rs）：
    /// 与 [`Self::handle_approval`] 的普通审批段同一套登记、召唤窗口、事件与收尾，只是在调用方
    /// 线程里等决定，不需要 TcpStream。等不到（窗口起不来、超时）返回 `Pass`，由调用方决定怎么回 agent。
    pub(crate) fn hold_external_approval(
        &self,
        request: &ApprovalRequest,
        timeout: std::time::Duration,
    ) -> ApprovalDecision {
        use meowo_protocol::runtime_request::RuntimeRequestStatus;
        // 对话宿主转来的提问（Claude 的 AskUserQuestion、Codex 的 requestUserInput、ACP 的表单提问）
        // 和 hook 的挂起代答走同一个出口：先入题面表，发 interactive-question，前端渲染可作答的
        // 提问卡。只进审批表的话，审批出口按设计跳过提问、题面出口又读不到它，会话卡死在提问上。
        let question = request.tool_name == "AskUserQuestion";
        if question {
            if let Ok(mut questions) = self.attach.interactive_questions.lock() {
                questions.insert(request.session_id, (request.clone(), crate::now_ms()));
            }
        }
        let (tx, rx) = mpsc::channel();
        if self
            .insert_pending_approval(request, tx, &crate::db_path())
            .is_err()
        {
            if question {
                self.clear_interactive_question(request.session_id);
            }
            return ApprovalDecision::Pass;
        }
        let hold = self.ensure_approval_window(request.session_id);
        let finish = |status, reason| {
            if let Ok(mut approvals) = self.attach.approvals.lock() {
                approvals.remove(&request.request_id);
            }
            self.record_runtime_request_outcome(request, status, reason, None);
            if question {
                // 答过、撤回或进程退出：题面一并收掉，轮询不会把它弹回来。
                self.clear_interactive_question(request.session_id);
                // 撤回（中断）的提问也发结束事件，前端照实说「已取消」。答过的不发。
                if matches!(status, RuntimeRequestStatus::Cancelled) {
                    self.emit_approval_ended(request, status);
                }
            } else {
                self.emit_approval_ended(request, status);
            }
            self.clear_pending_review_if_no_requests(&crate::db_path(), request.session_id);
        };
        if matches!(hold, ApprovalHold::Reject) {
            finish(RuntimeRequestStatus::Cancelled, "consumer_unavailable");
            return ApprovalDecision::Pass;
        }
        if question {
            self.emit_question(request, true);
        } else {
            self.emit_pending_approval(request);
        }
        match rx.recv_timeout(timeout) {
            // 宿主撤回的（用户中断回合、进程退出）记成「已取消」，卡片提示照实说，不说成「在别处处理」。
            Ok(decision) if take_withdrawn(&request.request_id) => {
                finish(RuntimeRequestStatus::Cancelled, "withdrawn");
                decision
            }
            Ok(decision) => {
                finish(RuntimeRequestStatus::Resolved, "answered");
                decision
            }
            Err(_) => {
                take_withdrawn(&request.request_id);
                finish(RuntimeRequestStatus::Expired, "timed_out");
                ApprovalDecision::Pass
            }
        }
    }

    /// 撤回一条还没答的外部审批（ACP 回合被取消、进程退出）：卡片随之消失。
    pub(crate) fn cancel_external_approval(&self, request_id: &str) {
        let removed = self
            .attach
            .approvals
            .lock()
            .ok()
            .and_then(|mut a| a.remove(request_id));
        if let Some(pending) = removed {
            mark_withdrawn(request_id);
            let _ = pending.response.send(ApprovalDecision::Pass);
        }
    }

    /// 仅在没有其他 broker 请求时做会话级兜底清理。锁覆盖检查与写入；新请求一旦先入表，
    /// 这次清理就跳过，后入表的请求则由 [`Self::insert_pending_approval`] 重申自己的标记。
    pub(crate) fn clear_pending_review_if_no_requests(&self, db_path: &std::path::Path, session_id: i64) {
        let Ok(approvals) = self.attach.approvals.lock() else {
            return;
        };
        if approvals.values().any(|pending| pending.request.session_id == session_id) {
            return;
        }
        if let Ok(store) = crate::open_store(db_path) {
            let _ = store.clear_pending_review(session_id, crate::now_ms());
        }
    }

    fn record_runtime_request_outcome(
        &self,
        request: &ApprovalRequest,
        status: meowo_protocol::runtime_request::RuntimeRequestStatus,
        reason: &str,
        choice: Option<&str>,
    ) {
        if !runtime_request_supported(request) {
            return;
        }
        let now = crate::now_ms();
        let Ok(mut receipts) = self.attach.runtime_request_receipts.lock() else {
            return;
        };
        receipts.retain(|_, receipt| now.saturating_sub(receipt.at) < RUNTIME_REQUEST_RECEIPT_TTL_MS);
        if receipts.len() >= RUNTIME_REQUEST_RECEIPT_LIMIT
            && !receipts.contains_key(&request.request_id)
        {
            if let Some(oldest) = receipts
                .iter()
                .min_by_key(|(_, receipt)| receipt.at)
                .map(|(id, _)| id.clone())
            {
                receipts.remove(&oldest);
            }
        }
        receipts
            .entry(request.request_id.clone())
            .and_modify(|receipt| {
                receipt.status = status;
                receipt.reason = reason.to_string();
                receipt.at = now;
                if choice.is_some() {
                    receipt.choice = choice.map(str::to_string);
                }
            })
            .or_insert_with(|| RuntimeRequestReceipt {
                request: request.clone(),
                choice: choice.map(str::to_string),
                status,
                reason: reason.to_string(),
                at: now,
            });
    }

    pub(crate) fn respond_runtime_request(
        &self,
        session_id: i64,
        request_id: &str,
        choice: &str,
    ) -> Result<RuntimeResponseOutcome, String> {
        let now = crate::now_ms();
        {
            let mut receipts = self
                .attach
                .runtime_request_receipts
                .lock()
                .map_err(|_| LOCK_POISONED)?;
            receipts.retain(|_, receipt| now.saturating_sub(receipt.at) < RUNTIME_REQUEST_RECEIPT_TTL_MS);
            if let Some(receipt) = receipts.get(request_id) {
                if receipt.request.session_id != session_id {
                    return Err("runtime_request/session_mismatch".into());
                }
                return if receipt.choice.as_deref() == Some(choice) {
                    Ok(RuntimeResponseOutcome::ReceiptReplay)
                } else {
                    Err("runtime_request/already_resolved".into())
                };
            }
        }

        let mut approvals = self
            .attach
            .approvals
            .lock()
            .map_err(|_| LOCK_POISONED)?;
        // 两个客户端可同时通过上面的收据检查；等待 approvals 锁后再复核一次。
        if let Some(receipt) = self
            .attach
            .runtime_request_receipts
            .lock()
            .map_err(|_| LOCK_POISONED)?
            .get(request_id)
        {
            return if receipt.request.session_id == session_id && receipt.choice.as_deref() == Some(choice) {
                Ok(RuntimeResponseOutcome::ReceiptReplay)
            } else if receipt.request.session_id != session_id {
                Err("runtime_request/session_mismatch".into())
            } else {
                Err("runtime_request/already_resolved".into())
            };
        }
        let pending = approvals
            .get(request_id)
            .ok_or("runtime_request/not_resumable")?;
        if pending.request.session_id != session_id {
            return Err("runtime_request/session_mismatch".into());
        }
        if !runtime_request_supported(&pending.request) {
            return Err("runtime_request/unsupported".into());
        }
        let decision = approval_decision_for_choice(&pending.request, choice)?;
        let pending = approvals.remove(request_id).expect("刚验证存在的运行时请求");
        let request = pending.request.clone();
        if pending.response.send(decision).is_err() {
            self.record_runtime_request_outcome(
                &request,
                meowo_protocol::runtime_request::RuntimeRequestStatus::Cancelled,
                "peer_gone",
                None,
            );
            return Err("runtime_request/not_resumable".into());
        }

        let (status, reason) = if choice == "pass" {
            (
                meowo_protocol::runtime_request::RuntimeRequestStatus::Cancelled,
                "passed_to_terminal",
            )
        } else {
            (
                meowo_protocol::runtime_request::RuntimeRequestStatus::Resolved,
                "answered",
            )
        };
        self.record_runtime_request_outcome(&request, status, reason, Some(choice));
        Ok(RuntimeResponseOutcome::Delivered)
    }

    /// 用户已处理完该题面（前端收卡时调用）：撤下表，避免轮询把答过的题重新弹出来。
    pub(crate) fn clear_interactive_question(&self, session_id: i64) {
        if let Ok(mut questions) = self.attach.interactive_questions.lock() {
            questions.remove(&session_id);
        }
    }

    /// 前端「收卡」的出口：只撤已经了结的题面。broker 还持有这条提问（hook 仍在等作答）时
    /// 拒绝撤下——那时终端里没有表单，题面卡是唯一的作答入口，撤掉它会话就卡死，只能 Esc
    /// 打断整轮（2026-11-20 实拍：hook 挂了 10 小时，手机只剩「没认出选项」的兜底卡）。
    /// 前端的收卡判断是推测（transcript 变长、回合状态），持有中的请求以 broker 为准。
    /// 返回是否真的撤下。
    ///
    /// 锁顺序 approvals → interactive_questions（别处两把锁都不嵌套，不会反序）：「是否持有」
    /// 与「删除」在同一临界区里判定。残留窗口：handle_approval 先入题面表、隔一次建通道再入
    /// approvals，收卡恰好落在这两步之间仍会被当成未持有——微秒级，且前端没见过这张卡就不会
    /// 来收它，接受。
    pub(crate) fn dismiss_settled_interactive_question(&self, session_id: i64) -> bool {
        let Ok(approvals) = self.attach.approvals.lock() else {
            return false;
        };
        let Ok(mut questions) = self.attach.interactive_questions.lock() else {
            return false;
        };
        let held = questions
            .get(&session_id)
            .is_some_and(|(request, _)| approvals.contains_key(&request.request_id));
        if held {
            return false;
        }
        questions.remove(&session_id).is_some()
    }

    /// 对话窗/手机端此刻停在哪些会话上。审批消费者租约由对话页的 useEffect 在切到某
    /// 会话后注册、切走时注销，语义正是「有个视图正显示这条会话」——通知抑制复用它当
    /// 「用户正在看」的信号，不必再造一套上报。手机端新鲜租约同样算「在看」（人在
    /// 手机上看着，桌面 toast 不必弹）；过期远端租约不算。
    pub(crate) fn viewed_session_ids(&self) -> HashSet<i64> {
        let now = crate::now_ms();
        self.attach
            .approval_consumers
            .lock()
            .map(|consumers| {
                consumers
                    .iter()
                    // 用更严的 viewing 判活(非 60s 租约):兜里的手机不该压住桌面 toast。
                    .filter(|(id, lease)| consumer_lease_viewing(id, lease.seen_ms, now))
                    .map(|(_, lease)| lease.session_id)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn has_approval_consumer(&self, session_id: i64) -> bool {
        let now = crate::now_ms();
        self.attach
            .approval_consumers
            .lock()
            .is_ok_and(|consumers| {
                consumers.iter().any(|(id, lease)| {
                    lease.session_id == session_id && consumer_lease_fresh(id, lease.seen_ms, now)
                })
            })
    }

    /// 手机端是否正看着这条会话（新鲜的 `remote:` 租约）。审批/提问闸门据此
    /// 短路：远端就位时请求直接可领取，且**不召唤桌面窗**——人在手机上，弹桌面窗
    /// 是夺屏（与「用户正盯着别的会话不切窗」同一条产品判断）。
    fn has_fresh_remote_consumer(&self, session_id: i64) -> bool {
        let now = crate::now_ms();
        self.attach
            .approval_consumers
            .lock()
            .is_ok_and(|consumers| {
                consumers.iter().any(|(id, lease)| {
                    lease.session_id == session_id
                        && is_remote_consumer(id)
                        && consumer_lease_fresh(id, lease.seen_ms, now)
                })
            })
    }

    /// 有任何**桌面**会话的消费者租约 = 对话窗的 WebView 活着且正显示着某条会话。
    /// 与 [`crate::window::chat_window_in_view`] 合取才构成「桌面用户正在看」：
    /// 隐藏到托盘的窗口租约仍在（只有销毁才清），单凭租约不能断定有人注视。
    /// **排除远端租约**：它表示「手机在看某会话」，与「桌面窗此刻是否被注视」无关。
    /// 若把远端租约算进来，别的会话有手机在看时会把本会话的召唤从 Summon 误降为 Hold
    /// （桌面用户其实没在看任何会话，却不切窗过去，审批空等 300s）。
    fn has_any_approval_consumer(&self) -> bool {
        let now = crate::now_ms();
        self.attach
            .approval_consumers
            .lock()
            .is_ok_and(|consumers| {
                consumers.iter().any(|(id, lease)| {
                    !is_remote_consumer(id) && consumer_lease_fresh(id, lease.seen_ms, now)
                })
            })
    }

    /// 注册即续约：同 id 重复注册刷新 seen_ms（远端 20s 心跳走的就是这条）。
    pub(crate) fn register_approval_consumer(
        &self,
        session_id: i64,
        consumer_id: String,
    ) -> Result<(), String> {
        if session_id <= 0 || consumer_id.is_empty() || consumer_id.len() > 128 {
            return Err("审批消费者无效".into());
        }
        self.attach
            .approval_consumers
            .lock()
            .map_err(|_| LOCK_POISONED.to_string())?
            .insert(
                consumer_id,
                ConsumerLease {
                    session_id,
                    seen_ms: crate::now_ms(),
                },
            );
        Ok(())
    }

    /// 对话窗被销毁时的租约兜底。租约平时靠前端卸载时 unregister，但窗口销毁瞬间
    /// 那次 IPC 未必执行得到；残留租约会让 `ensure_approval_window` 误判「有 GUI
    /// 消费者」而把审批入队空等 300s，而不是立即交还 TUI。
    ///
    /// 只清**桌面**租约：chat 窗是单例，非 `remote:` 的 consumer 都属于它；手机端
    /// 新鲜租约与桌面窗生命周期无关，不许被关窗连坐（过期远端租约顺手清掉）。
    /// 随后仅把「无任何新鲜消费者」会话的挂起审批交还 TUI——手机端正看着的会话
    /// 继续可领取。
    pub(crate) fn release_desktop_consumers(&self) {
        let now = crate::now_ms();
        if let Ok(mut consumers) = self.attach.approval_consumers.lock() {
            consumers.retain(|id, lease| {
                is_remote_consumer(id) && consumer_lease_fresh(id, lease.seen_ms, now)
            });
        }
        self.pass_approvals_without_consumer();
    }

    /// 把没有任何新鲜消费者的会话的挂起审批交还各自 TUI。
    fn pass_approvals_without_consumer(&self) {
        let watched = self.viewed_session_ids();
        let pending = self
            .attach
            .approvals
            .lock()
            .map(|mut approvals| {
                let ids = approvals
                    .iter()
                    .filter(|(_, item)| !watched.contains(&item.request.session_id))
                    .map(|(id, _)| id.clone())
                    .collect::<Vec<_>>();
                ids.into_iter()
                    .filter_map(|id| approvals.remove(&id))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        for item in pending {
            let _ = item.response.send(ApprovalDecision::Pass);
        }
    }

    pub(crate) fn unregister_approval_consumer(&self, consumer_id: &str) {
        let now = crate::now_ms();
        let session_id = self
            .attach
            .approval_consumers
            .lock()
            .ok()
            .and_then(|mut consumers| {
                let lease = consumers.remove(consumer_id)?;
                // 只剩过期远端租约也算「没人看了」：它们不会来领卡，压着不放只会空等 300s。
                let still_watched = consumers.iter().any(|(id, other)| {
                    other.session_id == lease.session_id
                        && consumer_lease_fresh(id, other.seen_ms, now)
                });
                (!still_watched).then_some(lease.session_id)
            });
        let Some(session_id) = session_id else { return };
        let pending = self
            .attach
            .approvals
            .lock()
            .map(|mut approvals| {
                let ids = approvals
                    .iter()
                    .filter(|(_, item)| item.request.session_id == session_id)
                    .map(|(id, _)| id.clone())
                    .collect::<Vec<_>>();
                ids.into_iter()
                    .filter_map(|id| approvals.remove(&id))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        for item in pending {
            let _ = item.response.send(ApprovalDecision::Pass);
        }
    }

    fn handle_attach(
        &self,
        mut stream: TcpStream,
        handshake_slot: Option<HandshakeSlot>,
    ) -> Result<(), String> {
        stream.set_nodelay(true).ok();
        // 握手必须限时：loopback 上任何本地进程都能 connect，不设读超时的话，连上后
        // 一言不发就永久占住一个 handler 线程（每连接一线程），反复建连即可耗尽线程数。
        // 认证通过进入转发模式后再放开（attach 空闲时本来就没有输入帧）。
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(10)))
            .ok();
        let handshake = read_handshake(&mut stream).map_err(|e| e.to_string())?;
        // 握手字节已收齐——名额到此归还。后面是即时的解析/鉴权，或已认证的长驻转发/
        // 审批等待，那些不该占握手名额（外部终端可以合法开很多个）。
        drop(handshake_slot);
        let BrokerRequest::Attach {
            token,
            session_id,
            cols,
            rows,
            nonce,
            pid: client_pid,
        } = handshake
        else {
            return match handshake {
                BrokerRequest::Claim {
                    token,
                    launch_token,
                    session_id,
                    pid,
                } => self.handle_claim(&token, &launch_token, session_id, pid),
                BrokerRequest::Approval { token, request } => {
                    self.handle_approval(&token, request, stream)
                }
                BrokerRequest::Browser { token, tool, args } => {
                    self.handle_browser(&token, &tool, &args, stream)
                }
                BrokerRequest::LeadContext {
                    token,
                    process_id,
                    native_thread_id,
                    catalog,
                } => self.handle_lead_context(
                    &token,
                    process_id,
                    native_thread_id.as_deref(),
                    catalog,
                    stream,
                ),
                BrokerRequest::Attach { .. } => unreachable!(),
            };
        };
        // attach = PTY 完全接管权（读全部输出 + 写输入帧），只认 full token。
        // 注入 agent 环境的 scoped reporter token 到此为止——它能递审批，不能碰终端字节流。
        if token != self.attach.token {
            return Err("attach 认证失败".into());
        }
        // 第六段是客户端 nonce，当前只用于禁止旧五段协议被误接入。
        if nonce.len() < 8 {
            return Err("attach nonce 无效".into());
        }
        // 认证已通过——此后拒绝必须把原因写回给客户端再断开。客户端此时已进入
        // raw 转发模式，收到的字节会原样上屏；一言不发地 drop socket，对端只会
        // 得到一个 exit 0 的 EOF，用户面对的就是一扇纯空白的终端窗。
        let refuse = |mut stream: TcpStream, error: String| -> Result<(), String> {
            let _ = stream.write_all(format!("\r\nMeowo attach: {error}\r\n").as_bytes());
            Err(error)
        };
        // 外部终端从 spawn 到连上有秒级窗口，期间 SessionStart 的 claim 可能已把临时负 id
        // 重绑成真实 id；握手里带的还是旧 id，按绑定表翻译后再查，否则「新会话开在外部
        // 终端」会间歇性打开一扇只写着「PTY 会话未运行」的死窗口。
        let session_id = self.binding(session_id).unwrap_or(session_id);
        let session = match self
            .sessions
            .lock()
            .map_err(|_| LOCK_POISONED.to_string())
            .and_then(|sessions| {
                sessions
                    .get(&session_id)
                    .cloned()
                    .ok_or_else(|| "PTY 会话未运行".to_string())
            }) {
            Ok(session) => session,
            Err(error) => return refuse(stream, error),
        };
        let subscriber_id = self.attach.next_subscriber.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        // 与 reader 的锁顺序一致：先 backlog 后 subscribers，确保回放与订阅之间没有输出缺口。
        let backlog = {
            let backlog = session.backlog.lock().map_err(|_| "PTY 回放锁已损坏")?;
            session
                .subscribers
                .lock()
                .map_err(|_| "PTY 订阅锁已损坏")?
                .push(AttachSubscriber {
                    id: subscriber_id,
                    pid: client_pid,
                    tx,
                });
            // as_slices + extend_from_slice 确定走 memcpy（与 snapshot 同款理由）：
            // 这里正持着 backlog + subscribers 两把锁，逐字节拷 1MiB 会把 PTY 读线程
            // 卡在门外一整段肉眼可感的时间。
            let (front, back) = backlog.as_slices();
            let mut data: Vec<u8> = Vec::with_capacity(backlog.len());
            data.extend_from_slice(front);
            data.extend_from_slice(back);
            data
        };
        // 回放给外部终端前滤掉历史查询(理由见 strip_dsr_queries):否则客户端 DsrFilter
        // 每次重开外部同步终端都会把它们再代答一遍。订阅之后的实时字节不过滤——
        // 新查询正是 DsrFilter 该答的。
        let backlog = strip_dsr_queries(&backlog);
        // 订阅已落表（上面的临界区）——对话页的「输入可能交错」提示从现在开始算在线。
        self.emit_external_viewers(&session, true);
        let mut output = stream.try_clone().map_err(|e| e.to_string())?;
        std::thread::spawn(move || {
            if output.write_all(&backlog).is_ok() {
                for chunk in rx {
                    if output.write_all(&chunk).is_err() {
                        break;
                    }
                }
            }
            // PTY 退出时 subscribers 随 ManagedPty 一起 drop；关闭 socket 唤醒客户端与服务端读循环。
            let _ = output.shutdown(Shutdown::Both);
        });

        // 尺寸对齐放在订阅+回放**之后**且只 best-effort：resize 要过 master 锁 + 一次
        // ResizePseudoConsole，conhost 僵死时两者都可能卡死/失败。此前它排在回放之前
        // 还带一票否决（refuse），僵死会话的外部终端于是一个字节都收不到——纯黑屏，
        // 连「定格的最后画面」这条诊断线索都没有（实拍）。backlog 在我们自己内存里，
        // 与 conhost 死活无关；失败的代价只是尺寸不齐，画面凑合能看、回放照常。
        // 会话真不存在的拒绝由上方 sessions 查询兜底，不靠 resize 探测。
        if let Err(error) = self.resize(session_id, cols, rows) {
            eprintln!("attach 握手 resize 失败（尺寸未对齐，回放照常）: {error}");
        }

        stream.set_read_timeout(None).ok();
        // 出错也必须走下方的 subscriber 清理，不能 `?` 提前返回——残留的订阅项会让
        // 转发线程带着半开 socket 等到 finalize_exit 才被收走。
        let mut frame_error = None;
        loop {
            let mut header = [0u8; 5];
            if stream.read_exact(&mut header).is_err() {
                break;
            }
            let kind = header[0];
            let len = u32::from_be_bytes(header[1..5].try_into().unwrap()) as usize;
            if len > 64 * 1024 {
                break;
            }
            let mut payload = vec![0u8; len];
            if stream.read_exact(&mut payload).is_err() {
                break;
            }
            let current_id = session.session_id.load(Ordering::Acquire);
            let result = match kind {
                1 => self.write(current_id, &payload),
                2 if payload.len() == 4 => self.resize(
                    current_id,
                    u16::from_be_bytes([payload[0], payload[1]]),
                    u16::from_be_bytes([payload[2], payload[3]]),
                ),
                _ => break,
            };
            if let Err(error) = result {
                // 输入积压 / 尺寸通道忙都是**临时**状态（agent 正忙、或另一次 resize 卡在
                // syscall 里）：丢掉这一帧继续转发，别把整条镜像连接杀掉——外部同步终端
                // 因为打字太快被整个断开、画面定格，比丢几个按键糟得多。其余错误
                // （会话没了 / 输入通道已关闭）才是终态，照旧断开清理。
                if error == INPUT_BACKLOGGED || error == RESIZE_BUSY {
                    continue;
                }
                frame_error = Some(error);
                break;
            }
        }
        if let Ok(mut subscribers) = session.subscribers.lock() {
            subscribers.retain(|subscriber| subscriber.id != subscriber_id);
            let online = !subscribers.is_empty();
            drop(subscribers);
            // 可能还有别的外部终端在线——推的是「表空没空」，不是「我退出了一个」。
            self.emit_external_viewers(&session, online);
        }
        match frame_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    /// claim 的 sessions 锁内段：目标 id 已被占用 → Err；`from_id` 已登记 → 在同一锁程内
    /// 完成「取出 + 改 id + 重绑」，外部观察者看不到空窗；尚未登记 → Ok(None)，由调用方
    /// 决定等（启动占位还在）还是报错（真的已结束）。首次认领时 `from_id` 是负数临时 id；
    /// /clear 换代时是被接替的旧真实 id（见 [`Self::handle_reclaim`]）。
    fn try_claim_rebind(
        &self,
        from_id: i64,
        to_id: i64,
    ) -> Result<Option<Arc<ManagedPty>>, String> {
        let mut sessions = self.sessions.lock().map_err(|_| LOCK_POISONED)?;
        if sessions.contains_key(&to_id) {
            return Err("真实 PTY 会话已存在".into());
        }
        let Some(managed) = sessions.remove(&from_id) else {
            return Ok(None);
        };
        managed.session_id.store(to_id, Ordering::Release);
        sessions.insert(to_id, managed.clone());
        // 绑定在同一锁程内落表，换绑对外才真的没有空窗：先摘键、等出了锁再写绑定的话，
        // 中间那一瞬旧 id 既查不到会话、也翻译不出新 id，[`Self::lookup`] 会对着一个活得
        // 好好的 PTY 报「PTY 会话未运行」。锁序 sessions → bindings 仅此一处嵌套，
        // 反向（持 bindings 再拿 sessions）没有持有者。
        if let Ok(mut bindings) = self.attach.bindings.lock() {
            // 顺带把已指向 from_id 的条目改指 to_id（路径压缩）：同一个 PTY 可以换代
            // 多次（temp → A → B → C），留成链的话 lookup 只翻一跳就落到中间那个早已
            // 不存在的 id 上，等于没修。压缩后每条都直指当前键，一跳到底。
            // 退出清理（finalize_exit 按 real == session_id 摘条目）也才扫得干净——
            // 链式的中间条目谁都清不掉，会一直烂在表里。
            for real in bindings.values_mut() {
                if *real == from_id {
                    *real = to_id;
                }
            }
            bindings.insert(from_id, to_id);
        }
        drop(sessions);
        #[cfg(not(test))]
        crate::prompt_queue::move_prompt_queue(&crate::db_path(), from_id, to_id);
        Ok(Some(managed))
    }

    /// 解出凭据级别：full token → Full；已登记的 scoped reporter token → Scoped(绑定会话)。
    /// 其余一律 None（调用方拒绝）。锁中毒同样归 None——鉴权路径不信任受损状态。
    fn token_level(&self, token: &str) -> Option<TokenLevel> {
        if token == self.attach.token {
            return Some(TokenLevel::Full);
        }
        self.attach
            .scoped_tokens
            .lock()
            .ok()?
            .get(token)
            .map(|owner| TokenLevel::Scoped(*owner))
    }

    /// scoped token（签发时绑定 `owner`）此刻是否拥有会话 `session_id`：resume/重启路径
    /// owner 即真实 id，直接相等；start_pending 的临时负 id 经 claim 落进 bindings
    /// （/clear 换代同步换成新 id），按当前绑定比对。锁中毒按不拥有处理（default-deny）。
    fn scoped_owns_session(&self, owner: i64, session_id: i64) -> bool {
        if owner == session_id {
            return true;
        }
        self.attach
            .bindings
            .lock()
            .is_ok_and(|bindings| bindings.get(&owner) == Some(&session_id))
    }

    /// 对话模式的 app-server 线程挂 Meowo MCP 用：签发一张 scoped token，返回（本机端点, token）。
    /// 新会话在 thread/start 时还没有会话行，`owner` 先记占位，建好行后 [`Self::rebind_chat_token`]；
    /// 回合（也就是工具调用）只会在那之后开始。端点没起来（无头测试）返回 None，不挂 MCP。
    pub(crate) fn issue_chat_token(&self, owner: i64) -> Option<(String, String)> {
        let endpoint = (*self.attach.endpoint.lock().ok()?)?;
        let token = random_token().ok()?;
        // 两张表一起登记（锁序：先 chat_tokens 再 scoped_tokens，同 PTY 退出收尾），收尾看不到半登记的状态。
        let mut chat = self.attach.chat_tokens.lock().ok()?;
        self.attach.scoped_tokens.lock().ok()?.insert(token.clone(), owner);
        chat.insert(token.clone());
        Some((endpoint.to_string(), token))
    }

    /// 把对话 token 改记到真实会话上（见 [`Self::issue_chat_token`]）。
    pub(crate) fn rebind_chat_token(&self, token: &str, owner: i64) {
        if let Ok(mut tokens) = self.attach.scoped_tokens.lock() {
            if let Some(slot) = tokens.get_mut(token) {
                *slot = owner;
            }
        }
    }

    /// 对话进程退出或启动失败：吊销它的 token。
    pub(crate) fn revoke_chat_token(&self, token: &str) {
        self.revoke_scoped_token(token);
        if let Ok(mut chat) = self.attach.chat_tokens.lock() {
            chat.remove(token);
        }
    }

    /// 测试用：对话宿主的单测要看 token 归属、签发前要有端点（无头测试里 broker 没起监听）。
    #[cfg(test)]
    pub(crate) fn chat_token_owner(&self, token: &str) -> Option<i64> {
        self.attach.scoped_tokens.lock().ok()?.get(token).copied()
    }

    #[cfg(test)]
    pub(crate) fn set_endpoint_for_test(&self, endpoint: SocketAddr) {
        *self.attach.endpoint.lock().unwrap() = Some(endpoint);
    }

    /// 启动失败路径吊销单张 scoped token；正常退出由 finalize_exit 按会话批量清理。
    fn revoke_scoped_token(&self, token: &str) {
        if let Ok(mut tokens) = self.attach.scoped_tokens.lock() {
            tokens.remove(token);
        }
    }

    fn handle_claim(
        &self,
        token: &str,
        launch_token: &str,
        real_id: i64,
        claim_pid: Option<u32>,
    ) -> Result<(), String> {
        let level = match self.token_level(token) {
            Some(level) => level,
            None => return Err("PTY claim 认证失败".into()),
        };
        if real_id <= 0 {
            return Err("PTY claim session 无效".into());
        }
        // 认领的会话必须在本库里：reporter 先落库再认领，合法认领一定查得到这一行。查不到 =
        // 别的库里的 id（会话内跑的测试、探针继承了 PTY 凭据），照单换绑会把真会话的终端交给
        // 一个不存在的会话——此前是先换绑、后落库失败，1537 就这样成了「外部会话」（实拍）。
        // 打不开库时不拦：守卫只在证据齐全时收紧。
        if session_missing(real_id) {
            return Err(format!(
                "PTY claim 拒绝：会话 {real_id} 不在本库中（别的库里的会话 id）"
            ));
        }
        let temp_id = *self
            .attach
            .pending
            .lock()
            .map_err(|_| LOCK_POISONED)?
            .get(launch_token)
            .ok_or("PTY claim token 无效或已过期")?;
        // scoped token 只许认领签发时绑定的那次 launch——拿着 A 会话的环境变量来认领
        // B 会话的 launch token（嵌套 agent/恶意后代）一律按认证失败拒绝。
        if let TokenLevel::Scoped(owner) = level {
            if owner != temp_id {
                return Err("PTY claim 认证失败".into());
            }
        }
        // launch token 不消费，随 PTY 生命周期存续（退出路径清理）：agent 在同一进程里
        // /clear 换新会话时，SessionStart 会带着继承的同一 token 再次认领。历次认领的
        // 语义由 bindings 区分——无绑定 = 启动首次认领；同 id 重放（compact 后补发等）
        // 幂等成功；异 id = 原地换代，PTY 从旧会话行换绑到新行。
        let prior = self
            .attach
            .bindings
            .lock()
            .map_err(|_| LOCK_POISONED)?
            .get(&temp_id)
            .copied();
        if let Some(old_sid) = prior {
            if old_sid == real_id {
                return Ok(());
            }
            return self.handle_reclaim(temp_id, old_sid, real_id, claim_pid);
        }
        // start 的 openpty+spawn 在锁外进行（冷启动+杀软扫描可达数秒），claim 又是一次性的
        // （reporter 不重试）——子进程已起、登记未落的窗口里绝不能按「已结束」把这次绑定
        // 错杀掉。占位还在就等它落地：占的是本连接自己的 handler 线程，不挤别人。
        let mut managed = None;
        for _ in 0..200 {
            if let Some(current) = self.try_claim_rebind(temp_id, real_id)? {
                managed = Some(current);
                break;
            }
            let still_starting = self
                .starting
                .lock()
                .map_err(|_| LOCK_POISONED)?
                .contains(&temp_id);
            if !still_starting {
                // 占位刚被摘掉：可能是登记落表（先 insert 后 remove，正常时上面一轮就该
                // 命中），也可能是启动失败清了占位——复查一次再下「已结束」的结论。
                managed = self.try_claim_rebind(temp_id, real_id)?;
                if managed.is_none() {
                    return Err("临时 PTY 会话已结束".into());
                }
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        // 占位最长存留一个 spawn 周期；5s 还没落地按启动失败处理，token 保留供重认。
        let managed = managed.ok_or("PTY 启动登记超时")?;
        if let Ok(mut bindings) = self.attach.bindings.lock() {
            bindings.insert(temp_id, real_id);
        }
        // 新会话在认领前（还是临时编号）就可能开了面板终端 / 浏览器：归属跟着换到真实编号，
        // 否则换号后页签消失、进程还在跑却没处关。
        crate::browser_agent::reassign_panels(temp_id, real_id);
        // 认领前排进临时 id 的切模型 / 模式跟到真实 id（做空 N5：否则没人再取它）。
        crate::session_settings::migrate_queued(temp_id, real_id);
        // 首次认领 = 这条会话是 Meowo 新建的（新建、分叉、复制到另一 agent、改选项重开、基础档都经这里）。
        // hook 落库时只知道「来源已知」，不记这一笔的话「显示外部会话」关着时它会被当成外部会话藏掉，
        // 之后也没有别的路径补回来：库忙（锁超时）时隔一会儿再试，最多三次；仍失败只记日志，认领本身
        // 已经成功。先打标、再撤占位卡，免得重试期间占位已撤、真行还没打标，两张卡都看不到。
        let mut marked = Err(String::new());
        for attempt in 0..3 {
            if attempt > 0 {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            marked = crate::open_store(&crate::db_path())
                .and_then(|store| store.mark_created_in_meowo(real_id).map_err(|e| e.to_string()));
            if marked.is_ok() {
                break;
            }
        }
        if let Err(e) = marked {
            eprintln!("记录 Meowo 新建标记失败（会话 {real_id}）: {e}");
        }
        // 占位卡使命达成：真实会话行已由 hook 落库（先于 claim），看板下一次刷新用真实卡
        // 顶替——元数据此刻摘除，占位与真卡不会同屏并存（前端另有 provider/cwd 对账兜底）。
        if let Ok(mut map) = self.attach.pending_launches.lock() {
            map.remove(&temp_id);
        }
        // 新建时的选项选择此刻才有会话行可写：落进 sessions.launch_args（JSON 对象），
        // resume/接管重启进程时经插件声明表翻译回放（见 terminal.rs 的 splice_stored_launch_args）。
        // 本函数跑在 attach 连接的 handler 线程上，DB 写不碰主线程消息泵。
        let stored = self
            .attach
            .pending_launch_args
            .lock()
            .ok()
            .and_then(|mut map| map.remove(launch_token));
        if let Some(args) = stored.filter(|a| !a.is_empty()) {
            if let (Ok(store), Ok(json)) = (
                crate::open_store(&crate::db_path()),
                serde_json::to_string(&args),
            ) {
                let _ = store.set_session_launch_args(real_id, &json);
                // 会话服务机制的档（Codex 权限）在认领后经服务补设一次：启动参数在某些平台不生效
                // （真机验证 codex 问题 1），会话里显示的是实际值，不补设就和新建页选的不一致。
                if let Ok(header) = store.session_header(real_id) {
                    crate::session_settings::apply_launch_server_settings(
                        crate::db_path(),
                        real_id,
                        header.cc_session_id,
                        header.provider,
                        args,
                    );
                }
            }
        }
        // 跨 provider 切换的接续链此刻才有会话行可指：双向成对写入（set_session_lineage
        // 单事务）。best-effort 容错与 launch_args 同款——落库失败只丢「同一张卡」的
        // 视觉折叠，不阻断认领；分叉被 store 层拒绝时同理（并发切换只有先到者成链）。
        let lineage = self
            .attach
            .pending_lineage
            .lock()
            .ok()
            .and_then(|mut map| map.remove(launch_token));
        if let Some(old_sid) = lineage {
            if let Ok(store) = crate::open_store(&crate::db_path()) {
                if let Err(e) = store.set_session_lineage(real_id, old_sid) {
                    eprintln!("接续链落库失败（{old_sid} → {real_id}）: {e}");
                }
            }
        }
        // 保持 Arc 活到映射完成，避免极短命进程在重绑边界提前析构。
        drop(managed);
        Ok(())
    }

    /// /clear 换代：agent 进程原地开新会话（新 cc_session_id → reporter 建了新 DB 行），
    /// PTY 却还绑在旧行上——不换绑的话旧卡片拿着活终端但状态定格，新会话则被当成
    /// 外部起的、只给「在外部终端同步打开」（实拍反馈）。这里把 PTY 换绑到新行，旧行
    /// 标记结束并写接续链（superseded_by），看板折叠成同一张卡；开着旧段的对话窗靠
    /// 轮询 header 里的 supersededBy 自动跟随跳转。
    fn handle_reclaim(
        &self,
        temp_id: i64,
        old_sid: i64,
        new_sid: i64,
        claim_pid: Option<u32>,
    ) -> Result<(), String> {
        // 同 launch token 换了会话 id 不一定是 /clear：会话内 Bash 起的嵌套 agent
        // （`claude -p` 探针等）继承 PTY 环境变量后，SessionStart 也会带着同一 token 来
        // 认领——照单换绑会把真会话 supersede 到探针行（卡片顶着探针标题、对话窗跟着
        // 接续链跳进已结束的探针段、子任务全失联，实拍）。按认领方 pid 裁决：同 pid =
        // 原进程原地换代；异 pid 且旧会话进程还活着 = 嵌套误认领，拒绝（探针按普通外部
        // 会话落库）；旧进程已死 = 同一终端手动重启 agent，PTY 真换主，放行。
        // claim_pid 缺失（旧 reporter / owner_pid 上溯失败）时不开库、直接放行——守卫
        // 只在证据齐全时收紧，宁可漏挡不可错杀真 /clear。
        //
        // 例外：agent 自己在旧 transcript 里声明「已转到新会话继续」。claude 2.1.311 会中途把
        // 会话交给 daemon 托管：认领方是 daemon 拉起的新进程，原 TUI 还活着、留在终端里显示
        // 新会话——守卫会把它判成嵌套误认领，PTY 留在旧行，对话页从此停在交接那一刻
        // （实拍 1293 → 1323）。接续标记指名道姓地指向这次认领的会话，比 pid 关系更可信；
        // 同批派生的其它新会话不是标记指向的那个，照旧拦下。
        // 下面的进程树检查同样受这个例外豁免：交接目标本来就在树外，同批的其它后台会话
        // 则两道检查都过不去（实拍 1318 被同批的 1319 抢走终端）。
        if let Some(claim) = claim_pid.filter(|_| !agent_declared_continuation(old_sid, new_sid)) {
            let child_pid = self
                .sessions
                .lock()
                .ok()
                .and_then(|sessions| sessions.get(&old_sid).and_then(|m| m.child_pid));
            if let Some(child) = child_pid {
                // Codex 远程模式下 hook 由 Meowo 为这个 TUI 起的 app-server 派生，不在 PTY 树里，但同属本会话。
                if claim_outside_pty_tree(claim, child, &crate::proc::parent_map())
                    && !crate::lead_native::codex_app_server::serves_tui(claim, child)
                {
                    return Err(format!(
                        "拒绝换代：认领方 pid {claim} 不在旧会话 {old_sid} 的 PTY 进程树内（agent 守护进程派生的后台会话误认领）"
                    ));
                }
            }
            let old_pid = crate::open_store(&crate::db_path())
                .ok()
                .and_then(|store| store.session_pid(old_sid).ok().flatten());
            if nested_claim_hijacks_reclaim(claim, old_pid, |pid| {
                crate::proc::agent_pids_snapshot().contains(&pid)
            }) {
                return Err(format!(
                    "拒绝换代：认领方 pid {claim} 不是旧会话 {old_sid} 的进程且后者仍存活（嵌套 agent 误认领）"
                ));
            }
        }
        // 首次认领已完成（bindings 有值），不存在 starting 占位竞态，无需等待循环。
        let managed = self
            .try_claim_rebind(old_sid, new_sid)?
            .ok_or("旧 PTY 会话已结束")?;
        if let Ok(mut bindings) = self.attach.bindings.lock() {
            bindings.insert(temp_id, new_sid);
        }
        // /clear 换代：对话窗跟着切到新会话，面板里开着的终端 / 浏览器也跟过去。
        crate::browser_agent::reassign_panels(old_sid, new_sid);
        // DB 收尾 best-effort（与首次认领的 launch_args 落库同款容错）：失败只丢同卡
        // 折叠与选项回放，不阻断换绑——PTY 归属是主语义，必须先落。
        // 「旧段结束 + 启动选项复制 + 接续链成对写入」在 store 层一个事务里原子完成
        // （supersede_session）：此前是三笔独立事务，中途失败留半态——孤立的旧活卡，
        // 或用户看不见、reaper 却还管着的行。整体失败时旧段由 agent 的 SessionEnd(clear)
        // hook 兜底收尾，不依赖到达顺序。
        match crate::open_store(&crate::db_path()) {
            Ok(store) => {
                if let Err(e) = store.supersede_session(old_sid, new_sid, crate::now_ms()) {
                    eprintln!("换代收尾落库失败（{old_sid} → {new_sid}）: {e}");
                }
            }
            Err(e) => eprintln!("换代后打开数据库失败（{old_sid} → {new_sid}）: {e}"),
        }
        if let Some(app) = self.attach.app.lock().ok().and_then(|app| app.clone()) {
            crate::watch::emit_board_changed(&app, "pty-reclaim");
        }
        drop(managed);
        Ok(())
    }

    /// agent 操作面板浏览器（见 browser_agent.rs）。只认 scoped token：会话归属从签发时
    /// 绑定的会话来（临时负 id 按 claim 后的绑定换成真实 id），agent 碰不到别的会话的浏览器。
    /// full token 没有会话归属，拒绝。
    fn handle_lead_context(
        &self,
        token: &str,
        process_id: u32,
        native_thread_id: Option<&str>,
        catalog: bool,
        mut stream: TcpStream,
    ) -> Result<(), String> {
        let resolve = || -> Result<serde_json::Value, String> {
            use meowo_agent::lead_install::LeadBindingPolicy;
            let Some(TokenLevel::Scoped(owner)) = self.token_level(token) else {
                return Err("lead/context_auth".into());
            };
            let session_id = self.binding(owner).unwrap_or(owner);
            let managed = self.lookup(session_id)?.ok_or("lead/context_not_managed")?;
            let store = crate::open_store(&crate::db_path())?;
            let header = store
                .session_header(session_id)
                .map_err(|_| "lead/context_missing")?;
            let cap = meowo_agent::by_id(&header.provider)
                .and_then(|plugin| plugin.lead())
                .ok_or("lead/context_unverified")?;
            let parents = crate::proc::parent_map();
            if process_id == 0 || !parents.contains_key(&process_id) {
                return Err("lead/context_process".into());
            }
            match cap.binding_policy() {
                LeadBindingPolicy::NativeThreadMeta => {
                    // Codex 0.167.2实测：原生顶层threadId覆盖客户端伪值，其余meta字段不能作身份依据。
                    // 工具目录没有执行thread，真正call必须携带与本token归属完全一致的原生字段。
                    if !catalog && native_thread_id != Some(header.cc_session_id.as_str()) {
                        return Err("lead/context_thread".into());
                    }
                }
                LeadBindingPolicy::ExclusiveProcess => {
                    let child = managed.child_pid.ok_or("lead/context_process")?;
                    if claim_outside_pty_tree(process_id, child, &parents) {
                        return Err("lead/context_process".into());
                    }
                    // 后代CLI会继承token，必须拒绝父链中的第二个CLI，不能把它当作主会话。
                    let mut current = process_id;
                    let mut agents = 0;
                    for _ in 0..32 {
                        if meowo_reporter::proc::process_scope(current)
                            != meowo_agent::registry::ProcessScope::Unknown
                        {
                            agents += 1;
                        }
                        if current == child {
                            break;
                        }
                        current = *parents.get(&current).ok_or("lead/context_process")?;
                    }
                    if agents != 1 {
                        return Err("lead/context_process".into());
                    }
                }
                LeadBindingPolicy::Unavailable => return Err("lead/context_unverified".into()),
            }
            let cwd = header
                .cwd
                .filter(|cwd| std::path::Path::new(cwd).is_absolute())
                .ok_or("lead/context_cwd")?;
            Ok(
                serde_json::json!({"ok":true,"sessionId":header.cc_session_id,"cwd":cwd,"provider":header.provider}),
            )
        };
        let reply = match resolve() {
            Ok(reply) => reply,
            Err(error) => serde_json::json!({"ok":false,"error":error}),
        };
        stream
            .write_all(reply.to_string().as_bytes())
            .map_err(|e| e.to_string())
    }

    fn handle_browser(
        &self,
        token: &str,
        tool: &str,
        args: &serde_json::Value,
        mut stream: TcpStream,
    ) -> Result<(), String> {
        let Some(TokenLevel::Scoped(owner)) = self.token_level(token) else {
            let reply = serde_json::json!({ "ok": false, "error": "Meowo 浏览器通道认证失败" });
            let _ = stream.write_all(reply.to_string().as_bytes());
            return Err("浏览器通道认证失败".into());
        };
        let session_id = self.binding(owner).unwrap_or(owner);
        // 操作可能要等页面加载十几秒；连接已认证，放开读超时。
        stream.set_read_timeout(None).ok();
        // 发图、对照、方案卡、交文件、提醒、表单、视图卡不是浏览器操作：不受「允许 agent 操作面板浏览器」开关约束，也不碰面板。
        let outcome = if tool == "send_image" {
            crate::chat_images::send_image(args)
        } else if tool == "compare_images" {
            crate::chat_images::compare_images(args)
        } else if tool == "offer_choices" {
            crate::chat_choices::offer_choices(args)
        } else if tool == "send_file" {
            crate::chat_files::send_file(args)
        } else if tool == "ask_form" {
            crate::chat_forms::ask_form(args)
        } else if tool == "show_html" {
            crate::chat_views::show_html(args)
        } else if tool == "notify_user" {
            match self.attach.app.lock().ok().and_then(|app| app.clone()) {
                Some(app) => crate::chat_files::notify_user(&app, session_id, args),
                None => Err("Meowo 还没准备好，提醒没发出去".to_string()),
            }
        } else {
            crate::browser_agent::handle(session_id, tool, args)
        };
        let reply = match outcome {
            Ok(mut body) => {
                body["ok"] = serde_json::json!(true);
                body
            }
            Err(error) => serde_json::json!({ "ok": false, "error": error }),
        };
        stream
            .write_all(reply.to_string().as_bytes())
            .map_err(|e| e.to_string())
    }

    fn handle_approval(
        &self,
        token: &str,
        request: ApprovalRequest,
        mut stream: TcpStream,
    ) -> Result<(), String> {
        let level = match self.token_level(token) {
            Some(level) => level,
            None => return Err("审批通道认证失败".into()),
        };
        if request.session_id <= 0 || request.request_id.len() < 8 {
            return Err("审批请求无效".into());
        }
        // scoped token 只许为签发时绑定的会话提交审批：跨会话提交（恶意后代往别的项目
        // 的审批通道里塞请求）按认证失败拒绝，reporter 侧回落 agent 自己的 TUI。
        if let TokenLevel::Scoped(owner) = level {
            if !self.scoped_owns_session(owner, request.session_id) {
                return Err("审批通道认证失败".into());
            }
        }
        // 外部终端跑的会话（不是本 broker 托管的 PTY）：审批与提问一律留在终端处理。
        // 用户就坐在那个终端前，TUI 的权限框/提问表单当场可答；GUI 这边弹卡、召唤
        // 对话窗反而是打扰——尤其审批会被 GUI 租约抢走挂起，终端里那个正等着的人
        // 看不到任何权限框（实拍反馈）。提问回 allow（表单零延迟出现）、审批回 pass
        // （决定权交还 agent 自己的界面），两者都不入表、不发事件、不动窗口。
        let externally_run = !self
            .sessions
            .lock()
            .is_ok_and(|sessions| sessions.contains_key(&request.session_id));
        if externally_run {
            let decision = if request.tool_name == "AskUserQuestion" {
                ApprovalDecision::Allow
            } else {
                ApprovalDecision::Pass
            };
            return stream
                .write_all(format!("{}\n", decision.as_wire()).as_bytes())
                .map_err(|e| e.to_string());
        }
        // PreToolUse 代答桥：表单尚未渲染（PreToolUse 在权限流程之前拦住了工具），挂起
        // 等 GUI 在题面卡上作答。答案以 Answer 回 hook——allow + updatedInput.answers，
        // 表单不再出现；GUI 不可用/超时/「去终端作答」回 pass——reporter 零输出，CC 继续走权限
        // 流程，PermissionRequest 会再来一遍并走下面的自动放行段，表单照常出现在终端。
        // 旧 reporter 不带 pre_tool_use 标记，永远走不进这里。
        if request.tool_name == "AskUserQuestion" && request.pre_tool_use {
            // 先入题面表：窗口冷启动期间事件打进虚空，前端轮询靠这张表补卡（同下）。
            if let Ok(mut questions) = self.attach.interactive_questions.lock() {
                questions.insert(request.session_id, (request.clone(), crate::now_ms()));
            }
            // 与普通审批同款「先入表再等窗口」：晚注册的窗口靠轮询也能找回请求。
            let (tx, rx) = mpsc::channel();
            self.insert_pending_approval(&request, tx, &crate::db_path())?;
            let hold = self.ensure_approval_window(request.session_id);
            if matches!(hold, ApprovalHold::Reject) {
                if let Ok(mut approvals) = self.attach.approvals.lock() {
                    approvals.remove(&request.request_id);
                }
                // 题面条目刻意留下：它是降级展示卡的数据源（approvals 出表后 answerable
                // 自动为 false），随后 PermissionRequest 的放行段会以同会话新题面覆盖。
                return stream.write_all(b"pass\n").map_err(|e| e.to_string());
            }
            self.emit_question(&request, true);
            // 探针与普通审批同理：挂起期间表单虽不在屏，并行工具的事件仍可能结算
            // pending_review——Pass 交还终端是安全降级（失去代答，不丢作答机会）。
            let store = crate::open_store(&crate::db_path()).ok();
            // 放弃探针语义与普通审批段同款:仅远端 Claimable 时「手机租约过期且再无
            // 消费者即回落 TUI」,桌面路径整个等待期保持可领取。
            let remote_only = matches!(hold, ApprovalHold::RemoteClaimable);
            // 提问不限时（用户要求 2026-11-09）：等到作答、「去终端页」交还、取消或断连为止。
            let outcome = await_approval_outcome(
                &rx,
                &stream,
                std::time::Instant::now()
                    + std::time::Duration::from_secs(meowo_protocol::broker::QUESTION_WAIT_SECS),
                std::time::Duration::from_millis(500),
                || {
                    store
                        .as_ref()
                        .and_then(|s| s.session_pending_review(request.session_id).ok())
                        .map(|pending| pending.is_some())
                },
                || remote_only && !self.has_approval_consumer(request.session_id),
            );
            if let Ok(mut approvals) = self.attach.approvals.lock() {
                approvals.remove(&request.request_id);
            }
            let decision = match &outcome {
                ApprovalWait::PeerGone => {
                    self.record_runtime_request_outcome(
                        &request,
                        meowo_protocol::runtime_request::RuntimeRequestStatus::Cancelled,
                        "peer_gone",
                        None,
                    );
                    // CC 撤销了提问（Esc/回合终止）：题面已失效，收掉防轮询诈尸。
                    self.clear_interactive_question(request.session_id);
                    return Ok(());
                }
                ApprovalWait::Decision(decision) => decision.clone(),
                // Abandoned = 远端领卡方消失(手机租约过期):与超时/别处结算同语义,
                // Pass 交还终端表单作答。
                ApprovalWait::TimedOut
                | ApprovalWait::ResolvedElsewhere
                | ApprovalWait::Abandoned => ApprovalDecision::Pass,
            };
            let (status, reason) = match &outcome {
                ApprovalWait::TimedOut => (
                    meowo_protocol::runtime_request::RuntimeRequestStatus::Expired,
                    "timed_out",
                ),
                ApprovalWait::ResolvedElsewhere => (
                    meowo_protocol::runtime_request::RuntimeRequestStatus::Resolved,
                    "resolved_elsewhere",
                ),
                ApprovalWait::Abandoned => (
                    meowo_protocol::runtime_request::RuntimeRequestStatus::Cancelled,
                    "consumer_abandoned",
                ),
                ApprovalWait::Decision(ApprovalDecision::Answer(_)) => (
                    meowo_protocol::runtime_request::RuntimeRequestStatus::Resolved,
                    "answered",
                ),
                _ => (
                    meowo_protocol::runtime_request::RuntimeRequestStatus::Cancelled,
                    "passed_to_terminal",
                ),
            };
            self.record_runtime_request_outcome(&request, status, reason, None);
            if matches!(decision, ApprovalDecision::Answer(_)) {
                // 已代答：收题面，已答的卡不许靠轮询弹回来。
                self.clear_interactive_question(request.session_id);
            }
            let _ = stream.set_nonblocking(false);
            return stream
                .write_all(format!("{}\n", decision.as_wire()).as_bytes())
                .map_err(|e| e.to_string());
        }
        // AskUserQuestion 不是权限请求而是提问：「允许提问」这个决定没有信息量（且它属于
        // 「需用户交互」的工具，连 bypassPermissions 都拦不住触发），弹一张 JSON 审批卡
        // 纯属摩擦。直接放行让 TUI 表单立即出现；结构化题面转发给对话窗，选择列表卡从
        // 题面同步渲染，不必等屏幕识别从终端文本反推（识别只做作答就绪信号与兜底）。
        //
        // 刻意不走 ensure_approval_window 的消费者等待：放行不需要 GUI 表态，等满一个
        // 10s 窗口只会把终端表单的出现拖慢同样久。窗口没开/开晚了也无碍——表单在终端里
        // 本来就能答，事件错过时既有的屏幕识别路径仍会长出可作答的卡。
        // （PermissionRequest 阶段与旧 reporter 的所有提问都走这里；代答桥在上面。）
        if request.tool_name == "AskUserQuestion" {
            // 先入表再切窗：窗口冷启动期间事件会打进虚空（见 interactive_questions 的
            // 文档），前端轮询靠这张表把错过的题面补回来。
            if let Ok(mut questions) = self.attach.interactive_questions.lock() {
                questions.insert(request.session_id, (request.clone(), crate::now_ms()));
            }
            if let Some(app) = self.attach.app.lock().ok().and_then(|app| app.clone()) {
                // 与审批同一套召唤策略（approval_summon_action）：用户正盯着别的会话时
                // 不切窗只闪烁 + 亮徽标，题面已入表，用户过去时轮询可取；窗口不在眼前
                // 才切会话安静唤醒。quiet 同理不抢焦点。
                // 手机端正看着这条会话时整段跳过：题面已入表（上面），手机轮询可取，
                // 桌面既不切窗也不闪烁——与审批闸门的 Claimable 分支同一条判断。
                if !self.has_fresh_remote_consumer(request.session_id) {
                    match approval_summon_action(
                        self.has_approval_consumer(request.session_id),
                        self.has_any_approval_consumer(),
                        crate::window::chat_window_in_view(&app),
                    ) {
                        SummonAction::Summon => {
                            crate::window::open_chat_window_quiet(app.clone(), request.session_id);
                        }
                        SummonAction::Ready | SummonAction::Hold => {}
                    }
                    if let Some(window) = app.get_window("chat") {
                        let _ =
                            window.request_user_attention(Some(tauri::UserAttentionType::Critical));
                    }
                }
            }
            self.emit_question(&request, false);
            return stream
                .write_all(format!("{}\n", ApprovalDecision::Allow.as_wire()).as_bytes())
                .map_err(|e| e.to_string());
        }
        // 先入表再等窗口：冷启动的 WebView2 完成消费者注册可能晚于任何固定等待窗口。
        // 请求在表里，晚注册的窗口靠 getPendingApproval 轮询就能找回它；反过来（等到了
        // 才入表）则超时瞬间请求人间蒸发，用户面对一扇刚弹出的空窗口。
        let (tx, rx) = mpsc::channel();
        self.insert_pending_approval(&request, tx, &crate::db_path())?;
        let hold = self.ensure_approval_window(request.session_id);
        if matches!(hold, ApprovalHold::Reject) {
            // 窗口没起来：撤回请求，把决定权交还 agent 自己的审批界面。
            if let Ok(mut approvals) = self.attach.approvals.lock() {
                approvals.remove(&request.request_id);
            }
            self.record_runtime_request_outcome(
                &request,
                meowo_protocol::runtime_request::RuntimeRequestStatus::Cancelled,
                "consumer_unavailable",
                None,
            );
            self.emit_approval("pending-approval-cleared", &request);
            return stream.write_all(b"pass\n").map_err(|e| e.to_string());
        }
        self.emit_pending_approval(&request);
        // 等 GUI 决策的同时监视「已在终端结算」的信号(见 await_approval_outcome)——TUI
        // 权限框与 hook 是并行竞速的(claude 官方 hooks 文档明载),用户完全可能直接在终端
        // 作答。此前这里盲等满 300s,对话页的审批卡片残留成幽灵卡(实拍:终端已批准,切回
        // 对话页倒计时还在走)。store 打不开时探针恒 None,退化为断连+超时两路,不会更坏。
        let store = crate::open_store(&crate::db_path()).ok();
        // 仅远端 Claimable 时启用「消费者消失即放弃」:手机租约过期且本会话再无任何新鲜
        // 消费者 = 无人会来领卡,回落 TUI 好过盲等 300s。桌面路径(含召唤后 300s 保持
        // 可领取)不启用——那是刻意等用户切过来的设计。
        let remote_only = matches!(hold, ApprovalHold::RemoteClaimable);
        let outcome = await_approval_outcome(
            &rx,
            &stream,
            std::time::Instant::now() + std::time::Duration::from_secs(300),
            std::time::Duration::from_millis(500),
            || {
                store
                    .as_ref()
                    .and_then(|s| s.session_pending_review(request.session_id).ok())
                    .map(|pending| pending.is_some())
            },
            || remote_only && !self.has_approval_consumer(request.session_id),
        );
        if let Ok(mut approvals) = self.attach.approvals.lock() {
            approvals.remove(&request.request_id);
        }
        let (status, reason) = match &outcome {
            ApprovalWait::Decision(ApprovalDecision::Pass) => (
                meowo_protocol::runtime_request::RuntimeRequestStatus::Cancelled,
                "passed_to_terminal",
            ),
            ApprovalWait::Decision(_) => (
                meowo_protocol::runtime_request::RuntimeRequestStatus::Resolved,
                "answered",
            ),
            ApprovalWait::TimedOut => (
                meowo_protocol::runtime_request::RuntimeRequestStatus::Expired,
                "timed_out",
            ),
            ApprovalWait::PeerGone => (
                meowo_protocol::runtime_request::RuntimeRequestStatus::Cancelled,
                "peer_gone",
            ),
            ApprovalWait::ResolvedElsewhere => (
                meowo_protocol::runtime_request::RuntimeRequestStatus::Resolved,
                "resolved_elsewhere",
            ),
            ApprovalWait::Abandoned => (
                meowo_protocol::runtime_request::RuntimeRequestStatus::Cancelled,
                "consumer_abandoned",
            ),
        };
        self.record_runtime_request_outcome(&request, status, reason, None);
        self.emit_approval("pending-approval-cleared", &request);
        let decision = match outcome {
            // 对端已死,写响应只会得到 broken pipe——收尾即可,卡片已随上面的事件清掉。
            ApprovalWait::PeerGone => return Ok(()),
            ApprovalWait::Decision(decision) => decision,
            // 别处结算时 hook 若还活着,pass 让它零决策退出——CLI 反正会丢弃迟到的 hook
            // 结果;超时/领卡方消失沿用既有语义交还终端。
            ApprovalWait::TimedOut | ApprovalWait::ResolvedElsewhere | ApprovalWait::Abandoned => {
                ApprovalDecision::Pass
            }
        };
        let _ = stream.set_nonblocking(false);
        stream
            .write_all(format!("{}\n", decision.as_wire()).as_bytes())
            .map_err(|e| e.to_string())
    }
}

/// 审批入 GUI 通道的第一道闸门（在召唤策略之前）。
#[derive(Debug, PartialEq, Eq)]
enum ApprovalGate {
    /// 手机端正看着目标会话：请求直接可领取，桌面窗一概不动。
    Claimable,
    /// 走桌面的既有召唤逻辑（approval_summon_action）。
    Desktop,
}

/// 闸门纯决策（供单测矩阵）。远程有自己的开关：没开就注册不了 `remote:` 租约，参数恒
/// false，一律走桌面。原第二参（对话功能开关）随 2026-11-20 去掉轻量模式一并删除。
fn approval_gate(remote_watching_target: bool) -> ApprovalGate {
    if remote_watching_target {
        ApprovalGate::Claimable
    } else {
        ApprovalGate::Desktop
    }
}

/// `ensure_approval_window` 的结果:决定 await 循环用哪种耐心等待。
#[derive(Debug, PartialEq, Eq)]
enum ApprovalHold {
    /// 远端手机在看这条会话:靠它轮询来领卡。手机若消失(60s 租约过期且本会话再无任何
    /// 新鲜消费者)即放弃等待、回落 TUI——不空等满 300s(手机锁屏/被杀后审批会盲等)。
    RemoteClaimable,
    /// 桌面消费者已就位或已召唤:整个等待期(300s)保持可领取,用户可能随时切过来。
    Desktop,
    /// 没有合法消费者(召唤窗起不来):立即交还 TUI。
    Reject,
}

/// 审批/提问到达时对对话窗的召唤动作。
#[derive(Debug, PartialEq, Eq)]
enum SummonAction {
    /// 目标会话已有消费者（用户就在这条会话上）：无需任何窗口操作。
    Ready,
    /// 用户正盯着**别的**会话：不切窗，只闪任务栏 + 让前端亮徽标，请求保持可领取。
    Hold,
    /// 窗口不在用户眼前（隐藏/最小化/未创建）：切到目标会话安静唤醒。
    Summon,
}

/// 召唤策略的纯决策（供单测）。参数依次是：目标会话是否已有消费者租约、
/// 是否存在任何消费者租约、对话窗是否在用户眼前（可见且未最小化）。
///
/// 「有租约但窗口不在眼前」（隐藏到托盘：WebView 活着、租约未清）必须走 Summon——
/// 那时不存在可打断的注视，而 Hold 的徽标没人看得见，等同把审批藏起来。
fn approval_summon_action(
    has_target_consumer: bool,
    has_any_consumer: bool,
    window_in_view: bool,
) -> SummonAction {
    if has_target_consumer {
        SummonAction::Ready
    } else if has_any_consumer && window_in_view {
        SummonAction::Hold
    } else {
        SummonAction::Summon
    }
}

/// 审批等待的结局:GUI 决策 / 超时 / 对端断开 / 已在别处结算,四路信号谁先到算谁的。
#[derive(Debug, PartialEq, Eq)]
enum ApprovalWait {
    Decision(ApprovalDecision),
    TimedOut,
    PeerGone,
    ResolvedElsewhere,
    /// 唯一的领卡方(远端手机)消失了:放弃等待,回落 TUI(同 pass 语义)。
    Abandoned,
}

/// 审批等待循环(纯逻辑,供单测)。除 GUI 决策与超时外,还监视两路「已在终端结算」的信号:
///
/// 1. **连接断开**(PeerGone):用户在 TUI 作答后 CLI 会取消 hook,reporter 进程一死,
///    对端 EOF/RESET 经 peek 立刻可见。也覆盖 CLI 崩溃/会话被杀。
/// 2. **pending_review 从「已置位」翻到「已清除」**(ResolvedElsewhere):作答后
///    PostToolUse/Stop 落库清位,覆盖 hook 没有被杀的形态。必须先观察到置位才认清除——
///    reporter 在连 broker **之前**就已把它置位,从未见到置位只有两种解释:写库失败
///    (codex 的 hook 可能继承只读沙箱)或迟到的上一工具事件抢先清了位,这两种「清除」
///    都不是本请求的结算;认了就是把活着的审批误撤。再要求连续两拍确认,躲开毫秒级的
///    事件乱序窗口。
///
/// peek 依赖非阻塞模式;set_nonblocking 失败时跳过对端监视(阻塞 peek 会挂死循环),
/// 退化为其余三路。probe 返回 None = 本拍读不到状态(store 没开成/查询失败),跳过。
fn await_approval_outcome(
    rx: &mpsc::Receiver<ApprovalDecision>,
    stream: &TcpStream,
    deadline: std::time::Instant,
    tick: std::time::Duration,
    mut pending_review_probe: impl FnMut() -> Option<bool>,
    // 每拍探一次「该放弃了吗」:远端 Claimable 下,手机租约过期且本会话再无消费者即 true。
    // 桌面路径恒 false(整个 300s 保持可领取)。
    mut abandon_probe: impl FnMut() -> bool,
) -> ApprovalWait {
    let peer_watch = stream.set_nonblocking(true).is_ok();
    let mut seen_pending = false;
    let mut cleared_streak = 0u8;
    loop {
        match rx.recv_timeout(tick) {
            Ok(decision) => return ApprovalWait::Decision(decision),
            // tx 被清理路径摘走(会话结束清租约等):按超时语义交还终端。
            Err(mpsc::RecvTimeoutError::Disconnected) => return ApprovalWait::TimedOut,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if std::time::Instant::now() >= deadline {
            return ApprovalWait::TimedOut;
        }
        if abandon_probe() {
            return ApprovalWait::Abandoned;
        }
        if peer_watch {
            let mut probe = [0u8; 1];
            match stream.peek(&mut probe) {
                Ok(0) => return ApprovalWait::PeerGone,
                // 协议上对端此刻不会再发数据;真有字节也不影响继续等。
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(_) => return ApprovalWait::PeerGone,
            }
        }
        match pending_review_probe() {
            Some(true) => {
                seen_pending = true;
                cleared_streak = 0;
            }
            Some(false) if seen_pending => {
                cleared_streak += 1;
                if cleared_streak >= 2 {
                    return ApprovalWait::ResolvedElsewhere;
                }
            }
            _ => {}
        }
    }
}

/// 卡内代答的答案映射是否与挂起提问的题面一一对应。CC 的 AskUserQuestion 按问题原文
/// 取答案：键必须恰好是全部题面（不多不漏），每题答案为非空字符串。题面本身不可键控
/// （解析失败 / 无题 / 空题面 / 同文重题）时一律 false——那种提问只能交还终端表单作答。
/// 与前端 askUserQuestion.ts 的 answersRepresentable 同一判据。
fn answers_match_questions(
    input: &str,
    answers: &serde_json::Map<String, serde_json::Value>,
) -> bool {
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(input) else {
        return false;
    };
    let Some(questions) = parsed.get("questions").and_then(|q| q.as_array()) else {
        return false;
    };
    let mut keys = HashSet::new();
    for question in questions {
        let text = question
            .get("question")
            .and_then(|q| q.as_str())
            .unwrap_or("");
        if text.trim().is_empty() || !keys.insert(text) {
            return false;
        }
    }
    !keys.is_empty()
        && answers.len() == keys.len()
        && answers.iter().all(|(key, value)| {
            keys.contains(key.as_str()) && value.as_str().is_some_and(|s| !s.trim().is_empty())
        })
}

/// 宿主撤回（[`PtyBroker::cancel_external_approval`]）的外部审批 id：等待方据此把结局记成「已取消」。
/// 用户作答与宿主撤回都会先把请求移出表再发决定，单看表分不出是谁了结的。
fn withdrawn_external_approvals() -> &'static Mutex<std::collections::HashSet<String>> {
    static SET: std::sync::OnceLock<Mutex<std::collections::HashSet<String>>> = std::sync::OnceLock::new();
    SET.get_or_init(Default::default)
}

fn mark_withdrawn(request_id: &str) {
    if let Ok(mut set) = withdrawn_external_approvals().lock() {
        set.insert(request_id.to_string());
    }
}

fn take_withdrawn(request_id: &str) -> bool {
    withdrawn_external_approvals().lock().is_ok_and(|mut set| set.remove(request_id))
}

#[cfg(test)]
mod tests;

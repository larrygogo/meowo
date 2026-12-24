//! 审批 broker：reporter 经 attach 服务提交的审批/提问请求在这里排队、召唤桌面或手机端、等用户作答，
//! 以及审批消费者（对话窗、手机）的租约。从 pty.rs 拆出（2026-12-08，终端解耦第 1 步）：只搬代码、
//! 不改逻辑，原来私有的条目放宽到 pub(super)；仍是 pty 的子模块，直接用 PtyBroker / AttachState 的字段。

use super::*;

/// 普通审批（要人批准的工具调用）与挂起代答的提问（AskUserQuestion）同住 approvals 表；后者属于
/// 题面卡（interactive_question 出口），不能被当成普通审批吐出去——否则前端同一次提问双卡
/// （审批卡+题面卡），「待批准」的存活校正也会被一条提问顶住。单条与批量两个出口共用这一判据。
fn is_plain_approval(request: &ApprovalRequest) -> bool {
    request.tool_name != "AskUserQuestion"
}

pub(super) struct PendingApproval {
    pub(super) request: ApprovalRequest,
    pub(super) response: mpsc::Sender<ApprovalDecision>,
    /// 对话宿主挂的请求。它没有终端可以交还，`Pass` 会被当成拒绝，所以没人看着时继续等。
    pub(super) hosted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeResponseOutcome {
    Delivered,
    ReceiptReplay,
}

#[derive(Clone)]
pub(super) struct RuntimeRequestReceipt {
    pub(super) request: ApprovalRequest,
    pub(super) choice: Option<String>,
    pub(super) status: meowo_protocol::runtime_request::RuntimeRequestStatus,
    pub(super) reason: String,
    pub(super) at: i64,
}

/// 待处理题面在 broker 侧的存活上限。取 150s：略早于前端题面卡自己的 180s 兜底过期，
/// 保证「卡还在但表里已空」而不是反过来（表里残留会让轮询把答过的题重新弹出来）。
pub(super) const INTERACTIVE_QUESTION_TTL_MS: i64 = 150_000;

pub(super) const RUNTIME_REQUEST_RECEIPT_TTL_MS: i64 = 600_000;
pub(super) const RUNTIME_REQUEST_RECEIPT_LIMIT: usize = 64;

pub(super) fn approval_decision_for_choice(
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

pub(super) fn runtime_request_kind(
    request: &ApprovalRequest,
) -> Option<meowo_protocol::runtime_request::RuntimeRequestKind> {
    use meowo_protocol::runtime_request::RuntimeRequestKind;
    // ACP 的权限请求（acp/session.rs）由宿主自己持有回复通道，不依赖插件的 broker 声明：
    // kimi 走 hook 时没有 broker_approval，但对话界面下的权限卡必须能答。
    if host().is_chat_request(&request.request_id) {
        return Some(RuntimeRequestKind::Approval);
    }
    let plugin = meowo_agent::registry::by_id(&request.provider)?;
    if request.tool_name == "AskUserQuestion" {
        plugin.broker_question().map(|_| RuntimeRequestKind::Question)
    } else {
        plugin.broker_approval().map(|_| RuntimeRequestKind::Approval)
    }
}

pub(super) fn runtime_request_supported(request: &ApprovalRequest) -> bool {
    runtime_request_kind(request).is_some()
}

pub(super) fn runtime_request_dto(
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

/// 远端审批消费者租约的保鲜期。手机端（useApprovalChannel 远程模式）每 20s 重注册
/// 续约，60s = 三个续约周期都缺席才判死——网络抖动不误杀，锁屏/关页 1 分钟内桌面
/// 召唤恢复。
pub(super) const REMOTE_CONSUMER_TTL_MS: i64 = 60_000;

/// 远端消费者的 id 前缀。由 remote.rs 的桥接臂在**服务端**强制添加：桌面端无法
/// 伪造远端身份，远端也无法冒充桌面租约。
pub const REMOTE_CONSUMER_PREFIX: &str = "remote:";

/// 审批消费者租约：哪条会话 + 最近一次注册/续约时刻。
pub(super) struct ConsumerLease {
    pub(super) session_id: i64,
    pub(super) seen_ms: i64,
}

pub(super) fn is_remote_consumer(consumer_id: &str) -> bool {
    consumer_id.starts_with(REMOTE_CONSUMER_PREFIX)
}

/// 租约是否仍然有效：桌面租约恒新鲜（无 TTL），远端租约按 TTL 判定。纯函数供单测。
pub(super) fn consumer_lease_fresh(consumer_id: &str, seen_ms: i64, now_ms: i64) -> bool {
    !is_remote_consumer(consumer_id) || now_ms.saturating_sub(seen_ms) <= REMOTE_CONSUMER_TTL_MS
}

/// 「此刻正被注视」比「租约还有效」严格得多。远端心跳 20s 一发,租约 60s 才过期——
/// 这段差是**给审批领卡留的宽限**(手机锁屏 60s 内切回仍能批),但拿去抑制桌面 toast
/// 就错了:手机装兜里 20-60s,人根本没在看,桌面却被压着不弹「等你回复」。故 viewed
/// 信号用 1.5×心跳(30s)判活:漏一次心跳就不再算「在看」,jitter 不误伤活跃手机。
pub(super) const REMOTE_CONSUMER_VIEWING_MS: i64 = 30_000;

pub(super) fn consumer_lease_viewing(consumer_id: &str, seen_ms: i64, now_ms: i64) -> bool {
    !is_remote_consumer(consumer_id) || now_ms.saturating_sub(seen_ms) <= REMOTE_CONSUMER_VIEWING_MS
}

/// 审批入 GUI 通道的第一道闸门（在召唤策略之前）。
#[derive(Debug, PartialEq, Eq)]
pub(super) enum ApprovalGate {
    /// 手机端正看着目标会话：请求直接可领取，桌面窗一概不动。
    Claimable,
    /// 走桌面的既有召唤逻辑（approval_summon_action）。
    Desktop,
}

/// 闸门纯决策（供单测矩阵）。远程有自己的开关：没开就注册不了 `remote:` 租约，参数恒
/// false，一律走桌面。原第二参（对话功能开关）随 2026-11-20 去掉轻量模式一并删除。
pub(super) fn approval_gate(remote_watching_target: bool) -> ApprovalGate {
    if remote_watching_target {
        ApprovalGate::Claimable
    } else {
        ApprovalGate::Desktop
    }
}

/// `ensure_approval_window` 的结果:决定 await 循环用哪种耐心等待。
#[derive(Debug, PartialEq, Eq)]
pub(super) enum ApprovalHold {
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
pub(super) enum SummonAction {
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
pub(super) fn approval_summon_action(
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
pub(super) enum ApprovalWait {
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
pub(super) fn await_approval_outcome(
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
pub(super) fn answers_match_questions(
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
pub(super) fn withdrawn_external_approvals() -> &'static Mutex<std::collections::HashSet<String>> {
    static SET: std::sync::OnceLock<Mutex<std::collections::HashSet<String>>> = std::sync::OnceLock::new();
    SET.get_or_init(Default::default)
}

pub(super) fn mark_withdrawn(request_id: &str) {
    if let Ok(mut set) = withdrawn_external_approvals().lock() {
        set.insert(request_id.to_string());
    }
}

pub(super) fn take_withdrawn(request_id: &str) -> bool {
    withdrawn_external_approvals().lock().is_ok_and(|mut set| set.remove(request_id))
}

impl PtyBroker {
    /// 发给前端的必须是 [`PendingApprovalDto`]（GUI 边界的稳定形态），**不能**是原始
    /// [`ApprovalRequest`]：后者是 reporter↔app 的线路结构，`permission_suggestions` 空时
    /// 会被 `skip_serializing_if` 整个略去——而前端类型（ts-rs 从 DTO 生成）承诺该字段恒在，
    /// 拿到瘦负载就在 `.map` 上崩整个 ChatWindow。codex 的审批从不带 suggestions，必踩。
    pub(super) fn emit_approval(&self, event: &str, request: &ApprovalRequest) {
        if let Some(app) = self.attach.app.lock().ok().and_then(|app| app.clone()) {
            let _ = app.emit(
                event,
                meowo_protocol::ipc::PendingApprovalDto::from(request.clone()),
            );
        }
    }

    /// 外部审批了结：同 `pending-approval-cleared`，另带 `endedStatus`（cancelled / expired），
    /// 卡片还挂着就被收走时前端据此说清原因（用户中断回合 ≠ 在别处处理）。作答了结的不带。
    pub(super) fn emit_approval_ended(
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
    pub(super) fn emit_pending_approval(&self, request: &ApprovalRequest) {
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
    pub(super) fn emit_question(&self, request: &ApprovalRequest, answerable: bool) {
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
    pub(super) fn ensure_approval_window(&self, session_id: i64) -> ApprovalHold {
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
            host().chat_window_in_view(&app),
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
        host().open_chat_window_quiet(app.clone(), session_id);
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

    /// 此刻 broker 手里还压着**任何**请求（审批或挂起代答的提问）的会话。远程端「等你处理」
    /// 徽标用它（再并上题面）；「待批准」的存活校正要的是只含普通审批的
    /// [`Self::pending_approval_session_ids`]。
    pub fn approval_session_ids(&self) -> HashSet<i64> {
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

    /// 此刻 broker 手里还压着**普通审批**的会话（[`Self::pending_approval`] 的批量版，供看板/角标/
    /// 通知一次取齐；两者同一判据 [`is_plain_approval`]，对话页与看板不再各用一份口径）。
    ///
    /// 这是「agent 真的在等你批」的**实时**事实源：`PermissionRequest` hook 阻塞期间请求挂在
    /// 这儿，hook 一返回（放行 / 拒绝 / 交还终端）就没了。DB 里的 `pending_review` 则要等到
    /// 下一个 hook 事件（PostToolUse/Stop）才清——被放行的工具跑多久，那个标记就滞留多久。
    pub fn pending_approval_session_ids(&self) -> HashSet<i64> {
        self.attach
            .approvals
            .lock()
            .map(|approvals| {
                approvals
                    .values()
                    .filter(|pending| is_plain_approval(&pending.request))
                    .map(|pending| pending.request.session_id)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn pending_approval(&self, session_id: i64) -> Option<ApprovalRequest> {
        self.attach
            .approvals
            .lock()
            .ok()?
            .values()
            .find(|pending| {
                pending.request.session_id == session_id && is_plain_approval(&pending.request)
            })
            .map(|pending| pending.request.clone())
    }

    /// 此刻挂着同步题面(AskUserQuestion)的会话(批量版,供远程徽标扫描)。
    /// 与 [`Self::interactive_question`] 同一 TTL 口径（共用 pruned_interactive_questions，
    /// 挂起代答中的题面不过期）:过期条目就地清掉,不点亮徽标。
    pub fn interactive_question_session_ids(&self) -> HashSet<i64> {
        self.pruned_interactive_questions()
            .map(|questions| questions.keys().copied().collect())
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub fn resolve_approval(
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

    pub fn resolve_approval_choice(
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
    pub fn interactive_question(&self, session_id: i64) -> Option<ApprovalRequest> {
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
    pub(super) fn pruned_interactive_questions(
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
    pub fn interactive_question_dto(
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

    pub fn runtime_question(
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

    pub fn runtime_approval(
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
    pub fn runtime_requests(
        &self,
        session_id: i64,
    ) -> Vec<meowo_protocol::runtime_request::RuntimeRequestDto> {
        [self.runtime_approval(session_id), self.runtime_question(session_id)]
            .into_iter()
            .flatten()
            .collect()
    }

    pub(super) fn terminal_runtime_request(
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

    pub(super) fn latest_terminal_runtime_request(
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
    pub(super) fn insert_pending_approval(
        &self,
        request: &ApprovalRequest,
        response: mpsc::Sender<ApprovalDecision>,
        hosted: bool,
        db_path: &std::path::Path,
    ) -> Result<(), String> {
        let mut approvals = self.attach.approvals.lock().map_err(|_| LOCK_POISONED)?;
        approvals.insert(
            request.request_id.clone(),
            PendingApproval {
                request: request.clone(),
                response,
                hosted,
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
    pub fn hold_external_approval(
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
            .insert_pending_approval(request, tx, true, &crate::db_path())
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
        // 对话会话没有终端可退回。窗口藏着时两个会话同时来问，只会切到其中一个，
        // 另一个只要界面还在就留着等人处理，不能当成拒绝。
        if matches!(hold, ApprovalHold::Reject) && !self.has_any_approval_consumer() {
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
    pub fn cancel_external_approval(&self, request_id: &str) {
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
    pub fn clear_pending_review_if_no_requests(&self, db_path: &std::path::Path, session_id: i64) {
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

    pub(super) fn record_runtime_request_outcome(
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

    pub fn respond_runtime_request(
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
    pub fn clear_interactive_question(&self, session_id: i64) {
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
    pub fn dismiss_settled_interactive_question(&self, session_id: i64) -> bool {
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
    pub fn viewed_session_ids(&self) -> HashSet<i64> {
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

    pub(super) fn has_approval_consumer(&self, session_id: i64) -> bool {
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
    pub(super) fn has_fresh_remote_consumer(&self, session_id: i64) -> bool {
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
    /// 与 [`PtyHost::chat_window_in_view`] 合取才构成「桌面用户正在看」：
    /// 隐藏到托盘的窗口租约仍在（只有销毁才清），单凭租约不能断定有人注视。
    /// **排除远端租约**：它表示「手机在看某会话」，与「桌面窗此刻是否被注视」无关。
    /// 若把远端租约算进来，别的会话有手机在看时会把本会话的召唤从 Summon 误降为 Hold
    /// （桌面用户其实没在看任何会话，却不切窗过去，审批空等 300s）。
    pub(super) fn has_any_approval_consumer(&self) -> bool {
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
    pub fn register_approval_consumer(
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
    pub fn release_desktop_consumers(&self) {
        let now = crate::now_ms();
        if let Ok(mut consumers) = self.attach.approval_consumers.lock() {
            consumers.retain(|id, lease| {
                is_remote_consumer(id) && consumer_lease_fresh(id, lease.seen_ms, now)
            });
        }
        self.pass_approvals_without_consumer();
    }

    /// 把没有任何新鲜消费者的会话的挂起审批交还各自 TUI。
    pub(super) fn pass_approvals_without_consumer(&self) {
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

    pub fn unregister_approval_consumer(&self, consumer_id: &str) {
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
                // 从主会话的侧边面板看子任务时，返回列表就会注销。审批要留给用户回来处理。
                let ids = approvals
                    .iter()
                    .filter(|(_, item)| item.request.session_id == session_id && !item.hosted)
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


    pub(super) fn handle_approval(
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
            self.insert_pending_approval(&request, tx, false, &crate::db_path())?;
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
                        host().chat_window_in_view(&app),
                    ) {
                        SummonAction::Summon => {
                            host().open_chat_window_quiet(app.clone(), request.session_id);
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
        self.insert_pending_approval(&request, tx, false, &crate::db_path())?;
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

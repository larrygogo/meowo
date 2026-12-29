//! 对话日志的中间事件与公共组装器。分层和规则取自 Orca 的 `provider-timeline-event.ts`、
//! `agent-session-timeline` 组装器（MIT）：各家协议的翻译层（ACP 的 [`super::acp_journal`]、Codex 的
//! [`super::codex_journal`]）只把协议事件翻成 [`TimelineEvent`]，条目怎么写由这里统一决定：
//!
//! - 回合行只由 [`TimelineEvent::TurnOpen`] 开、[`TimelineEvent::TurnEnd`] 收，起止时间由这里记；
//! - 流式文字按条目累加，写出去的永远是全文（重复收到也不多字）；没有名字的流遇到工具、角色切换就另起一行；
//!   有名字的文字第一次出现所在的回合收尾后，迟到的同一条丢掉；
//! - 已收尾的条目不回退：之后同一 id 的更新丢掉（最多记 [`SETTLED_CAP`] 个）；
//! - 回合结束时还开着的文字写成已完成，还在跑的工具按翻译层给的结局收，被打断的回合补一条中断分隔行。
//!
//! 条目 id 由翻译层给（各家的稳定键），只有没名字的文字流由这里编号。
//! 和 Orca 不同的地方：没有准入、回压、按版本重试和多进程代次（Meowo 只有一个写入方、写入是同步 upsert）；
//! 请求（审批、提问）不进日志，走各自的卡片通道。

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use meowo_protocol::journal::{JournalBody, JournalItemState, JournalRole, JournalToolState, JournalTurnState};

/// 已收尾的条目最多记多少个（防迟到的更新把终态改回去），上限取自 Orca timeline 组装器（MIT）。
pub(crate) const SETTLED_CAP: usize = 512;

/// 一条要写的条目。`now` 为 true 的立即写库推送（回合起止），其余合并 60 毫秒。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Out {
    pub id: String,
    pub turn_id: Option<String>,
    pub body: JournalBody,
    pub now: bool,
}

/// 流式文字属于哪一行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TextItem {
    /// 协议给了名字（ACP 的 messageId、Codex 的条目 id）：同名的累加进同一行。参数是完整的条目 id。
    Named(String),
    /// 没有名字：接在当前的匿名流后面，没有就新开一行。
    Anon,
}

/// 翻译层交给组装器的事件（Orca `ProviderTimelineEvent` 里 Meowo 用到的部分）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TimelineEvent {
    /// 开一个回合（id 由协议给，或翻译层按来源造）。
    TurnOpen { turn: String, at: i64 },
    /// 收回合：`turn` 为空收当前回合；没有回合开着时只收残余条目。
    /// `open_tools` 是还在跑的工具的结局；`divider` 为 true 时被打断的回合补一条中断分隔行。
    TurnEnd { turn: Option<String>, at: i64, state: JournalTurnState, open_tools: JournalToolState, divider: bool },
    /// 条目的完整快照（`Message`/`ToolCall`/`Diff`/`Status`）。`close` 为 true 表示终态：之后同 id 的更新丢掉。
    /// 进行中的工具、改动会被记下，回合结束时按结局收尾。
    /// 装箱：工具卡带上子任务定位后 `JournalBody` 比别的变体大一截，事件逐条传，不值得让每个变体都按它的大小占位。
    Item { id: String, body: Box<JournalBody>, close: bool },
    /// 流式文字增量。
    TextDelta { item: TextItem, role: JournalRole, text: String },
    /// 文字条目结束；`text` 有值时以它为准（覆盖累加的增量），之后同 id 的更新丢掉。
    TextClose { id: String, role: JournalRole, text: Option<String> },
}

pub(crate) struct Assembler {
    /// 没名字的文字流的 id 前缀（`acp`、`codex`）。
    ns: &'static str,
    turn: Option<String>,
    turn_started: Option<i64>,
    /// 流式累加中的文字：行 id → (角色, 全文)。
    texts: HashMap<String, (JournalRole, String)>,
    /// 回合内文字行的先后（收尾时按顺序写成已完成）。
    text_order: Vec<String>,
    /// 当前匿名流：(角色, 行 id)。
    anon: Option<(JournalRole, String)>,
    anon_seq: u32,
    /// 有名字的文字第一次出现时所在的回合。
    owner: HashMap<String, Option<String>>,
    /// 还在跑的工具、改动：id → 最近的快照（按 id 排序，收尾时顺序稳定）。
    open: BTreeMap<String, JournalBody>,
    settled: VecDeque<String>,
    settled_set: HashSet<String>,
}

/// 开始和完成复用同一条日志。开始时只更新运行条，避免提前画出「上下文已压缩」。
pub(crate) fn compaction_status(done: bool) -> JournalBody {
    let presentation = if done { "compaction" } else { "compacting" };
    JournalBody::Status { text: String::new(), label: None, presentation: presentation.into() }
}

/// 快照是否处在进行中（回合结束时要收尾的）。
fn running(body: &JournalBody) -> bool {
    match body {
        JournalBody::ToolCall { state, .. } | JournalBody::Diff { state, .. } => *state == JournalToolState::Running,
        JournalBody::Message { state, .. } => *state == Some(JournalItemState::Running),
        _ => false,
    }
}

/// 收尾一份快照：文字写成已完成，工具、改动按结局。
fn settle_body(mut body: JournalBody, tool_end: JournalToolState) -> JournalBody {
    match &mut body {
        JournalBody::ToolCall { state, .. } | JournalBody::Diff { state, .. } => *state = tool_end,
        JournalBody::Message { state, .. } => *state = Some(JournalItemState::Completed),
        _ => {}
    }
    body
}

impl Assembler {
    pub(crate) fn new(ns: &'static str) -> Self {
        Self {
            ns,
            turn: None,
            turn_started: None,
            texts: HashMap::new(),
            text_order: Vec::new(),
            anon: None,
            anon_seq: 0,
            owner: HashMap::new(),
            open: BTreeMap::new(),
            settled: VecDeque::new(),
            settled_set: HashSet::new(),
        }
    }

    /// 当前开着的回合。
    pub(crate) fn turn(&self) -> Option<&str> {
        self.turn.as_deref()
    }

    /// 当前回合的开始时间。
    pub(crate) fn turn_started(&self) -> Option<i64> {
        self.turn_started
    }

    /// 这个条目已经收尾（翻译层据此丢掉迟到的增量更新，不再合并快照）。
    pub(crate) fn is_settled(&self, id: &str) -> bool {
        self.settled_set.contains(id)
    }

    /// 这个条目改由翻译层自己管（转到后台的工具）：回合结束时不替它收尾，之后也不再接它的更新。
    pub(crate) fn detach(&mut self, id: &str) {
        self.open.remove(id);
        self.remember_settled(id.to_string());
    }

    /// 结束当前还在流式累加的文字（插话插进来时让前面的半截回复停在用户消息上方，不和后续拼成一段），
    /// 但保留当前回合与还在跑的工具。
    pub(crate) fn flush_texts(&mut self) -> Vec<Out> {
        let mut out = Vec::new();
        for id in std::mem::take(&mut self.text_order) {
            if let Some((role, text)) = self.texts.remove(&id) {
                out.push(self.out(id.clone(), JournalBody::Message { role, text, state: Some(JournalItemState::Completed) }));
                self.remember_settled(id);
            }
        }
        self.texts.clear();
        self.anon = None;
        out
    }

    /// 有没有还没收尾的东西（回合、文字、工具）。
    pub(crate) fn is_idle(&self) -> bool {
        self.turn.is_none() && self.texts.is_empty() && self.open.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn apply_all(&mut self, events: impl IntoIterator<Item = TimelineEvent>) -> Vec<Out> {
        let mut out = Vec::new();
        for ev in events {
            out.extend(self.apply(ev));
        }
        out
    }

    pub(crate) fn apply(&mut self, ev: TimelineEvent) -> Vec<Out> {
        let mut out = Vec::new();
        match ev {
            TimelineEvent::TurnOpen { turn, at } => {
                self.turn = Some(turn.clone());
                self.turn_started = Some(at);
                self.anon = None;
                let body = JournalBody::Turn { turn_id: turn.clone(), state: JournalTurnState::Running, started_at: Some(at), completed_at: None };
                out.push(Out { id: format!("turn:{turn}"), turn_id: Some(turn), body, now: true });
            }
            TimelineEvent::TurnEnd { turn, at, state, open_tools, divider } => self.end_turn(turn, at, state, open_tools, divider, &mut out),
            TimelineEvent::Item { id, body, close } => {
                let mut body = *body;
                if self.is_settled(&id) {
                    return out;
                }
                if let JournalBody::ToolCall { name, tool_kind, detail, title, input, output, .. } = &mut body {
                    meowo_agent::tool_semantics::canonicalize_tool_call(
                        name,
                        tool_kind,
                        title,
                        detail,
                        input.as_deref(),
                        output.as_deref(),
                    );
                }
                // 工具、改动打断没名字的文字流（之后的文字另起一行）；状态行（重试、出错）不打断。
                if matches!(body, JournalBody::ToolCall { .. } | JournalBody::Diff { .. }) {
                    self.anon = None;
                }
                if close {
                    self.open.remove(&id);
                    if self.texts.remove(&id).is_some() {
                        self.text_order.retain(|t| t != &id);
                    }
                    self.remember_settled(id.clone());
                } else if running(&body) {
                    if let (JournalBody::Message { role, text, .. }, Some(slot)) = (&body, self.texts.get_mut(&id)) {
                        // 流式缓冲已建立时同步更新它，不另写一份进 self.open，避免两处状态分叉。
                        *slot = (*role, text.clone());
                    } else {
                        self.open.insert(id.clone(), body.clone());
                    }
                } else {
                    self.open.remove(&id);
                }
                out.push(self.out(id, body));
            }
            TimelineEvent::TextDelta { item, role, text } => self.on_text(item, role, &text, &mut out),
            TimelineEvent::TextClose { id, role, text } => {
                if self.is_settled(&id) {
                    return out;
                }
                let streamed = self.texts.remove(&id);
                self.text_order.retain(|t| t != &id);
                // OpenCode 可能先经 Item(Running) 写入初始片段，随后直接或经 delta 再 TextClose；
                // 必须同时移出 self.open，否则 TurnEnd 会把旧的 Running 快照再写一遍覆盖终态。
                let open_text = match self.open.remove(&id) {
                    Some(JournalBody::Message { role: r, text: t, .. }) => Some((r, t)),
                    Some(other) => {
                        self.open.insert(id.clone(), other);
                        None
                    }
                    None => None,
                };
                if self.anon.as_ref().is_some_and(|(_, a)| a == &id) {
                    self.anon = None;
                }
                let (role, full) = match (text, streamed, open_text) {
                    (Some(text), _, _) => (role, text),
                    (None, Some((r, t)), _) => (r, t),
                    (None, None, Some((r, t))) => (r, t),
                    (None, None, None) => (role, String::new()),
                };
                self.remember_settled(id.clone());
                // 文字为空也写：之前写过的进行中条目靠这一条才变成已完成（界面不显示空文字）。
                out.push(self.out(id, JournalBody::Message { role, text: full, state: Some(JournalItemState::Completed) }));
            }
        }
        out
    }

    fn out(&self, id: String, body: JournalBody) -> Out {
        Out { id, turn_id: self.turn.clone(), body, now: false }
    }

    fn on_text(&mut self, item: TextItem, role: JournalRole, text: &str, out: &mut Vec<Out>) {
        if text.is_empty() {
            return;
        }
        let id = match item {
            TextItem::Named(id) => {
                if self.is_settled(&id) {
                    return;
                }
                // 第一次出现所在的回合已经收尾：迟到的残余，丢掉。
                match self.owner.get(&id) {
                    Some(owner) if owner != &self.turn => return,
                    Some(_) => {}
                    None => {
                        self.owner.insert(id.clone(), self.turn.clone());
                    }
                }
                // 有名字的流不打断它自己，但没名字的流此后要另起一行。
                self.anon = None;
                id
            }
            TextItem::Anon => match &self.anon {
                Some((r, id)) if *r == role => id.clone(),
                _ => {
                    // 纯空白的开头不建行。
                    if text.trim().is_empty() {
                        return;
                    }
                    self.anon_seq += 1;
                    let id = format!("{}:text:{}:{}", self.ns, self.turn.clone().unwrap_or_default(), self.anon_seq);
                    self.anon = Some((role, id.clone()));
                    id
                }
            },
        };
        let entry = self.texts.entry(id.clone()).or_insert_with(|| {
            self.text_order.push(id.clone());
            // OpenCode 的 message.part.updated 可能先以 Item(Running) 写入开头片段，随后再推
            // message.part.delta；把已有正文迁进流式缓冲并移出 self.open，既不丢前文也不在 TurnEnd 重复收尾。
            let seed = match self.open.remove(&id) {
                Some(JournalBody::Message { text: prev, .. }) => prev,
                Some(other) => {
                    self.open.insert(id.clone(), other);
                    String::new()
                }
                None => String::new(),
            };
            (role, seed)
        });
        entry.1.push_str(text);
        let body = JournalBody::Message { role: entry.0, text: entry.1.clone(), state: Some(JournalItemState::Running) };
        out.push(self.out(id, body));
    }

    fn end_turn(&mut self, turn: Option<String>, at: i64, state: JournalTurnState, open_tools: JournalToolState, divider: bool, out: &mut Vec<Out>) {
        for id in std::mem::take(&mut self.text_order) {
            if let Some((role, text)) = self.texts.remove(&id) {
                out.push(self.out(id.clone(), JournalBody::Message { role, text, state: Some(JournalItemState::Completed) }));
                self.remember_settled(id);
            }
        }
        self.texts.clear();
        for (id, body) in std::mem::take(&mut self.open) {
            if self.is_settled(&id) {
                continue;
            }
            out.push(self.out(id.clone(), settle_body(body, open_tools)));
            self.remember_settled(id);
        }
        let turn = turn.or_else(|| self.turn.clone());
        if divider && state == JournalTurnState::Interrupted {
            if let Some(turn) = &turn {
                out.push(self.out(
                    format!("interrupted:{turn}"),
                    JournalBody::Status { text: String::new(), label: None, presentation: "interrupted".into() },
                ));
            }
        }
        if let Some(turn) = turn {
            let body = JournalBody::Turn { turn_id: turn.clone(), state, started_at: self.turn_started, completed_at: Some(at) };
            out.push(Out { id: format!("turn:{turn}"), turn_id: Some(turn), body, now: true });
        }
        self.turn = None;
        self.turn_started = None;
        self.anon = None;
    }

    pub(crate) fn reopen_subagent(&mut self, id: &str) {
        if self.settled_set.remove(id) {
            self.settled.retain(|key| key != id);
        }
    }

    fn remember_settled(&mut self, id: String) {
        if self.settled_set.insert(id.clone()) {
            self.settled.push_back(id);
            while self.settled.len() > SETTLED_CAP {
                if let Some(old) = self.settled.pop_front() {
                    self.settled_set.remove(&old);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meowo_protocol::ipc::ToolKind;

    fn tool(state: JournalToolState) -> JournalBody {
        JournalBody::ToolCall {
            name: "shell".into(),
            tool_kind: ToolKind::Run,
            detail: None,
            title: "ls".into(),
            input: None,
            output: None,
            state,
            exit_code: None,
            background: false,
            subagent: None,
        }
    }

    fn text(o: &Out) -> &str {
        match &o.body {
            JournalBody::Message { text, .. } => text,
            _ => "",
        }
    }

    #[test]
    fn named_text_accumulates_and_close_wins() {
        let mut a = Assembler::new("x");
        a.apply(TimelineEvent::TurnOpen { turn: "t".into(), at: 1 });
        let d = a.apply_all([
            TimelineEvent::TextDelta { item: TextItem::Named("m".into()), role: JournalRole::Assistant, text: "你".into() },
            TimelineEvent::TextDelta { item: TextItem::Named("m".into()), role: JournalRole::Assistant, text: "好".into() },
        ]);
        assert_eq!((text(&d[0]), text(&d[1])), ("你", "你好"));
        let c = a.apply(TimelineEvent::TextClose { id: "m".into(), role: JournalRole::Assistant, text: Some("你好。".into()) });
        assert_eq!(text(&c[0]), "你好。");
        assert!(a.apply(TimelineEvent::TextDelta { item: TextItem::Named("m".into()), role: JournalRole::Assistant, text: "迟".into() }).is_empty());
    }

    #[test]
    fn anonymous_stream_splits_on_tools_and_role() {
        let mut a = Assembler::new("x");
        a.apply(TimelineEvent::TurnOpen { turn: "t".into(), at: 1 });
        let t = |a: &mut Assembler, role, s: &str| a.apply(TimelineEvent::TextDelta { item: TextItem::Anon, role, text: s.into() })[0].id.clone();
        let first = t(&mut a, JournalRole::Assistant, "a");
        assert_eq!(first, "x:text:t:1");
        assert_eq!(t(&mut a, JournalRole::Assistant, "b"), first);
        assert_ne!(t(&mut a, JournalRole::Reasoning, "c"), first);
        a.apply(TimelineEvent::Item { id: "tool".into(), body: Box::new(tool(JournalToolState::Running)), close: false });
        assert_eq!(t(&mut a, JournalRole::Reasoning, "d"), "x:text:t:3");
    }

    #[test]
    fn turn_end_settles_open_items_and_settled_never_regress() {
        let mut a = Assembler::new("x");
        a.apply(TimelineEvent::TurnOpen { turn: "t".into(), at: 1 });
        a.apply(TimelineEvent::TextDelta { item: TextItem::Anon, role: JournalRole::Assistant, text: "半句".into() });
        a.apply(TimelineEvent::Item { id: "c".into(), body: Box::new(tool(JournalToolState::Running)), close: false });
        let out = a.apply(TimelineEvent::TurnEnd { turn: None, at: 3, state: JournalTurnState::Interrupted, open_tools: JournalToolState::Interrupted, divider: true });
        assert!(matches!(&out[0].body, JournalBody::Message { state: Some(JournalItemState::Completed), .. }));
        assert!(matches!(&out[1].body, JournalBody::ToolCall { state: JournalToolState::Interrupted, .. }));
        assert!(matches!(&out[2].body, JournalBody::Status { presentation, .. } if presentation == "interrupted"));
        assert!(matches!(&out[3].body, JournalBody::Turn { started_at: Some(1), completed_at: Some(3), .. }) && out[3].now);
        // 收尾后的更新不回退
        assert!(a.apply(TimelineEvent::Item { id: "c".into(), body: Box::new(tool(JournalToolState::Completed)), close: true }).is_empty());
        assert!(a.is_idle());
    }

    /// 两家翻译层走同一个组装器：等价的一轮（正文写到一半、命令在跑、被打断）收尾的样子一样。
    #[test]
    fn acp_and_codex_settle_the_same_way() {
        use super::super::{acp_dialect, acp_journal::AcpJournal, codex_journal::CodexJournal};
        use serde_json::json;
        let shape = |out: &[Out]| -> Vec<String> {
            out.iter()
                .map(|o| match &o.body {
                    JournalBody::Message { role, state, .. } => format!("text:{role:?}:{state:?}"),
                    JournalBody::ToolCall { state, .. } => format!("tool:{state:?}"),
                    JournalBody::Status { presentation, .. } => format!("status:{presentation}"),
                    JournalBody::Turn { state, started_at, completed_at, .. } => format!("turn:{state:?}:{}:{}", started_at.is_some(), completed_at.is_some()),
                    other => format!("{other:?}"),
                })
                .collect()
        };
        let mut acp = AcpJournal::new(acp_dialect::of(meowo_agent::acp::AcpDialect::Kimi));
        let (turn, _) = acp.begin_prompt("x", 1);
        acp.on_update(&json!({"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "半句"}}}), 2);
        acp.on_update(&json!({"update": {"sessionUpdate": "tool_call", "toolCallId": "c", "title": "sleep", "kind": "execute", "status": "in_progress"}}), 3);
        acp.on_cancel(4);
        let a = acp.on_prompt_result(&turn, Some("cancelled"), 5);

        let mut codex = CodexJournal::default();
        codex.on("turn/started", &json!({"turn": {"id": "t"}}), 1);
        codex.on("item/agentMessage/delta", &json!({"itemId": "m", "delta": "半句"}), 2);
        codex.on("item/started", &json!({"item": {"type": "commandExecution", "id": "c", "command": "sleep", "status": "inProgress"}}), 3);
        let c = codex.on("turn/completed", &json!({"turn": {"id": "t", "status": "interrupted"}}), 5);

        assert_eq!(shape(&a), shape(&c));
        assert_eq!(shape(&a), vec!["text:Assistant:Some(Completed)", "tool:Interrupted", "status:interrupted", "turn:Interrupted:true:true"]);
    }

    #[test]
    fn plain_rows_are_written_without_settling() {
        let mut a = Assembler::new("x");
        let row = |t: &str| JournalBody::Status { text: t.into(), label: None, presentation: "error".into() };
        assert_eq!(a.apply(TimelineEvent::Item { id: "e".into(), body: Box::new(row("1")), close: false }).len(), 1);
        assert_eq!(a.apply(TimelineEvent::Item { id: "e".into(), body: Box::new(row("2")), close: false }).len(), 1, "同一行可以再写");
        assert!(a.is_idle());
    }

    #[test]
    fn running_message_then_delta_and_close_never_rewritten_at_turn_end() {
        let mut a = Assembler::new("oc");
        a.apply(TimelineEvent::TurnOpen { turn: "t1".into(), at: 1 });
        let init = a.apply(TimelineEvent::Item {
            id: "oc:msg:p1".into(),
            body: Box::new(JournalBody::Message {
                role: JournalRole::Assistant,
                text: "Hello".into(),
                state: Some(JournalItemState::Running),
            }),
            close: false,
        });
        assert_eq!(text(&init[0]), "Hello");

        // 增量必须续在已有初始文本后面，不能抹掉 "Hello"。
        let delta = a.apply(TimelineEvent::TextDelta {
            item: TextItem::Named("oc:msg:p1".into()),
            role: JournalRole::Assistant,
            text: " world".into(),
        });
        assert_eq!(text(&delta[0]), "Hello world");

        let closed = a.apply(TimelineEvent::TextClose {
            id: "oc:msg:p1".into(),
            role: JournalRole::Assistant,
            text: Some("Hello world".into()),
        });
        assert_eq!(text(&closed[0]), "Hello world");

        // TurnEnd 不得再吐出一条旧的 "Hello" 快照覆盖已完成的回复。
        let end = a.apply(TimelineEvent::TurnEnd {
            turn: None,
            at: 2,
            state: JournalTurnState::Completed,
            open_tools: JournalToolState::Completed,
            divider: false,
        });
        assert!(
            !end.iter().any(|o| matches!(o.body, JournalBody::Message { .. })),
            "已 TextClose 的消息不应在 TurnEnd 被重写: {end:?}"
        );
        assert!(a.is_idle());
    }

    #[test]
    fn running_message_closed_directly_without_delta_is_not_rewritten_at_turn_end() {
        let mut a = Assembler::new("oc");
        a.apply(TimelineEvent::TurnOpen { turn: "t1".into(), at: 1 });
        a.apply(TimelineEvent::Item {
            id: "oc:think:r1".into(),
            body: Box::new(JournalBody::Message {
                role: JournalRole::Reasoning,
                text: "先想想".into(),
                state: Some(JournalItemState::Running),
            }),
            close: false,
        });
        let closed = a.apply(TimelineEvent::TextClose {
            id: "oc:think:r1".into(),
            role: JournalRole::Reasoning,
            text: Some("先想想，再动手".into()),
        });
        assert_eq!(text(&closed[0]), "先想想，再动手");

        let end = a.apply(TimelineEvent::TurnEnd {
            turn: None,
            at: 2,
            state: JournalTurnState::Completed,
            open_tools: JournalToolState::Completed,
            divider: false,
        });
        assert!(
            !end.iter().any(|o| matches!(o.body, JournalBody::Message { .. })),
            "直接 TextClose 的思考条目不应在 TurnEnd 被旧快照覆盖: {end:?}"
        );
        assert!(a.is_idle());
    }

    /// 跨管线矩阵测试：不论哪个对话管线（OpenCode / KAP / ACP）经 Assembler 写入工具调用，
    /// Meowo 8 种卡片工具名、发图（ToolKind::Image + ToolDetail::Image）以及各家提问工具（ToolKind::Ask +
    /// ToolDetail::Ask）都由公共层统一规整，不再因管线漏写逻辑而退化。
    #[test]
    fn cross_pipeline_matrix_canonicalizes_meowo_cards_and_ask_tools() {
        use meowo_protocol::ipc::{AskAnswerPair, ToolDetail, ToolKind};
        use super::super::acp_dialect;
        use super::super::acp_journal::AcpJournal;
        use super::super::kap::journal::KimiJournal;
        use super::super::opencode::journal::OpencodeJournal;
        use serde_json::json;

        // 1. OpenCode 原生 SSE 管线：meowo_* 8 种卡片 + question
        let mut oc = OpencodeJournal::new();
        oc.on_event(&json!({"type": "session.status", "properties": {"status": {"type": "busy"}}}), 1);
        for short in meowo_agent::images::IMAGE_TOOLS {
            let raw_name = format!("meowo_{short}");
            let input = if *short == "send_image" {
                json!({"source": "C:/oc.png", "caption": "OC图"})
            } else {
                json!({"x": 1})
            };
            let (outs, _, _) = oc.on_event(&json!({
                "type": "message.part.updated",
                "properties": {"part": {"id": format!("p_{short}"), "messageID": "m1", "type": "tool", "callID": short, "tool": raw_name, "state": {"status": "completed", "input": input, "output": "ok"}}}
            }), 2);
            let want_name = format!("mcp__meowo__{short}");
            assert!(matches!(&outs[0].body, JournalBody::ToolCall { name, .. } if name == &want_name), "opencode {short}: {outs:?}");
            if *short == "send_image" {
                assert!(matches!(&outs[0].body, JournalBody::ToolCall { tool_kind: ToolKind::Image, detail: Some(ToolDetail::Image { source, .. }), .. } if source == "C:/oc.png"));
            }
        }
        let (oc_ask, _, _) = oc.on_event(&json!({
            "type": "message.part.updated",
            "properties": {"part": {"id": "p_ask", "messageID": "m1", "type": "tool", "callID": "ask1", "tool": "question", "state": {"status": "completed", "input": {"questions": [{"question": "继续吗？"}]}, "output": r#"{"0":"继续"}"#}}}
        }), 3);
        assert!(matches!(
            &oc_ask[0].body,
            JournalBody::ToolCall { tool_kind: ToolKind::Ask, detail: Some(ToolDetail::Ask { questions, answers: Some(answers) }), .. }
            if questions == &["继续吗？"] && answers == &[AskAnswerPair { question: "继续吗？".into(), answer: "继续".into() }]
        ), "opencode ask: {oc_ask:?}");

        // 2. Kimi KAP 管线：裸名 send_image
        let mut kap = KimiJournal::new();
        let _ = kap.on_frame(&json!({"type": "turn.started", "turn": {"turn_id": "t1", "status": "running"}}), 9);
        let (kap_img, _) = kap.on_frame(&json!({
            "type": "item.started",
            "item": {"type": "tool_call", "item_id": "k1", "name": "send_image", "status": "running", "input": {"source": "C:/kap.png", "caption": "KAP图"}}
        }), 10);
        assert!(matches!(
            &kap_img.last().unwrap().body,
            JournalBody::ToolCall { name, tool_kind: ToolKind::Image, detail: Some(ToolDetail::Image { source, .. }), .. }
            if name == "mcp__meowo__send_image" && source == "C:/kap.png"
        ), "kap send_image: {kap_img:?}");

        // 3. 通用 ACP（Qwen / Antigravity）管线：ask_user_question / ask_question 均归 Ask 且带结构化问答。
        for (dialect, tool_name, use_meta) in [
            (meowo_agent::acp::AcpDialect::Generic, "ask_user_question", true),
            (meowo_agent::acp::AcpDialect::Antigravity, "ask_question", false),
        ] {
            let mut acp = AcpJournal::new(acp_dialect::of(dialect));
            acp.begin_prompt("问我", 1);
            let mut update = json!({
                "sessionUpdate": "tool_call",
                "toolCallId": "a1",
                "kind": "other",
                "status": "completed",
                "rawInput": {"questions": [{"question": "选哪项？"}]},
                "content": [{"type": "content", "content": {"type": "text", "text": r#"{"0":"选项一"}"#}}]
            });
            if use_meta {
                update["_meta"] = json!({"toolName": tool_name});
            } else {
                update["name"] = json!(tool_name);
            }
            let outs = acp.on_update(&json!({"update": update}), 2);
            assert!(matches!(
                &outs[0].body,
                JournalBody::ToolCall { tool_kind: ToolKind::Ask, detail: Some(ToolDetail::Ask { questions, answers: Some(answers) }), .. }
                if questions == &["选哪项？"] && answers == &[AskAnswerPair { question: "选哪项？".into(), answer: "选项一".into() }]
            ), "acp {tool_name}: {outs:?}");
        }
    }
}

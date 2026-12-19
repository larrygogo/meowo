//! KAP（Kimi Agent Protocol 1.0.0）WebSocket 事件流 → 对话日志条目（翻译层）。
//!
//! 纯换算，不碰进程和库：宿主把 WS 帧（`turn.started`/`turn.ended`/`turn.updated`、
//! `item.started`/`item.updated`/`item.ended`/`item.delta`、`notice`）和本地发出的提示交给
//! [`KimiJournal`]，这里翻成 [`TimelineEvent`] 交给公共组装器 [`Assembler`]（与 ACP / Codex 共用）。
//!
//! 对比 `acp_journal.rs`：KAP 的 `Item` 联合体已自带稳定 `item_id`、清晰区分 `user_message`
//! （含 `placement: "steer"` 插话标记）、`assistant_message`、`reasoning`、`tool_call` 与 `system`
//! 压缩条目，无需再读盘猜静默失败或按文字猜工具状态。

use std::collections::{HashMap, HashSet};

use meowo_protocol::ipc::{ToolDetail, ToolKind};
use meowo_protocol::journal::{
    JournalBody, JournalItemState, JournalRole, JournalToolState, JournalTurnState, SubagentLocator,
};
use serde_json::Value;

use crate::acp::timeline::{compaction_status, Assembler, Out, TextItem, TimelineEvent};

#[path = "journal/background.rs"]
mod background;

/// 工具输出在日志里最多留多少字（同 `acp_journal`）。
const OUTPUT_MAX_CHARS: usize = 64 * 1024;
/// 编辑/写入详情每段文字最多留多少字。
const DETAIL_TEXT_MAX_CHARS: usize = 16_000;

/// KAP 里一条工具调用的合并快照（`item.started` 给全量，`item.updated`/`item.delta` 给增量）。
#[derive(Debug, Clone)]
struct ToolSnap {
    name: String,
    kind: ToolKind,
    detail: Option<ToolDetail>,
    title: String,
    input: Option<String>,
    output: Option<String>,
    exit: Option<i64>,
    state: JournalToolState,
    subagent: Option<SubagentLocator>,
}

impl ToolSnap {
    fn body(&self) -> JournalBody {
        JournalBody::ToolCall {
            name: self.name.clone(),
            tool_kind: self.kind,
            detail: self.detail.clone(),
            title: self.title.clone(),
            input: self.input.clone(),
            output: self.output.clone(),
            state: self.state,
            exit_code: self.exit,
            background: false,
            subagent: self.subagent.clone(),
        }
    }
}

/// 翻译层记住的条目角色：`item.delta` 只带 `item_id` 与 `field`，靠它决定往哪一类条目追加。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ItemRole {
    Assistant,
    Thinking,
    Tool,
    Other,
}

pub(crate) struct KimiJournal {
    asm: Assembler,
    /// `item_id` → 角色。
    roles: HashMap<String, ItemRole>,
    /// 还没收尾的工具快照。
    tools: HashMap<String, ToolSnap>,
    /// 按真实 task_id 保存跨回合的工具，原条目和回合号在结束时原样写回。
    detached: HashMap<String, Out>,
    /// 本宿主乐观写入过的 `prompt_id`：WS 随后推来对应的 `user_message` 时去重，不写双份。
    echoed_prompts: HashSet<String>,
    /// 本回合最近一次已写出的重试行（连着重试共用一行，免得刷屏）。
    retry: Option<(String, Vec<String>)>,
    retry_seq: u32,
    /// 本回合累计的助手正文（回合结束写 `last_ai_text` 用）。
    reply_text: String,
    /// 最近已见的 `turn_id`（`prompt` 与 WS 交错时追踪当前回合）。
    active_turn: Option<String>,
}

impl KimiJournal {
    pub(crate) fn new() -> Self {
        Self {
            asm: Assembler::new("kap"),
            roles: HashMap::new(),
            tools: HashMap::new(),
            detached: HashMap::new(),
            echoed_prompts: HashSet::new(),
            retry: None,
            retry_seq: 0,
            reply_text: String::new(),
            active_turn: None,
        }
    }

    pub(crate) fn is_running(&self) -> bool {
        self.active_turn.is_some() || self.asm.turn().is_some()
    }

    pub(crate) fn active_turn_id(&self) -> Option<&str> {
        self.active_turn.as_deref().or_else(|| self.asm.turn())
    }

    pub(crate) fn last_reply(&self) -> &str {
        &self.reply_text
    }

    /// 宿主发出一条消息（普通或回合中插话）后立刻乐观写入用户消息行，零延迟回显。
    /// 若此刻未开回合，不提前捏造假 `turn_id`——等服务端 `turn.started` 带真实 `turn_id` 来开回合
    /// （用户消息不绑假回合，前端同样立即渲染）。
    pub(crate) fn on_local_prompt(&mut self, prompt_id: &str, text: &str) -> Vec<Out> {
        self.echoed_prompts.insert(prompt_id.to_string());
        let id = format!("kap:user:{prompt_id}");
        let body = JournalBody::Message {
            role: JournalRole::User,
            text: text.to_string(),
            state: Some(JournalItemState::Completed),
        };
        vec![Out {
            id,
            turn_id: self.asm.turn().map(str::to_string),
            body,
            now: true,
        }]
    }

    /// 进程意外退出或主动停止时收掉还没结束的回合与条目。
    pub(crate) fn on_closed(&mut self, at: i64, state: JournalTurnState) -> Vec<Out> {
        self.active_turn = None;
        self.retry = None;
        let open_tools = if state == JournalTurnState::Failed {
            JournalToolState::Failed
        } else {
            JournalToolState::Interrupted
        };
        self.tools.clear();
        let mut rows = self.asm.apply(TimelineEvent::TurnEnd {
            turn: None,
            at,
            state,
            open_tools,
            divider: state == JournalTurnState::Interrupted,
        });
        rows.extend(self.detached.drain().map(|(_, row)| background::finish(row, JournalToolState::Interrupted)));
        rows
    }

    /// 处理一条 KAP WebSocket 帧，返回要写入对话日志的条目与（若回合出错）错误原文。
    pub(crate) fn on_frame(&mut self, frame: &Value, at: i64) -> (Vec<Out>, Option<String>) {
        let kind = frame["type"].as_str().unwrap_or("");
        match kind {
            "turn.started" => (self.on_turn_started(&frame["turn"], at), None),
            "turn.ended" => self.on_turn_ended(&frame["turn"], at),
            "turn.updated" => (self.on_turn_updated(frame), None),
            "item.started" => (self.on_item_started(&frame["item"]), None),
            "item.ended" => (self.on_item_ended(&frame["item"]), None),
            "item.updated" => (self.on_item_updated(frame), None),
            "item.delta" => (self.on_item_delta(frame), None),
            "task" => (self.on_task(frame), None),
            "notice" => self.on_notice(frame),
            _ => (Vec::new(), None),
        }
    }

    fn on_turn_started(&mut self, turn: &Value, at: i64) -> Vec<Out> {
        let Some(turn_id) = turn["turn_id"].as_str().filter(|s| !s.is_empty()) else {
            return Vec::new();
        };
        // 若上一回合还没来得及收尾（极少见），先按完成收掉，避免两条 running 回合重叠。
        let mut out = Vec::new();
        if self.asm.turn().is_some_and(|cur| cur != turn_id) {
            out.extend(self.asm.apply(TimelineEvent::TurnEnd {
                turn: None,
                at,
                state: JournalTurnState::Completed,
                open_tools: JournalToolState::Completed,
                divider: false,
            }));
        }
        self.active_turn = Some(turn_id.to_string());
        self.retry = None;
        self.reply_text.clear();
        out.extend(self.asm.apply(TimelineEvent::TurnOpen { turn: turn_id.to_string(), at }));
        out
    }

    fn on_turn_ended(&mut self, turn: &Value, at: i64) -> (Vec<Out>, Option<String>) {
        let turn_id = turn["turn_id"].as_str().map(str::to_string);
        let outcome = turn["outcome"].as_str().unwrap_or("completed");
        let (state, open_tools) = match outcome {
            "interrupted" => (JournalTurnState::Interrupted, JournalToolState::Interrupted),
            "failed" => (JournalTurnState::Failed, JournalToolState::Failed),
            _ => (JournalTurnState::Completed, JournalToolState::Completed),
        };
        let mut out = Vec::new();
        let mut err_msg = None;
        if state == JournalTurnState::Failed {
            let msg = turn["error"]["message"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("回合出错")
                .to_string();
            let err_id = format!("kap:err:{}", turn_id.as_deref().unwrap_or("turn"));
            out.extend(self.asm.apply(TimelineEvent::Item {
                id: err_id,
                body: Box::new(JournalBody::Status {
                    text: msg.clone(),
                    label: Some("回合出错".into()),
                    presentation: "error".into(),
                }),
                close: true,
            }));
            err_msg = Some(msg);
        }
        out.extend(self.asm.apply(TimelineEvent::TurnEnd {
            turn: turn_id.clone(),
            at,
            state,
            open_tools,
            divider: state == JournalTurnState::Interrupted,
        }));
        if self.active_turn == turn_id || turn_id.is_none() {
            self.active_turn = None;
        }
        self.retry = None;
        self.tools.clear();
        (out, err_msg)
    }

    fn on_turn_updated(&mut self, frame: &Value) -> Vec<Out> {
        let Some(retry) = frame.get("retry").filter(|r| r.is_object()) else {
            return Vec::new();
        };
        let attempt = retry["attempt"].as_u64().unwrap_or(1);
        let msg = retry["error"]["message"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| retry["error"]["status_code"].as_i64().map(|c| format!("HTTP {c}")))
            .unwrap_or_else(|| "请求失败，正在重试".into());
        let line = format!("第 {attempt} 次重试：{msg}");
        let (id, text) = match self.retry.as_mut() {
            Some((id, lines)) => {
                if lines.last().map(String::as_str) != Some(line.as_str()) {
                    lines.push(line);
                }
                (id.clone(), lines.join("\n"))
            }
            None => {
                self.retry_seq += 1;
                let id = format!("kap:retry:{}", self.retry_seq);
                self.retry = Some((id.clone(), vec![line.clone()]));
                (id, line)
            }
        };
        self.asm.apply(TimelineEvent::Item {
            id,
            body: Box::new(JournalBody::Status {
                text,
                label: Some("重试".into()),
                presentation: "retry".into(),
            }),
            close: false,
        })
    }

    fn on_item_started(&mut self, item: &Value) -> Vec<Out> {
        let Some(item_id) = item["item_id"].as_str().filter(|s| !s.is_empty()) else {
            return Vec::new();
        };
        let kind = item["type"].as_str().unwrap_or("");
        match kind {
            "user_message" => {
                self.roles.insert(item_id.to_string(), ItemRole::Other);
                self.handle_user_message(item)
            }
            "assistant_message" => {
                self.roles.insert(item_id.to_string(), ItemRole::Assistant);
                let text = item["text"].as_str().unwrap_or_default();
                if text.is_empty() {
                    return Vec::new();
                }
                self.reply_text.push_str(text);
                self.asm.apply(TimelineEvent::TextDelta {
                    item: TextItem::Named(format!("kap:msg:{item_id}")),
                    role: JournalRole::Assistant,
                    text: text.to_string(),
                })
            }
            "reasoning" => {
                self.roles.insert(item_id.to_string(), ItemRole::Thinking);
                let text = item["text"].as_str().unwrap_or_default();
                if text.is_empty() {
                    return Vec::new();
                }
                self.asm.apply(TimelineEvent::TextDelta {
                    item: TextItem::Named(format!("kap:think:{item_id}")),
                    role: JournalRole::Reasoning,
                    text: text.to_string(),
                })
            }
            "tool_call" => {
                self.roles.insert(item_id.to_string(), ItemRole::Tool);
                let snap = parse_tool_snap(item_id, item);
                let close = snap.state != JournalToolState::Running;
                let body = snap.body();
                if !close {
                    self.tools.insert(item_id.to_string(), snap);
                }
                self.asm.apply(TimelineEvent::Item {
                    id: format!("kap:tool:{item_id}"),
                    body: Box::new(body),
                    close,
                })
            }
            "system" => {
                self.roles.insert(item_id.to_string(), ItemRole::Other);
                self.handle_system_item(item_id, item)
            }
            _ => {
                self.roles.insert(item_id.to_string(), ItemRole::Other);
                Vec::new()
            }
        }
    }

    fn on_item_ended(&mut self, item: &Value) -> Vec<Out> {
        let Some(item_id) = item["item_id"].as_str().filter(|s| !s.is_empty()) else {
            return Vec::new();
        };
        let kind = item["type"].as_str().unwrap_or("");
        match kind {
            "user_message" => self.handle_user_message(item),
            "assistant_message" => {
                let text = item["text"].as_str().map(str::to_string);
                if let Some(t) = text.as_deref().filter(|t| !t.is_empty()) {
                    self.reply_text = t.to_string();
                }
                self.asm.apply(TimelineEvent::TextClose {
                    id: format!("kap:msg:{item_id}"),
                    role: JournalRole::Assistant,
                    text,
                })
            }
            "reasoning" => {
                let text = item["text"].as_str().map(str::to_string);
                self.asm.apply(TimelineEvent::TextClose {
                    id: format!("kap:think:{item_id}"),
                    role: JournalRole::Reasoning,
                    text,
                })
            }
            "tool_call" => {
                let mut snap = self
                    .tools
                    .remove(item_id)
                    .unwrap_or_else(|| parse_tool_snap(item_id, item));
                merge_tool_fields(item_id, &mut snap, item, true);
                let body = snap.body();
                self.asm.apply(TimelineEvent::Item {
                    id: format!("kap:tool:{item_id}"),
                    body: Box::new(body),
                    close: true,
                })
            }
            "system" => self.handle_system_item(item_id, item),
            _ => Vec::new(),
        }
    }

    fn on_item_updated(&mut self, frame: &Value) -> Vec<Out> {
        let Some(item_id) = frame["item_id"].as_str().filter(|s| !s.is_empty()) else {
            return Vec::new();
        };
        if self.roles.get(item_id) != Some(&ItemRole::Tool) {
            return Vec::new();
        }
        let journal_id = format!("kap:tool:{item_id}");
        if self.asm.is_settled(&journal_id) {
            return Vec::new();
        }
        let Some(set) = frame.get("set").filter(|v| v.is_object()) else {
            return Vec::new();
        };
        let Some(snap) = self.tools.get_mut(item_id) else {
            return Vec::new();
        };
        merge_tool_fields(item_id, snap, set, false);
        let close = snap.state != JournalToolState::Running;
        let body = snap.body();
        if close {
            self.tools.remove(item_id);
        }
        self.asm.apply(TimelineEvent::Item { id: journal_id, body: Box::new(body), close })
    }

    fn on_item_delta(&mut self, frame: &Value) -> Vec<Out> {
        let Some(item_id) = frame["item_id"].as_str().filter(|s| !s.is_empty()) else {
            return Vec::new();
        };
        let Some(delta) = frame["delta"].as_str().filter(|s| !s.is_empty()) else {
            return Vec::new();
        };
        let field = frame["field"].as_str().unwrap_or("");
        match (self.roles.get(item_id).copied(), field) {
            (Some(ItemRole::Assistant), "text") => {
                self.reply_text.push_str(delta);
                self.asm.apply(TimelineEvent::TextDelta {
                    item: TextItem::Named(format!("kap:msg:{item_id}")),
                    role: JournalRole::Assistant,
                    text: delta.to_string(),
                })
            }
            (Some(ItemRole::Thinking), "text") => self.asm.apply(TimelineEvent::TextDelta {
                item: TextItem::Named(format!("kap:think:{item_id}")),
                role: JournalRole::Reasoning,
                text: delta.to_string(),
            }),
            (Some(ItemRole::Tool), "output") => {
                let journal_id = format!("kap:tool:{item_id}");
                if self.asm.is_settled(&journal_id) {
                    return Vec::new();
                }
                let Some(snap) = self.tools.get_mut(item_id) else {
                    return Vec::new();
                };
                let mut cur = snap.output.take().unwrap_or_default();
                if cur.chars().count() < OUTPUT_MAX_CHARS {
                    cur.push_str(delta);
                    cur = cap(cur);
                }
                snap.output = Some(cur);
                let body = snap.body();
                self.asm.apply(TimelineEvent::Item { id: journal_id, body: Box::new(body), close: false })
            }
            // `input_text` 是模型流式生成工具参数的 JSON 碎片，不作为输出展示。
            _ => Vec::new(),
        }
    }

    fn on_notice(&mut self, frame: &Value) -> (Vec<Out>, Option<String>) {
        let level = frame["level"].as_str().unwrap_or("info");
        if level != "error" && level != "warning" {
            return (Vec::new(), None);
        }
        let title = frame["title"].as_str().map(str::trim).unwrap_or("");
        let detail = frame["detail"].as_str().map(str::trim).unwrap_or("");
        let text = match (title.is_empty(), detail.is_empty()) {
            (false, false) => format!("{title}：{detail}"),
            (false, true) => title.to_string(),
            (true, false) => detail.to_string(),
            (true, true) => return (Vec::new(), None),
        };
        let code = frame["code"].as_str().unwrap_or("notice");
        let ts = frame["event_created_at"].as_str().unwrap_or("");
        let id = format!("kap:notice:{code}:{ts}");
        let presentation = if level == "error" { "error" } else { "notice" };
        let outs = self.asm.apply(TimelineEvent::Item {
            id,
            body: Box::new(JournalBody::Status {
                text: text.clone(),
                label: None,
                presentation: presentation.into(),
            }),
            close: true,
        });
        let err = (level == "error").then_some(text);
        (outs, err)
    }

    fn handle_user_message(&mut self, item: &Value) -> Vec<Out> {
        let prompt_ids: Vec<&str> = item["prompt_ids"]
            .as_array()
            .map(|arr| arr.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        // 已由本宿主乐观写入的消息直接跳过，避免界面重复出现。
        if !prompt_ids.is_empty() && prompt_ids.iter().all(|id| self.echoed_prompts.contains(*id)) {
            return Vec::new();
        }
        let Some(item_id) = item["item_id"].as_str().filter(|s| !s.is_empty()) else {
            return Vec::new();
        };
        let text = item["text"].as_str().unwrap_or("").trim();
        if text.is_empty() {
            return Vec::new();
        }
        // 非用户或非技能激活的内部注入消息（如后台任务完成通知）不冒充用户发言。
        let origin_kind = item["origin"]["kind"].as_str().unwrap_or("user");
        if origin_kind != "user" && origin_kind != "skill" && origin_kind != "plugin_command" {
            return Vec::new();
        }
        for pid in prompt_ids {
            self.echoed_prompts.insert(pid.to_string());
        }
        self.asm.apply(TimelineEvent::Item {
            id: format!("kap:user-item:{item_id}"),
            body: Box::new(JournalBody::Message {
                role: JournalRole::User,
                text: text.to_string(),
                state: Some(JournalItemState::Completed),
            }),
            close: true,
        })
    }

    fn handle_system_item(&mut self, item_id: &str, item: &Value) -> Vec<Out> {
        if item["kind"].as_str() != Some("compaction") {
            return Vec::new();
        }
        let close = item["status"] == "ended";
        let body = if close && item["outcome"] == "failed" {
            let reason = item["error"]["message"].as_str().unwrap_or("上下文压缩失败");
            JournalBody::Status {
                text: format!("上下文压缩失败：{reason}"),
                label: Some("压缩".into()),
                presentation: "error".into(),
            }
        } else {
            compaction_status(close)
        };
        self.asm.apply(TimelineEvent::Item {
            id: format!("kap:sys:{item_id}"),
            body: Box::new(body),
            close,
        })
    }
}

fn cap(text: String) -> String {
    if text.chars().count() <= OUTPUT_MAX_CHARS {
        text
    } else {
        text.chars().take(OUTPUT_MAX_CHARS).collect()
    }
}

fn clip_detail(text: &str) -> (String, bool) {
    if text.chars().count() > DETAIL_TEXT_MAX_CHARS {
        (text.chars().take(DETAIL_TEXT_MAX_CHARS).collect(), true)
    } else {
        (text.to_string(), false)
    }
}

fn tool_kind_for(name: &str) -> ToolKind {
    match name.to_ascii_lowercase().as_str() {
        "agent" | "agentswarm" => ToolKind::Agent,
        "shell" | "bash" | "runcommand" | "execute" => ToolKind::Run,
        "readfile" | "readmediafile" | "read" => ToolKind::Read,
        "writefile" | "strreplacefile" | "edit" | "multiedit" | "applypatch" => ToolKind::Edit,
        "glob" | "grep" | "search" | "findfiles" => ToolKind::Search,
        "fetchurl" | "searchweb" | "webfetch" | "websearch" => ToolKind::Web,
        _ => ToolKind::Other,
    }
}

/// 旧 KAP 日志保留了原始调用 id，但没标委派。仅修正这条管线的内置工具。
pub(crate) fn fill_delegation(id: &str, body: &mut JournalBody) {
    let Some(call) = id.strip_prefix("kap:tool:").filter(|s| !s.is_empty()) else { return };
    let JournalBody::ToolCall { name, tool_kind, subagent, .. } = body else { return };
    if *tool_kind == ToolKind::Other && tool_kind_for(name) == ToolKind::Agent {
        *tool_kind = ToolKind::Agent;
        subagent.get_or_insert_with(|| SubagentLocator { call_id: Some(call.to_owned()), threads: vec![] });
    }
}

fn parse_tool_snap(item_id: &str, item: &Value) -> ToolSnap {
    let name = item["name"].as_str().unwrap_or("tool").to_string();
    let kind = tool_kind_for(&name);
    let mut snap = ToolSnap {
        title: name.clone(),
        name,
        kind,
        detail: None,
        input: None,
        output: None,
        exit: None,
        state: JournalToolState::Running,
        subagent: None,
    };
    merge_tool_fields(item_id, &mut snap, item, false);
    snap
}

fn merge_tool_fields(item_id: &str, snap: &mut ToolSnap, src: &Value, ended_frame: bool) {
    if let Some(name) = src["name"].as_str().filter(|s| !s.is_empty()) {
        snap.name = name.to_string();
        snap.kind = tool_kind_for(name);
    }
    if let Some(input) = src.get("input").filter(|v| !v.is_null()) {
        if !input.as_object().is_some_and(|o| o.is_empty()) {
            snap.input = Some(match input {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            });
            if let Some(title) = extract_title(&snap.name, input) {
                snap.title = title;
            }
            if snap.detail.is_none() {
                snap.detail = extract_detail_from_input(&snap.name, input);
            }
        }
    }
    if let Some(display) = src.get("display").filter(|v| !v.is_null()) {
        if let Some(detail) = extract_detail_from_display(display) {
            snap.detail = Some(detail);
        }
        if snap.title == snap.name {
            if let Some(brief) = extract_brief_from_display(display) {
                snap.title = brief;
            }
        }
    }
    if let Some(output) = src["output"].as_str() {
        snap.output = Some(cap(output.to_string()));
    } else if let Some(err) = src["error"].as_str().filter(|s| !s.is_empty()) {
        snap.output = Some(cap(err.to_string()));
    }
    if let Some(code) = src["fields"]["exit_code"]
        .as_i64()
        .or_else(|| src["fields"]["exitCode"].as_i64())
        .or_else(|| src["fields"]["task"]["exitCode"].as_i64())
        .or_else(|| src["fields"]["task"]["exit_code"].as_i64())
    {
        snap.exit = Some(code);
    }
    if snap.kind == ToolKind::Agent {
        // 派出时可能还没有 agent_refs。先按调用定位，后续帧再补分支，不能因终帧缺字段丢掉已有定位。
        let locator = snap.subagent.get_or_insert_with(|| SubagentLocator {
            call_id: Some(item_id.to_string()),
            threads: Vec::new(),
        });
        if let Some(refs) = src["agent_refs"].as_array() {
            for id in refs.iter().filter_map(|r| r["agent_id"].as_str()).map(str::trim) {
                if !id.is_empty() && !locator.threads.iter().any(|old| old == id) {
                    locator.threads.push(id.to_owned());
                }
            }
        }
    } else {
        snap.subagent = None;
    }
    let is_ended = ended_frame || src["status"].as_str() == Some("ended");
    if is_ended {
        snap.state = match src["outcome"].as_str() {
            Some("interrupted") => JournalToolState::Interrupted,
            Some("failed") => JournalToolState::Failed,
            _ if src["error"].as_str().is_some_and(|s| !s.is_empty()) => JournalToolState::Failed,
            _ => JournalToolState::Completed,
        };
    }
}

fn extract_title(name: &str, input: &Value) -> Option<String> {
    let obj = input.as_object()?;
    for key in ["command", "path", "file_path", "pattern", "query", "url", "description"] {
        if let Some(val) = obj.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            let line = val.lines().next().unwrap_or(val);
            let clipped: String = line.chars().take(120).collect();
            return Some(format!("{name}: {clipped}"));
        }
    }
    None
}

fn extract_brief_from_display(display: &Value) -> Option<String> {
    let items = display.as_array()?;
    items.iter().find_map(|block| {
        (block["type"] == "brief")
            .then(|| block["text"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
            .flatten()
    })
}

fn extract_detail_from_display(display: &Value) -> Option<ToolDetail> {
    let items = display.as_array()?;
    for block in items {
        if block["type"] == "diff" {
            let path = block["path"].as_str()?.to_string();
            let old_raw = block["old_text"].as_str().or_else(|| block["oldText"].as_str()).unwrap_or("");
            let new_raw = block["new_text"].as_str().or_else(|| block["newText"].as_str()).unwrap_or("");
            if old_raw.is_empty() && !new_raw.is_empty() {
                let lines = u32::try_from(new_raw.lines().count()).unwrap_or(u32::MAX);
                let (content, truncated) = clip_detail(new_raw);
                return Some(ToolDetail::Write { path, content, lines, truncated });
            }
            let (old, t1) = clip_detail(old_raw);
            let (new, t2) = clip_detail(new_raw);
            return Some(ToolDetail::Edit { path, old, new, replace_all: false, truncated: t1 || t2 });
        }
    }
    None
}

fn extract_detail_from_input(name: &str, input: &Value) -> Option<ToolDetail> {
    let obj = input.as_object()?;
    let path = obj.get("path").or_else(|| obj.get("file_path")).and_then(Value::as_str)?;
    match name.to_ascii_lowercase().as_str() {
        "writefile" => {
            let raw = obj.get("content").and_then(Value::as_str)?;
            let lines = u32::try_from(raw.lines().count()).unwrap_or(u32::MAX);
            let (content, truncated) = clip_detail(raw);
            Some(ToolDetail::Write { path: path.to_string(), content, lines, truncated })
        }
        "strreplacefile" | "edit" => {
            let edit = obj.get("edit").and_then(Value::as_object).unwrap_or(obj);
            let old_raw = edit.get("old").or_else(|| edit.get("old_string")).and_then(Value::as_str)?;
            let new_raw = edit.get("new").or_else(|| edit.get("new_string")).and_then(Value::as_str)?;
            let replace_all = edit
                .get("replace_all")
                .or_else(|| edit.get("replaceAll"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let (old, t1) = clip_detail(old_raw);
            let (new, t2) = clip_detail(new_raw);
            Some(ToolDetail::Edit { path: path.to_string(), old, new, replace_all, truncated: t1 || t2 })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn compaction_progress_is_replaced_by_its_outcome() {
        for (outcome, expected) in [("success", "compaction"), ("failed", "error")] {
            let mut j = KimiJournal::new();
            j.on_frame(&json!({"type":"turn.started", "turn":{"turn_id":"t1"}}), 1);
            let mut item = json!({"type":"system", "item_id":"c1", "kind":"compaction", "status":"running"});
            let (start, _) = j.on_frame(&json!({"type":"item.started", "item":item}), 2);
            assert!(matches!(&start[0].body, JournalBody::Status { presentation, .. } if presentation == "compacting"));
            item["status"] = json!("ended");
            item["outcome"] = json!(outcome);
            let (end, _) = j.on_frame(&json!({"type":"item.ended", "item":item}), 3);
            assert_eq!(start[0].id, end[0].id);
            assert!(matches!(&end[0].body, JournalBody::Status { presentation, .. } if presentation == expected));
        }
    }

    #[test]
    fn streams_turn_reasoning_tool_and_reply_and_dedups_local_steer() {
        let mut j = KimiJournal::new();

        // 本地乐观写入普通首句
        let local1 = j.on_local_prompt("p1", "先看下目录");
        assert_eq!(local1.len(), 1);
        assert!(matches!(local1[0].body, JournalBody::Message { role: JournalRole::User, .. }));

        // 回合开始
        let (outs, err) = j.on_frame(&json!({"type": "turn.started", "turn": {"turn_id": "t1", "status": "running"}}), 100);
        assert!(err.is_none());
        assert!(j.is_running());
        assert!(outs.iter().any(|o| matches!(o.body, JournalBody::Turn { state: JournalTurnState::Running, .. })));

        // 服务端回显同一 prompt_id 的 user_message：去重不重复写
        let (dup, _) = j.on_frame(
            &json!({"type": "item.started", "item": {"type": "user_message", "item_id": "u1", "prompt_ids": ["p1"], "placement": "opener", "origin": {"kind": "user"}, "text": "先看下目录"}}),
            101,
        );
        assert!(dup.is_empty());

        // 回合中插话（steer）：本地先乐观写入，服务端回显同 prompt_id 时去重
        let steer_local = j.on_local_prompt("p2", "顺便看 Cargo.toml");
        assert!(matches!(steer_local[0].body, JournalBody::Message { role: JournalRole::User, .. }));
        let (dup_steer, _) = j.on_frame(
            &json!({"type": "item.started", "item": {"type": "user_message", "item_id": "u2", "prompt_ids": ["p2"], "placement": "steer", "origin": {"kind": "user"}, "text": "顺便看 Cargo.toml"}}),
            102,
        );
        assert!(dup_steer.is_empty());

        // 外部来源的 steer（非本宿主乐观写入）：照常落日志
        let (ext_steer, _) = j.on_frame(
            &json!({"type": "item.started", "item": {"type": "user_message", "item_id": "u3", "prompt_ids": ["p3"], "placement": "steer", "origin": {"kind": "user"}, "text": "外部插话"}}),
            103,
        );
        assert!(matches!(ext_steer[0].body, JournalBody::Message { role: JournalRole::User, .. }));

        // 思考 + 流式增量
        j.on_frame(&json!({"type": "item.started", "item": {"type": "reasoning", "item_id": "r1", "text": ""}}), 104);
        let (d1, _) = j.on_frame(&json!({"type": "item.delta", "item_id": "r1", "field": "text", "delta": "想一下"}), 105);
        assert!(matches!(&d1[0].body, JournalBody::Message { role: JournalRole::Reasoning, text, .. } if text == "想一下"));
        j.on_frame(&json!({"type": "item.ended", "item": {"type": "reasoning", "item_id": "r1", "text": "想一下"}}), 106);

        // 工具调用 + 流式输出 + 结束
        let (t_start, _) = j.on_frame(
            &json!({"type": "item.started", "item": {"type": "tool_call", "item_id": "tc1", "name": "Shell", "status": "running", "input": {"command": "ls"}}}),
            107,
        );
        assert!(matches!(&t_start[0].body, JournalBody::ToolCall { tool_kind: ToolKind::Run, state: JournalToolState::Running, .. }));
        let (t_delta, _) = j.on_frame(&json!({"type": "item.delta", "item_id": "tc1", "field": "output", "delta": "a.rs\n"}), 108);
        assert!(matches!(&t_delta[0].body, JournalBody::ToolCall { output: Some(ref o), .. } if o == "a.rs\n"));
        let (t_end, _) = j.on_frame(
            &json!({"type": "item.ended", "item": {"type": "tool_call", "item_id": "tc1", "name": "Shell", "status": "ended", "outcome": "completed", "output": "a.rs\n", "fields": {"exit_code": 0}}}),
            109,
        );
        assert!(matches!(&t_end[0].body, JournalBody::ToolCall { state: JournalToolState::Completed, exit_code: Some(0), .. }));

        // 助手回复 + 回合结束
        j.on_frame(&json!({"type": "item.started", "item": {"type": "assistant_message", "item_id": "a1", "text": ""}}), 110);
        j.on_frame(&json!({"type": "item.delta", "item_id": "a1", "field": "text", "delta": "看完了"}), 111);
        j.on_frame(&json!({"type": "item.ended", "item": {"type": "assistant_message", "item_id": "a1", "text": "看完了"}}), 112);
        let (end_outs, err) = j.on_frame(&json!({"type": "turn.ended", "turn": {"turn_id": "t1", "status": "ended", "outcome": "completed"}}), 120);
        assert!(err.is_none());
        assert!(!j.is_running());
        assert_eq!(j.last_reply(), "看完了");
        assert!(end_outs.iter().any(|o| matches!(o.body, JournalBody::Turn { state: JournalTurnState::Completed, .. })));
    }

    #[test]
    fn failed_turn_reports_structured_error_without_reading_wire() {
        let mut j = KimiJournal::new();
        j.on_frame(&json!({"type": "turn.started", "turn": {"turn_id": "t9", "status": "running"}}), 10);
        let (outs, err) = j.on_frame(
            &json!({"type": "turn.ended", "turn": {"turn_id": "t9", "status": "ended", "outcome": "failed", "error": {"code": "provider.api_error", "message": "400 bad thinking"}}}),
            20,
        );
        assert_eq!(err.as_deref(), Some("400 bad thinking"));
        assert!(outs.iter().any(|o| matches!(&o.body, JournalBody::Status { presentation, text, .. } if presentation == "error" && text == "400 bad thinking")));
        assert!(outs.iter().any(|o| matches!(o.body, JournalBody::Turn { state: JournalTurnState::Failed, .. })));
    }
}

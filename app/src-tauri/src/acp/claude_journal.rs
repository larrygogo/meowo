//! Claude stream-json 的输出 → 对话日志条目。条目种类和读法取自 Orca 的 claude 结构化会话
//! （`claude-stream-event-translation`、`claude-structured-item-translation`，MIT）；条目怎么写交给
//! 公共组装器（`timeline.rs`，和 ACP、Codex 共用）。
//!
//! 纯换算，不碰进程和库：宿主把 stdout 的每条消息交给 [`ClaudeJournal::on`]，拿回要写的条目。
//!
//! 形状（2.1.335 实测，evidence/p3/claude-stream-partial.jsonl）：
//! - 开了 `--include-partial-messages` 后，正文、思考先以 `stream_event` 的 `content_block_delta` 逐段到达，
//!   块由 `message_start` 的消息 id 加块序号认；每个块结束后再来一条只含这个块的 `assistant` 定稿。
//! - 思考在这一版是空串（只有签名），空的不建行。
//! - 工具调用在 `assistant` 定稿里（`tool_use` 块），结果在随后的 `user` 消息里（`tool_result` 块），
//!   旁边的 `tool_use_result` 是 transcript 里 `toolUseResult` 的同一份（编辑的 structuredPatch、命令是否被打断）。
//! - 开了 `--replay-user-messages` 后，CLI 真正接收一句话时把它原样回显（`isReplay: true`，`uuid` 是宿主发时给的）。
//!   回合进行中再发的一句，CLI 可能并进当前回合（只出一个 `result`，`user_message_uuids` 列出两句），也可能等
//!   当前回合结束后另起一个回合（两个 `result`），两种都实测到过。所以回合归属按回显定（规则取自 Orca 的
//!   `claude-replay-turn-resolution.ts`，MIT）：回显时有回合开着就并进去，没有就另开一个。
//! - `parent_tool_use_id` 不为空的是子代理内部的消息：不进主时间线（子任务块展开时照旧读侧车文件）。
//!
//! 工具卡的类别、标题和详情直接用终端会话的 Claude 解析器（同一份 transcript 行格式），两种会话的卡片一致。

use std::collections::{HashMap, HashSet};

use meowo_protocol::ipc::{ChatItem, DiffHunk, PatchFile, ToolDetail, ToolKind};
use meowo_protocol::journal::{JournalBody, JournalItemState, JournalRole, JournalToolState, JournalTurnState, SubagentLocator};
use serde_json::Value;

pub(crate) use super::timeline::Out;
use super::timeline::{Assembler, TextItem, TimelineEvent};

pub(crate) struct ClaudeJournal {
    asm: Assembler,
    /// 当前流式消息的 id（`message_start` 给）。
    message: Option<String>,
    /// 每条消息已经收到定稿的块数：定稿一次只带一个块，第 n 条定稿就是第 n 块。
    finished_blocks: HashMap<String, usize>,
    /// 还没收到结果的工具调用：tool_use id → 调用时的快照。
    tools: HashMap<String, JournalBody>,
    /// 用户点了停止：这一回合的 `result` 按中断收。
    cancelled: bool,
    /// 发出了、还没等到回显的话：uuid → (条目 id, 原文)。
    unechoed: HashMap<String, (String, String)>,
    /// 开回合的那句话的 uuid：它的回显到达时回合已经开着，不用再处理。
    opener: Option<String>,
    /// 转到后台跑的工具（后台子代理、后台命令）：tool_use id → (进行中的快照, 所属回合)。
    /// 结果里只是「已启动」回执，真正的结局等 `system/task_notification`。
    background: HashMap<String, (JournalBody, Option<String>)>,
    /// 后台子代理的 agentId → 派它的 tool_use id。SendMessage 续上时只给 agentId，靠它找回原卡片。
    agents: HashMap<String, String>,
    /// 已收尾的后台子代理：tool_use id → (定稿的快照, 所属回合)。被续上时从这里取出来重新标成在跑。
    settled: HashMap<String, (JournalBody, Option<String>)>,
    /// 子任务和后台命令：tool_use id → CLI 给的 task_id，单独停下时要用。
    tasks: HashMap<String, String>,
    /// 前台子任务被单独停下：通知先到，随后的工具结果是一条出错回执，不能算失败。
    stopped: HashSet<String>,
}

impl Default for ClaudeJournal {
    fn default() -> Self {
        Self {
            asm: Assembler::new("claude"),
            message: None,
            finished_blocks: HashMap::new(),
            tools: HashMap::new(),
            cancelled: false,
            unechoed: HashMap::new(),
            opener: None,
            background: HashMap::new(),
            agents: HashMap::new(),
            settled: HashMap::new(),
            tasks: HashMap::new(),
            stopped: HashSet::new(),
        }
    }
}

/// 用终端会话的 Claude 解析器解析一行（工具调用、工具结果、出错行），拿到和终端会话一样的卡片字段。
fn parse_line(msg: &Value) -> Vec<ChatItem> {
    let Some(spec) = meowo_agent::by_id("claude").and_then(|a| a.telemetry()).and_then(|t| t.transcript()) else {
        return Vec::new();
    };
    let mut line = msg.clone();
    // stream-json 用蛇形名，transcript 用驼峰名，内容相同。
    if let Some(result) = line.get("tool_use_result").cloned() {
        line["toolUseResult"] = result;
    }
    let Ok(text) = serde_json::to_string(&line) else { return Vec::new() };
    spec.parse_transcript_line(&text).into_iter().map(ChatItem::from).collect()
}

/// 编辑类工具的结果带了 structuredPatch：把详情换成带真实行号的补丁（和 Codex 的改动卡同一结构）。
fn patched(detail: Option<ToolDetail>, hunks: Vec<DiffHunk>) -> Option<ToolDetail> {
    let path = match &detail {
        Some(ToolDetail::Edit { path, .. }) | Some(ToolDetail::Write { path, .. }) => path.clone(),
        _ => return detail,
    };
    let count = |prefix: char| hunks.iter().flat_map(|h| &h.lines).filter(|l| l.starts_with(prefix)).count() as u32;
    let (added, removed) = (count('+'), count('-'));
    let op = if removed == 0 && hunks.first().is_some_and(|h| h.old_start == 0) { "add" } else { "update" };
    Some(ToolDetail::Patch { files: vec![PatchFile { path, op: op.into(), move_to: None, hunks, added, removed, truncated: false }] })
}

const TOOL_PREFIX: &str = "claude:tool:";

fn tool_id(tool_use_id: &str) -> String {
    format!("{TOOL_PREFIX}{tool_use_id}")
}

/// 派子代理的工具卡记下会话文件里的原始调用 id：日志条目 id 带了前缀，展开子任务时按原始 id 认委派。
fn subagent_locator(kind: ToolKind, tool_use_id: &str) -> Option<SubagentLocator> {
    (kind == ToolKind::Agent).then(|| SubagentLocator { call_id: Some(tool_use_id.to_string()), threads: Vec::new() })
}

/// 旧日志（记子任务定位之前写的）里的派子代理工具卡：按本适配器的条目 id 格式补出定位。
pub(crate) fn legacy_subagent_locator(item_id: &str) -> Option<SubagentLocator> {
    item_id.strip_prefix(TOOL_PREFIX).and_then(|raw| subagent_locator(ToolKind::Agent, raw))
}

/// 工具结果只是「转到后台」的回执：后台子代理（`status: async_launched`）或后台命令（带 `backgroundTaskId`）。
/// 2026-12-04 实拍：后台子代理一启动就被画成「已完成 0 秒」，其实还在跑（2.1.336 的 tool_use_result 形状）。
fn launched_in_background(msg: &Value) -> bool {
    let result = &msg["tool_use_result"];
    result["status"] == "async_launched" || result["isAsync"] == true || result["backgroundTaskId"].is_string()
}

/// SendMessage 把一个已经收尾的子代理续上时，回执里的 agentId（2.1.340：
/// `{"success":true,"message":"Resuming agent aed1aa8","resumedAgentId":"aed1aa8e3890e8a62",…}`）。
/// 子代理还在跑时发的消息只是排队，没有这个字段。
fn resumed_agent(msg: &Value) -> Option<&str> {
    msg["tool_use_result"]["resumedAgentId"].as_str().filter(|id| !id.is_empty())
}

impl ClaudeJournal {
    /// 自动投递只开回合。回显的 UUID 不进入用户插话队列，取消时也不回填到草稿。
    pub(crate) fn begin_delivery(&mut self, uuid: &str, at: i64) -> Vec<Out> {
        self.opener = Some(uuid.to_owned());
        self.ensure_turn(at)
    }

    /// 用户发了一句（`uuid` 是写给 CLI 的那条消息的 uuid）。空闲时开一个回合，这句就是回合的开头；
    /// 回合进行中（插话）先记在当前回合下面，等回显再定它属于哪个回合。
    pub(crate) fn begin_prompt(&mut self, text: &str, uuid: &str, at: i64) -> Vec<Out> {
        let mut out = Vec::new();
        let id = format!("claude:user:{uuid}");
        if self.asm.turn().is_none() && self.unechoed.is_empty() {
            self.cancelled = false;
            self.opener = Some(uuid.to_string());
            out.extend(self.asm.apply(TimelineEvent::TurnOpen { turn: format!("prompt:{at}"), at }));
        } else {
            self.unechoed.insert(uuid.to_string(), (id.clone(), text.to_string()));
        }
        out.extend(self.user_row(id, text));
        out
    }

    /// 用户消息一行。不收尾：回显后可能要改挂到新开的回合下面。立即写（界面马上看到自己发的话）。
    fn user_row(&mut self, id: String, text: &str) -> Vec<Out> {
        let body = JournalBody::Message { role: JournalRole::User, text: text.to_string(), state: Some(JournalItemState::Completed) };
        let mut rows = self.asm.apply(TimelineEvent::Item { id, body: Box::new(body), close: false });
        rows.iter_mut().for_each(|o| o.now = true);
        rows
    }

    /// 有内容到达但没有回合开着（回显丢了、CLI 自己续跑）：补开一个，内容不落在回合外面。
    fn ensure_turn(&mut self, at: i64) -> Vec<Out> {
        if self.asm.turn().is_some() {
            return Vec::new();
        }
        self.cancelled = false;
        self.asm.apply(TimelineEvent::TurnOpen { turn: format!("claude:{at}"), at })
    }

    /// 用户点了停止：回合由随后的 `result` 收尾，按中断记。
    pub(crate) fn on_cancel(&mut self) {
        if self.asm.turn().is_some() {
            self.cancelled = true;
        }
    }

    /// 进程退出：还开着的回合按中断收，还在跑的工具写成已中断。
    pub(crate) fn on_closed(&mut self, at: i64) -> Vec<Out> {
        // 后台任务跟着进程一起没了：收成已中断。
        let mut out: Vec<Out> = std::mem::take(&mut self.background)
            .into_iter()
            .map(|(tool_use_id, (mut body, turn))| {
                if let JournalBody::ToolCall { state, background, .. } = &mut body {
                    *state = JournalToolState::Interrupted;
                    *background = false;
                }
                Out { id: tool_id(&tool_use_id), turn_id: turn, body, now: false }
            })
            .collect();
        if self.asm.is_idle() {
            return out;
        }
        self.tools.clear();
        out.extend(self.asm.apply(TimelineEvent::TurnEnd {
            turn: None,
            at,
            state: JournalTurnState::Interrupted,
            open_tools: JournalToolState::Interrupted,
            divider: true,
        }));
        out
    }

    pub(crate) fn on(&mut self, msg: &Value, at: i64) -> Vec<Out> {
        // 子代理内部的消息不进主时间线。
        if !msg["parent_tool_use_id"].is_null() {
            return Vec::new();
        }
        let kind = msg["type"].as_str().unwrap_or_default();
        if kind == "user" && msg["isReplay"].as_bool() == Some(true) {
            return self.on_replay(msg, at);
        }
        let content = match kind {
            "stream_event" => msg.pointer("/event/type").and_then(Value::as_str) == Some("content_block_delta"),
            "assistant" => true,
            "user" => msg.pointer("/message/content").and_then(Value::as_array).is_some_and(|b| b.iter().any(|b| b["type"] == "tool_result")),
            "system" => matches!(msg["subtype"].as_str(), Some("compact_boundary" | "api_retry")),
            _ => false,
        };
        let mut out = if content { self.ensure_turn(at) } else { Vec::new() };
        out.extend(match kind {
            "stream_event" => self.on_stream(&msg["event"]),
            "assistant" => self.on_assistant(msg),
            "user" => self.on_user(msg),
            "system" => self.on_system(msg),
            "result" => self.on_result(msg, at),
            _ => Vec::new(),
        });
        out
    }

    /// CLI 接收了一句话（回显）。开回合的那句不用管；插话这时才定归属：回合还开着就并进去，
    /// 已经结束就另开一个回合，这句挂到新回合下面。
    fn on_replay(&mut self, msg: &Value, at: i64) -> Vec<Out> {
        let uuid = msg["uuid"].as_str().unwrap_or_default();
        if self.opener.as_deref() == Some(uuid) {
            self.opener = None;
            return Vec::new();
        }
        let Some((id, text)) = self.unechoed.remove(uuid) else { return Vec::new() };
        let mut out = Vec::new();
        if self.asm.turn().is_none() {
            self.cancelled = false;
            out.extend(self.asm.apply(TimelineEvent::TurnOpen { turn: format!("prompt:{at}"), at }));
        }
        out.extend(self.user_row(id, &text));
        out
    }

    /// 停止时从 CLI 的队列里撤下来的话（`withdrawn` 是撤下成功的 uuid）：从时间线收掉（写成空文字，
    /// 界面不显示），原文交给宿主退回排队，不悄悄丢掉（同第二期 D9：停止后排着的消息先不发）。
    pub(crate) fn take_dropped(&mut self, withdrawn: &[String]) -> (Vec<Out>, Vec<String>) {
        let mut out = Vec::new();
        let mut texts = Vec::new();
        for uuid in withdrawn {
            if let Some((id, text)) = self.unechoed.remove(uuid) {
                let body = JournalBody::Message { role: JournalRole::User, text: String::new(), state: Some(JournalItemState::Completed) };
                out.extend(self.asm.apply(TimelineEvent::Item { id, body: Box::new(body), close: true }));
                texts.push(text);
            }
        }
        (out, texts)
    }

    fn on_stream(&mut self, event: &Value) -> Vec<Out> {
        match event["type"].as_str().unwrap_or_default() {
            "message_start" => {
                self.message = event.pointer("/message/id").and_then(Value::as_str).map(String::from);
                Vec::new()
            }
            "content_block_delta" => {
                let (Some(message), Some(index)) = (self.message.as_deref(), event["index"].as_u64()) else {
                    return Vec::new();
                };
                let delta = &event["delta"];
                let (role, text) = match delta["type"].as_str().unwrap_or_default() {
                    "text_delta" => (JournalRole::Assistant, delta["text"].as_str()),
                    "thinking_delta" => (JournalRole::Reasoning, delta["thinking"].as_str()),
                    _ => return Vec::new(),
                };
                let Some(text) = text.filter(|t| !t.is_empty()) else { return Vec::new() };
                let item = TextItem::Named(format!("claude:{message}:{index}"));
                self.asm.apply(TimelineEvent::TextDelta { item, role, text: text.to_string() })
            }
            _ => Vec::new(),
        }
    }

    fn on_assistant(&mut self, msg: &Value) -> Vec<Out> {
        let Some(blocks) = msg.pointer("/message/content").and_then(Value::as_array) else { return Vec::new() };
        let message = msg.pointer("/message/id").and_then(Value::as_str).unwrap_or_default().to_string();
        let base = self.finished_blocks.get(&message).copied().unwrap_or(0);
        self.finished_blocks.insert(message.clone(), base + blocks.len());
        let mut out = Vec::new();
        let mut parsed: Option<Vec<ChatItem>> = None;
        for (i, block) in blocks.iter().enumerate() {
            let id = format!("claude:{message}:{}", base + i);
            match block["type"].as_str().unwrap_or_default() {
                "text" => {
                    let text = block["text"].as_str().unwrap_or_default().to_string();
                    out.extend(self.asm.apply(TimelineEvent::TextClose { id, role: JournalRole::Assistant, text: Some(text) }));
                }
                "thinking" => {
                    let text = block["thinking"].as_str().unwrap_or_default();
                    // 空思考（只有签名）不建行；流式时建过的行由定稿收成已完成。
                    let streamed = !self.asm.is_settled(&id) && !text.is_empty();
                    if streamed {
                        out.extend(self.asm.apply(TimelineEvent::TextClose { id, role: JournalRole::Reasoning, text: Some(text.to_string()) }));
                    }
                }
                "tool_use" => {
                    let Some(tool_use_id) = block["id"].as_str() else { continue };
                    let items = parsed.get_or_insert_with(|| parse_line(msg));
                    let Some(ChatItem::ToolUse { name, kind, summary, detail, .. }) =
                        items.iter().find(|item| matches!(item, ChatItem::ToolUse { id, .. } if id == tool_use_id))
                    else {
                        continue;
                    };
                    let body = JournalBody::ToolCall {
                        name: name.clone(),
                        tool_kind: *kind,
                        detail: detail.clone(),
                        title: summary.clone(),
                        input: Some(block["input"].to_string()),
                        output: None,
                        state: JournalToolState::Running,
                        exit_code: None,
                        background: false,
                        subagent: subagent_locator(*kind, tool_use_id),
                    };
                    self.tools.insert(tool_use_id.to_string(), body.clone());
                    out.extend(self.asm.apply(TimelineEvent::Item { id: tool_id(tool_use_id), body: Box::new(body), close: false }));
                }
                _ => {}
            }
        }
        // API 出错时 CLI 写一条 model 为 <synthetic> 的正文：解析器认得出是出错，记成失败行。
        if msg.pointer("/message/model").and_then(Value::as_str) == Some("<synthetic>") {
            for item in parsed.unwrap_or_else(|| parse_line(msg)) {
                if let ChatItem::TurnError { label, text, .. } = item {
                    let body = JournalBody::Status { text, label: Some(label), presentation: "error".into() };
                    out.extend(self.asm.apply(TimelineEvent::Item { id: format!("claude:error:{message}"), body: Box::new(body), close: true }));
                }
            }
        }
        out
    }

    fn on_user(&mut self, msg: &Value) -> Vec<Out> {
        let Some(blocks) = msg.pointer("/message/content").and_then(Value::as_array) else { return Vec::new() };
        if !blocks.iter().any(|b| b["type"] == "tool_result") {
            // 用户自己的话由 begin_prompt 记；CLI 回显的、注入的不再记一遍。
            return Vec::new();
        }
        let mut out = Vec::new();
        for item in parse_line(msg) {
            let ChatItem::ToolResult { tool_use_id: Some(tool_use_id), text, is_error, exit_code, interrupted, patch, .. } = item else {
                continue;
            };
            let Some(JournalBody::ToolCall { name, tool_kind, detail, title, input, subagent, .. }) = self.tools.remove(&tool_use_id) else {
                continue;
            };
            // 用户点了停止后 CLI 给还在跑的工具回一条出错结果（「The user doesn't want to proceed…」，
            // 2.1.335 实测）：那是被打断，不是失败。
            let interrupted = self.stopped.remove(&tool_use_id) || interrupted;
            let background = !is_error && !interrupted && launched_in_background(msg);
            let state = if background {
                JournalToolState::Running
            } else if interrupted || (is_error && self.cancelled) {
                JournalToolState::Interrupted
            } else if is_error {
                JournalToolState::Failed
            } else {
                JournalToolState::Completed
            };
            let detail = match patch {
                Some(hunks) if !is_error => patched(detail, hunks),
                _ => detail,
            };
            let body = JournalBody::ToolCall {
                name,
                tool_kind,
                detail,
                title,
                input,
                output: Some(text).filter(|t| !t.is_empty()),
                state,
                exit_code: exit_code.map(i64::from),
                background,
                subagent,
            };
            if background {
                // 不交给组装器：回合结束时它会把还开着的工具一并收成已完成。直接写一条进行中的，
                // 记下来等结局通知。
                if let Some(agent) = msg["tool_use_result"]["agentId"].as_str().filter(|id| !id.is_empty()) {
                    self.agents.insert(agent.to_string(), tool_use_id.clone());
                }
                let turn = self.asm.turn().map(String::from);
                self.asm.detach(&tool_id(&tool_use_id));
                self.background.insert(tool_use_id.clone(), (body.clone(), turn.clone()));
                out.push(Out { id: tool_id(&tool_use_id), turn_id: turn, body, now: false });
                continue;
            }
            out.extend(self.asm.apply(TimelineEvent::Item { id: tool_id(&tool_use_id), body: Box::new(body), close: true }));
            if !is_error {
                out.extend(self.resume_agent(msg));
            }
        }
        out
    }

    /// SendMessage 续上了一个已收尾的后台子代理：把原来那张卡片重新标成在跑，等它下一次的结局通知。
    /// 此前第一次完成后卡片就定格在「完成」，续上这段停靠栏看不见，状态行却说「后台子任务还在运行」
    /// （2026-12-10 用户截图：同一屏两处说法相反）。
    fn resume_agent(&mut self, msg: &Value) -> Vec<Out> {
        let Some(agent) = resumed_agent(msg) else { return Vec::new() };
        let Some(origin) = self.agents.get(agent).cloned() else { return Vec::new() };
        let Some((mut body, turn)) = self.settled.remove(&origin) else { return Vec::new() };
        if let JournalBody::ToolCall { state, background, .. } = &mut body {
            *state = JournalToolState::Running;
            *background = true;
        }
        self.background.insert(origin.clone(), (body.clone(), turn.clone()));
        vec![Out { id: tool_id(&origin), turn_id: turn, body, now: false }]
    }

    /// 后台任务结束（`system/task_notification`，带 `tool_use_id` 和 `status`，2.1.336 程序文件里的形状）。
    /// 重复的通知（已经收尾、没被续上）不再写。续上后的那次通知可能挂在续上它的 SendMessage 上，
    /// 按 tool_use id 找不到时再按 task_id（就是 agentId）找回原卡片。
    fn on_task_notification(&mut self, msg: &Value) -> Vec<Out> {
        let by_task = || msg["task_id"].as_str().and_then(|task| self.agents.get(task)).cloned();
        let Some(tool_use_id) = msg["tool_use_id"]
            .as_str()
            .filter(|id| self.background.contains_key(*id))
            .map(String::from)
            .or_else(by_task)
        else {
            return Vec::new();
        };
        let Some((mut body, turn)) = self.background.remove(&tool_use_id) else { return Vec::new() };
        let end = match msg["status"].as_str().unwrap_or_default() {
            "completed" => JournalToolState::Completed,
            "failed" => JournalToolState::Failed,
            _ => JournalToolState::Interrupted,
        };
        if let JournalBody::ToolCall { state, output, background, .. } = &mut body {
            *state = end;
            *background = false;
            if let Some(summary) = msg["summary"].as_str().filter(|s| !s.is_empty()) {
                *output = Some(summary.to_string());
            }
        }
        if self.agents.values().any(|origin| *origin == tool_use_id) {
            self.settled.insert(tool_use_id.clone(), (body.clone(), turn.clone()));
        }
        vec![Out { id: tool_id(&tool_use_id), turn_id: turn, body, now: false }]
    }

    /// 这条还在跑的任务对应的 task_id。已经结束或还没启动的没有。
    pub(crate) fn running_task(&self, item: &str) -> Option<String> {
        let tool = item.strip_prefix(TOOL_PREFIX)?;
        let running = self.tools.contains_key(tool) || self.background.contains_key(tool);
        running.then(|| self.tasks.get(tool).cloned()).flatten()
    }

    fn on_system(&mut self, msg: &Value) -> Vec<Out> {
        let task = |key: &str| msg[key].as_str().filter(|id| !id.is_empty()).map(String::from);
        if msg["subtype"] == "task_started" {
            if let (Some(tool), Some(id)) = (task("tool_use_id"), task("task_id")) {
                self.tasks.insert(tool, id);
            }
            return Vec::new();
        }
        if msg["subtype"] == "task_notification" {
            if let Some(tool) = task("tool_use_id").filter(|id| msg["status"] == "stopped" && self.tools.contains_key(id)) {
                self.stopped.insert(tool);
            }
            return self.on_task_notification(msg);
        }
        let uuid = msg["uuid"].as_str().unwrap_or_default();
        let body = match msg["subtype"].as_str().unwrap_or_default() {
            "compact_boundary" => JournalBody::Status { text: String::new(), label: None, presentation: "compaction".into() },
            // API 临时出错、CLI 自己在重试：显示「正在重试（第 N 次）」和原因。
            "api_retry" => {
                let attempt = msg["attempt"].as_u64().map(|n| n.to_string());
                let reason = msg["error"]
                    .as_str()
                    .map(String::from)
                    .or_else(|| msg["error_status"].as_u64().map(|s| format!("HTTP {s}")))
                    .unwrap_or_default();
                JournalBody::Status { text: reason, label: attempt, presentation: "retry".into() }
            }
            _ => return Vec::new(),
        };
        self.asm.apply(TimelineEvent::Item { id: format!("claude:system:{uuid}"), body: Box::new(body), close: true })
    }

    fn on_result(&mut self, msg: &Value, at: i64) -> Vec<Out> {
        let cancelled = std::mem::take(&mut self.cancelled);
        self.opener = None;
        // 并进这个回合的插话：result 里列出了它们，不会再有回显，算接收了。
        if let Some(listed) = msg["user_message_uuids"].as_array() {
            for uuid in listed.iter().filter_map(Value::as_str) {
                self.unechoed.remove(uuid);
            }
        }
        let failed = msg["is_error"].as_bool() == Some(true) || msg["subtype"].as_str().is_some_and(|s| s.starts_with("error"));
        let state = if cancelled {
            JournalTurnState::Interrupted
        } else if failed {
            JournalTurnState::Failed
        } else {
            JournalTurnState::Completed
        };
        let mut out = Vec::new();
        if failed && !cancelled {
            if let Some(text) = super::claude::result_error(msg) {
                let body = JournalBody::Status { text, label: Some("回合出错".into()), presentation: "error".into() };
                let id = format!("claude:result:{}", msg["uuid"].as_str().unwrap_or_default());
                out.extend(self.asm.apply(TimelineEvent::Item { id, body: Box::new(body), close: true }));
            }
        }
        let open_tools = if cancelled { JournalToolState::Interrupted } else { JournalToolState::Completed };
        self.tools.clear();
        out.extend(self.asm.apply(TimelineEvent::TurnEnd { turn: None, at, state, open_tools, divider: cancelled }));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(j: &mut ClaudeJournal, lines: &[Value]) -> Vec<Out> {
        lines.iter().flat_map(|l| j.on(l, 100)).collect()
    }

    /// 每个条目 id 最后一次写的内容。
    fn last(outs: &[Out]) -> HashMap<String, JournalBody> {
        outs.iter().map(|o| (o.id.clone(), o.body.clone())).collect()
    }

    fn delta(index: u64, kind: &str, key: &str, text: &str) -> Value {
        json!({"type":"stream_event","parent_tool_use_id":null,"event":{"type":"content_block_delta","index":index,"delta":{"type":kind,key:text}}})
    }

    /// 实测形状（evidence/p3/claude-stream-partial.jsonl）：空思考 → 逐段正文 → 定稿 → 工具调用 → 结果 → result。
    #[test]
    fn streams_text_then_tool_then_settles() {
        let mut j = ClaudeJournal::default();
        let mut outs = j.begin_prompt("介绍一下", "u1", 1);
        outs.extend(run(&mut j, &[
            json!({"type":"stream_event","parent_tool_use_id":null,"event":{"type":"message_start","message":{"id":"m1"}}}),
            delta(0, "thinking_delta", "thinking", ""),
            json!({"type":"assistant","parent_tool_use_id":null,"message":{"id":"m1","model":"claude-haiku-5-5","content":[{"type":"thinking","thinking":"","signature":"x"}]}}),
            delta(1, "text_delta", "text", "我是"),
            delta(1, "text_delta", "text", " Claude"),
        ]));
        let growing: Vec<_> = outs.iter().filter(|o| o.id == "claude:m1:1").collect();
        assert_eq!(growing.len(), 2, "正文逐段写出");
        assert!(matches!(&growing[1].body, JournalBody::Message { text, state: Some(JournalItemState::Running), .. } if text == "我是 Claude"));
        assert!(!outs.iter().any(|o| o.id == "claude:m1:0"), "空思考不建行");
        outs.extend(run(&mut j, &[
            json!({"type":"assistant","parent_tool_use_id":null,"message":{"id":"m1","content":[{"type":"text","text":"我是 Claude。"}]}}),
            json!({"type":"assistant","parent_tool_use_id":null,"message":{"id":"m1","content":[{"type":"tool_use","id":"toolu_1","name":"Bash","input":{"command":"echo hi","description":"say hi"}}]}}),
            json!({"type":"user","parent_tool_use_id":null,"message":{"role":"user","content":[{"tool_use_id":"toolu_1","type":"tool_result","content":"hi","is_error":false}]},"tool_use_result":{"stdout":"hi","stderr":"","interrupted":false}}),
            json!({"type":"result","subtype":"success","is_error":false,"result":"ok"}),
        ]));
        let rows = last(&outs);
        assert!(matches!(&rows["claude:m1:1"], JournalBody::Message { text, state: Some(JournalItemState::Completed), .. } if text == "我是 Claude。"));
        match &rows["claude:tool:toolu_1"] {
            JournalBody::ToolCall { name, title, output, state, detail, .. } => {
                assert_eq!(name, "Bash");
                assert_eq!(title, "echo hi");
                assert_eq!(output.as_deref(), Some("hi"));
                assert_eq!(*state, JournalToolState::Completed);
                assert!(matches!(detail, Some(ToolDetail::Command { .. })));
            }
            other => panic!("{other:?}"),
        }
        let turn = outs.iter().rev().find(|o| o.id.starts_with("turn:")).unwrap();
        assert!(matches!(turn.body, JournalBody::Turn { state: JournalTurnState::Completed, .. }));
        assert!(j.asm.is_idle());
    }

    fn replay(uuid: &str) -> Value {
        json!({"type":"user","isReplay":true,"uuid":uuid,"parent_tool_use_id":null,"message":{"role":"user","content":[{"type":"text","text":"x"}]}})
    }

    #[test]
    fn delegation_host_claude_echo_does_not_write_a_user_row_or_hide_interruptions() {
        let mut journal = ClaudeJournal::default();
        let out = journal.begin_delivery("auto", 1);
        assert_eq!(out.len(), 1);
        assert!(matches!(out[0].body, JournalBody::Turn { .. }));
        assert!(journal.on(&replay("auto"), 2).is_empty());
        let user = journal.begin_prompt("x", "manual", 3);
        assert!(matches!(&user[0].body, JournalBody::Message { role: JournalRole::User, text, .. } if text == "x"));
        assert!(journal.on(&replay("manual"), 4).iter().all(|row| row.id == user[0].id));
        assert!(journal.unechoed.is_empty());
        journal.on(&json!({"type":"result","subtype":"success","user_message_uuids":["auto","manual"]}), 5);
        assert!(journal.asm.is_idle());
    }

    /// 插话被并进当前回合（2.1.335 实测之一）：回显时回合还开着，留在当前回合；回合只收一次。
    #[test]
    fn mid_turn_prompt_folded_into_the_open_turn() {
        let mut j = ClaudeJournal::default();
        let first = j.begin_prompt("第一句", "u1", 1);
        assert!(j.on(&replay("u1"), 2).is_empty(), "开回合那句的回显不再处理");
        let second = j.begin_prompt("插一句", "u2", 3);
        assert_eq!(first.iter().filter(|o| o.id.starts_with("turn:")).count(), 1);
        assert_eq!(second.iter().filter(|o| o.id.starts_with("turn:")).count(), 0);
        let echoed = j.on(&replay("u2"), 4);
        assert_eq!(echoed[0].turn_id.as_deref(), Some("prompt:1"));
        let end = j.on(&json!({"type":"result","subtype":"success","is_error":false,"user_message_uuids":["u1","u2"]}), 5);
        assert_eq!(end.iter().filter(|o| o.id == "turn:prompt:1").count(), 1);
        assert!(j.unechoed.is_empty());
    }

    /// 插话等到当前回合结束才被接收（2.1.335 实测之二）：另开回合，这句改挂到新回合下面，回复也在新回合里。
    #[test]
    fn mid_turn_prompt_echoed_after_the_turn_opens_a_new_one() {
        let mut j = ClaudeJournal::default();
        j.begin_prompt("第一句", "u1", 1);
        j.begin_prompt("插一句", "u2", 2);
        j.on(&json!({"type":"result","subtype":"success","is_error":false,"user_message_uuids":["u1"]}), 3);
        let echoed = j.on(&replay("u2"), 4);
        assert!(echoed.iter().any(|o| o.id == "turn:prompt:4"));
        let row = echoed.iter().find(|o| o.id == "claude:user:u2").unwrap();
        assert_eq!(row.turn_id.as_deref(), Some("prompt:4"));
        let reply = j.on(&json!({"type":"assistant","parent_tool_use_id":null,"message":{"id":"m2","content":[{"type":"text","text":"好"}]}}), 5);
        assert_eq!(reply[0].turn_id.as_deref(), Some("prompt:4"));
    }

    /// 停止时还没回显的插话：从时间线撤下（空文字），原文交回宿主退回排队。
    #[test]
    fn dropped_prompts_handed_back_after_stop() {
        let mut j = ClaudeJournal::default();
        j.begin_prompt("第一句", "u1", 1);
        j.begin_prompt("插一句", "u2", 2);
        j.on_cancel();
        j.on(&json!({"type":"result","subtype":"error_during_execution","is_error":true,"user_message_uuids":["u1"]}), 3);
        let (outs, texts) = j.take_dropped(&["u2".to_string()]);
        assert_eq!(texts, vec!["插一句".to_string()]);
        assert!(matches!(&outs[0].body, JournalBody::Message { text, .. } if text.is_empty()));
    }

    /// 没有回合开着时到达的内容（回显丢了）：补开一个回合。
    #[test]
    fn content_without_a_turn_opens_one() {
        let mut j = ClaudeJournal::default();
        let outs = j.on(&json!({"type":"assistant","parent_tool_use_id":null,"message":{"id":"m9","content":[{"type":"text","text":"自己续跑"}]}}), 7);
        assert!(outs.iter().any(|o| o.id == "turn:claude:7"));
        assert_eq!(outs.last().unwrap().turn_id.as_deref(), Some("claude:7"));
    }

    /// 停止：还在跑的工具收成已中断，补中断分隔行，回合记中断。
    #[test]
    fn cancel_interrupts_running_tools() {
        let mut j = ClaudeJournal::default();
        j.begin_prompt("跑个命令", "u1", 1);
        j.on(&json!({"type":"assistant","parent_tool_use_id":null,"message":{"id":"m1","content":[{"type":"tool_use","id":"toolu_9","name":"Bash","input":{"command":"sleep 100"}}]}}), 2);
        j.on_cancel();
        let mut outs = j.on(&json!({"type":"user","parent_tool_use_id":null,"message":{"role":"user","content":[{"tool_use_id":"toolu_9","type":"tool_result","content":"The user doesn't want to proceed with this tool use.","is_error":true}]}}), 3);
        outs.extend(j.on(&json!({"type":"result","subtype":"error_during_execution","is_error":true}), 3));
        let rows = last(&outs);
        assert!(matches!(rows["claude:tool:toolu_9"], JournalBody::ToolCall { state: JournalToolState::Interrupted, .. }));
        assert!(rows.contains_key("interrupted:prompt:1"));
        assert!(matches!(rows["turn:prompt:1"], JournalBody::Turn { state: JournalTurnState::Interrupted, .. }));
        assert!(!rows.keys().any(|k| k.starts_with("claude:result:")), "用户点的停止不记失败行");
    }

    /// 编辑的结果带 structuredPatch：卡片详情换成带行号的补丁，增删行数照实。
    #[test]
    fn edit_result_carries_the_structured_patch() {
        let mut j = ClaudeJournal::default();
        j.begin_prompt("改文件", "u1", 1);
        j.on(&json!({"type":"assistant","parent_tool_use_id":null,"message":{"id":"m1","content":[{"type":"tool_use","id":"toolu_e","name":"Edit","input":{"file_path":"C:/w/a.txt","old_string":"a","new_string":"b"}}]}}), 2);
        let outs = j.on(&json!({"type":"user","parent_tool_use_id":null,"message":{"role":"user","content":[{"tool_use_id":"toolu_e","type":"tool_result","content":"ok"}]},
            "tool_use_result":{"filePath":"C:/w/a.txt","structuredPatch":[{"oldStart":3,"oldLines":1,"newStart":3,"newLines":1,"lines":["-a","+b"," c"]}]}}), 3);
        match &last(&outs)["claude:tool:toolu_e"] {
            JournalBody::ToolCall { detail: Some(ToolDetail::Patch { files }), .. } => {
                assert_eq!(files[0].path, "C:/w/a.txt");
                assert_eq!((files[0].added, files[0].removed), (1, 1));
                assert_eq!(files[0].hunks[0].old_start, 3);
            }
            other => panic!("{other:?}"),
        }
    }

    /// 子代理内部的消息不进主时间线；进程退出时开着的回合按中断收。
    #[test]
    fn sidechain_ignored_and_exit_settles() {
        let mut j = ClaudeJournal::default();
        j.begin_prompt("派个子代理", "u1", 1);
        let side = j.on(&json!({"type":"assistant","parent_tool_use_id":"toolu_task","message":{"id":"s1","content":[{"type":"text","text":"子代理的话"}]}}), 2);
        assert!(side.is_empty());
        let outs = j.on_closed(3);
        assert!(matches!(last(&outs)["turn:prompt:1"], JournalBody::Turn { state: JournalTurnState::Interrupted, .. }));
        assert!(j.on_closed(4).is_empty());
    }

    /// 重试和压缩记成提示行。
    #[test]
    fn retry_and_compaction_rows() {
        let mut j = ClaudeJournal::default();
        j.begin_prompt("长任务", "u1", 1);
        let outs = run(&mut j, &[
            json!({"type":"system","subtype":"api_retry","uuid":"r1","attempt":2,"error_status":529,"parent_tool_use_id":null}),
            json!({"type":"system","subtype":"compact_boundary","uuid":"c1","parent_tool_use_id":null}),
        ]);
        let rows = last(&outs);
        assert_eq!(rows["claude:system:r1"], JournalBody::Status { text: "HTTP 529".into(), label: Some("2".into()), presentation: "retry".into() });
        assert!(matches!(&rows["claude:system:c1"], JournalBody::Status { presentation, .. } if presentation == "compaction"));
    }

    fn tool_state(outs: &[Out], id: &str) -> Option<JournalToolState> {
        outs.iter().rev().find(|o| o.id == id).and_then(|o| match &o.body {
            JournalBody::ToolCall { state, .. } => Some(*state),
            _ => None,
        })
    }

    /// 后台子代理：启动回执不算完成，回合结束也不收，等 task_notification 才定结局（2026-12-04 实拍
    /// 「已完成 0 秒」）。重复的通知不再写。
    #[test]
    fn background_agent_stays_running_until_notified() {
        let mut j = ClaudeJournal::default();
        j.begin_prompt("后台调研", "u1", 1);
        let mut outs = run(&mut j, &[
            json!({"type":"assistant","parent_tool_use_id":null,"message":{"id":"m1","content":[{"type":"tool_use","id":"toolu_bg","name":"Agent","input":{"description":"调研","prompt":"去查","run_in_background":true}}]}}),
            json!({"type":"user","parent_tool_use_id":null,"message":{"role":"user","content":[{"tool_use_id":"toolu_bg","type":"tool_result","content":[{"type":"text","text":"Async agent launched successfully.
agentId: a1"}]}]},
                "tool_use_result":{"isAsync":true,"status":"async_launched","agentId":"a1","description":"调研"}}),
            json!({"type":"result","subtype":"success","is_error":false}),
        ]);
        assert_eq!(tool_state(&outs, "claude:tool:toolu_bg"), Some(JournalToolState::Running));
        assert!(matches!(last(&outs)["turn:prompt:1"], JournalBody::Turn { state: JournalTurnState::Completed, .. }));
        let row = outs.iter().rev().find(|o| o.id == "claude:tool:toolu_bg").unwrap();
        assert_eq!(row.turn_id.as_deref(), Some("prompt:1"));
        outs = j.on(&json!({"type":"system","subtype":"task_notification","task_id":"a1","tool_use_id":"toolu_bg","status":"completed","summary":"Agent \"调研\" finished"}), 9);
        assert_eq!(tool_state(&outs, "claude:tool:toolu_bg"), Some(JournalToolState::Completed));
        assert_eq!(outs[0].turn_id.as_deref(), Some("prompt:1"));
        assert!(j.on(&json!({"type":"system","subtype":"task_notification","task_id":"a1","tool_use_id":"toolu_bg","status":"completed"}), 10).is_empty());
    }

    /// 单独停下一个任务（通知形状取自 2026-12-24 对真实 CLI 的实测）：能查到它的 task_id，停下后算已中断。
    /// 前台子任务先来通知，再来一条出错回执，不能显示成失败。
    #[test]
    fn a_task_stopped_on_its_own_is_interrupted_not_failed() {
        let call = |id: &str, name: &str| json!({"type":"assistant","parent_tool_use_id":null,"message":{"id":id,"content":[{"type":"tool_use","id":id,"name":name,"input":{"command":"sleep 40","description":"等待","prompt":"等"}}]}});
        let started = |id: &str, task: &str| json!({"type":"system","subtype":"task_started","task_id":task,"tool_use_id":id});
        let ended = |id: &str, task: &str| json!({"type":"system","subtype":"task_notification","task_id":task,"tool_use_id":id,"status":"stopped"});
        let mut j = ClaudeJournal::default();
        j.begin_prompt("等一会儿", "u1", 1);
        run(&mut j, &[call("fg", "Agent")]);
        assert_eq!(j.running_task("claude:tool:fg"), None);
        run(&mut j, &[started("fg", "a1")]);
        assert_eq!(j.running_task("claude:tool:fg").as_deref(), Some("a1"));
        assert_eq!(j.running_task("fg"), None);
        let outs = run(&mut j, &[ended("fg", "a1"), json!({"type":"user","parent_tool_use_id":null,"message":{"role":"user","content":[{"type":"tool_result","content":"[Request interrupted by user for tool use]","is_error":true,"tool_use_id":"fg"}]}})]);
        assert_eq!(tool_state(&outs, "claude:tool:fg"), Some(JournalToolState::Interrupted));
        assert_eq!(j.running_task("claude:tool:fg"), None);

        run(&mut j, &[call("bg", "Bash"), started("bg", "b9"),
            json!({"type":"user","parent_tool_use_id":null,"message":{"role":"user","content":[{"tool_use_id":"bg","type":"tool_result","content":"Command running in background with ID: b9."}]},"tool_use_result":{"backgroundTaskId":"b9"}})]);
        assert_eq!(j.running_task("claude:tool:bg").as_deref(), Some("b9"));
        let outs = run(&mut j, &[ended("bg", "b9")]);
        assert_eq!(tool_state(&outs, "claude:tool:bg"), Some(JournalToolState::Interrupted));
        assert_eq!(j.running_task("claude:tool:bg"), None);
    }

    /// 2026-12-10 用户截图那一条（2.1.340，回执形状取自真实 transcript，id 缩短）：子代理完成后
    /// 被 SendMessage 续上，原卡片要重新算在跑，下一次通知（不论挂在原调用还是 SendMessage 上）再收尾。
    #[test]
    fn resumed_agent_runs_again_until_next_notification() {
        let mut j = ClaudeJournal::default();
        j.begin_prompt("修隔离问题", "u1", 1);
        run(&mut j, &[
            json!({"type":"assistant","parent_tool_use_id":null,"message":{"id":"m1","content":[{"type":"tool_use","id":"toolu_fix","name":"Agent","input":{"description":"修复子进程隔离审查问题","prompt":"修","run_in_background":true}}]}}),
            json!({"type":"user","parent_tool_use_id":null,"message":{"role":"user","content":[{"tool_use_id":"toolu_fix","type":"tool_result","content":[{"type":"text","text":"Async agent launched successfully.\nagentId: aed1"}]}]},
                "tool_use_result":{"isAsync":true,"status":"async_launched","agentId":"aed1","description":"修复子进程隔离审查问题"}}),
            json!({"type":"result","subtype":"success","is_error":false}),
        ]);
        let id = "claude:tool:toolu_fix";
        let done = j.on(&json!({"type":"system","subtype":"task_notification","task_id":"aed1","tool_use_id":"toolu_fix","status":"completed"}), 5);
        assert_eq!(tool_state(&done, id), Some(JournalToolState::Completed));

        j.begin_prompt("继续修剩下两个", "u2", 6);
        let outs = run(&mut j, &[
            json!({"type":"assistant","parent_tool_use_id":null,"message":{"id":"m2","content":[{"type":"tool_use","id":"toolu_send","name":"SendMessage","input":{"to":"aed1","summary":"复核剩 2 个中级问题，继续修","message":"继续修"}}]}}),
            json!({"type":"user","parent_tool_use_id":null,"message":{"role":"user","content":[{"tool_use_id":"toolu_send","type":"tool_result","content":[{"type":"text","text":"{\"success\":true,\"message\":\"Resuming agent aed1\",\"resumedAgentId\":\"aed1\"}"}]}]},
                "tool_use_result":{"success":true,"message":"Resuming agent aed1","resumedAgentId":"aed1","revivedAgentId":"aed1","pin":{"id":"aed1","name":"aed1","ref":"d7cef3"}}}),
            json!({"type":"result","subtype":"success","is_error":false}),
        ]);
        assert_eq!(tool_state(&outs, id), Some(JournalToolState::Running), "续上后原卡片重新在跑");
        assert!(is_background(&outs, id));
        assert_eq!(tool_state(&outs, "claude:tool:toolu_send"), Some(JournalToolState::Completed));
        let row = outs.iter().rev().find(|o| o.id == id).unwrap();
        assert_eq!(row.turn_id.as_deref(), Some("prompt:1"), "卡片留在派它的那个回合");

        // 续上后的通知挂在 SendMessage 上：按 task_id 找回原卡片。
        let again = j.on(&json!({"type":"system","subtype":"task_notification","task_id":"aed1","tool_use_id":"toolu_send","status":"completed"}), 9);
        assert_eq!(tool_state(&again, id), Some(JournalToolState::Completed));
        assert!(!is_background(&again, id));
        assert!(j.on(&json!({"type":"system","subtype":"task_notification","task_id":"aed1","tool_use_id":"toolu_fix","status":"completed"}), 10).is_empty(), "重复通知不再写");
    }

    /// 子代理还在跑时发的消息只是排队，回执没有 resumedAgentId，不碰原卡片。
    #[test]
    fn queued_message_to_running_agent_changes_nothing() {
        let mut j = ClaudeJournal::default();
        j.begin_prompt("x", "u1", 1);
        let outs = run(&mut j, &[
            json!({"type":"assistant","parent_tool_use_id":null,"message":{"id":"m1","content":[{"type":"tool_use","id":"toolu_send","name":"SendMessage","input":{"to":"a9","message":"补充一句"}}]}}),
            json!({"type":"user","parent_tool_use_id":null,"message":{"role":"user","content":[{"tool_use_id":"toolu_send","type":"tool_result","content":"Message queued for delivery to a9"}]},
                "tool_use_result":{"success":true,"message":"Message queued for delivery to a9"}}),
        ]);
        assert!(outs.iter().all(|o| o.id != "claude:tool:toolu_a9"));
        assert_eq!(tool_state(&outs, "claude:tool:toolu_send"), Some(JournalToolState::Completed));
    }

    /// 后台命令同理；进程退出时还在后台的收成已中断。
    #[test]
    fn background_command_interrupted_when_process_exits() {
        let mut j = ClaudeJournal::default();
        j.begin_prompt("编译", "u1", 1);
        run(&mut j, &[
            json!({"type":"assistant","parent_tool_use_id":null,"message":{"id":"m1","content":[{"type":"tool_use","id":"toolu_b","name":"Bash","input":{"command":"cargo build","run_in_background":true}}]}}),
            json!({"type":"user","parent_tool_use_id":null,"message":{"role":"user","content":[{"tool_use_id":"toolu_b","type":"tool_result","content":"Command running in background with ID: b1"}]},
                "tool_use_result":{"stdout":"","stderr":"","interrupted":false,"backgroundTaskId":"b1"}}),
            json!({"type":"result","subtype":"success","is_error":false}),
        ]);
        let outs = j.on_closed(5);
        assert_eq!(tool_state(&outs, "claude:tool:toolu_b"), Some(JournalToolState::Interrupted));
        assert!(!is_background(&outs, "claude:tool:toolu_b"), "收成已中断后不再是在跑的后台任务");
    }

    fn is_background(outs: &[Out], id: &str) -> bool {
        outs.iter().rev().find(|o| o.id == id).is_some_and(|o| matches!(&o.body, JournalBody::ToolCall { background: true, .. }))
    }

    /// 2026-12-05 手机实拍那一条（2.1.337，transcript d7c55001 第 6238/6240 行裁掉无关字段；stream-json 的
    /// tool_use_result 就是 transcript 的 toolUseResult）：后台命令的启动回执到了、回合结束后，条目仍是
    /// running 且标着 background——界面靠它画「在跑」、停靠栏出后台命令；3 分钟后 task_notification
    /// 回来才定稿成已完成并撤掉标记。此前条目只是 running 没有标记，界面当成「回合停了还没结果」画已中断。
    #[test]
    fn background_command_marked_until_notified() {
        let mut j = ClaudeJournal::default();
        j.begin_prompt("装好了", "u1", 1);
        let outs = run(&mut j, &[
            json!({"type":"assistant","parent_tool_use_id":null,"message":{"id":"msg_011Chi1WRskBKEdy1xtS6qHu","role":"assistant","content":[{"type":"tool_use","id":"toolu_01KyecK9pugXuf7KM1hEigaQ","name":"Bash","input":{"command":"for i in $(seq 1 18); do sleep 10; done; echo done","description":"起一个约 3 分钟的后台命令用于验证终端状态行","timeout":300000,"run_in_background":true}}]}}),
            json!({"type":"user","parent_tool_use_id":null,"message":{"role":"user","content":[{"tool_use_id":"toolu_01KyecK9pugXuf7KM1hEigaQ","type":"tool_result","content":"Command running in background with ID: bkprcziwu. Output is being written to: C:/tasks/bkprcziwu.output. You will be notified when it completes. To check interim output, use Read on that file path.","is_error":false}]},
                "tool_use_result":{"stdout":"","stderr":"","interrupted":false,"isImage":false,"noOutputExpected":false,"backgroundTaskId":"bkprcziwu","backgroundOutputPath":"C:/tasks/bkprcziwu.output"}}),
            json!({"type":"result","subtype":"success","is_error":false}),
        ]);
        let id = "claude:tool:toolu_01KyecK9pugXuf7KM1hEigaQ";
        assert_eq!(tool_state(&outs, id), Some(JournalToolState::Running));
        assert!(is_background(&outs, id));
        let done = j.on(&json!({"type":"system","subtype":"task_notification","task_id":"bkprcziwu","tool_use_id":"toolu_01KyecK9pugXuf7KM1hEigaQ","status":"completed",
            "summary":"Background command \"起一个约 3 分钟的后台命令用于验证终端状态行\" completed (exit code 0)"}), 9);
        assert_eq!(tool_state(&done, id), Some(JournalToolState::Completed));
        assert!(!is_background(&done, id));
    }
}

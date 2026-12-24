//! Codex app-server 的通知 → 对话日志条目。条目种类与字段读法取自 Orca 的
//! codex-structured-item-translation.ts、codex-structured-item-stream-events.ts、
//! codex-collab-agent-tool-call.ts（MIT）。
//!
//! 纯换算，不碰进程和库：宿主把每条通知交给 [`CodexJournal::on`]，这里翻成中间事件交给公共组装器
//! （`timeline.rs`，和 ACP 共用），拿回要写的条目。正文、思考的流式增量由组装器累加成全文。工具的类别和结构化详情（命令、补丁、发图）与终端会话
//! 的解析用同一套结构，界面的改动卡、方案卡、发图卡照常认得。

use std::collections::HashMap;

use meowo_protocol::ipc::{DiffHunk, PatchFile, ToolDetail, ToolKind};
use meowo_protocol::journal::{
    JournalBody, JournalItemState, JournalRole, JournalToolState, JournalTurnState, SubagentLocator,
};
use serde_json::Value;

pub(crate) use super::timeline::Out;
use super::timeline::{compaction_status, Assembler, TextItem, TimelineEvent};

#[path = "codex_journal/background.rs"]
mod background;

/// Codex app-server 通知的翻译层：只把通知翻成中间事件，条目怎么写由公共组装器决定（和 ACP 共用）。
pub(crate) struct CodexJournal {
    asm: Assembler,
    // 读线程可能在 turn/start 的 RPC 返回前就收到条目。按下一真实回合及其首条输入 id 过滤回显。
    expecting_delivery: bool,
    delivery: Option<(String, Option<String>)>,
    /// 命令输出、补丁进度、计划的增量：条目 id → (条目类型, 已收到的全文)。正文、思考由组装器累加。
    streams: HashMap<String, (String, String)>,
    /// 进行中的条目最近一次 started 的原样：增量到达时补标题。
    started: HashMap<String, Value>,
    /// 从原回合移交的命令，含回合结束后正核对进程的条目。键含原回合 id。
    commands: HashMap<String, background::Command>,
    /// 清单漏掉了刚退出的命令时，允许原回合的完成通知补正一次。只留标识，不留输出。
    awaiting_exit: HashMap<String, Option<String>>,
    /// 子代理活动：子线程 id → 它那一行的条目 id。started、completed 两条的条目 id 不同，按子线程认作一行；
    /// 子代理在后面的回合才结束时也回到原来那一行。
    subagents: HashMap<String, Spawn>,
}

struct Spawn {
    key: String,
    turn: Option<String>,
    call: Option<String>,
    label: String,
    phase: SpawnPhase,
}

#[derive(PartialEq, Eq)]
enum SpawnPhase { InTurn, Detached, Closed }

impl Spawn {
    fn row(&self, thread: &str, state: JournalToolState) -> Out {
        let body = JournalBody::ToolCall {
            name: "spawn_agent".into(),
            tool_kind: ToolKind::Agent,
            detail: None,
            title: self.label.clone(),
            input: None,
            output: None,
            state,
            exit_code: None,
            background: self.phase == SpawnPhase::Detached && state == JournalToolState::Running,
            subagent: Some(SubagentLocator { call_id: self.call.clone(), threads: vec![thread.to_owned()] }),
        };
        Out { id: self.key.clone(), turn_id: self.turn.clone(), body, now: false }
    }
}

impl Default for CodexJournal {
    fn default() -> Self {
        Self {
            asm: Assembler::new("codex"),
            expecting_delivery: false,
            delivery: None,
            streams: HashMap::new(),
            started: HashMap::new(),
            commands: HashMap::new(),
            awaiting_exit: HashMap::new(),
            subagents: HashMap::new(),
        }
    }
}

/// 增量通知 → 条目类型（取自 Orca 的 `CODEX_ITEM_STREAM_TYPES`，MIT）。
fn stream_type(method: &str) -> Option<&'static str> {
    Some(match method {
        "item/agentMessage/delta" => "agentMessage",
        "item/plan/delta" => "plan",
        "item/commandExecution/outputDelta" => "commandExecution",
        "item/fileChange/outputDelta" => "fileChange",
        "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => "reasoning",
        _ => return None,
    })
}

fn s<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v[key].as_str().filter(|t| !t.is_empty())
}

/// 字符串，或字符串/`{text}` 的数组（换行拼起来）。取自 Orca 的 `readTextContent`（MIT）。
fn text_content(v: &Value, key: &str) -> Option<String> {
    if let Some(t) = s(v, key) {
        return Some(t.to_string());
    }
    let parts: Vec<&str> = v[key]
        .as_array()?
        .iter()
        .filter_map(|p| p.as_str().or_else(|| p["text"].as_str()))
        .filter(|t| !t.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n"))
}

fn command_exit(item: &Value) -> Option<i64> {
    item["exitCode"].as_i64().or_else(|| item["exit_code"].as_i64())
}

fn command_output(item: &Value) -> Option<&str> {
    s(item, "aggregatedOutput").or_else(|| s(item, "aggregated_output"))
}

/// 结算帧可能省略状态或沿用启动帧的 inProgress，仍须核对退出码。中断优先于退出码。
fn done_state(item: &Value, done: bool) -> JournalToolState {
    if !done {
        return JournalToolState::Running;
    }
    match item["status"].as_str() {
        None | Some("inProgress" | "completed") => match command_exit(item) {
            Some(code) if code != 0 => JournalToolState::Failed,
            _ => JournalToolState::Completed,
        },
        Some("interrupted") => JournalToolState::Interrupted,
        Some(_) => JournalToolState::Failed,
    }
}

fn command_line(item: &Value) -> String {
    match &item["command"] {
        Value::String(c) => c.clone(),
        Value::Array(parts) => parts.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "),
        _ => String::new(),
    }
}

/// 一个文件补丁里最多保留的行数，超过的标 truncated（行数统计仍是全量）。
const PATCH_MAX_LINES: usize = 2000;

/// app-server 的一个文件改动 → 改动卡用的 [`PatchFile`]。新增、删除给的是整份内容；
/// 修改给的是统一 diff（`@@ -a,b +c,d @@` 分段）。
pub(crate) fn patch_file(path: &str, kind: &str, move_to: Option<&str>, diff: &str) -> PatchFile {
    let mut file = PatchFile {
        path: path.to_string(),
        op: kind.to_string(),
        move_to: move_to.map(str::to_string),
        hunks: Vec::new(),
        added: 0,
        removed: 0,
        truncated: false,
    };
    let mut kept = 0usize;
    let mut keep = |file: &mut PatchFile, line: String| {
        if kept < PATCH_MAX_LINES {
            if let Some(hunk) = file.hunks.last_mut() {
                hunk.lines.push(line);
            }
            kept += 1;
        } else {
            file.truncated = true;
        }
    };
    match kind {
        "add" | "delete" => {
            let add = kind == "add";
            file.hunks.push(DiffHunk { old_start: u32::from(!add), new_start: u32::from(add), lines: Vec::new() });
            for line in diff.lines() {
                if add { file.added += 1 } else { file.removed += 1 }
                keep(&mut file, format!("{}{line}", if add { '+' } else { '-' }));
            }
        }
        _ => {
            for line in diff.lines() {
                if let Some(rest) = line.strip_prefix("@@") {
                    // @@ -a,b +c,d @@
                    let num = |sign: char| {
                        rest.split_whitespace()
                            .find_map(|part| part.strip_prefix(sign))
                            .and_then(|r| r.split(',').next()?.parse::<u32>().ok())
                            .unwrap_or(0)
                    };
                    file.hunks.push(DiffHunk { old_start: num('-'), new_start: num('+'), lines: Vec::new() });
                    continue;
                }
                if line.starts_with("+++") || line.starts_with("---") || line.starts_with("diff --git") || line.starts_with("index ") {
                    continue;
                }
                if file.hunks.is_empty() {
                    file.hunks.push(DiffHunk { old_start: 0, new_start: 0, lines: Vec::new() });
                }
                if line.starts_with('+') {
                    file.added += 1;
                } else if line.starts_with('-') {
                    file.removed += 1;
                }
                keep(&mut file, line.to_string());
            }
        }
    }
    file
}

fn file_changes(item: &Value) -> Vec<PatchFile> {
    item["changes"]
        .as_array()
        .map(|changes| {
            changes
                .iter()
                .filter_map(|c| {
                    let path = s(c, "path")?;
                    let kind = c["kind"]["type"].as_str().or_else(|| c["kind"].as_str()).unwrap_or("update");
                    let move_to = c["kind"]["move_path"].as_str().or_else(|| c["kind"]["movePath"].as_str());
                    Some(patch_file(path, kind, move_to, c["diff"].as_str().unwrap_or("")))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn clip(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// 子代理协作调用的工具名（`spawnAgent` → `spawn_agent`），与终端会话的 rollout 里一致。
fn snake(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_ascii_uppercase() {
            out.push('_');
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

/// 一个 app-server 条目（started / completed / 历史）→ 日志内容。读不懂的类型返回 None（不显示）。
/// `stream` 是流式累加的全文，有就用它替代条目里的文本。
pub(crate) fn item_body(item: &Value, stream: Option<&str>, done: bool) -> Option<JournalBody> {
    let ty = item["type"].as_str()?;
    let state = Some(if done { JournalItemState::Completed } else { JournalItemState::Running });
    let tool = |name: String, tool_kind: ToolKind, title: String, detail: Option<ToolDetail>, input: Option<String>, output: Option<String>, state: JournalToolState, exit_code: Option<i64>| {
        JournalBody::ToolCall { name, tool_kind, detail, title, input, output, state, exit_code, background: false, subagent: None }
    };
    match ty {
        "userMessage" => {
            let mut text = s(item, "text").map(str::to_string).or_else(|| text_content(item, "content")).unwrap_or_default();
            for part in item["content"].as_array().into_iter().flatten() {
                if part["type"] != "localImage" {
                    continue;
                }
                if let Some(path) = s(part, "path").filter(|path| !path.trim().is_empty()) {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(&format!("[Image: source: {path}]"));
                }
            }
            let text = meowo_protocol::earlier::strip(&text).to_string();
            if text.is_empty() {
                return None;
            }
            Some(JournalBody::Message { role: JournalRole::User, text, state: None })
        }
        "agentMessage" => {
            let text = stream
                .map(str::to_string)
                .or_else(|| s(item, "text").map(str::to_string))
                .or_else(|| text_content(item, "content"))
                .unwrap_or_default();
            // 收尾时文本为空也要写：之前写过的进行中条目靠这一条才变成已结束（界面不显示空文本）。
            Some(JournalBody::Message { role: JournalRole::Assistant, text, state })
        }
        "reasoning" => {
            let text = stream
                .map(str::to_string)
                .or_else(|| text_content(item, "text"))
                .or_else(|| text_content(item, "summary"))
                .or_else(|| text_content(item, "content"))
                .unwrap_or_default();
            Some(JournalBody::Message { role: JournalRole::Reasoning, text, state })
        }
        "commandExecution" => {
            let output = stream
                .map(str::to_string)
                .or_else(|| command_output(item).map(str::to_string));
            let command = super::codex::unwrap_shell(&command_line(item));
            let detail = (!command.is_empty()).then(|| ToolDetail::Command { command: command.clone(), description: None });
            Some(tool(
                "shell".into(),
                ToolKind::Run,
                clip(&command, 800),
                detail,
                s(item, "cwd").map(str::to_string),
                output,
                done_state(item, done),
                command_exit(item),
            ))
        }
        "fileChange" => Some(JournalBody::Diff { files: file_changes(item), state: done_state(item, done) }),
        "mcpToolCall" => {
            let tool_name = s(item, "tool").unwrap_or("mcp");
            // Meowo 自己的工具用全名（界面认 `mcp__meowo__offer_choices` 等），别家同样拼成 `mcp__服务器__工具`。
            let name = match s(item, "server") {
                Some(server) => format!("mcp__{server}__{tool_name}"),
                None => tool_name.to_string(),
            };
            let failure = s(&item["error"], "message").map(str::to_string);
            let output = failure.clone().or_else(|| text_content(&item["result"], "content"));
            let args = &item["arguments"];
            let (tool_kind, title, detail) = if name == "mcp__meowo__send_image" {
                meowo_agent::images::send_image_call(args)
            } else {
                // 标题是参数（紧凑 JSON，和终端会话的 Claude 工具摘要同一上限）：工具名卡片上另有，
                // 再写一遍全名等于没说这次在做什么；前端从 JSON 里挑说明性的值显示（toolSummary）。
                let title = if args.is_null() { String::new() } else { clip(&args.to_string(), 800) };
                (ToolKind::Other, title, None)
            };
            let input = (!args.is_null()).then(|| args.to_string());
            let run = if failure.is_some() { JournalToolState::Failed } else { done_state(item, done) };
            Some(tool(name, tool_kind, title, detail, input, output, run, None))
        }
        "webSearch" => {
            let query = s(item, "query").or_else(|| s(&item["action"], "query")).map(str::to_string);
            let url = s(&item["action"], "url").map(str::to_string);
            let title = url.clone().or_else(|| query.clone()).unwrap_or_default();
            let detail = (url.is_some() || query.is_some()).then_some(ToolDetail::Web { url, query, more: 0 });
            let run = if done || !item["action"].is_null() { JournalToolState::Completed } else { JournalToolState::Running };
            Some(tool("web_search".into(), ToolKind::Web, title, detail, None, None, run, None))
        }
        "collabAgentToolCall" => {
            let call = s(item, "tool").unwrap_or("agent");
            let name = snake(call);
            let tool_kind = if call == "spawnAgent" { ToolKind::Agent } else { ToolKind::Other };
            let title = s(item, "prompt").map(helper_label).unwrap_or_default();
            let states: Vec<String> = item["agentsStates"]
                .as_object()
                .map(|m| m.values().filter_map(|v| s(v, "message").map(str::to_string)).collect())
                .unwrap_or_default();
            let output = (!states.is_empty()).then(|| states.join("\n"));
            // 子线程 id 记进子任务定位：展开子任务块时按它找子线程的 rollout（对话会话没有 SubAgentActivity 可认）。
            let threads = receiver_threads(item);
            let mut body = tool(name, tool_kind, title, None, None, output, done_state(item, done), None);
            if let JournalBody::ToolCall { subagent, .. } = &mut body {
                *subagent = (!threads.is_empty()).then_some(SubagentLocator { call_id: None, threads });
            }
            Some(body)
        }
        "plan" => {
            let text = stream.map(str::to_string).or_else(|| text_content(item, "text"))?;
            Some(JournalBody::Status { text, label: None, presentation: "plan".into() })
        }
        "contextCompaction" => Some(compaction_status(done)),
        _ => None,
    }
}

/// 回合失败 → 时间线的错误行。标签与终端会话的 rollout 解析同一分类：未登录是「需要重新登录」，其余「回合出错」。
fn error_row(error: &Value) -> JournalBody {
    let (kind, _, _) = super::codex::turn_failure(error);
    let text = s(error, "message").unwrap_or("Codex 没给出原因").to_string();
    let label = if kind == super::failure::Kind::Auth { "需要重新登录" } else { "回合出错" };
    JournalBody::Status { text, label: Some(label.into()), presentation: "error".into() }
}

impl CodexJournal {
    pub(crate) fn expect_delivery(&mut self, expected: bool) {
        self.expecting_delivery = expected;
    }

    fn key(&self, item_id: &str) -> String {
        match self.asm.turn() {
            Some(turn) => format!("codex:{turn}:{item_id}"),
            None => format!("codex:{item_id}"),
        }
    }

    fn item(&mut self, id: String, body: JournalBody, close: bool) -> Vec<Out> {
        self.asm.apply(TimelineEvent::Item { id, body: Box::new(body), close })
    }

    /// 进程停了（用户停止、退出）：还开着的条目和回合都按中断收尾（不补中断分隔行：没有收到 turn/completed）。
    pub(crate) fn on_stopped(&mut self, at: i64) -> Vec<Out> {
        self.streams.clear();
        self.started.clear();
        let mut out = self.interrupt_commands();
        for (thread, spawn) in &mut self.subagents {
            if spawn.phase == SpawnPhase::Detached {
                spawn.phase = SpawnPhase::Closed;
                out.push(spawn.row(thread, JournalToolState::Interrupted));
            }
        }
        if self.asm.is_idle() {
            return out;
        }
        out.extend(self.asm.apply(TimelineEvent::TurnEnd {
            turn: None,
            at,
            state: JournalTurnState::Interrupted,
            open_tools: JournalToolState::Interrupted,
            divider: false,
        }));
        out
    }

    /// 一条通知 → 要写的条目。`at` 是收到通知的本机时间（毫秒）。
    pub(crate) fn on(&mut self, method: &str, params: &Value, at: i64) -> Vec<Out> {
        if let Some(out) = self.command_event(method, params) {
            return out;
        }
        match method {
            "turn/started" => {
                let Some(turn) = s(&params["turn"], "id") else { return Vec::new() };
                if std::mem::take(&mut self.expecting_delivery) {
                    self.delivery = Some((turn.to_owned(), None));
                }
                self.streams.clear();
                self.started.clear();
                self.asm.apply(TimelineEvent::TurnOpen { turn: turn.to_string(), at })
            }
            "turn/completed" => {
                let turn = s(&params["turn"], "id").map(str::to_string).or_else(|| self.asm.turn().map(str::to_string));
                let Some(turn) = turn else { return Vec::new() };
                self.delivery.take_if(|(owner, _)| *owner == turn);
                let status = params["turn"]["status"].as_str();
                let (state, open_tools) = match status {
                    Some("failed") => (JournalTurnState::Failed, JournalToolState::Interrupted),
                    Some("interrupted") => (JournalTurnState::Interrupted, JournalToolState::Interrupted),
                    _ => (JournalTurnState::Completed, JournalToolState::Completed),
                };
                let mut out = Vec::new();
                if status == Some("failed") {
                    out.extend(self.item(format!("error:{turn}"), error_row(&params["turn"]["error"]), false));
                }
                if s(&params["turn"], "id").is_some() {
                    self.keep_open_commands(&turn);
                }
                // 父回合结束不代表子线程交回结果。只有明确派出且仍未结束的活动转到后台。
                if state == JournalTurnState::Completed {
                    for (thread, spawn) in &mut self.subagents {
                        if spawn.phase == SpawnPhase::InTurn && spawn.turn.as_deref() == Some(&turn) {
                            self.asm.detach(&spawn.key);
                            spawn.phase = SpawnPhase::Detached;
                            out.push(spawn.row(thread, JournalToolState::Running));
                        }
                    }
                }
                self.streams.clear();
                self.started.clear();
                // 没收到 completed 的条目（被打断）由组装器收尾，不留着转圈。
                let divider = state == JournalTurnState::Interrupted;
                out.extend(self.asm.apply(TimelineEvent::TurnEnd {
                    turn: Some(turn),
                    at,
                    state,
                    open_tools,
                    divider,
                }));
                out
            }
            // 会重试的错误只是过程，不进时间线；不重试的是这一轮的失败（和 turn/completed 的 failed 同一条）。
            "error" if params["willRetry"] != true => {
                let id = match self.asm.turn() {
                    Some(turn) => format!("error:{turn}"),
                    None => format!("error:{at}"),
                };
                self.item(id, error_row(&params["error"]), false)
            }
            // 计划（待办）更新：同一回合一条，每次更新整条重写。
            "turn/plan/updated" => {
                let turn = s(params, "turnId").map(str::to_string).or_else(|| self.asm.turn().map(str::to_string)).unwrap_or_default();
                let steps: Vec<String> = params["plan"]
                    .as_array()
                    .map(|steps| {
                        steps
                            .iter()
                            .filter_map(|p| Some(format!("[{}] {}", s(p, "status").unwrap_or("pending"), s(p, "step")?)))
                            .collect()
                    })
                    .unwrap_or_default();
                let title = s(params, "explanation").map(str::to_string).unwrap_or_default();
                let body = JournalBody::ToolCall {
                    name: "update_plan".into(),
                    tool_kind: ToolKind::Todo,
                    detail: None,
                    title,
                    input: None,
                    output: Some(steps.join("\n")),
                    state: JournalToolState::Completed,
                    exit_code: None,
                    background: false,
                    subagent: None,
                };
                self.item(format!("plan:{turn}"), body, false)
            }
            "item/started" | "item/completed" if params["item"]["type"] == "subAgentActivity" => {
                self.subagent_activity(&params["item"])
            }
            "item/started" | "item/completed" => {
                let item = &params["item"];
                let Some(item_id) = s(item, "id").map(str::to_string) else { return Vec::new() };
                if item["type"] == "userMessage" {
                    let turn = s(params, "turnId").or_else(|| self.asm.turn());
                    if let Some((owner, first)) = &mut self.delivery {
                        if Some(owner.as_str()) == turn && first.get_or_insert_with(|| item_id.clone()) == &item_id {
                            return Vec::new();
                        }
                    }
                }
                let done = method == "item/completed";
                let stream = if done { self.streams.remove(&item_id).map(|(_, t)| t) } else { None };
                let mut merged = None;
                if done {
                    // 派子代理：completed 报的子线程可能比 started 少（等待超时时一个都不报），并上 started 的。
                    if let Some(started) = self.started.remove(&item_id) {
                        let mut threads = receiver_threads(&started);
                        for t in receiver_threads(item) {
                            if !threads.contains(&t) {
                                threads.push(t);
                            }
                        }
                        if !threads.is_empty() && item["type"] == "collabAgentToolCall" {
                            let mut m = item.clone();
                            m["receiverThreadIds"] = serde_json::json!(threads);
                            merged = Some(m);
                        }
                    }
                } else {
                    self.started.insert(item_id.clone(), item.clone());
                }
                let key = self.key(&item_id);
                // 正文、思考：流式文字交给组装器累加；结束时自带全文的以它为准，没带的（思考摘要为空）用累加的。
                if let Some(role) = text_role(item["type"].as_str()) {
                    if !done {
                        return Vec::new();
                    }
                    let own = match item["type"].as_str() {
                        Some("agentMessage") => s(item, "text").map(str::to_string).or_else(|| text_content(item, "content")),
                        _ => ["text", "summary", "content"].iter().find_map(|k| text_content(item, k)),
                    };
                    return self.asm.apply(TimelineEvent::TextClose { id: key, role, text: own });
                }
                // completed 的命令自带输出时以它为准；只给增量的用累加的。
                let own_text = match item["type"].as_str() {
                    Some("commandExecution") => command_output(item).is_some(),
                    _ => true,
                };
                let use_stream = stream.as_deref().filter(|_| !own_text);
                match item_body(merged.as_ref().unwrap_or(item), use_stream, done) {
                    Some(body) => self.item(key, body, done),
                    None => Vec::new(),
                }
            }
            "thread/compacted" => {
                let id = format!("compaction:{at}");
                self.item(id, compaction_status(true), false)
            }
            _ => {
                let Some(ty) = stream_type(method) else { return Vec::new() };
                let Some(item_id) = s(params, "itemId").map(str::to_string) else { return Vec::new() };
                let delta = params["delta"].as_str().unwrap_or("");
                let key = self.key(&item_id);
                if let Some(role) = text_role(Some(ty)) {
                    return self.asm.apply(TimelineEvent::TextDelta { item: TextItem::Named(key), role, text: delta.to_string() });
                }
                // 命令输出、补丁进度、计划：累加后重写整张卡（翻译层的事，组装器只收完整快照）。
                if self.asm.is_settled(&key) {
                    return Vec::new();
                }
                let entry = self.streams.entry(item_id.clone()).or_insert_with(|| (ty.to_string(), String::new()));
                entry.1.push_str(delta);
                let text = entry.1.clone();
                let item = self.started.get(&item_id).cloned().unwrap_or_else(|| serde_json::json!({"type": ty}));
                match item_body(&item, Some(&text), false) {
                    Some(body) => self.item(key, body, false),
                    None => Vec::new(),
                }
            }
        }
    }
}

impl CodexJournal {
    /// 这一行对应的子线程，只认还在跑的。
    pub(crate) fn running_child(&self, item: &str) -> Option<String> {
        let open = |spawn: &Spawn| spawn.key == item && spawn.phase != SpawnPhase::Closed;
        self.subagents.iter().find(|(_, spawn)| open(spawn)).map(|(thread, _)| thread.clone())
    }

    /// 用户单独停下了它。Codex 不一定再发结束通知，这里直接收成已中断。
    pub(crate) fn stop_child(&mut self, thread: &str) -> Vec<Out> {
        self.subagent_activity(&serde_json::json!({"agentThreadId": thread, "kind": "interrupted"}))
    }

    /// 派子代理（Codex 0.173 实测：派出不再发 collabAgentToolCall 的 spawnAgent，改发 subAgentActivity，
    /// kind=started 带子线程 id 和路径，子代理结束再来一条 kind=completed，两条条目 id 不同）→ 一行子代理调用，
    /// 子线程 id 记进子任务定位（展开子任务块时按它读子线程 rollout）。路径就是 root 本身的不算子代理。
    /// 取自 Orca codex-subagent-activity.ts、codex-agent-path.ts（MIT）。
    fn subagent_activity(&mut self, item: &Value) -> Vec<Out> {
        let Some(thread) = s(item, "agentThreadId").map(str::to_string) else { return Vec::new() };
        let segments: Vec<&str> = item["agentPath"]
            .as_str()
            .map(|p| p.split('/').map(str::trim).filter(|x| !x.is_empty()).collect())
            .unwrap_or_default();
        if segments == ["root"] {
            return Vec::new();
        }
        let label = segments.iter().skip(usize::from(segments.first() == Some(&"root"))).copied().collect::<Vec<_>>().join("/");
        // interacted 只代表给子线程发过消息，不能据此创建任务或重新计时。
        let state = match s(item, "kind") {
            Some("started") => JournalToolState::Running,
            Some("completed") => JournalToolState::Completed,
            Some("interrupted") => JournalToolState::Interrupted,
            _ => return Vec::new(),
        };
        let done = state != JournalToolState::Running;
        let initial = self.key(&format!("subagent-{thread}"));
        let entry = self.subagents.entry(thread.clone()).or_insert_with(|| Spawn {
            key: initial, turn: self.asm.turn().map(str::to_string), call: None, label: thread.clone(), phase: SpawnPhase::InTurn,
        });
        if entry.phase == SpawnPhase::Closed || (!done && entry.phase == SpawnPhase::Detached) {
            return Vec::new();
        }
        if !done && entry.call.is_none() {
            entry.call = s(item, "id").map(str::to_string);
        }
        if !label.is_empty() {
            entry.label = label;
        }
        if done {
            entry.phase = SpawnPhase::Closed;
            self.asm.reopen_subagent(&entry.key);
        }
        // 结束通知可能在另一回合到达，保留原委派的归属。
        let original = entry.row(&thread, state);
        let mut out = self.item(original.id, original.body, done);
        for row in &mut out {
            row.turn_id.clone_from(&original.turn_id);
        }
        out
    }
}

/// 子代理的标题：提示词压成一行，超过 80 字截断加省略号（取自 Orca codexCollabHelperLabel，MIT）。
fn helper_label(prompt: &str) -> String {
    let line = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= 80 {
        return line;
    }
    format!("{}…", line.chars().take(79).collect::<String>())
}

/// 旧日志（记子任务定位之前写的）里的派子代理工具卡：那时子线程 id 记在 input 的 `receiverThreadIds`。
pub(crate) fn legacy_subagent_locator(input: Option<&str>) -> Option<SubagentLocator> {
    let value: Value = serde_json::from_str(input?).ok()?;
    let threads = receiver_threads(&value);
    (!threads.is_empty()).then_some(SubagentLocator { call_id: None, threads })
}

/// collabAgentToolCall 的子线程 id（去重保序）。
fn receiver_threads(item: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in item["receiverThreadIds"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if !id.is_empty() && !out.iter().any(|o| o == id) {
            out.push(id.to_string());
        }
    }
    out
}

/// 流式文字类的条目（交给组装器累加）。
fn text_role(ty: Option<&str>) -> Option<JournalRole> {
    match ty {
        Some("agentMessage") => Some(JournalRole::Assistant),
        Some("reasoning") => Some(JournalRole::Reasoning),
        _ => None,
    }
}

#[cfg(test)]
#[path = "codex_journal/background_tests.rs"]
mod background_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn text_of(o: &Out) -> &str {
        match &o.body {
            JournalBody::Message { text, .. } => text,
            JournalBody::ToolCall { output, .. } => output.as_deref().unwrap_or(""),
            _ => "",
        }
    }

    #[test]
    fn delegation_host_codex_suppresses_only_the_delivered_item() {
        let mut j = CodexJournal::default();
        let msg = |turn: &str, id: &str| json!({"turnId":turn,"item":{"type":"userMessage","id":id,"text":"same"}});
        j.expect_delivery(true);
        j.on("turn/started", &json!({"turn":{"id":"auto"}}), 1);
        for method in ["item/started", "item/completed"] {
            assert!(j.on(method, &msg("auto", "one"), 2).is_empty());
        }
        let same_turn = j.on("item/completed", &msg("auto", "two"), 3);
        assert_eq!(text_of(&same_turn[0]), "same");
        j.on("turn/completed", &json!({"turn":{"id":"auto","status":"completed"}}), 4);
        j.expect_delivery(true);
        j.expect_delivery(false);
        j.on("turn/started", &json!({"turn":{"id":"manual"}}), 5);
        let next = j.on("item/completed", &msg("manual", "three"), 6);
        assert_eq!(text_of(&next[0]), "same");
    }

    #[test]
    fn compaction_shows_progress_until_the_same_item_completes() {
        let mut j = CodexJournal::default();
        j.on("turn/started", &json!({"turn": {"id": "t1"}}), 1);
        let params = json!({"item": {"type": "contextCompaction", "id": "c1"}});
        let start = j.on("item/started", &params, 2);
        assert!(matches!(&start[0].body, JournalBody::Status { presentation, .. } if presentation == "compacting"));
        let end = j.on("item/completed", &params, 3);
        assert_eq!(start[0].id, end[0].id);
        assert!(matches!(&end[0].body, JournalBody::Status { presentation, .. } if presentation == "compaction"));
        assert!(j.on("item/started", &params, 4).is_empty());
    }

    #[test]
    fn deltas_accumulate_and_completed_wins() {
        let mut j = CodexJournal::default();
        j.on("turn/started", &json!({"turn": {"id": "t1"}}), 1);
        j.on("item/started", &json!({"item": {"type": "agentMessage", "id": "m1", "text": ""}}), 2);
        let a = j.on("item/agentMessage/delta", &json!({"itemId": "m1", "delta": "你"}), 3);
        let b = j.on("item/agentMessage/delta", &json!({"itemId": "m1", "delta": "好"}), 4);
        assert_eq!(text_of(&a[0]), "你");
        assert_eq!(text_of(&b[0]), "你好");
        assert_eq!(a[0].id, "codex:t1:m1");
        let c = j.on("item/completed", &json!({"item": {"type": "agentMessage", "id": "m1", "text": "你好。"}}), 5);
        assert_eq!(text_of(&c[0]), "你好。");
        assert!(matches!(c[0].body, JournalBody::Message { state: Some(JournalItemState::Completed), .. }));
    }

    #[test]
    fn command_output_streams_then_completes_with_exit_code() {
        let mut j = CodexJournal::default();
        j.on("turn/started", &json!({"turn": {"id": "t1"}}), 1);
        j.on("item/started", &json!({"item": {"type": "commandExecution", "id": "c1", "command": "ls", "status": "inProgress"}}), 2);
        let a = j.on("item/commandExecution/outputDelta", &json!({"itemId": "c1", "delta": "a\n"}), 3);
        assert!(matches!(&a[0].body, JournalBody::ToolCall { title, state: JournalToolState::Running, tool_kind: ToolKind::Run, .. } if title == "ls"));
        let c = j.on("item/completed", &json!({"item": {"type": "commandExecution", "id": "c1", "command": "ls", "status": "completed", "exitCode": 2}}), 4);
        assert!(matches!(&c[0].body, JournalBody::ToolCall { state: JournalToolState::Failed, exit_code: Some(2), output: Some(o), detail: Some(ToolDetail::Command { .. }), .. } if o == "a\n"));
    }

    #[test]
    fn command_parity_final_output_and_exit_without_status() {
        let mut j = CodexJournal::default();
        j.on("turn/started", &json!({"turn":{"id":"t"}}), 1);
        j.on("item/started", &json!({"item":{"type":"commandExecution","id":"x","command":"test"}}), 2);
        j.on("item/commandExecution/outputDelta", &json!({"itemId":"x","delta":"part"}), 3);
        let end = j.on("item/completed", &json!({"item":{"type":"commandExecution","id":"x",
            "command":"test","aggregated_output":"part 2","exit_code":7}}), 4);
        assert!(matches!(&end[0].body, JournalBody::ToolCall {
            state: JournalToolState::Failed, exit_code: Some(7), output: Some(s), ..
        } if s == "part 2"));
        for (status, expected) in [(Value::Null, JournalToolState::Failed), (json!("interrupted"), JournalToolState::Interrupted)] {
            let body = item_body(&json!({"type":"commandExecution","id":"x","status":status,"exitCode":1}), None, true);
            assert!(matches!(body, Some(JournalBody::ToolCall { state, .. }) if state == expected));
        }
    }

    #[test]
    fn file_change_becomes_patch_with_counts() {
        let mut j = CodexJournal::default();
        let c = j.on(
            "item/completed",
            &json!({"item": {"type": "fileChange", "id": "f1", "status": "completed",
                "changes": [
                    {"path": "a.txt", "kind": {"type": "add"}, "diff": "hi\nthere\n"},
                    {"path": "b.rs", "kind": {"type": "update", "move_path": null}, "diff": "--- a/b.rs\n+++ b/b.rs\n@@ -3,2 +3,2 @@\n ctx\n-old\n+new\n"}
                ]}}),
            1,
        );
        let JournalBody::Diff { files, state } = &c[0].body else { panic!("{:?}", c[0].body) };
        assert_eq!(*state, JournalToolState::Completed);
        assert_eq!((files[0].op.as_str(), files[0].added, files[0].removed), ("add", 2, 0));
        assert_eq!(files[0].hunks[0].lines, vec!["+hi", "+there"]);
        assert_eq!((files[1].added, files[1].removed), (1, 1));
        assert_eq!((files[1].hunks[0].old_start, files[1].hunks[0].new_start), (3, 3));
        assert_eq!(files[1].hunks[0].lines, vec![" ctx", "-old", "+new"]);
    }

    #[test]
    fn meowo_mcp_tools_keep_full_name_and_image_detail() {
        let choices = item_body(&json!({"type": "mcpToolCall", "id": "x", "server": "meowo", "tool": "offer_choices", "status": "completed", "arguments": {"a": 1}, "result": {"content": [{"type": "text", "text": "ok"}]}}), None, true);
        assert!(matches!(choices, Some(JournalBody::ToolCall { name, output: Some(o), .. }) if name == "mcp__meowo__offer_choices" && o == "ok"));
        // 别家 MCP 工具：标题是参数摘要，不是全名
        let other = item_body(&json!({"type": "mcpToolCall", "id": "z", "server": "github", "tool": "search_issues", "status": "completed", "arguments": {"query": "bug"}}), None, true);
        assert!(matches!(other, Some(JournalBody::ToolCall { name, title, .. }) if name == "mcp__github__search_issues" && title == r#"{"query":"bug"}"#));
        let image = item_body(&json!({"type": "mcpToolCall", "id": "y", "server": "meowo", "tool": "send_image", "status": "completed", "arguments": {"source": "C:/a.png", "caption": "图"}}), None, true);
        assert!(matches!(image, Some(JournalBody::ToolCall { tool_kind: ToolKind::Image, detail: Some(ToolDetail::Image { .. }), .. })), "{image:?}");
    }

    #[test]
    fn interrupted_turn_closes_open_items_and_marks_divider() {
        let mut j = CodexJournal::default();
        j.on("turn/started", &json!({"turn": {"id": "t1"}}), 1);
        j.on("item/agentMessage/delta", &json!({"itemId": "m1", "delta": "半句"}), 2);
        j.on("item/started", &json!({"item": {"type": "commandExecution", "id": "c1", "command": "sleep 9", "status": "inProgress"}}), 2);
        let out = j.on("turn/completed", &json!({"turn": {"id": "t1", "status": "interrupted"}}), 3);
        assert!(out.iter().any(|o| matches!(&o.body, JournalBody::Message { text, state: Some(JournalItemState::Completed), .. } if text == "半句")));
        assert!(out.iter().any(|o| matches!(&o.body, JournalBody::ToolCall { state: JournalToolState::Interrupted, .. })));
        assert!(out.iter().any(|o| matches!(&o.body, JournalBody::Status { presentation, .. } if presentation == "interrupted")));
        let last = out.last().unwrap();
        assert!(matches!(&last.body, JournalBody::Turn { state: JournalTurnState::Interrupted, started_at: Some(1), completed_at: Some(3), .. }));
        assert!(last.now);
    }

    #[test]
    fn error_and_failed_turn_share_one_row() {
        let mut j = CodexJournal::default();
        j.on("turn/started", &json!({"turn": {"id": "t1"}}), 1);
        assert!(j.on("error", &json!({"willRetry": true, "error": {"message": "重连"}}), 2).is_empty());
        let e = j.on("error", &json!({"willRetry": false, "error": {"message": "额度用完"}}), 3);
        let f = j.on("turn/completed", &json!({"turn": {"id": "t1", "status": "failed", "error": {"message": "额度用完"}}}), 4);
        let row = f.iter().find(|o| matches!(o.body, JournalBody::Status { .. })).unwrap();
        assert_eq!(e[0].id, row.id);
    }

    #[test]
    fn stop_closes_running_items() {
        let mut j = CodexJournal::default();
        j.on("turn/started", &json!({"turn": {"id": "t1"}}), 1);
        j.on("item/started", &json!({"item": {"type": "commandExecution", "id": "c1", "command": "sleep 9", "status": "inProgress"}}), 2);
        let out = j.on_stopped(5);
        assert!(matches!(&out[0].body, JournalBody::ToolCall { state: JournalToolState::Interrupted, .. }));
        assert!(matches!(&out[1].body, JournalBody::Turn { state: JournalTurnState::Interrupted, .. }));
        assert!(j.on_stopped(6).is_empty());
    }

    #[test]
    fn collab_spawn_and_plan_updates() {
        let spawn = item_body(&json!({"type": "collabAgentToolCall", "id": "s", "tool": "spawnAgent", "prompt": "查一下", "status": "completed"}), None, true);
        assert!(matches!(spawn, Some(JournalBody::ToolCall { name, tool_kind: ToolKind::Agent, title, input: None, .. }) if name == "spawn_agent" && title == "查一下"));
        assert_eq!(helper_label("  查一下
  登录页 "), "查一下 登录页");
        assert_eq!(helper_label(&"字".repeat(100)).chars().count(), 80);
        // 子线程 id 记进子任务定位；completed 没报的沿用 started 报过的
        let mut j = CodexJournal::default();
        j.on("turn/started", &json!({"turn": {"id": "t"}}), 1);
        j.on("item/started", &json!({"item": {"type": "collabAgentToolCall", "id": "w", "tool": "spawnAgent", "prompt": "查", "status": "inProgress", "receiverThreadIds": ["th1"]}}), 2);
        let done = j.on("item/completed", &json!({"item": {"type": "collabAgentToolCall", "id": "w", "tool": "spawnAgent", "prompt": "查", "status": "completed", "receiverThreadIds": []}}), 3);
        assert!(matches!(&done[0].body, JournalBody::ToolCall { input: None, subagent: Some(l), .. } if l.threads == ["th1"] && l.call_id.is_none()));
        let mut j = CodexJournal::default();
        let p = j.on("turn/plan/updated", &json!({"turnId": "t1", "explanation": "分三步", "plan": [{"step": "读代码", "status": "completed"}]}), 1);
        assert!(matches!(&p[0].body, JournalBody::ToolCall { tool_kind: ToolKind::Todo, output: Some(o), .. } if o == "[completed] 读代码"));
    }

    #[test]
    fn subagent_activity_keeps_turn_and_spawn_call_when_completion_arrives_later() {
        let mut j = CodexJournal::default();
        j.on("turn/started", &json!({"turn": {"id": "first"}}), 1);
        let start = j.on("item/completed", &json!({"item": {"type": "subAgentActivity", "id": "spawn",
            "kind": "started", "agentThreadId": "a", "agentPath": "/root/check"}}), 2);
        let parent = j.on("turn/completed", &json!({"turn": {"id":"first","status":"completed"}}), 3);
        assert!(parent.iter().any(|row| row.id == start[0].id && matches!(&row.body,
            JournalBody::ToolCall { state: JournalToolState::Running, background: true, .. })));
        j.on("turn/started", &json!({"turn": {"id": "second"}}), 4);
        let end = j.on("item/completed", &json!({"item": {"type":"subAgentActivity","id":"finish",
            "kind":"completed", "agentThreadId":"a"}}), 5);
        assert_eq!(end[0].id, start[0].id);
        assert_eq!(end[0].turn_id.as_deref(), Some("first"));
        assert!(matches!(&end[0].body, JournalBody::ToolCall { state: JournalToolState::Completed, subagent: Some(l), .. }
            if l.call_id.as_deref() == Some("spawn") && l.threads == ["a"]));
        assert!(!j.on_stopped(6).iter().any(|row| row.id == start[0].id));
    }

    #[test]
    fn a_child_can_be_stopped_by_its_row_only_while_running() {
        let mut j = CodexJournal::default();
        j.on("turn/started", &json!({"turn": {"id": "t"}}), 1);
        let start = j.on("item/completed", &json!({"item": {"type":"subAgentActivity",
            "kind":"started", "agentThreadId":"a", "agentPath":"/root/check"}}), 2);
        assert_eq!(j.running_child(&start[0].id).as_deref(), Some("a"));
        assert_eq!(j.running_child("other"), None);
        // 主回合结束后仍在跑，也能停。
        j.on("turn/completed", &json!({"turn":{"id":"t","status":"completed"}}), 3);
        assert_eq!(j.running_child(&start[0].id).as_deref(), Some("a"));
        let stopped = j.stop_child("a");
        assert!(matches!(&stopped[0].body, JournalBody::ToolCall { state: JournalToolState::Interrupted, .. }));
        assert_eq!(stopped[0].id, start[0].id);
        assert_eq!(j.running_child(&start[0].id), None);
        assert!(j.stop_child("a").is_empty());
    }

    #[test]
    fn subagent_activity_left_over_after_parent_turn_stops_with_process() {
        let mut j = CodexJournal::default();
        j.on("turn/started", &json!({"turn": {"id": "t"}}), 1);
        let start = j.on("item/completed", &json!({"item": {"type":"subAgentActivity",
            "kind":"started", "agentThreadId":"a", "agentPath":"/root/check"}}), 2);
        j.on("turn/completed", &json!({"turn":{"id":"t","status":"completed"}}), 3);
        let stopped = j.on_stopped(4);
        assert!(stopped.iter().any(|row| row.id == start[0].id && row.turn_id.as_deref() == Some("t")
            && matches!(row.body, JournalBody::ToolCall { state: JournalToolState::Interrupted, background: false, .. })));
        assert!(j.on_stopped(5).is_empty());
    }

    #[test]
    fn subagent_activity_interrupt_and_interaction_are_not_running() {
        let mut j = CodexJournal::default();
        j.on("turn/started", &json!({"turn": {"id": "t"}}), 1);
        let event = |kind: &str, thread: &str| json!({"item": {
            "type": "subAgentActivity", "id": format!("id-{kind}"), "kind": kind,
            "agentThreadId": thread, "agentPath": "/root/check"
        }});
        let started = j.on("item/completed", &event("started", "t1"), 2);
        let end = j.on("item/completed", &event("interrupted", "t1"), 3);
        assert_eq!(end[0].id, started[0].id);
        assert!(matches!(&end[0].body, JournalBody::ToolCall { state: JournalToolState::Interrupted, .. }));
        assert!(j.on("item/completed", &event("interacted", "t1"), 4).is_empty());
        assert!(j.on("item/completed", &event("interacted", "other"), 5).is_empty());
        assert!(j.on("item/completed", &event("unknown", "other"), 6).is_empty());
        let second = j.on("item/completed", &event("started", "t2"), 7);
        assert_ne!(second[0].id, started[0].id);
        assert!(matches!(&second[0].body, JournalBody::ToolCall { subagent: Some(l), .. }
            if l.call_id.as_deref() == Some("id-started") && l.threads == ["t2"]));
    }

    #[test]
    fn subagent_activity_is_one_spawn_row() {
        let mut j = CodexJournal::default();
        j.on("turn/started", &json!({"turn": {"id": "t"}}), 1);
        let start = j.on("item/completed", &json!({"item": {"type": "subAgentActivity", "id": "call_1", "kind": "started", "agentThreadId": "th1", "agentPath": "/root/count_lines"}}), 2);
        assert!(matches!(&start[0].body, JournalBody::ToolCall { name, tool_kind: ToolKind::Agent, title, state: JournalToolState::Running, subagent: Some(l), .. }
            if name == "spawn_agent" && title == "count_lines" && l.threads == ["th1"]));
        // 旧日志：子线程 id 还在 input 里
        assert_eq!(legacy_subagent_locator(Some(r#"{"receiverThreadIds":["a","b","a"]}"#)).map(|l| l.threads), Some(vec!["a".to_string(), "b".to_string()]));
        assert_eq!(legacy_subagent_locator(Some(r#"{"command":"ls"}"#)), None);
        assert_eq!(legacy_subagent_locator(None), None);
        // completed 的条目 id 不同：落回同一行，标完成
        let end = j.on("item/completed", &json!({"item": {"type": "subAgentActivity", "id": "subagent-completed-x", "kind": "completed", "agentThreadId": "th1"}}), 3);
        assert_eq!(end[0].id, start[0].id);
        assert!(matches!(&end[0].body, JournalBody::ToolCall { state: JournalToolState::Completed, .. }));
        // root 自己的活动不是子代理
        assert!(j.on("item/completed", &json!({"item": {"type": "subAgentActivity", "id": "r", "kind": "started", "agentThreadId": "main", "agentPath": "/root"}}), 4).is_empty());
    }

    #[test]
    fn empty_reasoning_still_closes() {
        let mut j = CodexJournal::default();
        j.on("turn/started", &json!({"turn": {"id": "t1"}}), 1);
        j.on("item/started", &json!({"item": {"type": "reasoning", "id": "r1", "summary": [], "content": []}}), 2);
        let c = j.on("item/completed", &json!({"item": {"type": "reasoning", "id": "r1", "summary": [], "content": []}}), 3);
        assert!(matches!(&c[0].body, JournalBody::Message { state: Some(JournalItemState::Completed), .. }));
    }

    #[test]
    fn shell_wrapper_is_stripped_from_title() {
        let body = item_body(&json!({"type": "commandExecution", "id": "c", "command": r#""C:\Program Files\PowerShell\7\pwsh.exe" -Command 'echo hi'"#, "status": "completed", "exitCode": 0}), None, true);
        assert!(matches!(body, Some(JournalBody::ToolCall { title, .. }) if title == "echo hi"));
    }

    #[test]
    fn user_message_preserves_screenshots() {
        for prefix in ["", "hello"] {
            let item = json!({"type":"userMessage", "content":[{"type":"text","text":prefix},
                {"type":"localImage","path":"C:/my screenshot.png"}, {"type":"localImage","path":"C:/2.png"}]});
            let expected = format!("{prefix}\n[Image: source: C:/my screenshot.png]\n[Image: source: C:/2.png]");
            assert_eq!(item_body(&item, None, true), Some(JournalBody::Message {
                role: JournalRole::User, text: expected.trim().into(), state: None,
            }));
        }
    }

    #[test]
    fn user_message_reads_content_parts() {
        let body = item_body(&json!({"type": "userMessage", "id": "u", "content": [{"type": "text", "text": "hi"}]}), None, true);
        assert_eq!(body, Some(JournalBody::Message { role: JournalRole::User, text: "hi".into(), state: None }));
    }

    #[test]
    fn unknown_items_are_skipped() {
        assert_eq!(item_body(&json!({"type": "somethingNew", "id": "x"}), None, true), None);
    }
}

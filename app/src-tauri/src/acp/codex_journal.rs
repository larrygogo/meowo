//! Codex app-server 的通知 → 对话日志条目。条目种类与字段读法取自 Orca 的
//! codex-structured-item-translation.ts、codex-structured-item-stream-events.ts、
//! codex-collab-agent-tool-call.ts（MIT）。
//!
//! 纯换算，不碰进程和库：宿主把每条通知交给 [`CodexJournal::on`]，拿回要写的条目。
//! 流式增量（`item/agentMessage/delta` 等）在这里按条目累加成全文，写出去的永远是当前全文，
//! 所以界面重复收到同一条也不会多字。工具的类别和结构化详情（命令、补丁、发图）与终端会话
//! 的解析用同一套结构，界面的改动卡、方案卡、发图卡照常认得。

use std::collections::HashMap;

use meowo_protocol::ipc::{DiffHunk, PatchFile, ToolDetail, ToolKind};
use meowo_protocol::journal::{
    JournalBody, JournalItemState, JournalRole, JournalToolState, JournalTurnState,
};
use serde_json::Value;

/// 一条要写的条目。`now` 为 true 的立即写库推送（回合起止），其余合并 60 毫秒。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Out {
    pub id: String,
    pub turn_id: Option<String>,
    pub body: JournalBody,
    pub now: bool,
}

#[derive(Default)]
pub(crate) struct CodexJournal {
    turn: Option<String>,
    /// 当前回合开始的本机时间：收尾时整条重写，开始时间要带上。
    turn_started: Option<i64>,
    /// 流式累加中的条目：条目 id → (条目类型, 已收到的全文)。
    streams: HashMap<String, (String, String)>,
    /// 进行中的条目最近一次 started 的原样：增量到达时补标题，回合被打断时据此收尾。
    started: HashMap<String, Value>,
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

/// `status`：没有或 inProgress 是进行中；interrupted 是中断；不是 completed 是失败；completed 但退出码非零也算失败。
fn run_state(item: &Value) -> JournalToolState {
    match item["status"].as_str() {
        None | Some("inProgress") => JournalToolState::Running,
        Some("completed") => match item["exitCode"].as_i64() {
            Some(code) if code != 0 => JournalToolState::Failed,
            _ => JournalToolState::Completed,
        },
        Some("interrupted") => JournalToolState::Interrupted,
        Some(_) => JournalToolState::Failed,
    }
}

/// completed 通知里的状态；没写状态的按已完成。
fn done_state(item: &Value, done: bool) -> JournalToolState {
    match (done, run_state(item)) {
        (false, _) => JournalToolState::Running,
        (true, JournalToolState::Running) => JournalToolState::Completed,
        (true, state) => state,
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
        JournalBody::ToolCall { name, tool_kind, detail, title, input, output, state, exit_code }
    };
    match ty {
        "userMessage" => {
            let text = s(item, "text").map(str::to_string).or_else(|| text_content(item, "content"))?;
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
                .or_else(|| s(item, "aggregatedOutput").or_else(|| s(item, "aggregated_output")).map(str::to_string));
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
                item["exitCode"].as_i64(),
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
                (ToolKind::Other, name.clone(), None)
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
            let title = s(item, "prompt").map(|p| clip(p, 200)).unwrap_or_default();
            let states: Vec<String> = item["agentsStates"]
                .as_object()
                .map(|m| m.values().filter_map(|v| s(v, "message").map(str::to_string)).collect())
                .unwrap_or_default();
            let output = (!states.is_empty()).then(|| states.join("\n"));
            Some(tool(name, tool_kind, title, None, None, output, done_state(item, done), None))
        }
        "plan" => {
            let text = stream.map(str::to_string).or_else(|| text_content(item, "text"))?;
            Some(JournalBody::Status { text, label: None, presentation: "plan".into() })
        }
        "contextCompaction" => Some(JournalBody::Status { text: String::new(), label: None, presentation: "compaction".into() }),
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
    fn key(&self, item_id: &str) -> String {
        match &self.turn {
            Some(turn) => format!("codex:{turn}:{item_id}"),
            None => format!("codex:{item_id}"),
        }
    }

    fn out(&self, id: String, body: JournalBody, now: bool) -> Out {
        Out { id, turn_id: self.turn.clone(), body, now }
    }

    /// 收尾还没结束的条目（回合结束、进程停止）：消息按已结束，工具按 `tool_end`。
    fn close_open(&mut self, tool_end: JournalToolState) -> Vec<Out> {
        let mut ids: Vec<String> = self.streams.keys().chain(self.started.keys()).cloned().collect();
        ids.sort();
        ids.dedup();
        let mut out = Vec::new();
        for item_id in ids {
            let text = self.streams.get(&item_id).map(|(_, t)| t.clone());
            let ty = self.streams.get(&item_id).map(|(ty, _)| ty.clone());
            let mut item = self
                .started
                .get(&item_id)
                .cloned()
                .unwrap_or_else(|| serde_json::json!({"type": ty.unwrap_or_default()}));
            let status = match tool_end {
                JournalToolState::Interrupted => "interrupted",
                _ => "completed",
            };
            item["status"] = Value::String(status.into());
            if let Some(body) = item_body(&item, text.as_deref(), true) {
                out.push(self.out(self.key(&item_id), body, false));
            }
        }
        self.streams.clear();
        self.started.clear();
        out
    }

    /// 进程停了（用户停止、退出）：还开着的条目和回合都按中断收尾。
    pub(crate) fn on_stopped(&mut self, at: i64) -> Vec<Out> {
        let mut out = self.close_open(JournalToolState::Interrupted);
        if let Some(turn) = self.turn.take() {
            let body = JournalBody::Turn { turn_id: turn.clone(), state: JournalTurnState::Interrupted, started_at: self.turn_started.take(), completed_at: Some(at) };
            out.push(Out { id: format!("turn:{turn}"), turn_id: Some(turn), body, now: true });
        }
        out
    }

    /// 一条通知 → 要写的条目。`at` 是收到通知的本机时间（毫秒）。
    pub(crate) fn on(&mut self, method: &str, params: &Value, at: i64) -> Vec<Out> {
        match method {
            "turn/started" => {
                let Some(turn) = s(&params["turn"], "id") else { return Vec::new() };
                self.turn = Some(turn.to_string());
                self.turn_started = Some(at);
                self.streams.clear();
                self.started.clear();
                let body = JournalBody::Turn { turn_id: turn.to_string(), state: JournalTurnState::Running, started_at: Some(at), completed_at: None };
                vec![self.out(format!("turn:{turn}"), body, true)]
            }
            "turn/completed" => {
                let turn = s(&params["turn"], "id").map(str::to_string).or_else(|| self.turn.clone());
                let Some(turn) = turn else { return Vec::new() };
                let status = params["turn"]["status"].as_str();
                let (state, tool_end) = match status {
                    Some("failed") => (JournalTurnState::Failed, JournalToolState::Interrupted),
                    Some("interrupted") => (JournalTurnState::Interrupted, JournalToolState::Interrupted),
                    _ => (JournalTurnState::Completed, JournalToolState::Completed),
                };
                // 没收到 completed 的条目（被打断）收尾，不留着转圈。
                let mut out = self.close_open(tool_end);
                match status {
                    Some("interrupted") => out.push(self.out(
                        format!("interrupted:{turn}"),
                        JournalBody::Status { text: String::new(), label: None, presentation: "interrupted".into() },
                        false,
                    )),
                    Some("failed") => out.push(self.out(format!("error:{turn}"), error_row(&params["turn"]["error"]), false)),
                    _ => {}
                }
                let body = JournalBody::Turn { turn_id: turn.clone(), state, started_at: self.turn_started.take(), completed_at: Some(at) };
                out.push(Out { id: format!("turn:{turn}"), turn_id: Some(turn), body, now: true });
                self.turn = None;
                out
            }
            // 会重试的错误只是过程，不进时间线；不重试的是这一轮的失败（和 turn/completed 的 failed 同一条）。
            "error" if params["willRetry"] != true => {
                let id = match &self.turn {
                    Some(turn) => format!("error:{turn}"),
                    None => format!("error:{at}"),
                };
                vec![self.out(id, error_row(&params["error"]), false)]
            }
            // 计划（待办）更新：同一回合一条，每次更新整条重写。
            "turn/plan/updated" => {
                let turn = s(params, "turnId").map(str::to_string).or_else(|| self.turn.clone()).unwrap_or_default();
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
                };
                vec![self.out(format!("plan:{turn}"), body, false)]
            }
            "item/started" | "item/completed" => {
                let item = &params["item"];
                let Some(item_id) = s(item, "id") else { return Vec::new() };
                let done = method == "item/completed";
                let stream = if done { self.streams.remove(item_id).map(|(_, t)| t) } else { None };
                if done {
                    self.started.remove(item_id);
                } else {
                    self.started.insert(item_id.to_string(), item.clone());
                }
                // completed 的条目自带全文时以它为准；没带的（命令只给增量、思考摘要为空）用累加的。
                let own_text = match item["type"].as_str() {
                    Some("commandExecution") => s(item, "aggregatedOutput").is_some(),
                    Some("agentMessage") => s(item, "text").is_some() || text_content(item, "content").is_some(),
                    Some("reasoning") => ["text", "summary", "content"].iter().any(|k| text_content(item, k).is_some()),
                    _ => true,
                };
                let use_stream = stream.as_deref().filter(|_| !own_text);
                match item_body(item, use_stream, done) {
                    Some(body) => vec![self.out(self.key(item_id), body, false)],
                    None => Vec::new(),
                }
            }
            "thread/compacted" => {
                let id = format!("compaction:{at}");
                vec![self.out(id, JournalBody::Status { text: String::new(), label: None, presentation: "compaction".into() }, false)]
            }
            _ => {
                let Some(ty) = stream_type(method) else { return Vec::new() };
                let Some(item_id) = s(params, "itemId") else { return Vec::new() };
                let delta = params["delta"].as_str().unwrap_or("");
                let entry = self.streams.entry(item_id.to_string()).or_insert_with(|| (ty.to_string(), String::new()));
                entry.1.push_str(delta);
                let text = entry.1.clone();
                let item = self.started.get(item_id).cloned().unwrap_or_else(|| serde_json::json!({"type": ty}));
                match item_body(&item, Some(&text), false) {
                    Some(body) => vec![self.out(self.key(item_id), body, false)],
                    None => Vec::new(),
                }
            }
        }
    }
}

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
        assert!(matches!(spawn, Some(JournalBody::ToolCall { name, tool_kind: ToolKind::Agent, title, .. }) if name == "spawn_agent" && title == "查一下"));
        let mut j = CodexJournal::default();
        let p = j.on("turn/plan/updated", &json!({"turnId": "t1", "explanation": "分三步", "plan": [{"step": "读代码", "status": "completed"}]}), 1);
        assert!(matches!(&p[0].body, JournalBody::ToolCall { tool_kind: ToolKind::Todo, output: Some(o), .. } if o == "[completed] 读代码"));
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
    fn user_message_reads_content_parts() {
        let body = item_body(&json!({"type": "userMessage", "id": "u", "content": [{"type": "text", "text": "hi"}]}), None, true);
        assert_eq!(body, Some(JournalBody::Message { role: JournalRole::User, text: "hi".into(), state: None }));
    }

    #[test]
    fn unknown_items_are_skipped() {
        assert_eq!(item_body(&json!({"type": "somethingNew", "id": "x"}), None, true), None);
    }
}

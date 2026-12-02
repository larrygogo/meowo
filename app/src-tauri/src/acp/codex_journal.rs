//! Codex app-server 的通知 → 对话日志条目。条目种类与字段读法取自 Orca 的
//! codex-structured-item-translation.ts、codex-structured-item-stream-events.ts（MIT）。
//!
//! 纯换算，不碰进程和库：宿主把每条通知交给 [`CodexJournal::on`]，拿回要写的条目。
//! 流式增量（`item/agentMessage/delta` 等）在这里按条目累加成全文，写出去的永远是当前全文，
//! 所以界面重复收到同一条也不会多字。

use std::collections::HashMap;

use meowo_protocol::journal::{
    JournalBody, JournalFileChange, JournalItemState, JournalRole, JournalToolState,
    JournalTurnState,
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
    /// 进行中的条目最近一次 started 的原样，增量到达时用来补全标题等字段。
    started: HashMap<String, Value>,
}

/// 增量通知 → 条目类型（同 Orca `CODEX_ITEM_STREAM_TYPES`）。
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

/// 字符串，或字符串/`{text}` 的数组（换行拼起来）。同 Orca `readTextContent`。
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

/// `status`：没有或 inProgress 是进行中；不是 completed 是失败；completed 但退出码非零也算失败。
fn run_state(item: &Value) -> JournalToolState {
    match item["status"].as_str() {
        None | Some("inProgress") => JournalToolState::Running,
        Some("completed") => match item["exitCode"].as_i64() {
            Some(code) if code != 0 => JournalToolState::Failed,
            _ => JournalToolState::Completed,
        },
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

fn file_changes(item: &Value) -> Vec<JournalFileChange> {
    item["changes"]
        .as_array()
        .map(|changes| {
            changes
                .iter()
                .filter_map(|c| {
                    let path = s(c, "path")?.to_string();
                    let kind = c["kind"]["type"].as_str().or_else(|| c["kind"].as_str()).unwrap_or("update");
                    Some(JournalFileChange { path, kind: kind.to_string(), patch: c["diff"].as_str().unwrap_or("").to_string() })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// 一个 app-server 条目（started / completed / 历史）→ 日志内容。读不懂的类型返回 None（不显示）。
/// `stream` 是流式累加的全文，有就用它替代条目里的文本。
pub(crate) fn item_body(item: &Value, stream: Option<&str>, done: bool) -> Option<JournalBody> {
    let ty = item["type"].as_str()?;
    let state = |done: bool| Some(if done { JournalItemState::Completed } else { JournalItemState::Running });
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
            Some(JournalBody::Message { role: JournalRole::Assistant, text, state: state(done) })
        }
        "reasoning" => {
            let text = stream
                .map(str::to_string)
                .or_else(|| text_content(item, "text"))
                .or_else(|| text_content(item, "summary"))
                .or_else(|| text_content(item, "content"))
                .unwrap_or_default();
            // 收尾时文本为空也要写：之前写过的进行中条目靠这一条才变成已结束（界面不显示空文本）。
            Some(JournalBody::Message { role: JournalRole::Reasoning, text, state: state(done) })
        }
        "commandExecution" => {
            let output = stream
                .map(str::to_string)
                .or_else(|| s(item, "aggregatedOutput").or_else(|| s(item, "aggregated_output")).map(str::to_string));
            let run = if done { run_state(item) } else { JournalToolState::Running };
            let run = if done && run == JournalToolState::Running { JournalToolState::Completed } else { run };
            Some(JournalBody::ToolCall {
                name: "shell".into(),
                title: super::codex::unwrap_shell(&command_line(item)),
                input: s(item, "cwd").map(str::to_string),
                output,
                state: run,
                exit_code: item["exitCode"].as_i64(),
            })
        }
        "fileChange" => {
            let files = file_changes(item);
            let run = if done { run_state(item) } else { JournalToolState::Running };
            let run = if done && run == JournalToolState::Running { JournalToolState::Completed } else { run };
            Some(JournalBody::Diff { files, state: run })
        }
        "mcpToolCall" => {
            let tool = s(item, "tool");
            let name = match (s(item, "server"), tool) {
                (Some(server), Some(tool)) => format!("{server}/{tool}"),
                (None, Some(tool)) => tool.to_string(),
                _ => "mcp".to_string(),
            };
            let failure = s(&item["error"], "message").map(str::to_string);
            let output = failure.clone().or_else(|| text_content(&item["result"], "content"));
            let args = match &item["arguments"] {
                Value::Null => None,
                v => Some(v.to_string()),
            };
            let run = if failure.is_some() { JournalToolState::Failed } else if done { run_state(item) } else { JournalToolState::Running };
            let run = if done && run == JournalToolState::Running { JournalToolState::Completed } else { run };
            Some(JournalBody::ToolCall { name: name.clone(), title: name, input: args, output, state: run, exit_code: None })
        }
        "webSearch" => {
            let query = s(item, "query").or_else(|| s(&item["action"], "query")).unwrap_or("").to_string();
            let run = if done || !item["action"].is_null() { JournalToolState::Completed } else { JournalToolState::Running };
            Some(JournalBody::ToolCall { name: "web_search".into(), title: query, input: None, output: None, state: run, exit_code: None })
        }
        "plan" => {
            let text = stream.map(str::to_string).or_else(|| text_content(item, "text"))?;
            Some(JournalBody::Status { text, presentation: "plan".into() })
        }
        "contextCompaction" => Some(JournalBody::Status { text: String::new(), presentation: "compaction".into() }),
        _ => None,
    }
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
                let state = match params["turn"]["status"].as_str() {
                    Some("failed") => JournalTurnState::Failed,
                    Some("interrupted") => JournalTurnState::Interrupted,
                    _ => JournalTurnState::Completed,
                };
                // 没收到 completed 的流式条目（被打断）按已结束收尾，不留着转圈。
                let mut out: Vec<Out> = std::mem::take(&mut self.streams)
                    .into_iter()
                    .filter_map(|(item_id, (ty, text))| {
                        let item = self.started.get(&item_id).cloned().unwrap_or_else(|| serde_json::json!({"type": ty}));
                        let body = item_body(&item, Some(&text), true)?;
                        Some(self.out(self.key(&item_id), body, false))
                    })
                    .collect();
                self.started.clear();
                let body = JournalBody::Turn { turn_id: turn.clone(), state, started_at: self.turn_started.take(), completed_at: Some(at) };
                out.push(Out { id: format!("turn:{turn}"), turn_id: Some(turn), body, now: true });
                self.turn = None;
                out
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
                // completed 的条目自带全文时以它为准；只有增量的（命令输出）才用累加的。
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
                vec![self.out(id, JournalBody::Status { text: String::new(), presentation: "compaction".into() }, false)]
            }
            _ => {
                let Some(ty) = stream_type(method) else { return Vec::new() };
                let Some(item_id) = s(params, "itemId") else { return Vec::new() };
                let delta = params["delta"].as_str().unwrap_or("");
                let entry = self.streams.entry(item_id.to_string()).or_insert_with(|| (ty.to_string(), String::new()));
                // 思考摘要换段（summaryPartAdded 不在这里）时 codex 自己会带换行；照收。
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
        assert!(matches!(&a[0].body, JournalBody::ToolCall { title, state: JournalToolState::Running, .. } if title == "ls"));
        let c = j.on("item/completed", &json!({"item": {"type": "commandExecution", "id": "c1", "command": "ls", "status": "completed", "exitCode": 2}}), 4);
        assert!(matches!(&c[0].body, JournalBody::ToolCall { state: JournalToolState::Failed, exit_code: Some(2), output: Some(o), .. } if o == "a\n"));
    }

    #[test]
    fn file_change_becomes_diff() {
        let mut j = CodexJournal::default();
        let c = j.on(
            "item/completed",
            &json!({"item": {"type": "fileChange", "id": "f1", "status": "completed",
                "changes": [{"path": "a.txt", "kind": {"type": "add"}, "diff": "hi\n"}]}}),
            1,
        );
        assert_eq!(
            c[0].body,
            JournalBody::Diff {
                files: vec![JournalFileChange { path: "a.txt".into(), kind: "add".into(), patch: "hi\n".into() }],
                state: JournalToolState::Completed
            }
        );
    }

    #[test]
    fn interrupted_turn_closes_open_streams() {
        let mut j = CodexJournal::default();
        j.on("turn/started", &json!({"turn": {"id": "t1"}}), 1);
        j.on("item/agentMessage/delta", &json!({"itemId": "m1", "delta": "半句"}), 2);
        let out = j.on("turn/completed", &json!({"turn": {"id": "t1", "status": "interrupted"}}), 3);
        assert!(matches!(&out[0].body, JournalBody::Message { text, state: Some(JournalItemState::Completed), .. } if text == "半句"));
        assert!(matches!(&out[1].body, JournalBody::Turn { state: JournalTurnState::Interrupted, completed_at: Some(3), .. }));
        assert!(out[1].now);
    }

    #[test]
    fn user_message_reads_content_parts() {
        let body = item_body(&json!({"type": "userMessage", "id": "u", "content": [{"type": "text", "text": "hi"}]}), None, true);
        assert_eq!(body, Some(JournalBody::Message { role: JournalRole::User, text: "hi".into(), state: None }));
    }

    #[test]
    fn empty_reasoning_still_closes() {
        let mut j = CodexJournal::default();
        j.on("turn/started", &json!({"turn": {"id": "t1"}}), 1);
        j.on("item/started", &json!({"item": {"type": "reasoning", "id": "r1", "summary": [], "content": []}}), 2);
        let c = j.on("item/completed", &json!({"item": {"type": "reasoning", "id": "r1", "summary": [], "content": []}}), 3);
        assert!(matches!(&c[0].body, JournalBody::Message { state: Some(JournalItemState::Completed), .. }));
        let end = j.on("turn/completed", &json!({"turn": {"id": "t1", "status": "completed"}}), 9);
        assert!(matches!(&end[0].body, JournalBody::Turn { started_at: Some(1), completed_at: Some(9), .. }));
    }

    #[test]
    fn shell_wrapper_is_stripped_from_title() {
        let body = item_body(&json!({"type": "commandExecution", "id": "c", "command": r#""C:\Program Files\PowerShell\7\pwsh.exe" -Command 'echo hi'"#, "status": "completed", "exitCode": 0}), None, true);
        assert!(matches!(body, Some(JournalBody::ToolCall { title, .. }) if title == "echo hi"));
    }

    #[test]
    fn unknown_items_are_skipped() {
        assert_eq!(item_body(&json!({"type": "somethingNew", "id": "x"}), None, true), None);
    }
}

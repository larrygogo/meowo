//! Antigravity（agy）的子代理支持：识别 `invoke_subagent`、解析子代理完成/失败系统通知、
//! 定位并读取子代理独立对话库（`~/.gemini/antigravity-cli/conversations/<conversationId>.db`）。
//!
//! 实测依据（2026-12-13 本机 `8e203b46`、`2cfbd082`、`f8386288` 对话库）：
//! - 派出：`step_type::GENERIC (132)`，工具名 `invoke_subagent`，参数含 `Role` / `TypeName` / `Prompt`，
//!   输出为 `Created the following subagent:\n{"conversationId": "<uuid>", ...}`（异步启动，~150ms 即返回 DONE）。
//! - 兼容旧形态：`step_type::INVOKE_SUBAGENT (127)`，导出为 `kind: "subagent"`，含 `conversation`。
//! - 结局（主会话 `step_type::SYSTEM_MESSAGE` → `kind: "system"`）：
//!   1. 子代理通过 `send_message` 交回汇报：`[Message] timestamp=... sender=<uuid> priority=... content=<正文>`；
//!   2. 子代理出错停止：`[Message] timestamp=... sender=system priority=... content=The subagent ... with id "<uuid>" encountered an error ...`；
//!   3. 服务重启叫停全部：`sender=system` 且 `content` 含 `All your subagents and background tasks have been stopped`。
//! - 侧车流：子代理是同构 SQLite 对话库，由 [`super::store::materialize`] 导出为 JSONL；
//!   首条（idx=0）是父代理发来的 `system` 消息（`content=<Prompt>`），解析成 `UserMessage` 后前端
//!   `SubagentBlock::splitPrompt` 自动收进折叠任务说明卡。

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::transcript::{
    SubagentOutcome, SubagentRef, SubagentSpec, SubagentStream, ToolFacts, TranscriptEvent,
};

use super::store;

pub(super) struct AntigravitySubagents;

/// `invoke_subagent` 实参 → 子任务块的展示信息。优先用 `Role`（简短明确），其次 `Prompt` 首行。
pub(super) fn detect_call_ref(args: Option<&Value>, title: Option<&str>) -> SubagentRef {
    let field = |key: &str| {
        args.and_then(|v| v.get(key))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let description = field("Role")
        .map(str::to_string)
        .or_else(|| field("Prompt").map(first_line_clipped))
        .or_else(|| title.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
        .unwrap_or_default();
    let agent_type = field("TypeName").map(str::to_string);
    SubagentRef {
        description,
        agent_type,
        count: 1,
    }
}

/// 长提示词缩成单行标题，避免整篇多行 Prompt 撑爆子任务头。
pub(super) fn first_line_clipped(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let clipped: String = line.chars().take(120).collect();
    if line.chars().count() > 120 {
        format!("{clipped}…")
    } else {
        clipped
    }
}

/// 从 `invoke_subagent` 输出里提取子代理 `conversationId`（格式：`Created the following subagent:\n{...}`）。
pub(super) fn extract_conversation_id(output: &str) -> Option<String> {
    let start = output.find('{')?;
    let end = output.rfind('}')?;
    if end <= start {
        return None;
    }
    let parsed: Value = serde_json::from_str(&output[start..=end]).ok()?;
    let id = parsed
        .get("conversationId")
        .and_then(Value::as_str)?
        .trim();
    is_conversation_id(id).then(|| id.to_string())
}

/// agy 对话 id（UUID 形：字母数字与连字符，排除 `system` 或 `<uuid>/task-N` 等非对话发送者）。
fn is_conversation_id(id: &str) -> bool {
    id.len() >= 8
        && id.len() <= 96
        && id.contains('-')
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// `[Message] timestamp=... sender=<sender> priority=... content=<content>` 解包。
struct Envelope<'a> {
    sender: &'a str,
    content: &'a str,
}

fn parse_envelope(text: &str) -> Option<Envelope<'_>> {
    let rest = text.trim_start().strip_prefix("[Message]")?;
    let sender_idx = rest.find("sender=")?;
    let after_sender = &rest[sender_idx + "sender=".len()..];
    let sender_end = after_sender.find(char::is_whitespace)?;
    let sender = &after_sender[..sender_end];
    let content_marker = " content=";
    let content_idx = after_sender.find(content_marker)?;
    let content = after_sender[content_idx + content_marker.len()..].trim();
    Some(Envelope { sender, content })
}

/// 主会话 `kind: "system"` 行里与子代理结局相关的事件。
pub(super) enum SystemSubagentEvent<'a> {
    Completed { conversation_id: String, content: &'a str },
    Failed { conversation_id: String, content: &'a str },
    AllStopped,
}

pub(super) fn parse_system_event(text: &str) -> Option<SystemSubagentEvent<'_>> {
    let env = parse_envelope(text)?;
    if is_conversation_id(env.sender) {
        return Some(SystemSubagentEvent::Completed {
            conversation_id: env.sender.to_string(),
            content: env.content,
        });
    }
    if env.sender == "system" {
        if env.content.contains("All your subagents and background tasks have been stopped") {
            return Some(SystemSubagentEvent::AllStopped);
        }
        // 实拍（2026-12-13 会话 2cfbd082）：
        // `The subagent Frontend & Mobile Fixer (self) with id "<uuid>" encountered an error ...`
        if env.content.starts_with("The subagent ") && env.content.contains("encountered an error") {
            if let Some(id) = extract_quoted_id(env.content, "with id \"") {
                return Some(SystemSubagentEvent::Failed {
                    conversation_id: id,
                    content: env.content,
                });
            }
        }
    }
    None
}

fn extract_quoted_id(text: &str, marker: &str) -> Option<String> {
    let idx = text.find(marker)?;
    let rest = &text[idx + marker.len()..];
    let end = rest.find('"')?;
    let id = rest[..end].trim();
    is_conversation_id(id).then(|| id.to_string())
}

/// 主会话导出 JSONL 里的 `kind: "system"` → 子代理结局回执（凭 `task_id = conversationId` 归回原委派）。
pub(super) fn system_events(
    id: &str,
    timestamp: Option<String>,
    value: &Value,
) -> Vec<TranscriptEvent> {
    let text = value.get("text").and_then(Value::as_str).unwrap_or_default();
    let (conversation_id, content, failed) = match parse_system_event(text) {
        Some(SystemSubagentEvent::Completed { conversation_id, content }) => {
            (conversation_id, content, false)
        }
        Some(SystemSubagentEvent::Failed { conversation_id, content }) => {
            (conversation_id, content, true)
        }
        _ => return Vec::new(),
    };
    let call_id = format!("{id}:subagent");
    vec![TranscriptEvent::ToolResult {
        id: call_id.clone(),
        timestamp,
        tool_call_id: Some(call_id),
        text: content.to_string(),
        is_error: failed,
        subagent: Some(SubagentOutcome {
            running: 0,
            completed: u32::from(!failed),
            failed: u32::from(failed),
            background_running: false,
            task_id: Some(conversation_id),
            interrupted: false,
        }),
        patch: None,
        facts: ToolFacts::default(),
    }]
}

struct MainSubagentHit {
    conv_id: String,
    label: Option<String>,
    status: Option<String>,
    finished_at: Option<String>,
}

/// 在主会话 JSONL 里按 `tool_use_id` 找子代理的定位与主链结局。
fn find_in_main_jsonl(main_transcript: &Path, tool_use_id: &str) -> Option<MainSubagentHit> {
    let content = std::fs::read_to_string(main_transcript).ok()?;
    let mut found: Option<(String, Option<String>)> = None;
    for line in content.lines() {
        if !line.contains(tool_use_id) {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        match v.get("kind").and_then(Value::as_str) {
            Some("tool")
                if v.get("id").and_then(Value::as_str) == Some(tool_use_id)
                    && v.get("name").and_then(Value::as_str) == Some("invoke_subagent") =>
            {
                let output = v.get("output").and_then(Value::as_str).unwrap_or_default();
                if let Some(conv) = extract_conversation_id(output) {
                    let role = v
                        .pointer("/args/Role")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    found = Some((conv, role));
                    break;
                }
            }
            Some("subagent") => {
                let idx = v.get("idx").and_then(Value::as_i64);
                if idx.is_some_and(|i| format!("step-{i}") == tool_use_id) {
                    if let Some(conv) = v
                        .get("conversation")
                        .and_then(Value::as_str)
                        .filter(|s| is_conversation_id(s))
                    {
                        let name = v
                            .get("name")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        found = Some((conv.to_string(), name));
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    let (conv_id, label) = found?;
    let (status, finished_at) = outcome_in_main_jsonl(&content, &conv_id);
    Some(MainSubagentHit {
        conv_id,
        label,
        status,
        finished_at,
    })
}

/// 扫描主 JSONL 里针对 `conv_id` 的最后一条结局通知。
fn outcome_in_main_jsonl(content: &str, conv_id: &str) -> (Option<String>, Option<String>) {
    let mut status = None;
    let mut finished_at = None;
    for line in content.lines() {
        if !line.contains("\"system\"") || !line.contains(conv_id) {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        if v.get("kind").and_then(Value::as_str) != Some("system") {
            continue;
        }
        let text = v.get("text").and_then(Value::as_str).unwrap_or_default();
        let ts = v
            .get("ts")
            .and_then(Value::as_i64)
            .map(super::telemetry::iso_from_ms);
        match parse_system_event(text) {
            Some(SystemSubagentEvent::Completed { conversation_id, .. })
                if conversation_id == conv_id =>
            {
                status = Some("completed".to_string());
                finished_at = ts;
            }
            Some(SystemSubagentEvent::Failed { conversation_id, .. })
                if conversation_id == conv_id =>
            {
                status = Some("failed".to_string());
                finished_at = ts;
            }
            _ => {}
        }
    }
    (status, finished_at)
}

/// 解析子代理侧车文件路径：先看主文件同目录下 `<conv_id>.jsonl`（测试夹具优先），再从 agy 库物化。
fn child_stream_path(main_transcript: Option<&Path>, conv_id: &str) -> Option<PathBuf> {
    if let Some(beside) = main_transcript
        .and_then(Path::parent)
        .map(|dir| dir.join(format!("{conv_id}.jsonl")))
        .filter(|p| p.is_file())
    {
        return Some(beside);
    }
    store::materialize(conv_id)
}

impl SubagentSpec for AntigravitySubagents {
    fn detect_call(&self, tool_name: &str, input: Option<&Value>) -> Option<SubagentRef> {
        (tool_name == "invoke_subagent").then(|| detect_call_ref(input, None))
    }

    fn detect_result(&self, output: &str) -> Option<SubagentOutcome> {
        let conv_id = extract_conversation_id(output)?;
        Some(SubagentOutcome {
            running: 1,
            completed: 0,
            failed: 0,
            background_running: false,
            task_id: Some(conv_id),
            interrupted: false,
        })
    }

    fn locate_streams(&self, main_transcript: &Path, tool_use_id: &str) -> Vec<SubagentStream> {
        let hit = match find_in_main_jsonl(main_transcript, tool_use_id) {
            Some(hit) => hit,
            None => {
                // 主会话前面若有未定稿步骤导致 JSONL 还没导出这一步，直接查父会话 SQLite 库。
                let Some(parent_id) = store::session_id_from_cache(main_transcript) else {
                    return Vec::new();
                };
                let Some(conv_id) = store::find_subagent_conv_in_db(&parent_id, tool_use_id) else {
                    return Vec::new();
                };
                MainSubagentHit {
                    conv_id,
                    label: None,
                    status: None,
                    finished_at: None,
                }
            }
        };
        let Some(path) = child_stream_path(Some(main_transcript), &hit.conv_id) else {
            return Vec::new();
        };
        let (status, finished_at) = if hit.status.is_some() {
            (hit.status, hit.finished_at)
        } else {
            match store::subagent_status(&hit.conv_id) {
                Some((s, ts)) => (Some(s), ts),
                None => (None, None),
            }
        };
        vec![SubagentStream {
            time_window_ms: None,
            label: hit.label,
            status,
            finished_at,
            path,
        }]
    }

    fn streams_for_threads(
        &self,
        main_transcript: Option<&Path>,
        thread_ids: &[String],
    ) -> Vec<SubagentStream> {
        thread_ids
            .iter()
            .filter_map(|conv_id| {
                let path = child_stream_path(main_transcript, conv_id)?;
                let (status, finished_at) = match store::subagent_status(conv_id) {
                    Some((s, ts)) => (Some(s), ts),
                    None => (None, None),
                };
                Some(SubagentStream {
                    time_window_ms: None,
                    label: None,
                    status,
                    finished_at,
                    path,
                })
            })
            .collect()
    }

    fn parse_stream_line(&self, line: &str) -> Vec<TranscriptEvent> {
        // 子代理库的 idx=0 是父代理发来的 system 消息（`[Message] ... content=<Prompt>`）：
        // 翻成 UserMessage，前端 SubagentBlock::splitPrompt 会自动抽出来画成折叠任务说明卡。
        if line.contains("\"system\"") {
            if let Ok(value) = serde_json::from_str::<Value>(line) {
                if value.get("kind").and_then(Value::as_str) == Some("system") {
                    let text = value.get("text").and_then(Value::as_str).unwrap_or_default();
                    if let Some(env) = parse_envelope(text).filter(|e| !e.content.is_empty()) {
                        let idx = value.get("idx").and_then(Value::as_i64).unwrap_or(0);
                        let timestamp = value
                            .get("ts")
                            .and_then(Value::as_i64)
                            .map(super::telemetry::iso_from_ms);
                        return vec![TranscriptEvent::UserMessage {
                            id: format!("step-{idx}"),
                            timestamp,
                            text: env.content.to_string(),
                            interjected: false,
                            turn_id: None,
                        }];
                    }
                }
            }
        }
        super::telemetry::parse_line(line)
    }

    fn stream_tokens(&self, stream: &Path) -> Option<u64> {
        let conv_id = store::session_id_from_cache(stream)?;
        store::stream_tokens(&conv_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::{read_subagent_chat, ChatItem};
    use serde_json::json;

    #[test]
    fn extract_conversation_id_from_real_output() {
        let out = "Created the following subagent:\n{\n  \"conversationId\":  \"f8386288-c5cc-4406-8148-17834eac23e0\",\n  \"logAbsoluteUri\": \"file:///x/transcript.jsonl\"\n}";
        assert_eq!(
            extract_conversation_id(out).as_deref(),
            Some("f8386288-c5cc-4406-8148-17834eac23e0")
        );
        assert_eq!(extract_conversation_id("plain text"), None);
    }

    #[test]
    fn parse_system_events_distinguish_subagent_completion_error_and_shell_task() {
        let ok = "[Message] timestamp=2026-12-13T16:27:14Z sender=f8386288-c5cc-4406-8148-17834eac23e0 priority=MESSAGE_PRIORITY_HIGH content=审查完成";
        assert!(matches!(
            parse_system_event(ok),
            Some(SystemSubagentEvent::Completed { conversation_id, content })
            if conversation_id == "f8386288-c5cc-4406-8148-17834eac23e0" && content == "审查完成"
        ));

        let err = "[Message] timestamp=2026-12-13T02:02:28Z sender=system priority=MESSAGE_PRIORITY_HIGH content=The subagent Frontend & Mobile Fixer (self) with id \"478e55c8-4c7a-47c6-a46e-38afae3f7602\" encountered an error and has either stopped or failed to start execution: RESOURCE_EXHAUSTED";
        assert!(matches!(
            parse_system_event(err),
            Some(SystemSubagentEvent::Failed { conversation_id, .. })
            if conversation_id == "478e55c8-4c7a-47c6-a46e-38afae3f7602"
        ));

        let shell = "[Message] timestamp=2026-12-12T15:31:47Z sender=2cfbd082-befb-4dde-a3d1-607af72501b3/task-113 priority=MESSAGE_PRIORITY_HIGH content=Task finished";
        assert!(parse_system_event(shell).is_none());

        let stopped = "[Message] timestamp=2026-12-13T01:40:31Z sender=system priority=MESSAGE_PRIORITY_LOW content=[Notice] All your subagents and background tasks have been stopped due to server restart.";
        assert!(matches!(
            parse_system_event(stopped),
            Some(SystemSubagentEvent::AllStopped)
        ));
    }

    #[test]
    fn read_subagent_chat_locates_child_and_turns_first_system_prompt_into_user_message() {
        let dir = std::env::temp_dir().join(format!("meowo-agy-sub-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let child_id = "f8386288-c5cc-4406-8148-17834eac23e0";
        let main = dir.join("8e203b46-3aa6-4cd1-9e08-d0a8dff0335b.jsonl");
        let child = dir.join(format!("{child_id}.jsonl"));

        let main_lines = [
            json!({
                "idx": 28, "kind": "tool", "ts": 1700000000000_i64, "end": 1700000000150_i64,
                "id": "call_102939", "name": "invoke_subagent",
                "args": {"Role": "Table Auditor", "TypeName": "research", "Prompt": "请审查表格"},
                "status": "done",
                "output": format!("Created the following subagent:\n{{\"conversationId\":\"{child_id}\"}}"),
            }),
            json!({
                "idx": 76, "kind": "system", "ts": 1700000060000_i64,
                "text": format!("[Message] timestamp=2026-12-13T16:27:14Z sender={child_id} priority=MESSAGE_PRIORITY_HIGH content=审查已完成"),
            }),
        ];
        std::fs::write(
            &main,
            main_lines.iter().map(|v| v.to_string()).collect::<Vec<_>>().join("\n") + "\n",
        )
        .unwrap();

        let child_lines = [
            json!({
                "idx": 0, "kind": "system", "ts": 1700000001000_i64,
                "text": "[Message] timestamp=2026-12-13T16:18:17Z sender=8e203b46-3aa6-4cd1-9e08-d0a8dff0335b priority=MESSAGE_PRIORITY_HIGH content=请审查表格",
            }),
            json!({
                "idx": 1, "kind": "assistant", "ts": 1700000005000_i64,
                "text": "审查报告已发送。", "thinking": "",
            }),
        ];
        std::fs::write(
            &child,
            child_lines.iter().map(|v| v.to_string()).collect::<Vec<_>>().join("\n") + "\n",
        )
        .unwrap();

        let runs = read_subagent_chat(&super::super::telemetry::TRANSCRIPT, &main, "call_102939");
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].label.as_deref(), Some("Table Auditor"));
        assert_eq!(runs[0].status.as_deref(), Some("completed"));
        assert!(matches!(&runs[0].items[0], ChatItem::UserText { text, .. } if text == "请审查表格"));
        assert!(matches!(&runs[0].items[1], ChatItem::AssistantText { text, .. } if text == "审查报告已发送。"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}

//! Qwen Code 的会话记录：`<QWEN_HOME>/projects/<sanitized cwd>/chats/<id>.jsonl`。
//!
//! 格式取自 0.29.1 隔离目录实测（本地假模型服务跑了读文件、写文件两轮，任务目录 agents/probe）：
//! 每行一条记录，公共字段 `uuid`、`parentUuid`、`sessionId`、`timestamp`（ISO）、`type`、`cwd`。
//!
//! | type | 内容 |
//! |---|---|
//! | `user`（`provenance: real_user`） | `message.parts[].text`：用户发的话 |
//! | `assistant` | `message.parts[]`：`text`（`thought: true` 为思考）、`functionCall {id,name,args}`；`usageMetadata` + `contextWindowSize` |
//! | `tool_result` | `message.parts[].functionResponse {id,name,response:{output|error}}`；`toolCallResult.status`（success / error） |
//! | `system` | `subtype` 区分模式、模型、快照、遥测，不是对话内容 |
//!
//! 标题在同目录的 `<id>.title.json`（`displayName`，qwen 自己从首条消息起的）。
//!
//! 对话界面会话的内容以 Meowo 的对话日志为准；这里的解析用在「终端里开的会话转到对话里」「分叉」时
//! 把旧内容导进来，以及看板的标题、预览、上下文占用。

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::{
    caps::TelemetryCap,
    registry::AgentPlugin,
    transcript::{
        ToolDetail, ToolFacts, ToolKind, TranscriptEvent, TranscriptInfo, TranscriptParser,
        TranscriptSpec,
    },
};

pub static TELEMETRY: QwenTelemetry = QwenTelemetry;
static TRANSCRIPT: QwenTranscript = QwenTranscript;

pub struct QwenTelemetry;

impl TelemetryCap for QwenTelemetry {
    fn transcript(&self) -> Option<&'static dyn TranscriptSpec> {
        Some(&TRANSCRIPT)
    }
    fn resolves_transcript_title(&self) -> bool {
        true
    }
    /// 标题是 qwen 自己起的（title.json 的 `source: "prompt"`），用户在 Meowo 里改过名就不覆盖。
    fn transcript_title_generated(&self) -> bool {
        true
    }
}

pub struct QwenTranscript;

/// 0.29.1 源码 `sanitizeCwd`：Windows 上先转小写，再把非 `[a-zA-Z0-9]` 的字符都换成 `-`。不可逆，
/// 所以找不到时还要扫一遍 projects/*。
fn sanitize_cwd(cwd: &str) -> String {
    let cwd = if cfg!(windows) {
        cwd.to_lowercase()
    } else {
        cwd.to_string()
    };
    cwd.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// 会话 id 只收 uuid 用的字符，不能借分隔符或 `..` 拼出 chats 之外的路径。
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn data_dir() -> Option<PathBuf> {
    super::QwenCode.resolve().map(|inst| inst.data_dir)
}

/// 先按 cwd 算出项目目录，找不到再扫全部项目目录（cwd 在 DB 里失真、或大小写不同）。
fn locate(data_dir: &Path, cwd: Option<&str>, session_id: &str, ext: &str) -> Option<PathBuf> {
    if !valid_id(session_id) {
        return None;
    }
    let projects = data_dir.join("projects");
    let file = format!("{session_id}{ext}");
    if let Some(cwd) = cwd.filter(|c| !c.is_empty()) {
        let direct = projects.join(sanitize_cwd(cwd)).join("chats").join(&file);
        if direct.is_file() {
            return Some(direct);
        }
    }
    std::fs::read_dir(&projects)
        .ok()?
        .flatten()
        .map(|entry| entry.path().join("chats").join(&file))
        .find(|p| p.is_file())
}

/// 看板分析：预览、上下文占用。出错的回合在 qwen 记录里只落成遥测行（ui_telemetry 的 api_error），
/// 形状没取证齐，不从这里报错。
#[derive(Default)]
struct QwenParser {
    preview: Option<String>,
    context_tokens: Option<u64>,
    context_pct: Option<u8>,
}

impl TranscriptParser for QwenParser {
    fn fold_line(&mut self, line: &str) {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return;
        };
        if value["type"] != "assistant" {
            return;
        }
        let text = assistant_text(&value);
        if !text.trim().is_empty() {
            self.preview = crate::transcript::preview_text(&text);
        }
        // promptTokenCount 是这次调用送进去的上下文；窗口大小 qwen 自己记在 contextWindowSize。
        if let Some(used) = value
            .pointer("/usageMetadata/promptTokenCount")
            .and_then(Value::as_u64)
        {
            let used = used
                + value
                    .pointer("/usageMetadata/candidatesTokenCount")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
            self.context_tokens = Some(used);
            self.context_pct = value["contextWindowSize"]
                .as_u64()
                .filter(|w| *w > 0)
                .map(|w| (used.saturating_mul(100) / w).min(100) as u8);
        }
    }

    fn to_info(&self) -> TranscriptInfo {
        TranscriptInfo {
            preview: self.preview.clone(),
            context_tokens: self.context_tokens,
            context_pct: self.context_pct,
            ..TranscriptInfo::default()
        }
    }
}

impl TranscriptSpec for QwenTranscript {
    fn new_parser(&self) -> Box<dyn TranscriptParser> {
        Box::new(QwenParser::default())
    }

    fn resolve_transcript_path(
        &self,
        transcript_path: Option<&str>,
        cwd: Option<&str>,
        session_id: &str,
    ) -> Option<PathBuf> {
        // hook 负载的 transcript_path（Claude 兼容家族照搬了这个字段）指得到文件就用它。
        if let Some(p) = transcript_path.map(PathBuf::from).filter(|p| p.is_file()) {
            return Some(p);
        }
        locate(&data_dir()?, cwd, session_id, ".jsonl")
    }

    fn resolve_title(
        &self,
        _: Option<&str>,
        cwd: Option<&str>,
        session_id: &str,
    ) -> Option<String> {
        let path = locate(&data_dir()?, cwd, session_id, ".title.json")?;
        title_from(&std::fs::read_to_string(path).ok()?)
    }

    fn parse_transcript_line(&self, line: &str) -> Vec<TranscriptEvent> {
        parse_line(line)
    }

    fn supports_chat(&self) -> bool {
        true
    }
}

fn title_from(text: &str) -> Option<String> {
    let value: Value = serde_json::from_str(text).ok()?;
    let title = value["displayName"].as_str()?.trim();
    (!title.is_empty()).then(|| title.chars().take(200).collect())
}

fn parts(value: &Value) -> &[Value] {
    value
        .pointer("/message/parts")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// assistant 行里给用户看的正文（不含思考）。
fn assistant_text(value: &Value) -> String {
    parts(value)
        .iter()
        .filter(|p| p["thought"] != true)
        .filter_map(|p| p["text"].as_str())
        .collect()
}

fn parse_line(line: &str) -> Vec<TranscriptEvent> {
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        return Vec::new();
    };
    let id = value["uuid"].as_str().unwrap_or_default().to_string();
    if id.is_empty() {
        return Vec::new();
    }
    let timestamp = value["timestamp"].as_str().map(str::to_string);
    match value["type"].as_str() {
        // 只收用户自己发的；别的 provenance（系统注入的提醒之类）不是对话内容。
        Some("user")
            if value["provenance"]
                .as_str()
                .is_none_or(|p| p == "real_user") =>
        {
            let text: Vec<&str> = parts(&value)
                .iter()
                .filter_map(|p| p["text"].as_str())
                .collect();
            let text = text.join("\n").trim().to_string();
            if text.is_empty() {
                return Vec::new();
            }
            vec![TranscriptEvent::UserMessage {
                id,
                timestamp,
                text,
                interjected: false,
                turn_id: None,
            }]
        }
        Some("assistant") => assistant_events(&id, timestamp, &value),
        Some("tool_result") => tool_results(&id, timestamp, &value),
        _ => Vec::new(),
    }
}

fn assistant_events(id: &str, timestamp: Option<String>, value: &Value) -> Vec<TranscriptEvent> {
    let mut events = Vec::new();
    let thinking: String = parts(value)
        .iter()
        .filter(|p| p["thought"] == true)
        .filter_map(|p| p["text"].as_str())
        .collect();
    if !thinking.trim().is_empty() {
        events.push(TranscriptEvent::Reasoning {
            id: format!("{id}:thinking"),
            timestamp: timestamp.clone(),
            text: thinking.trim().to_string(),
        });
    }
    let text = assistant_text(value);
    if !text.trim().is_empty() {
        events.push(TranscriptEvent::AssistantMessage {
            id: id.to_string(),
            timestamp: timestamp.clone(),
            text,
        });
    }
    for (index, call) in parts(value)
        .iter()
        .filter_map(|p| p.get("functionCall"))
        .enumerate()
    {
        let name = call["name"]
            .as_str()
            .filter(|n| !n.is_empty())
            .unwrap_or("tool");
        let args = call.get("args").filter(|a| !a.is_null());
        let call_id = call["id"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| format!("{id}:call{index}"));
        events.push(TranscriptEvent::ToolCall {
            id: call_id,
            timestamp: timestamp.clone(),
            name: name.to_string(),
            kind: tool_kind(name),
            summary: tool_summary(name, args),
            subagent: None,
            detail: tool_detail(name, args),
            plan: None,
        });
    }
    events
}

fn tool_results(id: &str, timestamp: Option<String>, value: &Value) -> Vec<TranscriptEvent> {
    let failed = value
        .pointer("/toolCallResult/status")
        .and_then(Value::as_str)
        == Some("error");
    parts(value)
        .iter()
        .filter_map(|p| p.get("functionResponse"))
        .enumerate()
        .map(|(index, response)| {
            let call_id = response["id"].as_str().map(str::to_string);
            let body = &response["response"];
            let error = body["error"].as_str().filter(|e| !e.is_empty());
            let text = error
                .or_else(|| body["output"].as_str())
                .map(str::to_string)
                .unwrap_or_else(|| {
                    if body.is_null() {
                        String::new()
                    } else {
                        body.to_string()
                    }
                });
            TranscriptEvent::ToolResult {
                id: format!("{id}:result{index}"),
                timestamp: timestamp.clone(),
                tool_call_id: call_id,
                text: crate::transcript::clip_text(&text, 16_000),
                is_error: failed || error.is_some(),
                subagent: None,
                patch: None,
                facts: ToolFacts::default(),
            }
        })
        .collect()
}

/// 内置工具名取自 0.29.1 源码的 `ToolNames` 表。
fn tool_kind(name: &str) -> ToolKind {
    match name {
        "read_file" | "list_directory" | "zoom_image" => ToolKind::Read,
        "write_file" => ToolKind::Write,
        "edit" | "notebook_edit" => ToolKind::Edit,
        "run_shell_command" | "exec" => ToolKind::Run,
        "grep_search" | "glob" => ToolKind::Search,
        "web_fetch" | "web_search" => ToolKind::Web,
        "agent" => ToolKind::Agent,
        "todo_write" => ToolKind::Todo,
        _ => ToolKind::Other,
    }
}

fn arg<'a>(args: Option<&'a Value>, key: &str) -> Option<&'a str> {
    args?
        .get(key)?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn tool_summary(name: &str, args: Option<&Value>) -> String {
    let keys: &[&str] = match name {
        "run_shell_command" => &["command"],
        "read_file" | "write_file" | "edit" | "notebook_edit" => &["file_path", "absolute_path"],
        "list_directory" => &["path"],
        "grep_search" | "glob" => &["pattern"],
        "web_fetch" => &["url"],
        "web_search" => &["query"],
        "agent" => &["description", "prompt"],
        _ => &[],
    };
    let text = keys
        .iter()
        .find_map(|k| arg(args, k))
        .map(str::to_string)
        .or_else(|| {
            args.filter(|a| a.as_object().is_some_and(|m| !m.is_empty()))
                .map(Value::to_string)
        })
        .unwrap_or_default();
    crate::transcript::clip_text(&text, 800)
}

/// 结构化详情。read_file / write_file 的参数名有实测样本（`file_path`、`content`）；edit 的
/// `old_string` / `new_string` / `replace_all` 与 shell 的 `command` / `description` 取自源码的工具声明。
fn tool_detail(name: &str, args: Option<&Value>) -> Option<ToolDetail> {
    let num = |key: &str| {
        args?
            .get(key)?
            .as_u64()
            .map(|v| v.min(u32::MAX as u64) as u32)
    };
    let path = || {
        arg(args, "file_path")
            .or_else(|| arg(args, "absolute_path"))
            .map(str::to_string)
    };
    match name {
        "run_shell_command" => Some(ToolDetail::Command {
            command: arg(args, "command")?.to_string(),
            description: arg(args, "description").map(str::to_string),
        }),
        "read_file" => Some(ToolDetail::Read {
            path: path()?,
            offset: num("offset"),
            limit: num("limit"),
        }),
        "write_file" => {
            let full = args?.get("content")?.as_str()?;
            let content = crate::transcript::clip_text(full, 16_000);
            Some(ToolDetail::Write {
                path: path()?,
                truncated: content.len() != full.len(),
                lines: full.lines().count().min(u32::MAX as usize) as u32,
                content,
            })
        }
        "edit" => {
            let old = args?.get("old_string")?.as_str()?;
            let new = args?.get("new_string")?.as_str()?;
            let (old_c, new_c) = (
                crate::transcript::clip_text(old, 16_000),
                crate::transcript::clip_text(new, 16_000),
            );
            Some(ToolDetail::Edit {
                path: path()?,
                truncated: old_c.len() != old.len() || new_c.len() != new.len(),
                old: old_c,
                new: new_c,
                replace_all: args?
                    .get("replace_all")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            })
        }
        "grep_search" | "glob" => Some(ToolDetail::Search {
            pattern: arg(args, "pattern")?.to_string(),
            path: arg(args, "path").map(str::to_string),
            glob: arg(args, "glob").map(str::to_string),
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 以下几行是 0.29.1 隔离目录实测记录（去掉了不参与解析的字段、路径缩短）。
    const USER: &str = r#"{"uuid":"u1","parentUuid":null,"sessionId":"s","timestamp":"2026-12-11T05:51:56.700Z","type":"user","provenance":"real_user","cwd":"C:\\w","message":{"role":"user","parts":[{"text":"DOREAD please read hello.txt"}]}}"#;
    const CALL: &str = r#"{"uuid":"a1","sessionId":"s","timestamp":"2026-12-11T05:51:56.800Z","type":"assistant","provenance":"assistant_output","model":"probe-model-a","message":{"role":"model","parts":[{"functionCall":{"id":"call_a3ced4","name":"write_file","args":{"file_path":"C:\\w\\written.txt","content":"written by probe\n"}}}]},"usageMetadata":{"promptTokenCount":1200,"candidatesTokenCount":20,"thoughtsTokenCount":0,"totalTokenCount":1220},"contextWindowSize":200000}"#;
    const RESULT_OK: &str = r#"{"uuid":"t1","sessionId":"s","timestamp":"2026-12-11T05:51:56.900Z","type":"tool_result","provenance":"tool_result","message":{"role":"user","parts":[{"functionResponse":{"id":"call_a3ced4","name":"write_file","response":{"output":"Successfully created and wrote to new file: C:\\w\\written.txt."}}}]},"toolCallResult":{"callId":"call_a3ced4","status":"success"}}"#;
    const RESULT_ERR: &str = r#"{"uuid":"t2","sessionId":"s","timestamp":"2026-12-11T05:51:57.000Z","type":"tool_result","provenance":"tool_result","message":{"role":"user","parts":[{"functionResponse":{"id":"call_cefc4f","name":"read_file","response":{"error":"File not found: C:\\w\\hello.txt"}}}]},"toolCallResult":{"callId":"call_cefc4f","status":"error","errorType":"file_not_found"}}"#;
    const REPLY: &str = r#"{"uuid":"a2","sessionId":"s","timestamp":"2026-12-11T05:51:57.100Z","type":"assistant","model":"probe-model-a","message":{"role":"model","parts":[{"text":"thinking...","thought":true},{"text":"Hello from fake model (probe-model-a). "}]},"usageMetadata":{"promptTokenCount":50000,"candidatesTokenCount":20},"contextWindowSize":200000}"#;
    const SYSTEM: &str = r#"{"uuid":"x1","sessionId":"s","timestamp":"2026-12-11T05:51:56.000Z","type":"system","subtype":"session_model","systemPayload":{"modelId":"probe-model-a","authType":"openai"}}"#;

    #[test]
    fn parses_user_tool_and_reply_lines_from_a_real_session() {
        assert!(
            matches!(&parse_line(USER)[..], [TranscriptEvent::UserMessage { text, .. }] if text == "DOREAD please read hello.txt")
        );
        match &parse_line(CALL)[..] {
            [TranscriptEvent::ToolCall {
                id,
                name,
                kind,
                detail: Some(ToolDetail::Write { path, lines, .. }),
                ..
            }] => {
                assert_eq!(
                    (id.as_str(), name.as_str(), *kind),
                    ("call_a3ced4", "write_file", ToolKind::Write)
                );
                assert_eq!((path.as_str(), *lines), (r"C:\w\written.txt", 1));
            }
            other => panic!("{other:?}"),
        }
        assert!(
            matches!(&parse_line(RESULT_OK)[..], [TranscriptEvent::ToolResult { tool_call_id: Some(c), is_error: false, text, .. }] if c == "call_a3ced4" && text.starts_with("Successfully"))
        );
        assert!(
            matches!(&parse_line(RESULT_ERR)[..], [TranscriptEvent::ToolResult { is_error: true, text, .. }] if text.starts_with("File not found"))
        );
        match &parse_line(REPLY)[..] {
            [TranscriptEvent::Reasoning { text: t, .. }, TranscriptEvent::AssistantMessage { text, .. }] =>
            {
                assert_eq!(t, "thinking...");
                assert!(text.starts_with("Hello from fake model"));
            }
            other => panic!("{other:?}"),
        }
        assert!(parse_line(SYSTEM).is_empty());
    }

    #[test]
    fn board_info_takes_preview_and_context_from_the_last_reply() {
        let mut parser = QwenParser::default();
        for line in [USER, CALL, RESULT_OK, REPLY, SYSTEM] {
            parser.fold_line(line);
        }
        let info = parser.to_info();
        assert_eq!(info.context_tokens, Some(50_020));
        assert_eq!(info.context_pct, Some(25));
        assert!(info.preview.unwrap().starts_with("Hello from fake model"));
    }

    #[test]
    fn locates_by_sanitized_cwd_then_by_scan_and_reads_the_title() {
        let dir = std::env::temp_dir().join(format!("meowo-qwen-locate-{}", std::process::id()));
        let cwd = if cfg!(windows) {
            r"C:\Users\Me\Proj.X"
        } else {
            "/home/me/proj.x"
        };
        let chats = dir.join("projects").join(sanitize_cwd(cwd)).join("chats");
        std::fs::create_dir_all(&chats).unwrap();
        std::fs::write(chats.join("abc-1.jsonl"), USER).unwrap();
        std::fs::write(
            chats.join("abc-1.title.json"),
            r#"{"version":1,"displayName":"DOREAD please read","source":"prompt"}"#,
        )
        .unwrap();
        if cfg!(windows) {
            assert!(sanitize_cwd(cwd).starts_with("c--users-me-proj-x"));
        }
        assert_eq!(
            locate(&dir, Some(cwd), "abc-1", ".jsonl"),
            Some(chats.join("abc-1.jsonl"))
        );
        // cwd 对不上：扫全部项目目录。
        assert_eq!(
            locate(&dir, Some("/elsewhere"), "abc-1", ".jsonl"),
            Some(chats.join("abc-1.jsonl"))
        );
        assert_eq!(locate(&dir, None, "../abc-1", ".jsonl"), None);
        let title =
            std::fs::read_to_string(locate(&dir, Some(cwd), "abc-1", ".title.json").unwrap())
                .unwrap();
        assert_eq!(title_from(&title).as_deref(), Some("DOREAD please read"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

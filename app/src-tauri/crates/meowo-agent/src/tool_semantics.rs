//! 跨 Agent 公共工具语义规整层：把各家协议/插件产出的原始工具调用收口成统一口径，
//! 不再让每条对话管线（ACP / Codex / Claude / OpenCode / KAP）和每个终端插件各写一份。
//!
//! 负责三件事：
//! 1. **Meowo MCP 工具名统一**：`mcp__meowo__<t>` / `mcp_meowo_<t>` / `meowo_<t>` / 已知裸名 → `mcp__meowo__<t>`；
//! 2. **发图语义统一**：`mcp__meowo__send_image` → `ToolKind::Image` + `ToolDetail::Image` + 摘要；
//! 3. **提问语义统一**：各家内置提问工具（`AskUserQuestion`、`ask_question`、`ask_user_question`、
//!    `question`、`ask_user`、`ask_human`）→ `ToolKind::Ask` + 结构化 `ToolDetail::Ask`（含题面与答案解析）。

use meowo_protocol::ipc::{AskAnswerPair, ToolDetail, ToolKind};
use serde_json::Value;

use crate::images::{self, MCP_SERVER};

/// Meowo 发图工具的规范全名。
pub const MEOWO_SEND_IMAGE: &str = "mcp__meowo__send_image";

/// Meowo 自己的全部 MCP 工具短名（卡片/提醒、记忆/上下文、内置浏览器）。
/// 各家若按单下划线（`mcp_meowo_*`、`meowo_*`）或裸名（Kimi）上报，只要命中这里就规整为 `mcp__meowo__<tool>`。
pub const MEOWO_KNOWN_TOOLS: &[&str] = &[
    images::SEND_IMAGE,
    images::COMPARE_IMAGES,
    images::OFFER_CHOICES,
    images::SEND_FILE,
    images::NOTIFY_USER,
    images::ASK_FORM,
    images::SHOW_HTML,
    images::SHOW_COPYABLE,
    "memory_save",
    "memory_update",
    "memory_forget",
    "memory_feedback",
    "memory_review",
    "memory_search",
    "session_context",
    "browser_open",
    "browser_navigate",
    "browser_snapshot",
    "browser_click",
    "browser_type",
    "browser_select",
    "browser_press",
    "browser_scroll",
    "browser_wait_for",
    "browser_screenshot",
    "browser_emulate",
    "browser_back",
    "browser_forward",
    "browser_reload",
    "browser_close",
    "browser_evaluate",
];

/// 判断一个短名是不是 Meowo 自己提供的 MCP 工具。
pub fn is_meowo_tool_short(short: &str) -> bool {
    MEOWO_KNOWN_TOOLS.contains(&short)
}

/// 统一把各种形态的 Meowo MCP 工具名归一为 `mcp__meowo__<tool>`；
/// 不是 Meowo 工具的原样返回。
///
/// 覆盖形态：
/// - 规范名：`mcp__meowo__<tool>`
/// - Antigravity 急加载：`mcp_meowo_<tool>`
/// - OpenCode：`meowo_<tool>`
/// - 裸名（如 Kimi 某些版本或自定义路由）：仅当命中 [`MEOWO_KNOWN_TOOLS`] 时补前缀
pub fn canonical_meowo_name(name: &str) -> Option<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("mcp__meowo__") {
        if !rest.is_empty() {
            return Some(format!("mcp__{MCP_SERVER}__{rest}"));
        }
    }
    if let Some(rest) = trimmed.strip_prefix("mcp_meowo_") {
        if !rest.is_empty() {
            return Some(format!("mcp__{MCP_SERVER}__{rest}"));
        }
    }
    if let Some(rest) = trimmed.strip_prefix("meowo_") {
        if !rest.is_empty() {
            return Some(format!("mcp__{MCP_SERVER}__{rest}"));
        }
    }
    if is_meowo_tool_short(trimmed) {
        return Some(format!("mcp__{MCP_SERVER}__{trimmed}"));
    }
    None
}

/// 规范的 Meowo 工具全名：`show_html` → `mcp__meowo__show_html`。
pub fn meowo_full_name(short: &str) -> String {
    format!("mcp__{MCP_SERVER}__{short}")
}

/// 各家 Agent 内置的「向用户提问并等待作答」工具名（不含 Meowo 自己的 `ask_form` / `offer_choices`，
/// 那两个是异步交互卡，不阻塞当前工具调用）。
pub fn is_ask_tool_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "askuserquestion"
            | "ask_user_question"
            | "ask_question"
            | "ask_user"
            | "askuser"
            | "question"
            | "ask_human"
            | "request_user_input"
            | "requestuserinput"
    )
}

/// 从任意 JSON 参数字符串解析成 `Value`；不是合法 JSON 对象返回 None。
pub fn parse_json_object(raw: Option<&str>) -> Option<Value> {
    let s = raw?.trim();
    if !s.starts_with('{') {
        return None;
    }
    let v: Value = serde_json::from_str(s).ok()?;
    v.is_object().then_some(v)
}

/// 从提问工具的入参（兼容 Claude / Antigravity / Qwen / OpenCode / Codex 等常见形状）提取题目列表。
///
/// 支持字段：
/// - `questions` / `Questions`: 字符串数组，或含 `question` / `prompt` / `title` / `text` 的对象数组；
/// - 顶层 `question` / `Question` / `prompt` / `Prompt`。
pub fn extract_ask_questions(args: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let arr = args
        .get("questions")
        .or_else(|| args.get("Questions"))
        .and_then(Value::as_array);
    if let Some(items) = arr {
        for item in items {
            let text = item
                .as_str()
                .or_else(|| item.get("question").and_then(Value::as_str))
                .or_else(|| item.get("Question").and_then(Value::as_str))
                .or_else(|| item.get("prompt").and_then(Value::as_str))
                .or_else(|| item.get("Prompt").and_then(Value::as_str))
                .or_else(|| item.get("title").and_then(Value::as_str))
                .or_else(|| item.get("text").and_then(Value::as_str))
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(q) = text {
                out.push(q.to_string());
            }
        }
    }
    if out.is_empty() {
        for key in ["question", "Question", "prompt", "Prompt"] {
            if let Some(q) = args
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                out.push(q.to_string());
                break;
            }
        }
    }
    out
}

/// 从提问工具的回执文本里提取问答对。
///
/// 依次尝试：
/// 1. JSON 形态（`{"answers": {...}}`、`{"0": "..."}`、`{"题目": "答案"}` 或 `[{"question": ..., "answer": ...}]`）；
/// 2. Claude 形态（`"题目"="答案"`，按已知题目精确定位，避免题目自带引号切错）；
/// 3. 行式 `Q:/A:` 或单题纯文本兜底（仅当明确只有 1 道题且回执不是错误提示时）。
pub fn parse_ask_answers(output: &str, questions: &[String]) -> Vec<AskAnswerPair> {
    let trimmed = output.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if let Some(pairs) = parse_json_answers(trimmed, questions) {
        if !pairs.is_empty() {
            return pairs;
        }
    }
    let claude = parse_claude_quoted_answers(trimmed, questions);
    if !claude.is_empty() {
        return claude;
    }
    // 部分 CLI（如 agy ask_question / qwen）把每题答案写成 `Question: ...\nAnswer: ...` 或按行给出。
    let qa = parse_labeled_qa(trimmed);
    if !qa.is_empty() {
        return qa;
    }
    // 单题纯文本答案：非空且不像通用错误/取消提示时，按该题的答案展示。
    if questions.len() == 1 && !looks_like_empty_or_cancel(trimmed) {
        let answer = strip_answer_prefix(trimmed);
        if !answer.is_empty() {
            return vec![AskAnswerPair {
                question: questions[0].clone(),
                answer,
            }];
        }
    }
    Vec::new()
}

fn format_answer_value(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.trim().to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::Array(items) => items
            .iter()
            .map(format_answer_value)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · "),
        Value::Object(map) => {
            if let Some(ans) = map.get("answers").or_else(|| map.get("answer")) {
                return format_answer_value(ans);
            }
            if let Some(sel) = map.get("selected").or_else(|| map.get("label")) {
                return format_answer_value(sel);
            }
            serde_json::to_string(map).unwrap_or_default()
        }
    }
}

fn parse_json_answers(text: &str, questions: &[String]) -> Option<Vec<AskAnswerPair>> {
    let value: Value = serde_json::from_str(text).ok()?;
    let target = value.get("answers").unwrap_or(&value);
    match target {
        Value::Object(map) => {
            let mut out = Vec::new();
            for (key, val) in map {
                let answer = format_answer_value(val);
                let question = key
                    .parse::<usize>()
                    .ok()
                    .and_then(|idx| questions.get(idx))
                    .cloned()
                    .unwrap_or_else(|| key.clone());
                if !question.trim().is_empty() {
                    out.push(AskAnswerPair { question, answer });
                }
            }
            Some(out)
        }
        Value::Array(items) => {
            let mut out = Vec::new();
            for (idx, item) in items.iter().enumerate() {
                if let Some(obj) = item.as_object() {
                    let q = obj
                        .get("question")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .or_else(|| questions.get(idx).cloned());
                    let a = obj
                        .get("answer")
                        .or_else(|| obj.get("answers"))
                        .map(format_answer_value)
                        .unwrap_or_default();
                    if let Some(question) = q {
                        out.push(AskAnswerPair { question, answer: a });
                    }
                } else if let Some(question) = questions.get(idx) {
                    let answer = format_answer_value(item);
                    if !answer.is_empty() {
                        out.push(AskAnswerPair {
                            question: question.clone(),
                            answer,
                        });
                    }
                }
            }
            Some(out)
        }
        _ => None,
    }
}

fn parse_claude_quoted_answers(text: &str, questions: &[String]) -> Vec<AskAnswerPair> {
    let body = match text.find("You can now continue") {
        Some(idx) => text[..idx].trim_end(),
        None => text,
    };
    let mut starts: Vec<(&str, usize)> = questions
        .iter()
        .filter_map(|q| {
            let needle = format!("\"{q}\"=\"");
            body.find(&needle).map(|at| (q.as_str(), at))
        })
        .collect();
    starts.sort_by_key(|(_, at)| *at);
    if !starts.is_empty() {
        return starts
            .iter()
            .enumerate()
            .map(|(idx, (q, at))| {
                let from = at + q.len() + 4;
                let to = starts.get(idx + 1).map_or(body.len(), |(_, next)| *next);
                let slice = body.get(from..to).unwrap_or("");
                let answer = slice
                    .trim_end()
                    .trim_end_matches([',', '.'])
                    .trim_end_matches('"')
                    .to_string();
                AskAnswerPair {
                    question: (*q).to_string(),
                    answer,
                }
            })
            .collect();
    }
    let mut out = Vec::new();
    let mut rest = body;
    while let Some(open) = rest.find('"') {
        let after_open = &rest[open + 1..];
        let Some(sep) = after_open.find("\"=\"") else {
            break;
        };
        let question = &after_open[..sep];
        let after_sep = &after_open[sep + 3..];
        let Some(close) = after_sep.find('"') else {
            break;
        };
        let answer = &after_sep[..close];
        out.push(AskAnswerPair {
            question: question.to_string(),
            answer: answer.to_string(),
        });
        rest = &after_sep[close + 1..];
    }
    out
}

fn parse_labeled_qa(text: &str) -> Vec<AskAnswerPair> {
    let mut out = Vec::new();
    let mut pending_q: Option<String> = None;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        let q = line
            .strip_prefix("Question:")
            .or_else(|| line.strip_prefix("Q:"))
            .or_else(|| line.strip_prefix("问题："))
            .or_else(|| line.strip_prefix("问题:"));
        if let Some(q) = q.map(str::trim).filter(|s| !s.is_empty()) {
            pending_q = Some(q.to_string());
            continue;
        }
        let a = line
            .strip_prefix("Answer:")
            .or_else(|| line.strip_prefix("A:"))
            .or_else(|| line.strip_prefix("回答："))
            .or_else(|| line.strip_prefix("回答:"))
            .or_else(|| line.strip_prefix("答案："))
            .or_else(|| line.strip_prefix("答案:"));
        if let (Some(q), Some(a)) = (pending_q.take(), a.map(str::trim)) {
            out.push(AskAnswerPair {
                question: q,
                answer: a.to_string(),
            });
        }
    }
    out
}

fn looks_like_empty_or_cancel(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("no valid answers")
        || lower.contains("user cancelled")
        || lower.contains("user canceled")
        || lower.contains("user declined")
        || lower.contains("dismissed")
}

fn strip_answer_prefix(text: &str) -> String {
    let trimmed = text.trim();
    // agy 的 ask_question 回执写成 `A1: b.txt`（真实样本 antigravity.1d982f23）：剥掉题号前缀。
    if let Some(rest) = trimmed.strip_prefix('A') {
        if let Some((digits, tail)) = rest.split_once(':') {
            if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
                return tail.trim().to_string();
            }
        }
    }
    for prefix in [
        "User answered:",
        "User answer:",
        "Selected:",
        "Answer:",
        "用户回答：",
        "用户选择：",
    ] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return rest.trim().to_string();
        }
    }
    trimmed.to_string()
}

/// 统一规整一条工具调用的规范名、语义类别、摘要与详情。
///
/// 对话模式（`acp/timeline.rs`）和终端模式（`transcript.rs`）共用这一个入口：
/// 任何新接入的 Agent 只要产出原始工具调用，Meowo MCP 命名、发图、提问语义与 MCP 保护自动生效。
pub fn canonicalize_tool_call(
    name: &mut String,
    kind: &mut ToolKind,
    summary: &mut String,
    detail: &mut Option<ToolDetail>,
    input_json: Option<&str>,
    output_text: Option<&str>,
) {
    // 1. Meowo MCP 工具名归一：`mcp_meowo_*`、`meowo_*`、已知裸名 → `mcp__meowo__*`
    let raw_name = name.clone();
    if let Some(canon) = canonical_meowo_name(name) {
        *name = canon;
    }

    // 2. MCP 工具防误归类：不应落到 Run / Command
    let is_mcp = name.starts_with("mcp__");
    if is_mcp && *kind == ToolKind::Run {
        *kind = ToolKind::Other;
        if matches!(detail, Some(ToolDetail::Command { .. })) {
            *detail = None;
        }
    }

    // 3. Meowo 发图工具统一：kind = Image，从入参（或摘要里的 JSON）补出 detail 与说明。
    if name == MEOWO_SEND_IMAGE {
        *kind = ToolKind::Image;
        if let Some(args) = parse_json_object(input_json).or_else(|| parse_json_object(Some(summary.as_str()))) {
            let (_, img_summary, img_detail) = images::send_image_call(&args);
            if let Some(d) = img_detail {
                *detail = Some(d);
            }
            if !img_summary.is_empty()
                && (summary.is_empty()
                    || summary.starts_with('{')
                    || summary.starts_with("MCP Tool ")
                    || summary == name.as_str()
                    || summary == raw_name.as_str())
            {
                *summary = img_summary;
            }
        }
        return;
    }

    // 4. 内置提问工具统一：kind = Ask，从入参提取题目、从回执（若有）提取问答对。
    if *kind == ToolKind::Ask || is_ask_tool_name(name) {
        *kind = ToolKind::Ask;
        let mut questions = match detail {
            Some(ToolDetail::Ask { questions, .. }) if !questions.is_empty() => questions.clone(),
            _ => Vec::new(),
        };
        if questions.is_empty() {
            if let Some(args) = parse_json_object(input_json).or_else(|| parse_json_object(Some(summary.as_str()))) {
                questions = extract_ask_questions(&args);
            }
        }
        let mut answers = match detail {
            Some(ToolDetail::Ask { answers: Some(answers), .. }) if !answers.is_empty() => answers.clone(),
            _ => Vec::new(),
        };
        if answers.is_empty() {
            if let Some(out) = output_text {
                answers = parse_ask_answers(out, &questions);
            }
        }
        if !questions.is_empty() || !answers.is_empty() {
            *detail = Some(ToolDetail::Ask {
                questions,
                answers: (!answers.is_empty()).then_some(answers),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonicalizes_every_meowo_name_variant() {
        assert_eq!(canonical_meowo_name("mcp__meowo__show_html").as_deref(), Some("mcp__meowo__show_html"));
        assert_eq!(canonical_meowo_name("mcp_meowo_show_html").as_deref(), Some("mcp__meowo__show_html"));
        assert_eq!(canonical_meowo_name("meowo_send_image").as_deref(), Some("mcp__meowo__send_image"));
        assert_eq!(canonical_meowo_name("send_file").as_deref(), Some("mcp__meowo__send_file"));
        assert_eq!(canonical_meowo_name("browser_navigate").as_deref(), Some("mcp__meowo__browser_navigate"));
        assert_eq!(canonical_meowo_name("read_file"), None);
        assert_eq!(canonical_meowo_name("mcp__github__get_issue"), None);
    }

    #[test]
    fn canonicalizes_send_image_from_any_prefix() {
        let mut name = "meowo_send_image".to_string();
        let mut kind = ToolKind::Other;
        let mut summary = "meowo_send_image".to_string();
        let mut detail = None;
        canonicalize_tool_call(
            &mut name,
            &mut kind,
            &mut summary,
            &mut detail,
            Some(r#"{"source":"C:/a.png","caption":"效果图"}"#),
            None,
        );
        assert_eq!(name, "mcp__meowo__send_image");
        assert_eq!(kind, ToolKind::Image);
        assert_eq!(summary, "效果图");
        assert!(matches!(detail, Some(ToolDetail::Image { ref source, ref caption })
            if source == "C:/a.png" && caption.as_deref() == Some("效果图")));
    }

    #[test]
    fn canonicalizes_ask_tools_across_agents() {
        for raw in ["AskUserQuestion", "ask_question", "ask_user_question", "question", "request_user_input"] {
            let mut name = raw.to_string();
            let mut kind = ToolKind::Other;
            let mut summary = String::new();
            let mut detail = None;
            canonicalize_tool_call(
                &mut name,
                &mut kind,
                &mut summary,
                &mut detail,
                Some(r#"{"questions":[{"question":"用哪个方案？","options":[{"label":"A"},{"label":"B"}]}]}"#),
                Some(r#"{"0":"A"}"#),
            );
            assert_eq!(kind, ToolKind::Ask, "{raw}");
            assert!(matches!(
                detail,
                Some(ToolDetail::Ask { ref questions, answers: Some(ref answers) })
                if questions == &["用哪个方案？"] && answers == &[AskAnswerPair { question: "用哪个方案？".into(), answer: "A".into() }]
            ), "{raw}: {detail:?}");
        }
    }

    #[test]
    fn parses_claude_json_and_labeled_ask_answers() {
        let qs = vec!["是否保留 \"旧\" 字段？".to_string(), "版本号".to_string()];
        let claude = r#"Your questions have been answered: "是否保留 "旧" 字段？"="保留", "版本号"="1.0". You can now continue."#;
        let pairs = parse_ask_answers(claude, &qs);
        assert_eq!(pairs.len(), 2);
        assert_eq!(pairs[0].answer, "保留");
        assert_eq!(pairs[1].answer, "1.0");

        let labeled = "Question: 部署到哪？\nAnswer: 生产环境";
        let pairs = parse_ask_answers(labeled, &[]);
        assert_eq!(pairs, vec![AskAnswerPair { question: "部署到哪？".into(), answer: "生产环境".into() }]);

        let single = parse_ask_answers("Selected: 方案二", &["选哪个？".to_string()]);
        assert_eq!(single, vec![AskAnswerPair { question: "选哪个？".into(), answer: "方案二".into() }]);
    }
}

//! codex（OpenAI Codex CLI）会话解析。codex 的 hooks 与 claude 同款：Stop hook 直带
//! `last_assistant_message`（故最近 AI 正文走 hook payload，不在此读），标题靠首条 prompt 命名
//! （rollout 首条 user 文本被 AGENTS.md/指令包裹，不适合当标题）。Stop 不携带模型和思考档，从同一轮记录补。
//!
//! rollout：`{CODEX_HOME 或 ~/.codex}/sessions/<YYYY>/<MM>/<DD>/rollout-<ISO>-<session_uuid>.jsonl`，
//! 每行一个事件 `{type, payload}`。首行 `type=session_meta`；其后 `type=turn_context` 的
//! `payload.model` 即模型（如 "gpt-5.5"），通常在文件靠前（首回合）。

use std::path::{Path, PathBuf};

#[cfg(test)]
use crate::transcript::ChatItem;
use super::exec_script::{output_parts, parse_patch, script_calls, OutputPart};
use crate::transcript::{
    clip_text, ToolDetail, ToolFacts, ToolKind, TranscriptEvent, TranscriptInfo, TranscriptParser,
    TranscriptSpec, TurnError, TurnModel,
};

fn chat_id(prefix: &str, line: &str) -> String {
    let mut hash = crate::codec::FNV1A_OFFSET;
    crate::codec::fnv1a(&mut hash, line.as_bytes());
    format!("codex-{prefix}-{hash:016x}")
}

fn content_text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(parts) => parts
            .iter()
            .filter_map(|part| {
                // 0.148 的 Reasoning.summary_text 是裸字符串数组，消息 content 是对象数组。
                part.as_str().map(str::to_string).or_else(|| {
                    part.get("text")
                        .or_else(|| part.get("input_text"))
                        .or_else(|| part.get("output_text"))
                        .and_then(|text| text.as_str())
                        .map(str::to_string)
                })
            })
            .collect::<Vec<_>>()
            .join(""),
        other => other.to_string(),
    }
}

/// codex 0.148+ 的统一逐项完成事件 `event_msg/item_completed`：老版本的
/// `event_msg/user_message`、`agent_message`、`agent_reasoning` 不再写入 rollout，
/// 用户与 AI 正文只剩这里（`response_item/message` 虽也存一份 assistant 正文，但
/// 与本事件同 id 重复，且其 user 形态裹着 environment_context，维持整体跳过）。
///
/// CommandExecution 与 FileChange 刻意不产出：它们是某次 `custom_tool_call`（exec 脚本）里
/// `exec_command` / `apply_patch` 的子事件，命令、补丁与输出已由主链承载（脚本在
/// [`tool_call_events`] 里解开），再发一遍就是同一件事上屏两次。本机 68 份 rollout 里
/// 每条 FileChange 都有一次脚本内的 apply_patch 对应（1573 次调用、656 条 FileChange）；
/// 反过来不成立——续写段带入的历史只有主链、没有这些子事件，所以主链才是完整的那份。
fn completed_item_events(
    payload: &serde_json::Value,
    timestamp: Option<String>,
    line: &str,
) -> Vec<TranscriptEvent> {
    let Some(item) = payload.get("item") else {
        return Vec::new();
    };
    let kind = item.get("type").and_then(|v| v.as_str()).unwrap_or("");
    // rollout 的 item.id 全局唯一；缺失时退回整行哈希。
    let id = |prefix: &str| {
        item.get("id")
            .and_then(|v| v.as_str())
            .map(|i| format!("codex-{prefix}-{i}"))
            .unwrap_or_else(|| chat_id(prefix, line))
    };
    match kind {
        "UserMessage" => {
            let text = item.get("content").map(content_text).unwrap_or_default();
            (!text.trim().is_empty())
                .then(|| TranscriptEvent::UserMessage {
                    id: id("user"),
                    timestamp,
                    text,
                    interjected: false,
                    // 回合进行中用户又发的话，codex 不另起回合：这条记录带的 turn_id 与该回合
                    // 第一条用户消息相同（本机 98 份 rollout 里 15 条回合中途的用户消息都是，
                    // 例：01a13d51 那份的 1962、1966 行与回合 01a13e4c 同号）。把它交给前端判
                    // 回合边界。不标 interjected：codex 的回溯把插话也算一轮（见 chat_line_mark），
                    // 标了撤回会数错轮数。老版本的 `event_msg/user_message` 没有这个字段。
                    turn_id: payload
                        .get("turn_id")
                        .and_then(|v| v.as_str())
                        .map(str::to_string),
                })
                .into_iter()
                .collect()
        }
        "AgentMessage" => {
            let text = item.get("content").map(content_text).unwrap_or_default();
            (!text.trim().is_empty())
                .then(|| TranscriptEvent::AssistantMessage {
                    id: id("assistant"),
                    timestamp,
                    text,
                })
                .into_iter()
                .collect()
        }
        "Reasoning" => {
            // 0.148 的思考多为 encrypted_content（summary_text/raw_content 皆空），
            // 只在真有可读摘要时上屏。
            let text = item
                .get("summary_text")
                .map(content_text)
                .filter(|t| !t.trim().is_empty())
                .or_else(|| item.get("raw_content").map(content_text))
                .unwrap_or_default();
            (!text.trim().is_empty())
                .then(|| TranscriptEvent::Reasoning {
                    id: id("reasoning"),
                    timestamp,
                    text,
                })
                .into_iter()
                .collect()
        }
        // 0.148 起压缩不再写 `event_msg/context_compacted`，改写 `compacted` +
        // `item_completed/ContextCompaction` + `response_item/compaction` 三行（本机 0.162.1
        // rollout 各 4/4/5 次，context_compacted 0 次；research-cli-drift X3，2026-11-12）。
        // 只认 ContextCompaction：`compacted` 在 0.144 与 context_compacted 成对出现（各 25 次），
        // 认它会让老会话每次压缩出两条分隔；`response_item/compaction` 还会出现在续写段开头
        // （ordinal 1，带入的旧压缩），不是这一刻发生的压缩。
        "SubAgentActivity" => super::subagents::activity_events(item, timestamp),
        "ContextCompaction" => vec![TranscriptEvent::Metadata {
            id: id("compact"),
            timestamp,
            kind: "compact".into(),
            compaction: None,
        }],
        _ => Vec::new(),
    }
}

/// `turn_context.approval_policy` → 审批维度的模式值。
///
/// 0.162.1 及以前是字符串（`never` / `on-request` / `untrusted`）。0.163.0 起默认启动写成对象
/// `{"granular":{"sandbox_approval":false,"rules":false,"skill_approval":false,
/// "request_permissions":true,"mcp_elicitations":true}}`（本机 0.163.0 与 0.166.0 rollout 的
/// turn_context 共 11 份全是这个形态；codex.exe 里枚举为 UnlessTrusted/OnRequest/Granular/Never；
/// research-cli-drift X4，2026-11-12）。按 `as_str` 取会落空，按钮退回显示维度名。
/// 五个开关全开等于「按需审批」，全关等于「从不询问」，其余如实报 `granular`（分类审批）。
/// rollout 的审批策略 + 沙箱类型 → 权限档 id（codex 插件 launch_options 的 approval 栏）。
/// 宿主读会话当前设置时也用它换成同一套 id。
/// 沙箱类型在 rollout 里是 kebab（`workspace-write`），在 app-server 里是驼峰（`workspaceWrite`），都认。
pub fn permission_tier(
    approval: Option<&str>,
    sandbox: Option<&str>,
    reviewer: Option<&str>,
) -> Option<&'static str> {
    let sandbox: String = sandbox?
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();
    match sandbox.as_str() {
        "readonly" => Some("readOnly"),
        "dangerfullaccess" => Some("yolo"),
        "workspacewrite" if approval == Some("on-request") => Some(
            if matches!(reviewer, Some("auto_review" | "guardian_subagent")) {
                "approveForMe"
            } else {
                "ask"
            },
        ),
        _ => None,
    }
}

fn approval_mode(policy: &serde_json::Value) -> Option<&str> {
    if let Some(name) = policy.as_str() {
        return Some(name);
    }
    let flags = policy.get("granular")?.as_object()?;
    let values: Vec<bool> = flags
        .values()
        .filter_map(serde_json::Value::as_bool)
        .collect();
    Some(if !values.is_empty() && values.iter().all(|v| *v) {
        "on-request"
    } else if !values.is_empty() && values.iter().all(|v| !*v) {
        "never"
    } else {
        "granular"
    })
}

/// 回合收尾带的错误（`task_complete.error`）。时间线的错误卡与会话级「出错」状态
/// （侧栏、灵动岛、通知，见 [`CodexParser`]）都从这里取，两处不会各说各话。
fn turn_error(payload: &serde_json::Value) -> Option<TurnError> {
    let error = payload.get("error").filter(|e| !e.is_null())?;
    let info = error
        .get("codex_error_info")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let text = error
        .get("message")
        .and_then(|v| v.as_str())
        .unwrap_or(info)
        .to_string();
    if text.trim().is_empty() {
        return None;
    }
    let label = if info == "unauthorized" {
        "需要重新登录"
    } else {
        "回合出错"
    };
    Some(TurnError {
        label: label.into(),
        raw: text,
        fingerprint: format!("codex:{label}"),
    })
}

/// 摘要上限（字符），与 claude / opencode 同值。
const SUMMARY_MAX_CHARS: usize = 800;

/// 命令行实参：字符串原样；数组形态（老版本 `["bash","-lc","…"]`、`["pwsh","-Command","…"]`）
/// 取真正的命令那一段，其余形态用空格拼起来。
fn command_text(value: &serde_json::Value) -> Option<String> {
    if let Some(text) = value.as_str() {
        return Some(text.to_string());
    }
    let parts: Vec<&str> = value.as_array()?.iter().filter_map(|v| v.as_str()).collect();
    match parts.as_slice() {
        [] => None,
        [_, flag, script] if matches!(*flag, "-lc" | "-c" | "-Command" | "/c") => {
            Some((*script).to_string())
        }
        parts => Some(parts.join(" ")),
    }
}

/// Meowo 发图工具在 codex 里的全名（MCP 工具 = `mcp__<服务器>__<工具>`）。
const CODEX_SEND_IMAGE: &str = "mcp__meowo__send_image";

/// 一次工具调用 → 语义类别、摘要与结构化详情。`name` 是脚本里 `tools.<name>` 的名字，
/// 或直接调用（老版本、协作类工具）的函数名；`arg` 是它的实参。
/// 表里没有的工具为 Other：协作类的 wait_agent / list_agents / interrupt_agent / send_message
/// 不是「派出子任务」，此前因为名字里有 agent 被前端算进「已派出 N 个子任务」。
fn describe_tool(name: &str, arg: &serde_json::Value) -> (ToolKind, String, Option<ToolDetail>) {
    let text = |key: &str| arg.get(key).and_then(|v| v.as_str()).map(str::to_string);
    match name {
        "exec_command" | "shell_command" | "shell" | "local_shell" | "container.exec" => {
            let command = arg
                .get("cmd")
                .or_else(|| arg.get("command"))
                .and_then(command_text);
            match command {
                Some(command) => (
                    ToolKind::Run,
                    clip_text(&command, SUMMARY_MAX_CHARS),
                    Some(ToolDetail::Command {
                        command,
                        description: None,
                    }),
                ),
                None => (ToolKind::Run, String::new(), None),
            }
        }
        "apply_patch" => {
            let patch = arg
                .as_str()
                .map(str::to_string)
                .or_else(|| text("patch"))
                .or_else(|| text("input"))
                .unwrap_or_default();
            let files = parse_patch(&patch);
            let summary = clip_text(
                &files
                    .iter()
                    .map(|file| file.path.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
                SUMMARY_MAX_CHARS,
            );
            // 只新建文件的补丁是「写入」，其余是「编辑」。
            let kind = if !files.is_empty() && files.iter().all(|file| file.op == "add") {
                ToolKind::Write
            } else {
                ToolKind::Edit
            };
            (
                kind,
                summary,
                (!files.is_empty()).then_some(ToolDetail::Patch { files }),
            )
        }
        "web__run" | "web_search" | "web.run" => {
            let list = |key: &str, field: &str| -> Vec<String> {
                arg.get(key)
                    .and_then(|v| v.as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(|item| item.get(field).and_then(|v| v.as_str()))
                    .map(str::to_string)
                    .collect()
            };
            // open 的 ref_id 可以是地址，也可以是上一次结果的引用号（turn6view0），后者不是地址。
            let urls: Vec<String> = list("open", "ref_id")
                .into_iter()
                .filter(|url| url.contains("://"))
                .collect();
            let mut queries = list("search_query", "q");
            queries.extend(text("query"));
            let total = urls.len() + queries.len();
            let url = urls.into_iter().next();
            let query = queries.into_iter().next();
            let summary = url.clone().or_else(|| query.clone()).unwrap_or_default();
            (
                ToolKind::Web,
                clip_text(&summary, SUMMARY_MAX_CHARS),
                (total > 0).then_some(ToolDetail::Web {
                    url,
                    query,
                    more: total.saturating_sub(1) as u32,
                }),
            )
        }
        "view_image" => match text("path") {
            Some(path) => (
                ToolKind::Read,
                path.clone(),
                Some(ToolDetail::Read {
                    path,
                    offset: None,
                    limit: None,
                }),
            ),
            None => (ToolKind::Read, String::new(), None),
        },
        // Meowo 的发图工具：脚本里是 `tools.mcp__meowo__send_image(…)`，直接调用时由
        // tool_call_events 把命名空间 `mcp__meowo` 拼回同一个全名。
        CODEX_SEND_IMAGE => crate::images::send_image_call(arg),
        "update_plan" => (
            ToolKind::Todo,
            clip_text(&text("explanation").unwrap_or_default(), SUMMARY_MAX_CHARS),
            None,
        ),
        // 派出子代理：任务正文（message）在 rollout 里是加密串，只有任务名可读。
        "spawn_agent" => (
            ToolKind::Agent,
            text("task_name")
                .or_else(|| text("agent_type"))
                .unwrap_or_default(),
            None,
        ),
        _ => (ToolKind::Other, other_summary(arg), None),
    }
}

/// 未归类工具的摘要：先取能认出对象的那个入参，再退回整包入参。协作类工具的 `message`
/// 是加密串（`gAAAA…`），显示出来只是一屏乱码，去掉。
fn other_summary(arg: &serde_json::Value) -> String {
    const KEYS: [&str; 7] = ["target", "task_name", "cell_id", "path", "name", "query", "url"];
    if let Some(text) = KEYS
        .iter()
        .find_map(|key| arg.get(key).and_then(|v| v.as_str()))
    {
        return clip_text(text, SUMMARY_MAX_CHARS);
    }
    match arg {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(text) => clip_text(text.trim(), SUMMARY_MAX_CHARS),
        serde_json::Value::Object(map) => {
            let readable: serde_json::Map<String, serde_json::Value> = map
                .iter()
                .filter(|(_, value)| !value.as_str().is_some_and(|s| s.starts_with("gAAAA")))
                // 输出预算、轮询间隔这类参数不说明「在干什么」。
                .filter(|(key, _)| {
                    !matches!(
                        key.as_str(),
                        "yield_time_ms" | "max_output_tokens" | "max_tokens" | "timeout_ms"
                    )
                })
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            if readable.is_empty() {
                String::new()
            } else {
                clip_text(
                    &serde_json::Value::Object(readable).to_string(),
                    SUMMARY_MAX_CHARS,
                )
            }
        }
        other => clip_text(&other.to_string(), SUMMARY_MAX_CHARS),
    }
}

/// `response_item/function_call`（直接调用）与 `custom_tool_call`（exec 脚本）→ 工具调用。
///
/// 脚本里有几个 `tools.<name>(…)` 就产出几条，id 是 `<call_id>#<序号>`，与回执一侧
/// [`tool_result_events`] 的分段约定一致（见 exec_script 模块头）。脚本里一个工具调用都
/// 认不出时（纯计算的脚本、认不得的写法）退回一条，摘要是脚本原文。
fn tool_call_events(
    payload: &serde_json::Value,
    scripted: bool,
    timestamp: Option<String>,
    line: &str,
) -> Vec<TranscriptEvent> {
    let name = payload
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("tool");
    // 0.16x 起直接调用带命名空间（`"namespace":"collaboration"`、MCP 是 `mcp__<服务器>`）：
    // MCP 工具拼回 `mcp__<服务器>__<工具>`，与脚本里的 `tools.mcp__…` 同一个名字。
    let qualified = payload
        .get("namespace")
        .and_then(|v| v.as_str())
        .filter(|ns| ns.starts_with("mcp__") && !name.starts_with(ns))
        .map(|ns| format!("{ns}__{name}"));
    let name = qualified.as_deref().unwrap_or(name);
    let call_id = payload
        .get("call_id")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| chat_id("tool", line));
    let raw = payload
        .get("arguments")
        .or_else(|| payload.get("input"))
        .map(content_text)
        .unwrap_or_default();
    let call = |id: String, name: &str, arg: &serde_json::Value| {
        let (kind, summary, detail) = describe_tool(name, arg);
        TranscriptEvent::ToolCall {
            id,
            timestamp: timestamp.clone(),
            name: name.to_string(),
            kind,
            summary,
            // 派出子代理：与 claude、kimi 同一个子任务块（开始、结局、过程见 subagents.rs）。
            subagent: (name == "spawn_agent").then(|| super::subagents::spawn_ref(arg)),
            detail,
            plan: None,
        }
    };
    if !scripted {
        // 直接调用的实参是一段 JSON 文本。
        let arg = serde_json::from_str::<serde_json::Value>(&raw)
            .unwrap_or(serde_json::Value::String(raw));
        return vec![call(call_id, name, &arg)];
    }
    if name != "exec" {
        // 老版本不走脚本的自定义工具（apply_patch 直接带补丁文本）。
        return vec![call(
            format!("{call_id}#0"),
            name,
            &serde_json::Value::String(raw),
        )];
    }
    let calls = script_calls(&raw);
    if calls.is_empty() {
        return vec![TranscriptEvent::ToolCall {
            id: format!("{call_id}#0"),
            timestamp,
            name: name.to_string(),
            kind: ToolKind::Other,
            summary: clip_text(raw.trim(), SUMMARY_MAX_CHARS),
            subagent: None,
            detail: None,
            plan: None,
        }];
    }
    calls
        .iter()
        .enumerate()
        .map(|(index, script_call)| {
            call(
                format!("{call_id}#{index}"),
                &script_call.name,
                &script_call.arg,
            )
        })
        .collect()
}

/// 回执里的一张内嵌图 → 持久目录里的副本。三种形态（本机 rollout 与 0.169 源码）：
/// - MCP 工具直接调用：`{"type":"image","data":<base64>,"mimeType":…}`（或 `source.data`）；
/// - `view_image` 与脚本里 `image(…)`：`{"type":"input_image","image_url":"data:image/png;base64,…"}`
///   （本机 2026-07-13 rollout 实样，代码模式里调 view_image）。
///
/// 声明的类型不可信，落盘前按文件头判断（images 模块）；落在 `images/tool/`，按内容哈希命名。
fn output_image(part: &serde_json::Value) -> Option<String> {
    let path = match part.get("type").and_then(|v| v.as_str()) {
        Some("image") => {
            let source = part.get("source").unwrap_or(part);
            crate::images::store_tool_base64(source.get("data")?.as_str()?)
        }
        Some("input_image") => {
            let url = part
                .get("image_url")
                .and_then(|u| u.as_str().or_else(|| u.get("url").and_then(|v| v.as_str())))?;
            crate::images::store_tool_data_url(url)
        }
        _ => None,
    }?;
    Some(crate::images::image_ref_line(&path))
}

/// 回执有时是 JSON 文本（老版本把 content 数组序列化成字符串）：解析出来再看。
fn output_items(output: &serde_json::Value) -> Option<serde_json::Value> {
    match output {
        serde_json::Value::String(raw) => serde_json::from_str::<serde_json::Value>(raw).ok(),
        _ => None,
    }
}

/// 直接调用的回执里有图：返回（文字, 引用行）。没有图返回 None，回执照常处理。
fn browser_mcp_media(output: &serde_json::Value, _base_id: &str) -> Option<(String, Vec<String>)> {
    let owned = output_items(output);
    let output = owned.as_ref().unwrap_or(output);
    let parts = output.as_array().or_else(|| output.get("content").and_then(|v| v.as_array()))?;
    let images: Vec<String> = parts.iter().filter_map(output_image).collect();
    if images.is_empty() { return None; }
    let text = parts.iter().filter_map(|part| part.get("text").or_else(|| part.get("output_text")).and_then(|v| v.as_str())).collect::<Vec<_>>().join("\n");
    Some((text, images))
}

/// 脚本回执里的图（`image(…)` 输出的 input_image）：引用行列表，按出现顺序。
fn script_images(output: &serde_json::Value) -> Vec<String> {
    let owned = output_items(output);
    let output = owned.as_ref().unwrap_or(output);
    output
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(output_image)
        .collect()
}

/// 脚本把发图回执当 JSON 输出时（`text(await tools.mcp__meowo__send_image(…))`），引用行被
/// 转义在字符串里（`\\n[Image: source: C:\\\\…]`），前端认不出。把每个引用行还原成独立一行补在后面。
fn unescaped_image_refs(text: &str) -> Vec<String> {
    const OPEN: &str = "[Image: source: ";
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(OPEN) {
        let after = &rest[at + OPEN.len()..];
        let Some(end) = after.find(']') else { break };
        let raw = &after[..end];
        rest = &after[end..];
        if raw.contains('\n') || raw.contains('"') {
            continue;
        }
        let line = format!("{OPEN}{}]", raw.replace("\\\\", "\\"));
        if !text.lines().any(|l| l.trim() == line) && !out.contains(&line) {
            out.push(line);
        }
    }
    for open in SUMMARY_LINES {
        if let Some(line) = unescaped_summary(text, open) {
            out.push(line);
        }
    }
    out
}

/// 回执里一行 JSON 摘要的开头：对照（compare_images）、方案卡（offer_choices）、交文件（send_file）、提醒（notify_user）、表单（ask_form）、视图卡（show_html）、可复制卡（show_copyable）、事项。
const SUMMARY_LINES: [&str; 8] = ["[Image compare: ", "[Choices: ", "[File: ", "[Notify: ", "[Form: ", "[View: ", "[Copy: ", "[Item: "];

/// 摘要行 `[Image compare: {JSON}]`、`[Choices: {JSON}]` 被当成 JSON 字符串输出时，里面的引号和
/// 反斜杠都多了一层转义。按 JSON 字符串的规则还原一次，还原出来是合法 JSON 对象才补回去。
/// 结尾逐个试 `}]`：方案卡的摘要里有选项数组，第一个 `}]` 是数组的结尾，不是整行的。
fn unescaped_summary(text: &str, open: &str) -> Option<String> {
    if text.lines().any(|l| l.trim().starts_with(open)) {
        return None;
    }
    let at = text.find(open)?;
    let after = &text[at + open.len()..];
    after.match_indices("}]").find_map(|(end, _)| {
        let escaped = &after[..end + 1];
        let json: String = serde_json::from_str(&format!("\"{escaped}\"")).ok()?;
        serde_json::from_str::<serde_json::Value>(&json).ok()?.as_object()?;
        Some(format!("{open}{json}]"))
    })
}

fn append_lines(text: &mut String, lines: impl IntoIterator<Item = String>) {
    for line in lines {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&line);
    }
}

/// 工具回执。脚本回执按 `text()` 分段，第 i 段挂到 `<call_id>#<i>`；直接调用的回执并成一条。
/// 失败的来源有三个：行上的 `is_error`（新版恒无）、脚本状态头 `Script failed`、命令结果里
/// 的非零退出码——此前只看第一个，失败的命令从不标红（走查 A2）。
fn tool_result_events(
    payload: &serde_json::Value,
    scripted: bool,
    timestamp: Option<String>,
    line: &str,
) -> Vec<TranscriptEvent> {
    let call_id = payload
        .get("call_id")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let flagged = payload
        .get("is_error")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let parts = output_parts(payload.get("output").unwrap_or(&serde_json::Value::Null));
    let result = |id: String, tool_call_id: Option<String>, part: OutputPart| {
        TranscriptEvent::ToolResult {
            id,
            timestamp: timestamp.clone(),
            tool_call_id,
            text: part.text,
            is_error: part.is_error || flagged,
            // codex 没有带侧车流的子任务（见 mod.rs 的 subagents 说明）。
            subagent: None,
            patch: None,
            facts: ToolFacts {
                exit_code: part.exit_code,
                count: None,
                interrupted: part.interrupted,
            },
        }
    };
    let base = chat_id("result", line);
    if !scripted {
        if let Some((plain, images)) = browser_mcp_media(payload.get("output").unwrap_or(&serde_json::Value::Null), &base) {
            let mut text = plain;
            for image in images {
                if !text.is_empty() { text.push('\n'); }
                text.push_str(&image);
            }
            let merged = OutputPart {
                text,
                exit_code: parts.iter().rev().find_map(|part| part.exit_code),
                is_error: parts.iter().any(|part| part.is_error),
                interrupted: parts.iter().any(|part| part.interrupted),
            };
            return vec![result(base, call_id, merged)];
        }
    }
    if scripted {
        let mut parts = parts;
        for part in parts.iter_mut() {
            let refs = unescaped_image_refs(&part.text);
            append_lines(&mut part.text, refs);
        }
        // 脚本里 image(…) 输出的图没有和哪次 tools.* 调用绑定：挂到最后一段（脚本通常先调
        // view_image / 截图，再把结果 image() 出来；一张图都不丢是第一位的）。
        let images = script_images(payload.get("output").unwrap_or(&serde_json::Value::Null));
        if let Some(last) = parts.last_mut() {
            append_lines(&mut last.text, images);
        }
        return parts
            .into_iter()
            .enumerate()
            .map(|(index, part)| {
                result(
                    if index == 0 {
                        base.clone()
                    } else {
                        format!("{base}-{index}")
                    },
                    call_id.as_ref().map(|id| format!("{id}#{index}")),
                    part,
                )
            })
            .collect();
    }
    let merged = OutputPart {
        text: parts
            .iter()
            .map(|part| part.text.as_str())
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        exit_code: parts.iter().rev().find_map(|part| part.exit_code),
        is_error: parts.iter().any(|part| part.is_error),
        interrupted: parts.iter().any(|part| part.interrupted),
    };
    vec![result(base, call_id, merged)]
}

pub(super) fn parse_transcript_events(line: &str) -> Vec<TranscriptEvent> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
        return Vec::new();
    };
    let timestamp = value
        .get("timestamp")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let payload = value.get("payload").unwrap_or(&value);
    let outer = value.get("type").and_then(|v| v.as_str()).unwrap_or("");
    let kind = payload.get("type").and_then(|v| v.as_str()).unwrap_or("");
    match (outer, kind) {
        ("event_msg", "user_message") => {
            let text = payload.get("message").map(content_text).unwrap_or_default();
            (!text.trim().is_empty())
                .then(|| TranscriptEvent::UserMessage {
                    id: chat_id("user", line),
                    timestamp,
                    text,
                    interjected: false,
                    turn_id: None,
                })
                .into_iter()
                .collect()
        }
        ("event_msg", "agent_message") => {
            let text = payload.get("message").map(content_text).unwrap_or_default();
            (!text.trim().is_empty())
                .then(|| TranscriptEvent::AssistantMessage {
                    id: chat_id("assistant", line),
                    timestamp,
                    text,
                })
                .into_iter()
                .collect()
        }
        ("event_msg", "agent_reasoning") => {
            let text = payload
                .get("text")
                .or_else(|| payload.get("message"))
                .map(content_text)
                .unwrap_or_default();
            (!text.trim().is_empty())
                .then(|| TranscriptEvent::Reasoning {
                    id: chat_id("reasoning", line),
                    timestamp,
                    text,
                })
                .into_iter()
                .collect()
        }
        ("response_item", "reasoning") => {
            let text = payload
                .get("summary")
                .or_else(|| payload.get("content"))
                .or_else(|| payload.get("text"))
                .map(content_text)
                .unwrap_or_default();
            (!text.trim().is_empty())
                .then(|| TranscriptEvent::Reasoning {
                    id: chat_id("reasoning", line),
                    timestamp,
                    text,
                })
                .into_iter()
                .collect()
        }
        ("response_item", "function_call") | ("response_item", "custom_tool_call") => {
            tool_call_events(payload, kind == "custom_tool_call", timestamp, line)
        }
        ("response_item", "function_call_output")
        | ("response_item", "custom_tool_call_output") => {
            tool_result_events(payload, kind == "custom_tool_call_output", timestamp, line)
        }
        // 用户按 Esc 打断回合（本机 68 份 rollout 里 64 次）。画成与 claude 同款的中断分隔条。
        ("event_msg", "turn_aborted") => vec![TranscriptEvent::Metadata {
            id: chat_id("interrupted", line),
            timestamp,
            kind: "interrupted".into(),
            compaction: None,
        }],
        ("event_msg", "item_completed") => completed_item_events(payload, timestamp, line),
        // 回合收尾带错误（如 unauthorized：refresh token 被吊销）：终端里满屏红字，
        // 对话窗此前却一片空白——这是 rollout 里唯一的回合级错误信号。
        ("event_msg", "task_complete") => turn_error(payload)
            .map(|error| TranscriptEvent::TurnError {
                id: chat_id("error", line),
                timestamp,
                label: error.label,
                text: error.raw,
            })
            .into_iter()
            .collect(),
        ("event_msg", "context_compacted") => vec![TranscriptEvent::Metadata {
            id: chat_id("compact", line),
            timestamp,
            kind: "compact".into(),
            compaction: None,
        }],
        _ => Vec::new(),
    }
}

/// `event_msg/item_completed` 的 `CommandExecution`：一条命令跑完了，带退出码。
///
/// 它不上屏（命令与输出已由主链的 exec 脚本承载，见 [`completed_item_events`]），但脚本只打印
/// `r.output` 时主链回执里没有退出码，要靠它补（规则见 `transcript::ExitJoin`）。
/// 本机 0.148 起的 30 份 rollout、2837 条记录（2026-11-14）：`command` 是
/// `[shell, "-Command", 命令原文]`（2702 条）或 `[shell, "-NoProfile", "-Command", 命令原文]`
/// （135 条，调用带 `login:false` 时），命令原文恒在最后一项；`exit_code` 与 `duration` 恒有；
/// 较新的版本在 payload 上另有 `started_at_ms`。只按需要的字段反序列化——`aggregated_output`
/// 可以有几百 KB。
/// MCP 工具调用的完整结果旁路记录（`event_msg/item_completed/McpToolCall`）里的图片引用行。
///
/// 代码模式下 MCP 工具是在 exec 脚本里 `await tools.mcp__<服务器>__<工具>(…)` 调的，结果交给
/// 脚本；脚本不 `text()` / `image()` 输出时，`custom_tool_call_output` 里只有一行状态头，发图
/// 回执的引用行、截图都看不到。这条旁路记录（0.169.0 真机：落在调用行与回执行之间，带 server、
/// tool、arguments、完整 result 与 started_at_ms，但没有 call_id）补上它：读取层按工具全名与
/// 时序对回调用（见 transcript.rs 的 ExitJoin）。结果里的引用行原样取，内嵌图落进持久目录。
fn mcp_side_images(line: &str) -> Option<crate::transcript::ToolSideImages> {
    if !line.contains("\"McpToolCall\"") {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    if value.get("type").and_then(|v| v.as_str()) != Some("event_msg") {
        return None;
    }
    let payload = value.get("payload")?;
    if payload.get("type").and_then(|v| v.as_str()) != Some("item_completed") {
        return None;
    }
    let item = payload.get("item")?;
    if item.get("type").and_then(|v| v.as_str()) != Some("McpToolCall") {
        return None;
    }
    let server = item.get("server")?.as_str()?;
    let tool = item.get("tool")?.as_str()?;
    let mut refs = Vec::new();
    for part in item.pointer("/result/content").and_then(|v| v.as_array()).into_iter().flatten() {
        if let Some(text) = part.get("text").and_then(|v| v.as_str()) {
            refs.extend(
                text.lines()
                    .map(str::trim)
                    // 对照、方案卡的摘要行（`[Image compare: {…}]`、`[Choices: {…}]`）也带上：前端靠它画卡片。
                    .filter(|l| (l.starts_with("[Image: source: ") || SUMMARY_LINES.iter().any(|open| l.starts_with(open))) && l.ends_with(']'))
                    .map(str::to_string),
            );
        } else if let Some(line) = output_image(part) {
            refs.push(line);
        }
    }
    if refs.is_empty() {
        return None;
    }
    Some(crate::transcript::ToolSideImages {
        tool: format!("mcp__{server}__{tool}"),
        refs,
        started_ms: payload.get("started_at_ms").and_then(|v| v.as_i64()),
    })
}

fn command_exit(line: &str) -> Option<crate::transcript::CommandExit> {
    #[derive(serde::Deserialize)]
    struct Line<'a> {
        #[serde(default, borrow)]
        timestamp: Option<std::borrow::Cow<'a, str>>,
        #[serde(rename = "type", borrow)]
        outer: std::borrow::Cow<'a, str>,
        payload: Payload<'a>,
    }
    #[derive(serde::Deserialize)]
    struct Payload<'a> {
        #[serde(rename = "type", borrow)]
        kind: std::borrow::Cow<'a, str>,
        #[serde(default)]
        started_at_ms: Option<i64>,
        item: Item<'a>,
    }
    #[derive(serde::Deserialize)]
    struct Item<'a> {
        #[serde(rename = "type", borrow)]
        kind: std::borrow::Cow<'a, str>,
        #[serde(default)]
        command: serde_json::Value,
        #[serde(default)]
        exit_code: Option<i64>,
        #[serde(default)]
        duration: Option<Duration>,
    }
    #[derive(serde::Deserialize)]
    struct Duration {
        #[serde(default)]
        secs: i64,
        #[serde(default)]
        nanos: i64,
    }
    if !line.contains("\"CommandExecution\"") {
        return None;
    }
    let record: Line = serde_json::from_str(line).ok()?;
    if record.outer != "event_msg"
        || record.payload.kind != "item_completed"
        || record.payload.item.kind != "CommandExecution"
    {
        return None;
    }
    let item = record.payload.item;
    let exit_code = item.exit_code?.clamp(i32::MIN as i64, i32::MAX as i64) as i32;
    // 开始时刻：payload 直接给了就用，否则用落盘时刻减去耗时。
    let started_ms = record.payload.started_at_ms.or_else(|| {
        let finished = crate::transcript::epoch_millis(record.timestamp.as_deref()?)?;
        let duration = item.duration.as_ref()?;
        Some(finished - duration.secs * 1000 - duration.nanos / 1_000_000)
    });
    Some(crate::transcript::CommandExit {
        command: executed_command(&item.command)?,
        exit_code,
        started_ms,
    })
}

/// CommandExecution 的 `command` 数组里真正执行的那段命令原文：紧跟在 shell 的「执行这段命令」
/// 开关（`-Command` / `-lc` / `-c` / `/c`）后面的最后一项。认不出这个形态就不取——拿整个数组
/// 拼起来的串去和调用实参比只会对不上，不如明说拿不到。
fn executed_command(value: &serde_json::Value) -> Option<String> {
    let parts = value.as_array()?;
    let (script, head) = parts.split_last()?;
    let flag = head.last()?.as_str()?;
    (head.len() >= 2 && matches!(flag, "-lc" | "-c" | "-Command" | "/c"))
        .then(|| script.as_str().map(str::to_string))
        .flatten()
}

#[cfg(test)]
fn parse_chat_items(line: &str) -> Vec<ChatItem> {
    parse_transcript_events(line)
        .into_iter()
        .map(ChatItem::from)
        .collect()
}

/// codex 的增量分析：会话级出错、用量和最近一轮的模型设置。
///
/// 为什么要有它：回合出错（`task_complete.error`，如 refresh token 被吊销）在时间线里是
/// 一张红色错误卡，可侧栏状态、灵动岛与通知读的是分析口径——此前这里是空解析器，
/// 同一个会话对话里报错、侧栏却写着「等待输入」，也不弹出错通知（走查 A8）。
/// 错误的判据与时间线共用 [`turn_error`]。新回合开始（`task_started`）即清掉。
/// 标题、预览、上下文用量仍不从 rollout 取（标题走 session_index，见 resolve_title）。
#[derive(Default)]
struct CodexParser {
    error: Option<TurnError>,
    turn_model: Option<TurnModel>,
    /// rollout 里 `token_count.info.total_token_usage` 是 codex 自己记的累计值，取最新一条。
    tokens: Option<crate::transcript::TokenTotals>,
    /// 上一条 token_count 的累计值：codex 每次调用后重报一遍累计，相邻两条相减才是这一次的用量。
    last_total: [u64; 4],
    /// 每次调用的用量按时间分桶。
    timeline: crate::transcript::TokenTimeline,
    /// 最近一条 session_meta 的线程 id。fork 出来的会话日志前面拼着父会话的前缀（lineage.rs），
    /// 线程 id 一变，之前的调用就是父会话的，已经记在父会话名下。
    thread_id: Option<String>,
    /// 刚换到新线程、还没见到它的第一次调用：这一次按 `last_token_usage` 记，
    /// 因为 fork 的首个累计值里含着父会话的全部用量。
    thread_started: bool,
}

impl TranscriptParser for CodexParser {
    fn exact_token_times(&mut self) {
        self.timeline = crate::transcript::TokenTimeline::exact();
    }
    fn fold_line(&mut self, line: &str) {
        // 先按字面量筛，免得每行整解析一次 JSON（rollout 动辄十几 MB）。
        if line.contains("\"token_count\"") {
            self.fold_token_count(line);
            return;
        }
        // session_meta 首行动辄上百 KB（带整份 base_instructions）：只看行首确认类型。
        // 不按紧凑格式比 `"type":"session_meta"`：别的写法（冒号后带空格）也得认，类型在解析后再核对。
        if line.get(..160).unwrap_or(line).contains("\"session_meta\"") {
            self.fold_session_meta(line);
            return;
        }
        if line.contains("\"turn_context\"") {
            if let Some(turn) = turn_model(line) {
                self.turn_model = Some(turn);
                return;
            }
        }
        if !line.contains("\"task_complete\"") && !line.contains("\"task_started\"") {
            return;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            return;
        };
        if value.get("type").and_then(|v| v.as_str()) != Some("event_msg") {
            return;
        }
        let Some(payload) = value.get("payload") else {
            return;
        };
        match payload.get("type").and_then(|v| v.as_str()) {
            Some("task_started") => self.error = None,
            Some("task_complete") => self.error = turn_error(payload),
            _ => {}
        }
    }

    fn to_info(&self) -> TranscriptInfo {
        TranscriptInfo {
            error: self.error.clone(),
            turn_model: self.turn_model.clone(),
            tokens: self.tokens.filter(|t| !t.is_empty()),
            token_timeline: self.timeline.clone(),
            ..TranscriptInfo::default()
        }
    }
}

impl CodexParser {
    /// `input_tokens` 已含读缓存与写缓存；拆成三份，未缓存输入 = 总输入 − 读 − 写。
    fn fold_session_meta(&mut self, line: &str) {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            return;
        };
        if value.get("type").and_then(|v| v.as_str()) != Some("session_meta") {
            return;
        }
        let Some(id) = value.pointer("/payload/id").and_then(|v| v.as_str()) else {
            return;
        };
        // 回溯续写段的 session_meta 沿用同一个线程 id，前面的历史就是这个会话自己的，照旧累计。
        if self.thread_id.as_deref().is_some_and(|prev| prev != id) {
            self.timeline.clear();
            self.turn_model = None;
            self.thread_started = true;
        } else if self.thread_id.is_none() && value.pointer("/payload/forked_from_id").is_some_and(|v| !v.is_null()) {
            // 没拼父会话前缀的 fork：首个累计值同样含着父会话的用量。
            self.thread_started = true;
        }
        self.thread_id = Some(id.to_string());
    }

    fn fold_token_count(&mut self, line: &str) {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            return;
        };
        let Some(info) = value
            .get("payload")
            .filter(|p| p.get("type").and_then(|v| v.as_str()) == Some("token_count"))
            .and_then(|p| p.get("info"))
            .filter(|i| !i.is_null())
        else {
            return;
        };
        let read = |usage: Option<&serde_json::Value>| -> Option<[u64; 4]> {
            let u = usage?;
            let g = |k: &str| u.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
            let (input, cached, write) = (g("input_tokens"), g("cached_input_tokens"), g("cache_write_input_tokens"));
            Some([input.saturating_sub(cached + write), cached, write, g("output_tokens")])
        };
        let Some(total) = read(info.get("total_token_usage")) else {
            return;
        };
        let mut tokens = crate::transcript::TokenTotals {
            input: total[0],
            cache_read: total[1],
            cache_write: total[2],
            output: total[3],
            ..Default::default()
        };
        tokens.last_prompt = read(info.get("last_token_usage")).map_or(0, |l| l[0] + l[1] + l[2]);
        tokens.last_call_ms = value
            .get("timestamp")
            .and_then(|x| x.as_str())
            .and_then(crate::codec::iso8601_to_unix_ms);
        // 同一累计值会重报（回合结束、限额刷新各报一次），相减为 0 不记；累计变小只会是换了计数起点，
        // 整份当作这一次。
        let prev = self.last_total;
        let delta = if total == prev {
            [0; 4]
        } else if self.thread_started {
            self.thread_started = false;
            read(info.get("last_token_usage")).unwrap_or([0; 4])
        } else if total.iter().zip(prev).all(|(t, p)| *t >= p) {
            [total[0] - prev[0], total[1] - prev[1], total[2] - prev[2], total[3] - prev[3]]
        } else {
            total
        };
        self.last_total = total;
        if let Some(at) = tokens.last_call_ms {
            self.timeline.add(at, delta);
        }
        self.tokens = Some(tokens);
    }
}

/// 看板轮询用的 rollout 定位缓存（见 [`crate::transcript::PolledPaths`]）。[`find_rollout`] 要走一遍
/// sessions 目录树；命中的路径记 30 秒——回溯后续写段会换文件，过期后重新找当前段。
static POLLED_ROLLOUTS: crate::transcript::PolledPaths =
    crate::transcript::PolledPaths::new(std::time::Duration::from_secs(30));

pub struct CodexTranscript;
pub static CODEX_TRANSCRIPT: CodexTranscript = CodexTranscript;

impl TranscriptSpec for CodexTranscript {
    fn new_parser(&self) -> Box<dyn TranscriptParser> {
        Box::new(CodexParser::default())
    }

    /// 分析只要当前在写的那一段（出错信号在最新的回合里），不必拼接回溯前的历史。
    fn resolve_transcript_path_polled(
        &self,
        _cwd: Option<&str>,
        session_id: &str,
    ) -> Option<PathBuf> {
        POLLED_ROLLOUTS.get_or_resolve(session_id, || {
            find_rollout(session_id)
                .map(|known| super::lineage::current_rollout(&known, session_id))
        })
    }

    fn resolve_transcript_path(
        &self,
        transcript_path: Option<&str>,
        _cwd: Option<&str>,
        session_id: &str,
    ) -> Option<PathBuf> {
        // 回溯后续写段另起文件（分页历史，见 lineage.rs）：先找当前段，再按 history_base 拼。
        let known = transcript_path
            .map(PathBuf::from)
            .filter(|p| p.exists())
            .or_else(|| find_rollout(session_id))?;
        let current = super::lineage::current_rollout(&known, session_id);
        Some(super::lineage::chat_path(&current, session_id))
    }

    fn resolve_transcript_for_installation(
        &self,
        installation: &crate::Installation,
        _cwd: Option<&str>,
        session_id: &str,
    ) -> Option<PathBuf> {
        let known = find_rollout_in_home(&installation.data_dir, session_id)?;
        let current = super::lineage::current_rollout(&known, session_id);
        Some(super::lineage::chat_path(&current, session_id))
    }

    fn resume_files(
        &self,
        source_dir: Option<&Path>,
        session_id: &str,
    ) -> Result<Vec<crate::transcript::ResumeFile>, String> {
        // 上一次切换留下的副本可能与原件同一时间写入，优先沿用会话所属账号。
        // 原账号已删除时，仍允许用其他账号留存的副本恢复。
        let known = source_dir
            .and_then(|home| find_rollout_in_home(home, session_id))
            .or_else(|| find_rollout(session_id));
        let Some(known) = known else {
            return Ok(Vec::new());
        };
        let current = super::lineage::current_rollout(&known, session_id);
        super::lineage::resume_files(&current, session_id)
    }

    /// codex 自己起的线程名：`<CODEX_HOME>/session_index.jsonl` 里该会话**最后一条**的
    /// `thread_name`（它按追加写，/rename 也是再追加一条）。实测是模型概括的短句，
    /// 如「Identify dominant color」，不是首句原文。
    fn resolve_title(
        &self,
        _transcript_path: Option<&str>,
        _cwd: Option<&str>,
        session_id: &str,
    ) -> Option<String> {
        std::iter::once(codex_home())
            .flatten()
            .chain(managed_codex_homes())
            .find_map(|home| thread_name_in(&home.join("session_index.jsonl"), session_id))
    }

    fn parse_transcript_line(&self, line: &str) -> Vec<TranscriptEvent> {
        parse_transcript_events(line)
    }

    fn subagents(&self) -> Option<&'static dyn crate::transcript::SubagentSpec> {
        Some(&super::subagents::CodexSubagents)
    }

    /// 回溯（TUI 双击 Esc 编辑上一条）不改写 rollout，追加 `event_msg/thread_rolled_back
    /// {num_turns}`（本机实拍 0.144），与 kimi 的 context.undo 同形，交给读取层回放。轮的边界
    /// 按 codex 源码 `is_user_turn_boundary`：每条非上下文注入的用户消息，插话也算一轮——即
    /// 我们产出 UserMessage 的那些行（老版本 `user_message`、0.148+ `item_completed/UserMessage`，
    /// 同一版本只写其一，本机 40 份 rollout 核对）。
    fn chat_line_mark(&self, line: &str) -> Option<crate::ChatLineMark> {
        if line.contains("\"thread_rolled_back\"") {
            let value: serde_json::Value = serde_json::from_str(line).ok()?;
            let payload = value.get("payload")?;
            if value.get("type")?.as_str()? != "event_msg"
                || payload.get("type")?.as_str()? != "thread_rolled_back"
            {
                return None;
            }
            let turns = payload.get("num_turns")?.as_u64()?;
            return (turns > 0).then_some(crate::ChatLineMark::Undo(turns as usize));
        }
        if !line.contains("\"user_message\"") && !line.contains("\"UserMessage\"") {
            return None;
        }
        parse_transcript_events(line)
            .iter()
            .any(|event| matches!(event, TranscriptEvent::UserMessage { .. }))
            .then_some(crate::ChatLineMark::TurnStart)
    }

    fn chat_command_exit(&self, line: &str) -> Option<crate::transcript::CommandExit> {
        command_exit(line)
    }

    fn chat_tool_images(&self, line: &str) -> Option<crate::transcript::ToolSideImages> {
        mcp_side_images(line)
    }

    /// 关联要看的行：工具调用与回执（exec 脚本的 `custom_tool_call(_output)`、直接调用的
    /// `function_call(_output)`）、命令执行完毕的旁路记录、一轮的起点（新老两种用户消息行）与回溯。
    fn command_exit_markers(&self) -> &'static [&'static str] {
        &[
            "\"custom_tool_call",
            "\"function_call",
            "\"CommandExecution\"",
            "\"McpToolCall\"",
            "\"user_message\"",
            "\"UserMessage\"",
            "\"thread_rolled_back\"",
        ]
    }

    fn agent_modes_from_line(&self, line: &str) -> Vec<crate::AgentMode> {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            return Vec::new();
        };
        let outer = value.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let payload = value.get("payload").unwrap_or(&value);
        let mut modes = Vec::new();
        if outer == "turn_context" {
            if let Some(mode) = payload
                .pointer("/collaboration_mode/mode")
                .and_then(|v| v.as_str())
            {
                modes.push(crate::AgentMode::new("collaboration", mode));
            }
            // 审批策略与沙箱合成 TUI `/permissions` 的一档（0.167.2 四档：Read Only / Ask for approval /
            // Approve for me / Full Access，research-codex-opencode §9），与新建页、会话里的权限菜单
            // 同一套 id。对不上任何一档（granular、旧的 never+workspace-write）时退回审批策略原值。
            let approval = payload.get("approval_policy").and_then(approval_mode);
            let sandbox = payload
                .pointer("/sandbox_policy/type")
                .and_then(|v| v.as_str());
            let reviewer = payload
                .get("approvals_reviewer")
                .or_else(|| payload.get("approvalsReviewer"))
                .and_then(|v| v.as_str());
            if let Some(tier) = permission_tier(approval, sandbox, reviewer).or(approval) {
                modes.push(crate::AgentMode::new("approval", tier));
            }
        } else if outer == "event_msg"
            && payload.get("type").and_then(|v| v.as_str()) == Some("task_started")
        {
            if let Some(mode) = payload
                .get("collaboration_mode_kind")
                .and_then(|v| v.as_str())
            {
                modes.push(crate::AgentMode::new("collaboration", mode));
            }
        }
        modes
    }

    fn supports_chat(&self) -> bool {
        true
    }

    fn records_agent_modes(&self) -> bool {
        true
    }

    /// 长会话首开只解析尾部一屏。rollout 逐行独立解析，回溯（thread_rolled_back）由通用读取层
    /// 回放、判不准时自己扩窗；续写段已由 lineage 拼成一份文件。模式只来自 turn_context 与
    /// task_started 两种行（agent_modes_from_line），codex 从不产出计划。
    fn tail_read(&self) -> Option<crate::transcript::TailRead> {
        Some(crate::transcript::TailRead {
            mode_markers: &["turn_context", "task_started"],
            plan_markers: &[],
        })
    }

    fn supports_analysis(&self) -> bool {
        true
    }
}

/// codex 在本机的实况（数据目录/hooks 规格/凭据/启动 argv）。变体表见
/// `meowo_agent::plugins::codex`：数据目录 `CODEX_HOME` 优先，否则 `~/.codex`。
/// 检测/接线/状态/账号/会话读取全部经此一处解析路径。
pub fn codex_install() -> Option<crate::Installation> {
    crate::registry::installation(crate::id::CODEX)
}

/// codex 数据根。`codex_install()` 的便捷取值。
pub fn codex_home() -> Option<PathBuf> {
    codex_install().map(|i| i.data_dir)
}

/// codex 的启动前缀 argv（不含 `resume <id>`）：bun 全局 exe ／ `node <codex.js>` ／ 独立安装 exe。
/// 都没有则 None（调用方回退裸名 codex）。优先级与理由见变体表的 `LAUNCH`。
pub fn codex_launch_prefix() -> Option<Vec<String>> {
    codex_install()?.launch
}

/// 在 codex 的 `sessions/` 下按 session_id 找 rollout 文件（文件名内嵌 uuid，以 `<uuid>.jsonl`
/// 结尾）。递归 walk 年/月/日（限深，避免误入无关深目录）。仅作 transcript_path 缺失时的兜底。
///
/// 依次查默认数据目录与**全部受管 profile 目录**：session_id 全局唯一，首个命中即返回。
/// reporter 由 profile 里的 codex 派生时自带 `CODEX_HOME`，`codex_home()` 即命中；meowo-app
/// 没有该变量，profile 会话靠 `managed_codex_homes()` 兜底——漏了它，多账号下的 codex 会话
/// 上下文/切换引擎/跨账号搬迁会全部静默落空（kimi 侧 `managed_share_dirs` 与 claude 侧
/// `managed_projects_dirs` 是同一条纪律）。
pub(super) fn find_rollout(session_id: &str) -> Option<PathBuf> {
    let suffix = format!("{session_id}.jsonl");
    // 切号恢复会在新账号目录留一份副本，codex 之后只写那份：几个目录都有时取最近写过的，
    // 取第一个找到的会读到停在切号那一刻的旧副本（对话停住、新账号的用量也读不到）。
    std::iter::once(codex_home())
        .flatten()
        .chain(managed_codex_homes())
        .filter_map(|home| walk_find(&home.join("sessions"), &suffix, 6))
        .max_by_key(|path| std::fs::metadata(path).map(|m| (m.modified().ok(), m.len())).ok())
}

/// 某份 `session_index.jsonl` 里该会话最后一次记下的线程名。空名不算。
fn thread_name_in(index: &Path, session_id: &str) -> Option<String> {
    let content = std::fs::read_to_string(index).ok()?;
    // 从尾往前找：追加写的索引里最新一条在最后，找到就停，不用把整份都解析一遍。
    content
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|v| v.get("id").and_then(|id| id.as_str()) == Some(session_id))
        .find_map(|v| {
            v.get("thread_name")
                .and_then(|n| n.as_str())
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(str::to_string)
        })
}

/// Meowo 管理的 codex profile 数据目录（每个 profile 根就是它的 `CODEX_HOME`，见
/// `plugins/codex` 的 `PROFILE` 声明）。
fn managed_codex_homes() -> Vec<PathBuf> {
    crate::managed_profile_dirs(crate::id::CODEX.as_str())
}

fn find_rollout_in_home(home: &Path, session_id: &str) -> Option<PathBuf> {
    walk_find(&home.join("sessions"), &format!("-{session_id}.jsonl"), 6)
}

fn walk_find(dir: &Path, suffix: &str, depth: usize) -> Option<PathBuf> {
    if depth == 0 {
        return None;
    }
    let mut subdirs: Vec<PathBuf> = Vec::new();
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if p.is_dir() {
            subdirs.push(p);
        } else if p
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(suffix))
        {
            return Some(p);
        }
    }
    for d in subdirs {
        if let Some(f) = walk_find(&d, suffix, depth - 1) {
            return Some(f);
        }
    }
    None
}

/// 读文件前 max_lines 行为一个 String（模型在文件靠前，无需读全量）。
fn read_head_lines(path: &Path, max_lines: usize) -> Option<String> {
    use std::io::{BufRead, BufReader};
    let f = std::fs::File::open(path).ok()?;
    let mut out = String::new();
    for line in BufReader::new(f)
        .lines()
        .take(max_lines)
        .map_while(Result::ok)
    {
        out.push_str(&line);
        out.push('\n');
    }
    Some(out)
}

/// 对话进程关闭后，模型与实际档位仍可从同一条 turn_context 恢复。
/// 有些版本只在协作设置里记档位（见宿主 codex_app_server 的 rollout 实测）。
fn turn_model(line: &str) -> Option<TurnModel> {
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    if value["type"] != "turn_context" {
        return None;
    }
    let payload = &value["payload"];
    let text = |v: &serde_json::Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
    let model = text(&payload["model"])?;
    let effort = text(&payload["effort"])
        .or_else(|| text(&payload["collaboration_mode"]["settings"]["reasoning_effort"]));
    Some(TurnModel { model, effort })
}

fn latest_turn_model(content: &str) -> Option<TurnModel> {
    content.lines().rev().filter(|line| line.contains("\"turn_context\"")).find_map(turn_model)
}

pub fn parse_model(content: &str) -> Option<String> {
    latest_turn_model(content).map(|turn| turn.model)
}

/// 会话当前在写的 rollout 段（回溯后续写段另起文件，见 lineage.rs）。宿主读当前设置用
/// （lead_native::codex_app_server::read_rollout_settings，任务 20261114-tui-model-switch）。
pub fn current_rollout_path(session_id: &str) -> Option<PathBuf> {
    let known = find_rollout(session_id)?;
    Some(super::lineage::current_rollout(&known, session_id))
}

/// 取某 codex 会话的模型展示名：优先用 hook 给的 transcript_path，否则按 session_id 在 sessions 下找。
/// 最新段尾部优先，尾部没有 turn_context 才退首轮；有界读取避免每轮扫描长会话。
fn read_turn_model(transcript_path: Option<&str>, session_id: &str) -> Option<TurnModel> {
    let path = transcript_path
        .map(PathBuf::from)
        .filter(|p| p.exists())
        .or_else(|| find_rollout(session_id))?;
    let path = super::lineage::current_rollout(&path, session_id);
    read_tail(&path, 128 * 1024)
        .and_then(|tail| latest_turn_model(&tail))
        // 头部可能是切换前的模型，不能用它的档位覆盖最近一轮。
        .or_else(|| {
            let model = parse_model(&read_head_lines(&path, 200)?)?;
            Some(TurnModel { model, effort: None })
        })
}

pub fn read_model(transcript_path: Option<&str>, session_id: &str) -> Option<String> {
    read_turn_model(transcript_path, session_id).map(|turn| turn.model)
}

/// 从 rollout 文本取**最后一条 info 非 null** 的 token_count 的 (input_tokens, model_context_window)。
/// codex 会话开头的 token_count `info` 为 null（只有 rate_limits），跳过。used 取 last_token_usage.input_tokens
/// （最近一次请求的 context 输入量，已含 cached_input_tokens）。
pub fn parse_context(content: &str) -> Option<(i64, i64)> {
    let mut last: Option<(i64, i64)> = None;
    for line in content.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let payload = v.get("payload");
        if payload.and_then(|p| p.get("type")).and_then(|t| t.as_str()) != Some("token_count") {
            continue;
        }
        let Some(info) = payload.and_then(|p| p.get("info")).filter(|i| !i.is_null()) else {
            continue;
        };
        let used = info
            .get("last_token_usage")
            .and_then(|l| l.get("input_tokens"))
            .and_then(|x| x.as_i64());
        let window = info.get("model_context_window").and_then(|x| x.as_i64());
        if let (Some(u), Some(w)) = (used, window) {
            last = Some((u, w));
        }
    }
    last
}

/// 读文件尾部最多 max_bytes 字节为 lossy UTF-8（首个半截行交给 parse_context 跳过）。
/// `pub(super)`：account 的 token_count 尾部扫描复用同一份有界读——rollout 可达数十 MB，
/// 绝不能整个读进内存。
pub(super) fn read_tail(path: &Path, max_bytes: u64) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let size = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(size.saturating_sub(max_bytes)))
        .ok()?;
    let mut buf = Vec::new();
    f.take(max_bytes).read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// codex 会话最近上下文占用：定位 rollout（hook 的 transcript_path 优先，否则按 id 找），
/// 尾部读取最后一条 token_count。定位/解析失败返回 None。
pub fn read_context(
    transcript_path: Option<&str>,
    session_id: &str,
) -> Option<crate::caps::ContextUsage> {
    let path = transcript_path
        .map(PathBuf::from)
        .filter(|p| p.exists())
        .or_else(|| find_rollout(session_id))?;
    // 最新的 token_count 在当前续写段末尾（回溯后根段不再增长，见 lineage.rs）。
    let path = super::lineage::current_rollout(&path, session_id);
    const TAIL_BYTES: u64 = 256 * 1024;
    let text = read_tail(&path, TAIL_BYTES)?;
    let (used, window) = parse_context(&text)?;
    if window <= 0 {
        return None;
    }
    let pct = (used * 100 / window).clamp(0, 100);
    Some(crate::caps::ContextUsage {
        used_pct: pct,
        window,
        // codex 的 token_count 事件不带模型名。
        model: None,
    })
}

// ═══ 能力槽 ═══

pub struct CodexTelemetry;
pub static TELEMETRY: CodexTelemetry = CodexTelemetry;

impl crate::caps::TelemetryCap for CodexTelemetry {
    /// codex 的 Stop hook 直带 AI 正文（同 claude）；模型 Stop 不带，从 rollout 的 turn_context 补。
    fn stop_outputs(&self, ctx: &crate::caps::HookContext) -> crate::caps::StopOutputs {
        let turn = read_turn_model(ctx.transcript_path, ctx.session_id);
        crate::caps::StopOutputs {
            last_ai: ctx.last_assistant_message.map(str::to_string),
            model: turn.as_ref().map(|turn| turn.model.clone()),
            effort: turn.and_then(|turn| turn.effort),
        }
    }

    fn read_context(&self, ctx: &crate::caps::HookContext) -> Option<crate::caps::ContextUsage> {
        read_context(ctx.transcript_path, ctx.session_id)
    }

    fn resolves_transcript_title(&self) -> bool {
        true
    }

    fn transcript_title_generated(&self) -> bool {
        true
    }

    fn transcript(&self) -> Option<&'static dyn TranscriptSpec> {
        Some(&CODEX_TRANSCRIPT)
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn browser_mcp_image_becomes_receipt_reference() {
        use serde_json::json;
        let output = json!({"content":[{"type":"text","text":"面板浏览器截图"},{"type":"image","mimeType":"image/jpeg","data":"/9j/wAARCAABAAEDASIAAhEBAxEB/9k="}]});
        let (text, images) = super::browser_mcp_media(&output, "codex-browser-test").unwrap();
        assert_eq!(text, "面板浏览器截图");
        let path = images[0].split("[Image: source: ").nth(1).and_then(|rest| rest.strip_suffix(']')).map(std::path::PathBuf::from).unwrap();
        assert!(path.exists());
        // 回执图进持久目录 images/tool/（按内容哈希去重，别的测试可能存了同一张，故不删）。
        assert!(path.starts_with(crate::images::images_root().unwrap().join("tool")));
    }

    const PNG_1X1_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGMAAQAABQABDQottAAAAABJRU5ErkJggg==";

    fn ref_path(text: &str) -> std::path::PathBuf {
        let line = text.lines().find(|l| l.starts_with("[Image: source: ")).unwrap_or_else(|| panic!("没有引用行：{text}"));
        std::path::PathBuf::from(line.trim_start_matches("[Image: source: ").trim_end_matches(']'))
    }

    /// 代码模式里调 view_image 再 image() 出来（本机 2026-07-13 rollout 第 1320–1321 行实样，
    /// base64 换成 1×1 PNG）：回执只有状态头和一个 input_image。图要挂到 `<call_id>#0` 那条
    /// view_image 的回执上，路径指向持久目录。
    #[test]
    fn exec_script_view_image_output_becomes_reference() {
        let call = r#"{"timestamp":"2026-07-13T07:41:32.408Z","type":"response_item","payload":{"type":"custom_tool_call","id":"ctc_0744","status":"completed","call_id":"call_EXlE1YwDaOn8mwNJoyVg9aUT","name":"exec","input":"const r = await tools.view_image({\"path\":\"C:\\\\Users\\\\35122\\\\Desktop\\\\workspace\\\\meowo\\\\app\\\\src\\\\assets\\\\kimi.png\",\"detail\":\"original\"});\nimage(r.image_url);\n"}}"#;
        let output = format!(
            r#"{{"timestamp":"2026-07-13T07:41:32.977Z","type":"response_item","payload":{{"type":"custom_tool_call_output","call_id":"call_EXlE1YwDaOn8mwNJoyVg9aUT","output":[{{"type":"input_text","text":"Script completed\nWall time 0.6 seconds\nOutput:\n"}},{{"type":"input_image","image_url":"data:image/png;base64,{PNG_1X1_B64}","detail":"high"}}]}}}}"#
        );
        let calls = parse_transcript_events(call);
        assert!(matches!(&calls[0], TranscriptEvent::ToolCall { id, name, kind: ToolKind::Read, .. } if id == "call_EXlE1YwDaOn8mwNJoyVg9aUT#0" && name == "view_image"));
        let results = parse_transcript_events(&output);
        let TranscriptEvent::ToolResult { tool_call_id, text, .. } = &results[0] else { panic!("{results:?}") };
        assert_eq!(tool_call_id.as_deref(), Some("call_EXlE1YwDaOn8mwNJoyVg9aUT#0"));
        let path = ref_path(text);
        assert!(path.starts_with(crate::images::images_root().unwrap().join("tool")), "{text}");
        assert!(path.exists());
    }

    /// 直接调用 view_image（function_call_output 的 output 是 content 数组，0.169 源码形态）。
    #[test]
    fn direct_view_image_output_becomes_reference() {
        let output = format!(
            r#"{{"timestamp":"t","type":"response_item","payload":{{"type":"function_call_output","call_id":"call_v","output":[{{"type":"input_image","image_url":"data:image/png;base64,{PNG_1X1_B64}"}}]}}}}"#
        );
        let results = parse_transcript_events(&output);
        let TranscriptEvent::ToolResult { text, .. } = &results[0] else { panic!("{results:?}") };
        assert!(ref_path(text).exists(), "{text}");
    }

    /// 真机样本（2026-11-21，codex-cli 0.169.0 `codex exec` 代码模式调 Meowo MCP 的 send_image，
    /// 审批策略 never 下靠 `tools.send_image.approval_mode='approve'` 放行；探针目录前缀换成 C:\probe）。
    #[test]
    fn real_send_image_sample_in_exec_script() {
        let lines: Vec<&str> = include_str!("../../../tests/fixtures/chat-replay/codex.probe-send-image.jsonl").lines().collect();
        let calls = parse_transcript_events(lines[0]);
        let TranscriptEvent::ToolCall { id, kind, summary, .. } = &calls[0] else { panic!("{calls:?}") };
        assert_eq!((id.as_str(), *kind, summary.as_str()), ("call_418109bc24f5498bbe36ffaff9335194#0", ToolKind::Image, "codex 探针"));
        let results = parse_transcript_events(lines[1]);
        let TranscriptEvent::ToolResult { tool_call_id, text, .. } = &results[0] else { panic!("{results:?}") };
        assert_eq!(tool_call_id.as_deref(), Some("call_418109bc24f5498bbe36ffaff9335194#0"));
        assert!(text.lines().any(|l| l == r"[Image: source: C:\probe\images\sent\0c6eebdca4b84ccf186723b705349400.png]"), "{text}");
    }

    /// 发图工具：脚本里 `tools.mcp__meowo__send_image(…)` 与直接调用（命名空间 `mcp__meowo`）
    /// 都是 Image 类，详情带来源与说明。本机没有 codex 调 meowo MCP 的 rollout 样本，形态按
    /// 本机 `tools.mcp__ologs__get_profile`（2026-11-14 rollout）与 `"namespace":"collaboration"`
    /// 的直接调用（2026-11-12 rollout）类推。
    #[test]
    fn send_image_maps_to_image_kind_in_script_and_direct_call() {
        let scripted = r#"{"timestamp":"t","type":"response_item","payload":{"type":"custom_tool_call","status":"completed","call_id":"call_s","name":"exec","input":"text(await tools.mcp__meowo__send_image({source:\"C:/repo/out/chart.png\",caption:\"本周趋势\"}));"}}"#;
        let events = parse_transcript_events(scripted);
        let TranscriptEvent::ToolCall { kind, summary, detail, .. } = &events[0] else { panic!("{events:?}") };
        assert_eq!(*kind, ToolKind::Image);
        assert_eq!(summary, "本周趋势");
        assert_eq!(
            detail,
            &Some(meowo_protocol::ipc::ToolDetail::Image { source: "C:/repo/out/chart.png".into(), caption: Some("本周趋势".into()) })
        );
        let direct = r#"{"timestamp":"t","type":"response_item","payload":{"type":"function_call","name":"send_image","namespace":"mcp__meowo","arguments":"{\"source\":\"https://example.com/a.png\"}","call_id":"call_d"}}"#;
        let events = parse_transcript_events(direct);
        let TranscriptEvent::ToolCall { kind, name, summary, .. } = &events[0] else { panic!("{events:?}") };
        assert_eq!((*kind, name.as_str(), summary.as_str()), (ToolKind::Image, "mcp__meowo__send_image", "https://example.com/a.png"));
        // 别的命名空间不拼（collaboration 的 send_message 仍叫 send_message）。
        let collab = r#"{"timestamp":"t","type":"response_item","payload":{"type":"function_call","name":"send_message","namespace":"collaboration","arguments":"{}","call_id":"c"}}"#;
        assert!(matches!(&parse_transcript_events(collab)[0], TranscriptEvent::ToolCall { name, .. } if name == "send_message"));
    }

    /// 脚本把发图回执当 JSON 文本输出时，引用行被转义在字符串里；补出一行干净的引用。
    #[test]
    fn escaped_send_image_receipt_in_script_output_is_restored() {
        let output = r#"{"timestamp":"t","type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"call_s","output":[{"type":"input_text","text":"Script completed\nWall time 0.3 seconds\nOutput:\n"},{"type":"input_text","text":"{\"content\":[{\"type\":\"text\",\"text\":\"图片已发给用户。\\n[Image: source: C:\\\\Users\\\\me\\\\.meowo\\\\images\\\\sent\\\\ab.png]\"}]}"}]}}"#;
        let results = parse_transcript_events(output);
        let TranscriptEvent::ToolResult { text, .. } = &results[0] else { panic!("{results:?}") };
        assert!(text.lines().any(|l| l == r"[Image: source: C:\Users\me\.meowo\images\sent\ab.png]"), "{text}");
        // 已经是干净的一行时不重复补。
        assert_eq!(unescaped_image_refs("ok\n[Image: source: C:\\a.png]"), Vec::<String>::new());
    }

    /// 对照回执同样被转义时：引用行和摘要行都还原出来，前端才画得出对照卡（做空：Codex 下误报失败）。
    #[test]
    fn escaped_compare_receipt_in_script_output_is_restored() {
        let output = r#"{"timestamp":"t","type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"call_c","output":[{"type":"input_text","text":"Script completed\nWall time 0.3 seconds\nOutput:\n"},{"type":"input_text","text":"{\"content\":[{\"type\":\"text\",\"text\":\"对照已发给用户。\\n[Image: source: C:\\\\i\\\\a.png]\\n[Image: source: C:\\\\i\\\\b.png]\\n[Image compare: {\\\"changed\\\":\\\"1.00%\\\",\\\"before\\\":[10,10],\\\"after\\\":[10,10],\\\"bounds\\\":[0,0,1,1],\\\"caption\\\":\\\"按钮] 换色\\\"}]\"}]}"}]}}"#;
        let results = parse_transcript_events(output);
        let TranscriptEvent::ToolResult { text, .. } = &results[0] else { panic!("{results:?}") };
        assert!(text.lines().any(|l| l == r"[Image: source: C:\i\b.png]"), "{text}");
        assert!(
            text.lines().any(|l| l == r#"[Image compare: {"changed":"1.00%","before":[10,10],"after":[10,10],"bounds":[0,0,1,1],"caption":"按钮] 换色"}]"#),
            "{text}"
        );
    }

    /// 脚本没输出回执、只有旁路记录时，对照的摘要行也跟着引用行补回来。
    #[test]
    fn side_channel_keeps_compare_summary() {
        let line = r#"{"timestamp":"t","type":"event_msg","payload":{"type":"item_completed","started_at_ms":1,"item":{"type":"McpToolCall","server":"meowo","tool":"compare_images","result":{"content":[{"type":"text","text":"ok\n[Image: source: C:\\a.png]\n[Image: source: C:\\b.png]\n[Image compare: {\"changed\":\"0%\",\"before\":[2,2],\"after\":[2,2],\"bounds\":null,\"caption\":null}]"}]}}}}"#;
        let side = mcp_side_images(line).expect("旁路记录");
        assert_eq!(side.tool, "mcp__meowo__compare_images");
        assert_eq!(side.refs.len(), 3, "{:?}", side.refs);
        assert!(side.refs[2].starts_with("[Image compare: "));
    }

    /// 方案卡回执被转义时：摘要里有选项数组（第一个 `}]` 是数组结尾），仍要还原出整行。
    #[test]
    fn escaped_choices_receipt_in_script_output_is_restored() {
        let output = r#"{"timestamp":"t","type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"call_x","output":[{"type":"input_text","text":"Script completed\nOutput:\n"},{"type":"input_text","text":"{\"content\":[{\"type\":\"text\",\"text\":\"方案卡已显示给用户。\\n[Image: source: C:\\\\i\\\\a.png]\\n[Choices: {\\\"question\\\":\\\"选布局\\\",\\\"options\\\":[{\\\"label\\\":\\\"卡片\\\",\\\"description\\\":null,\\\"image\\\":0},{\\\"label\\\":\\\"列表\\\",\\\"description\\\":\\\"密]度高\\\",\\\"image\\\":null}]}]\"}]}"}]}}"#;
        let results = parse_transcript_events(output);
        let TranscriptEvent::ToolResult { text, .. } = &results[0] else { panic!("{results:?}") };
        assert!(
            text.lines().any(|l| l == r#"[Choices: {"question":"选布局","options":[{"label":"卡片","description":null,"image":0},{"label":"列表","description":"密]度高","image":null}]}]"#),
            "{text}"
        );
    }

    #[test]
    fn side_channel_keeps_choices_summary() {
        let line = r#"{"timestamp":"t","type":"event_msg","payload":{"type":"item_completed","started_at_ms":1,"item":{"type":"McpToolCall","server":"meowo","tool":"offer_choices","result":{"content":[{"type":"text","text":"ok\n[Image: source: C:\\a.png]\n[Choices: {\"question\":\"q\",\"options\":[{\"label\":\"a\",\"description\":null,\"image\":0},{\"label\":\"b\",\"description\":null,\"image\":null}]}]"}]}}}}"#;
        let side = mcp_side_images(line).expect("旁路记录");
        assert_eq!(side.tool, "mcp__meowo__offer_choices");
        assert_eq!(side.refs.len(), 2, "{:?}", side.refs);
        assert!(side.refs[1].starts_with("[Choices: "));
    }

    #[test]
    fn thread_name_takes_the_last_entry_for_the_session() {
        let dir = std::env::temp_dir().join(format!("meowo-codex-idx-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let index = dir.join("session_index.jsonl");
        std::fs::write(
            &index,
            concat!(
                r#"{"id":"a","thread_name":"First name","updated_at":"t1"}"#,
                "\n",
                r#"{"id":"b","thread_name":"Other","updated_at":"t2"}"#,
                "\n",
                r#"{"id":"a","thread_name":"Renamed","updated_at":"t3"}"#,
                "\n",
                r#"{"id":"c","thread_name":"  ","updated_at":"t4"}"#,
                "\n",
            ),
        )
        .unwrap();
        assert_eq!(
            super::thread_name_in(&index, "a").as_deref(),
            Some("Renamed")
        );
        assert_eq!(super::thread_name_in(&index, "b").as_deref(), Some("Other"));
        assert_eq!(super::thread_name_in(&index, "c"), None);
        assert_eq!(super::thread_name_in(&index, "missing"), None);
        let _ = std::fs::remove_dir_all(dir);
    }
    use super::*;

    /// 压缩分隔：0.144.1 写 `event_msg/context_compacted`（与 `compacted` 成对），0.162.1 起写
    /// `compacted` + `item_completed/ContextCompaction` + `response_item/compaction`。两代各只出
    /// 一条分隔（行原文取自本机 rollout，长字段截短；research-cli-drift X3）。
    #[test]
    fn compaction_divider_old_and_new_rollouts() {
        let compacts = |lines: &[&str]| {
            lines
                .iter()
                .flat_map(|l| parse_transcript_events(l))
                .filter(
                    |e| matches!(e, TranscriptEvent::Metadata { kind, .. } if kind == "compact"),
                )
                .count()
        };
        // 0.144.1
        assert_eq!(
            compacts(&[
                r#"{"timestamp":"2026-07-13T07:00:00.000Z","type":"compacted","payload":{"message":"","replacement_history":[]}}"#,
                r#"{"timestamp":"2026-07-13T07:00:00.001Z","type":"event_msg","payload":{"type":"context_compacted"}}"#,
            ]),
            1
        );
        // 0.162.1（2026-10-15 rollout ordinal 1485/1490 与续写段 ordinal 1）
        assert_eq!(
            compacts(&[
                r#"{"timestamp":"2026-10-15T05:57:37.691Z","ordinal":1485,"type":"compacted","payload":{"message":"","replacement_history":[]}}"#,
                r#"{"timestamp":"2026-10-15T05:57:37.698Z","ordinal":1490,"type":"event_msg","payload":{"type":"item_completed","thread_id":"01a13d51-8612-7a62-adab-5bdfe4daf61f","turn_id":"01a13e20-9e5f-7433-98a0-2224340e0a8f","item":{"type":"ContextCompaction","id":"01a13e21-69bd-7160-91c2-008b5d13e015"},"started_at_ms":1792043739581,"completed_at_ms":1792043857698}}"#,
                r#"{"timestamp":"2026-10-15T06:05:57.748Z","ordinal":1,"type":"response_item","payload":{"type":"compaction","id":"cmp_0b0909f4","encrypted_content":"gAAAAABq0GtP"}}"#,
            ]),
            1
        );
    }

    /// 审批档：0.162.1 字符串、0.163.0/0.166.0 granular 对象（本机 rollout turn_context 原文）。
    #[test]
    fn approval_policy_string_and_granular_object() {
        let mode = |policy: &str| {
            let line = format!(
                r#"{{"type":"turn_context","payload":{{"approval_policy":{policy},"sandbox_policy":{{"type":"workspace-write"}}}}}}"#
            );
            CODEX_TRANSCRIPT
                .agent_modes_from_line(&line)
                .into_iter()
                .find(|m| m.dimension == "approval")
                .map(|m| m.value)
        };
        // never + workspace-write（旧 Full Auto）不是 0.167 的任何一档：退回审批策略原值。
        assert_eq!(mode(r#""never""#).as_deref(), Some("never"));
        assert_eq!(mode(r#""on-request""#).as_deref(), Some("ask"));
        assert_eq!(
            mode(r#"{"granular":{"sandbox_approval":false,"rules":false,"skill_approval":false,"request_permissions":true,"mcp_elicitations":true}}"#).as_deref(),
            Some("granular")
        );
        assert_eq!(
            mode(r#"{"granular":{"sandbox_approval":true,"rules":true,"skill_approval":true,"request_permissions":true,"mcp_elicitations":true}}"#).as_deref(),
            Some("ask")
        );
        assert_eq!(
            mode(r#"{"granular":{"sandbox_approval":false,"rules":false,"skill_approval":false,"request_permissions":false,"mcp_elicitations":false}}"#).as_deref(),
            Some("never")
        );
    }

    /// 回溯记录 `thread_rolled_back {num_turns}`（本机 0.144 实拍形态）：插话也算一轮（codex
    /// is_user_turn_boundary）；增量读到时整读重灌，被撤的那轮从对话里收回。
    #[test]
    fn thread_rollback_retracts_recent_turns() {
        use std::io::Write;
        let path =
            std::env::temp_dir().join(format!("meowo_codex_rollback_{}.jsonl", std::process::id()));
        let body = concat!(
            r#"{"timestamp":"2026-07-17T03:00:00.000Z","type":"event_msg","payload":{"type":"user_message","message":"先做甲"}}"#,
            "\n",
            r#"{"timestamp":"2026-07-17T03:00:01.000Z","type":"event_msg","payload":{"type":"agent_message","message":"甲好了"}}"#,
            "\n",
            r#"{"timestamp":"2026-07-17T03:00:02.000Z","type":"event_msg","payload":{"type":"user_message","message":"再做乙"}}"#,
            "\n",
            r#"{"timestamp":"2026-07-17T03:00:03.000Z","type":"event_msg","payload":{"type":"user_message","message":"顺便看看"}}"#,
            "\n",
            r#"{"timestamp":"2026-07-17T03:00:04.000Z","type":"event_msg","payload":{"type":"agent_message","message":"乙好了"}}"#,
            "\n",
        );
        std::fs::write(&path, body).unwrap();
        let first = crate::read_chat_delta(&CODEX_TRANSCRIPT, &path, 0, None);
        assert_eq!(first.items.len(), 5);
        // 插话也是一轮：撤 2 轮 = 从「再做乙」起全收回。
        std::fs::OpenOptions::new().append(true).open(&path).unwrap()
            .write_all(concat!(r#"{"timestamp":"2026-07-17T03:46:03.741Z","type":"event_msg","payload":{"type":"thread_rolled_back","num_turns":2}}"#, "\n").as_bytes())
            .unwrap();
        let next = crate::read_chat_delta(&CODEX_TRANSCRIPT, &path, first.offset, first.mtime);
        assert!(next.reset && next.undone);
        let texts: Vec<String> = next
            .items
            .iter()
            .filter_map(|item| match item {
                ChatItem::UserText { text, .. } | ChatItem::AssistantText { text, .. } => {
                    Some(text.clone())
                }
                _ => None,
            })
            .collect();
        assert_eq!(texts, ["先做甲", "甲好了"]);
        std::fs::remove_file(path).ok();
    }

    /// rollout 查找必须覆盖**受管 profile 目录**：meowo-app 进程没有 `CODEX_HOME`，
    /// 只查默认目录的话，多账号下的 codex 会话上下文/切换引擎/跨账号搬迁会全部静默落空
    /// （claude 与 kimi 侧各自栽过同一跤，见它们的同名用例）。
    #[test]
    fn rollout_lookup_includes_managed_codex_profiles() {
        let sid = format!("01a01e42-0000-0000-0000-{:012}", std::process::id());
        let home = std::env::temp_dir().join(format!("codex_profile_home_{}", std::process::id()));
        let rollout = home
            .join(".meowo/profiles/codex/work/sessions/2026/08/20")
            .join(format!("rollout-2026-08-20T16-21-09-{sid}.jsonl"));
        std::fs::create_dir_all(rollout.parent().unwrap()).unwrap();
        std::fs::write(&rollout, "{}\n").unwrap();

        let _env = crate::env_guard();
        let old_home = std::env::var("USERPROFILE").ok();
        // meowo PTY 里跑测试会带着指向真库的 MEOWO_DB——数据根解析优先读它，不一并指进
        // 临时 home 的话，managed 目录会扫到真实 profile 而不是本用例造的。
        let old_db = std::env::var("MEOWO_DB").ok();
        // 同理：外层若带着 CODEX_HOME（本会话自身就可能带），默认目录会命中别处。
        let old_codex = std::env::var("CODEX_HOME").ok();
        std::env::set_var("USERPROFILE", &home);
        std::env::set_var("MEOWO_DB", home.join(".meowo").join("board.db"));
        std::env::remove_var("CODEX_HOME");
        let found = find_rollout(&sid);
        match old_home {
            Some(value) => std::env::set_var("USERPROFILE", value),
            None => std::env::remove_var("USERPROFILE"),
        }
        match old_db {
            Some(value) => std::env::set_var("MEOWO_DB", value),
            None => std::env::remove_var("MEOWO_DB"),
        }
        if let Some(value) = old_codex {
            std::env::set_var("CODEX_HOME", value);
        }
        let _ = std::fs::remove_dir_all(&home);
        assert_eq!(found.as_deref(), Some(rollout.as_path()));
    }

    #[test]
    fn rollout_lookup_in_data_dir_ignores_other_codex_profiles() {
        let sid = format!("01a01e42-0000-0000-0000-{:012}", std::process::id());
        let root = std::env::temp_dir().join(format!(
            "codex_profile_pair_{}",
            std::process::id()
        ));
        let installation = crate::by_id("codex").unwrap().installation_for_profile(&root.join("selected")).unwrap();
        let selected = &installation.data_dir;
        let other = root.join("other");
        let make_rollout = |home: &Path, marker: &str| {
            let path = home
                .join("sessions/2026/08/20")
                .join(format!("rollout-{marker}-{sid}.jsonl"));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, marker).unwrap();
            path
        };
        let expected = make_rollout(selected, "selected");
        let _other = make_rollout(&other, "other");

        assert_eq!(
            find_rollout_in_home(selected, &sid).as_deref(),
            Some(expected.as_path())
        );
        assert_eq!(
            CODEX_TRANSCRIPT
                .resolve_transcript_for_installation(&installation, None, &sid)
                .as_deref(),
            Some(expected.as_path())
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn extracts_collaboration_approval_and_sandbox_dimensions() {
        let modes = CODEX_TRANSCRIPT.agent_modes_from_line(
            r#"{"type":"turn_context","payload":{"approval_policy":"on-request","sandbox_policy":{"type":"workspace-write"},"collaboration_mode":{"mode":"plan"}}}"#,
        );
        assert_eq!(
            modes,
            vec![
                crate::AgentMode::new("collaboration", "plan"),
                crate::AgentMode::new("approval", "ask"),
            ]
        );
        let tier = |line: &str| {
            CODEX_TRANSCRIPT
                .agent_modes_from_line(line)
                .into_iter()
                .find(|m| m.dimension == "approval")
                .map(|m| m.value)
        };
        assert_eq!(
            tier(r#"{"type":"turn_context","payload":{"approval_policy":"on-request","sandbox_policy":{"type":"read-only"}}}"#).as_deref(),
            Some("readOnly")
        );
        assert_eq!(
            tier(r#"{"type":"turn_context","payload":{"approval_policy":"never","sandbox_policy":{"type":"danger-full-access"}}}"#).as_deref(),
            Some("yolo")
        );
        assert_eq!(
            tier(r#"{"type":"turn_context","payload":{"approval_policy":"on-request","approvals_reviewer":"auto_review","sandbox_policy":{"type":"workspace-write"}}}"#).as_deref(),
            Some("approveForMe")
        );
        assert_eq!(
            CODEX_TRANSCRIPT.agent_modes_from_line(
                r#"{"type":"event_msg","payload":{"type":"task_started","collaboration_mode_kind":"default"}}"#,
            ),
            vec![crate::AgentMode::new("collaboration", "default")]
        );
    }

    #[test]
    fn parse_context_takes_last_nonnull_token_count() {
        let rollout = r#"
{"type":"event_msg","payload":{"type":"token_count","info":null,"rate_limits":{"primary":{"used_percent":7.0}}}}
{"type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":6766,"cached_input_tokens":4480},"model_context_window":258400}}}
"#;
        // 跳过 info=null 那条；取最后一条 info 非 null 的：input_tokens=6766, window=258400。
        assert_eq!(parse_context(rollout), Some((6766, 258400)));
    }

    #[test]
    fn parse_context_none_when_no_token_count() {
        assert_eq!(
            parse_context(r#"{"type":"turn_context","payload":{"model":"gpt-5.5"}}"#),
            None
        );
    }

    #[test]
    fn history_tracks_the_latest_codex_model() {
        let mut parser = CODEX_TRANSCRIPT.new_parser();
        parser.fold_line(r#"{"type":"turn_context","payload":{"model":"old","effort":"low"}}"#);
        parser.fold_line(r#"{"type":"turn_context","payload":{"model":"gpt-6.3-astra","effort":"xhigh"}}"#);
        let turn = parser.to_info().turn_model.unwrap();
        assert_eq!(turn.model, "gpt-6.3-astra");
        assert_eq!(turn.effort.as_deref(), Some("xhigh"));
        parser.fold_line(r#"{"type":"turn_context","payload":{"model":"next"}}"#);
        assert_eq!(parser.to_info().turn_model.unwrap().effort, None);
    }

    #[test]
    fn parse_model_takes_latest_turn_context() {
        let rollout = r#"
{"type":"session_meta","payload":{"id":"x","cwd":"/p","model_provider":"openai"}}
{"type":"turn_context","payload":{"model":"gpt-5.5","cwd":"/p","effort":"medium"}}
{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"hi"}]}}
{"type":"turn_context","payload":{"model":"gpt-5.3-codex"}}
"#;
        assert_eq!(parse_model(rollout).as_deref(), Some("gpt-5.3-codex"));
    }

    #[test]
    fn read_model_uses_latest_turn_beyond_the_original_head_window() {
        let path = std::env::temp_dir().join(format!(
            "meowo-model-{}-{}.jsonl",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut rollout = String::from(r#"{"type":"turn_context","payload":{"model":"first"}}"#);
        for _ in 0..300 {
            rollout.push_str("\n{\"type\":\"event_msg\",\"payload\":{}} ");
        }
        rollout.push_str(
            r#"
{"type":"turn_context","payload":{"model":"latest","collaboration_mode":{"settings":{"reasoning_effort":"xhigh"}}}}
"#,
        );
        std::fs::write(&path, rollout).unwrap();
        let model = read_model(path.to_str(), "test-thread");
        let stop = crate::caps::TelemetryCap::stop_outputs(&TELEMETRY, &crate::caps::HookContext {
            session_id: "test-thread",
            transcript_path: path.to_str(),
            last_assistant_message: None,
        });
        std::fs::remove_file(path).unwrap();
        assert_eq!(model.as_deref(), Some("latest"));
        assert_eq!(stop.model, model);
        assert_eq!(stop.effort.as_deref(), Some("xhigh"));
    }

    #[test]
    fn parse_model_none_when_absent() {
        let rollout = r#"{"type":"session_meta","payload":{"id":"x"}}
{"type":"turn_context","payload":{"cwd":"/p"}}"#;
        assert_eq!(parse_model(rollout), None);
        assert_eq!(parse_model(""), None);
    }

    #[test]
    fn chat_parser_uses_clean_events_and_tool_records_without_duplicates() {
        let user = r#"{"timestamp":"t1","type":"event_msg","payload":{"type":"user_message","message":"修复测试"}}"#;
        let assistant = r#"{"timestamp":"t2","type":"event_msg","payload":{"type":"agent_message","message":"开始处理"}}"#;
        let tool = r#"{"timestamp":"t3","type":"response_item","payload":{"type":"function_call","name":"shell_command","arguments":"{\"command\":\"cargo test\"}","call_id":"c1"}}"#;
        let reasoning = r#"{"timestamp":"t2","type":"response_item","payload":{"type":"reasoning","summary":[{"type":"summary_text","text":"先运行测试"}]}}"#;
        assert!(
            matches!(&parse_chat_items(user)[0], ChatItem::UserText { text, .. } if text == "修复测试")
        );
        assert!(
            matches!(&parse_chat_items(assistant)[0], ChatItem::AssistantText { text, .. } if text == "开始处理")
        );
        assert!(
            matches!(&parse_chat_items(tool)[0], ChatItem::ToolUse { name, summary, .. } if name == "shell_command" && summary.contains("cargo test"))
        );
        assert!(matches!(
            &parse_chat_items(reasoning)[0],
            ChatItem::Reasoning { text, .. } if text == "先运行测试"
        ));
        // 原始 response_item user message 常含指令包，与 event_msg.user_message 重复，必须跳过。
        assert!(parse_chat_items(
            r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[]}}"#
        )
        .is_empty());
    }

    /// codex 0.148 换了 rollout 形态：user/agent 正文只在 `event_msg/item_completed` 里
    ///（老的 `event_msg/user_message` 等不再写入），漏解析的直接后果是对话窗只剩 exec 组。
    /// 样本取自真机 rollout（0.148.0）。
    #[test]
    fn parses_codex_0148_item_completed_events() {
        let user = r#"{"timestamp":"t1","type":"event_msg","payload":{"type":"item_completed","item":{"type":"UserMessage","id":"u1","content":[{"type":"text","text":"我想做一个功能","text_elements":[]}]}}}"#;
        assert!(matches!(
            &parse_chat_items(user)[0],
            ChatItem::UserText { id, text, .. } if text == "我想做一个功能" && id == "codex-user-u1"
        ));

        let agent = r#"{"timestamp":"t2","type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","id":"m1","content":[{"type":"Text","text":"我先检查项目结构"}],"phase":"commentary"}}}"#;
        assert!(matches!(
            &parse_chat_items(agent)[0],
            ChatItem::AssistantText { text, .. } if text == "我先检查项目结构"
        ));

        // 0.148 的思考通常整段加密（summary_text/raw_content 皆空）→ 不产出。
        let encrypted = r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"Reasoning","id":"r1","summary_text":[],"raw_content":[]}}}"#;
        assert!(parse_chat_items(encrypted).is_empty());
        // 真有可读摘要（裸字符串数组）时上屏。
        let readable = r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"Reasoning","id":"r2","summary_text":["先运行测试"]}}}"#;
        assert!(matches!(
            &parse_chat_items(readable)[0],
            ChatItem::Reasoning { text, .. } if text == "先运行测试"
        ));

        // CommandExecution 是 exec custom_tool_call 的子事件，产出即同一命令上屏两次。
        let exec = r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"CommandExecution","id":"e1","command":["pwsh","-Command","ls"],"exit_code":0}}}"#;
        assert!(parse_chat_items(exec).is_empty());
    }

    /// FileChange 是脚本里 apply_patch 的子事件：补丁已由主链的调用带出，再产出就是
    /// 同一次修改显示两遍（走查 A2）。
    #[test]
    fn file_change_item_is_not_emitted() {
        let line = r##"{"timestamp":"t3","type":"event_msg","payload":{"type":"item_completed","item":{"type":"FileChange","id":"fc1","changes":{"/p/README.md":{"type":"add","content":"# 标题\n正文"}}}}}"##;
        assert!(parse_chat_items(line).is_empty());
    }

    /// 本机 0.167.2 实拍的形态：exec 脚本里包着一条命令，回执是命令结果的 JSON。
    /// 工具行要显示真实命令，非零退出要标红并带退出码。
    fn replay_fixture(name: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/chat-replay")
            .join(name);
        std::fs::read_to_string(path).unwrap().replace("\r\n", "\n")
    }

    /// 本机真实 0.167.2 rollout 的三条 CommandExecution（已脱敏，与它们的调用行、回执行一起
    /// 存在 codex-exit-join.jsonl）：取出命令原文、退出码与开始时刻。
    #[test]
    fn command_exit_reads_real_command_execution_records() {
        let text = replay_fixture("codex-exit-join.jsonl");
        let exits: Vec<_> = text.lines().filter_map(command_exit).collect();
        assert_eq!(
            exits.iter().map(|exit| exit.exit_code).collect::<Vec<_>>(),
            vec![101, 0, 1]
        );
        assert!(exits[0].command.starts_with("$env:CARGO_TARGET_DIR="));
        assert!(exits[0].command.ends_with("--maxWorkers=2"));
        assert_eq!(exits[0].started_ms, Some(1_794_493_056_174));
        // 调用行、回执行不是旁路记录。
        assert_eq!(text.lines().count(), 9);

        // 较早的版本 payload 上没有 started_at_ms：用落盘时刻减去耗时，得到同一个时刻。
        let line = text.lines().find(|line| command_exit(line).is_some()).unwrap();
        let mut value: serde_json::Value = serde_json::from_str(line).unwrap();
        value["payload"].as_object_mut().unwrap().remove("started_at_ms");
        assert_eq!(
            command_exit(&value.to_string()).unwrap().started_ms,
            Some(1_794_493_056_174)
        );
        // 调用带 login:false 时 shell 多一个 -NoProfile（本机实拍 135 条）：命令原文仍是最后一项。
        let mut no_profile: serde_json::Value = serde_json::from_str(line).unwrap();
        no_profile["payload"]["item"]["command"] = serde_json::json!([
            "C:\\Program Files\\PowerShell\\7\\pwsh.exe",
            "-NoProfile",
            "-Command",
            "Resolve-DnsName github.com -ErrorAction Continue | Select-Object Name,Type,IPAddress"
        ]);
        assert_eq!(
            command_exit(&no_profile.to_string()).unwrap().command,
            "Resolve-DnsName github.com -ErrorAction Continue | Select-Object Name,Type,IPAddress"
        );
        // 认不出的形态（没有「执行这段命令」的开关）不取。
        no_profile["payload"]["item"]["command"] = serde_json::json!(["git", "status"]);
        assert_eq!(command_exit(&no_profile.to_string()), None);
        // 没有退出码（还没跑完就落的记录）不算。
        value["payload"]["item"]["exit_code"] = serde_json::Value::Null;
        assert_eq!(command_exit(&value.to_string()), None);
        // 正文里提到这个词的普通行不算。
        let message = r#"{"timestamp":"t","type":"event_msg","payload":{"type":"agent_message","message":"看 \"CommandExecution\" 记录"}}"#;
        assert_eq!(command_exit(message), None);
    }

    /// 读取层回看窗口之前的内容时，只解析含 command_exit_markers 的行（见 transcript::ExitJoin）。
    /// 所以凡是关联要看的行——开出工具调用、给出回执、一轮的边界、旁路记录——都必须含其一，
    /// 否则增量读与整读的结果会不一致。拿两份真实样本逐行核对。
    #[test]
    fn command_exit_markers_cover_every_line_the_join_looks_at() {
        let markers = CODEX_TRANSCRIPT.command_exit_markers();
        assert!(!markers.is_empty());
        let mut relevant = 0;
        for name in ["codex.01a1cea4.jsonl", "codex.01a13ed0.jsonl", "codex-exit-join.jsonl", "codex.01a1f9bf.jsonl"] {
            for line in replay_fixture(name).lines() {
                let matters = command_exit(line).is_some()
                    || mcp_side_images(line).is_some()
                    || CODEX_TRANSCRIPT.chat_line_mark(line).is_some()
                    || parse_transcript_events(line).iter().any(|event| {
                        // 子代理的开始与结局（SubAgentActivity）产出的是子任务的结局回执，不是命令的回执：
                        // 关联不看它（ExitJoin::needs_exit），不必进标记。
                        matches!(
                            event,
                            TranscriptEvent::ToolCall { .. }
                                | TranscriptEvent::ToolResult { subagent: None, .. }
                        )
                    });
                if matters {
                    relevant += 1;
                    assert!(
                        markers.iter().any(|marker| line.contains(marker)),
                        "{name} 里这一行会影响关联，却不含任何标记：{}",
                        line.chars().take(160).collect::<String>()
                    );
                }
            }
        }
        assert!(relevant >= 30, "样本里只有 {relevant} 行相关记录，核对没有意义");
        // 回溯行（本机实拍 0.144）同样算一轮的边界。
        let rollback = r#"{"timestamp":"t","type":"event_msg","payload":{"type":"thread_rolled_back","num_turns":1}}"#;
        assert!(CODEX_TRANSCRIPT.chat_line_mark(rollback).is_some());
        assert!(markers.iter().any(|marker| rollback.contains(marker)));
    }

    #[test]
    fn exec_script_is_unwrapped_into_the_real_command() {
        let call = r##"{"timestamp":"2026-11-12T09:06:13.439Z","type":"response_item","payload":{"type":"custom_tool_call","status":"completed","call_id":"call_29b2","name":"exec","input":"text(await tools.exec_command({cmd:\"cargo test -p meowo-agent\",workdir:\"C:/repo\",max_output_tokens:3000}));"}}"##;
        let items = parse_chat_items(call);
        match items.as_slice() {
            [ChatItem::ToolUse { id, name, kind, summary, detail, .. }] => {
                assert_eq!(id, "call_29b2#0");
                assert_eq!(name, "exec_command");
                assert_eq!(*kind, ToolKind::Run);
                assert_eq!(summary, "cargo test -p meowo-agent");
                assert!(matches!(detail, Some(ToolDetail::Command { command, .. }) if command == "cargo test -p meowo-agent"));
            }
            other => panic!("{other:?}"),
        }
        let output = r##"{"timestamp":"2026-11-12T09:06:18.684Z","type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"call_29b2","output":[{"type":"input_text","text":"Script completed\nWall time 5.2 seconds\nOutput:\n"},{"type":"input_text","text":"{\"chunk_id\":\"aad648\",\"wall_time_seconds\":1.8,\"exit_code\":101,\"original_token_count\":19,\"output\":\"error: test failed\\n\"}"}]}}"##;
        match parse_chat_items(output).as_slice() {
            [ChatItem::ToolResult { tool_use_id, text, is_error, exit_code, .. }] => {
                assert_eq!(tool_use_id.as_deref(), Some("call_29b2#0"));
                assert_eq!(text, "error: test failed\n");
                assert!(*is_error, "非零退出必须标成失败");
                assert_eq!(*exit_code, Some(101));
            }
            other => panic!("{other:?}"),
        }
    }

    /// 一段脚本连调补丁和命令：各出一行，补丁带逐文件的 diff 与增删行数；回执按 text() 分段对上号。
    #[test]
    fn exec_script_with_patch_and_command_yields_one_row_each() {
        let call = r##"{"timestamp":"t","type":"response_item","payload":{"type":"custom_tool_call","call_id":"c1","name":"exec","input":"text(await tools.apply_patch(\"*** Begin Patch\\n*** Update File: src/a.rs\\n@@\\n-old\\n+new\\n+more\\n*** End Patch\"));\ntext(await tools.exec_command({cmd:\"git diff --stat\"}));"}}"##;
        let items = parse_chat_items(call);
        assert_eq!(items.len(), 2);
        match &items[0] {
            ChatItem::ToolUse { id, name, kind, summary, detail: Some(ToolDetail::Patch { files }), .. } => {
                assert_eq!((id.as_str(), name.as_str(), *kind), ("c1#0", "apply_patch", ToolKind::Edit));
                assert_eq!(summary, "src/a.rs");
                assert_eq!((files[0].added, files[0].removed), (2, 1));
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(&items[1], ChatItem::ToolUse { id, kind: ToolKind::Run, .. } if id == "c1#1"));
        let output = r##"{"timestamp":"t","type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"c1","output":[{"type":"input_text","text":"Script completed\nWall time 0.4 seconds\nOutput:\n"},{"type":"input_text","text":"{}"},{"type":"input_text","text":"{\"chunk_id\":\"ea5d29\",\"exit_code\":0,\"output\":\" src/a.rs | 3 ++-\\n\"}"}]}}"##;
        let results = parse_chat_items(output);
        assert!(matches!(
            results.as_slice(),
            [
                ChatItem::ToolResult { tool_use_id: Some(first), is_error: false, .. },
                ChatItem::ToolResult { tool_use_id: Some(second), is_error: false, exit_code: Some(0), text, .. },
            ] if first == "c1#0" && second == "c1#1" && text.contains("src/a.rs")
        ));
    }

    /// 协作类工具不是「派出子任务」；派出子代理的摘要是任务名，不是加密的 message。
    #[test]
    fn collaboration_tools_are_classified_by_table() {
        let kind_of = |name: &str, args: &str| {
            let line = serde_json::json!({"type": "response_item", "payload": {
                "type": "function_call", "name": name, "arguments": args, "call_id": "c"}})
            .to_string();
            match parse_chat_items(&line).as_slice() {
                [ChatItem::ToolUse { kind, summary, .. }] => (*kind, summary.clone()),
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(
            kind_of("spawn_agent", r#"{"task_name":"gemini_e2e","fork_turns":"all","message":"gAAAAABq9ddVY9O3"}"#),
            (ToolKind::Agent, "gemini_e2e".to_string())
        );
        assert_eq!(kind_of("wait_agent", r#"{"timeout_ms":10000}"#), (ToolKind::Other, String::new()));
        assert_eq!(kind_of("list_agents", "{}"), (ToolKind::Other, String::new()));
        assert_eq!(
            kind_of("send_message", r#"{"target":"/root","message":"gAAAAABq9YGatHbP"}"#),
            (ToolKind::Other, "/root".to_string())
        );
        assert_eq!(
            kind_of("wait", r#"{"cell_id":"g9:1","yield_time_ms":10000,"max_tokens":12000}"#),
            (ToolKind::Other, "g9:1".to_string())
        );
    }

    #[test]
    fn turn_aborted_becomes_an_interrupted_divider() {
        let line = r#"{"timestamp":"2026-11-12T15:16:16.944Z","type":"event_msg","payload":{"type":"turn_aborted","turn_id":"01a1d032","reason":"interrupted","duration_ms":1521570}}"#;
        assert!(matches!(
            parse_chat_items(line).as_slice(),
            [ChatItem::Meta { kind, .. }] if kind == "interrupted"
        ));
    }

    /// 会话级「出错」与时间线的错误卡同源：回合带错收尾即置位，新回合开始即清掉。
    #[test]
    fn analysis_parser_reports_turn_error_until_next_turn() {
        let mut parser = CodexParser::default();
        parser.fold_line(r#"{"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}"#);
        assert!(parser.to_info().error.is_none());
        let failed = r#"{"timestamp":"t4","type":"event_msg","payload":{"type":"task_complete","last_agent_message":null,"error":{"message":"Your access token could not be refreshed.","codex_error_info":"unauthorized"}}}"#;
        parser.fold_line(failed);
        let error = parser.to_info().error.expect("回合带错收尾应置位");
        assert_eq!(error.label, "需要重新登录");
        // 时间线上同一行就是那张错误卡，标签一致。
        assert!(matches!(
            parse_chat_items(failed).as_slice(),
            [ChatItem::TurnError { label, .. }] if *label == error.label
        ));
        parser.fold_line(r#"{"type":"event_msg","payload":{"type":"task_started","turn_id":"t2"}}"#);
        assert!(parser.to_info().error.is_none(), "新回合开始后不再报错");
        parser.fold_line(r#"{"type":"event_msg","payload":{"type":"task_complete","last_agent_message":"done"}}"#);
        assert!(parser.to_info().error.is_none());
    }

    #[test]
    fn task_complete_error_becomes_turn_error() {
        let unauthorized = r#"{"timestamp":"t4","type":"event_msg","payload":{"type":"task_complete","last_agent_message":null,"error":{"message":"Your access token could not be refreshed.","codex_error_info":"unauthorized"}}}"#;
        assert!(matches!(
            &parse_chat_items(unauthorized)[0],
            ChatItem::TurnError { label, text, .. }
                if label == "需要重新登录" && text.contains("could not be refreshed")
        ));
        // 正常收尾（error=null）不产出。
        assert!(parse_chat_items(
            r#"{"type":"event_msg","payload":{"type":"task_complete","last_agent_message":"done","error":null}}"#
        )
        .is_empty());
    }

    /// 回合中途送进去的话与回合开头那条写法相同，只有 turn_id 说明它们同属一个回合
    /// （本机 rollout 01a13d51 的 1962、1966 行，回合 01a13e4c；正文已换成占位）。
    #[test]
    fn user_message_carries_the_turn_id_from_the_record() {
        let line = r#"{"timestamp":"2026-10-15T06:49:36.271Z","ordinal":1965,"type":"event_msg","payload":{"type":"item_completed","thread_id":"01a13d51-8612-7a62-adab-5bdfe4daf61f","turn_id":"01a13e4c-2c55-7831-a8de-d0f6ddfb65d6","item":{"type":"UserMessage","id":"01a13e52-cd0e-7ae0-a8bc-4f7f2f45c10d","client_id":"6b982180-ed27-49ff-b20b-159a3d283a00","content":[{"type":"text","text":"clippy 也报错","text_elements":[]}]},"started_at_ms":1792046976271,"completed_at_ms":1792046976271}}"#;
        assert!(matches!(
            parse_chat_items(line).as_slice(),
            [ChatItem::UserText { turn_id: Some(turn), interjected: false, .. }]
                if turn == "01a13e4c-2c55-7831-a8de-d0f6ddfb65d6"
        ));
        // 老版本的 user_message 事件没有 turn_id。
        let old = r#"{"timestamp":"t1","type":"event_msg","payload":{"type":"user_message","message":"修复测试"}}"#;
        assert!(matches!(
            parse_chat_items(old).as_slice(),
            [ChatItem::UserText { turn_id: None, .. }]
        ));
    }
    /// token_count 的累计值：未缓存输入 = 总输入 − 读 − 写；info 为 null 的行不覆盖。
    #[test]
    fn token_totals_come_from_latest_total_usage() {
        let mut p = CodexParser::default();
        p.fold_line(r#"{"timestamp":"2026-12-05T12:55:40.000Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":100,"cached_input_tokens":60,"cache_write_input_tokens":10,"output_tokens":5},"last_token_usage":{"input_tokens":100,"cached_input_tokens":60,"output_tokens":5}}}}"#);
        p.fold_line(r#"{"type":"event_msg","payload":{"type":"token_count","info":null}}"#);
        let t = p.to_info().tokens.expect("tokens");
        assert_eq!((t.input, t.cache_read, t.cache_write, t.output), (30, 60, 10, 5));
        assert_eq!(t.last_prompt, 100);
        assert!(t.last_call_ms.is_some());
    }

    /// 时间线：相邻两条累计值相减才是一次调用；同一累计值重报不重复计。
    #[test]
    fn token_timeline_takes_differences_of_running_totals() {
        let line = |at: &str, input: u64, cached: u64, out: u64| {
            format!(
                r#"{{"timestamp":"{at}","type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":{input},"cached_input_tokens":{cached},"output_tokens":{out}}}}}}}}}"#
            )
        };
        let mut p = CodexParser::default();
        p.fold_line(&line("2026-12-10T10:00:00.000Z", 100, 60, 5));
        p.fold_line(&line("2026-12-10T10:00:01.000Z", 100, 60, 5));
        p.fold_line(&line("2026-12-10T23:59:00.000Z", 250, 160, 9));
        let info = p.to_info();
        let ms = |s: &str| crate::codec::iso8601_to_unix_ms(s).unwrap();
        assert_eq!(
            info.token_timeline.buckets(),
            &[(ms("2026-12-10T10:00:00.000Z"), [40, 60, 0, 5]), (ms("2026-12-10T23:45:00.000Z"), [50, 100, 0, 4])]
        );
        let t = info.tokens.unwrap();
        assert_eq!((t.input, t.cache_read, t.output), (90, 160, 9));
    }

    /// fork：日志前面拼着父会话的前缀，线程 id 换了之后才是 fork 自己的调用；
    /// fork 的首个累计值含父会话用量，这一次按 last_token_usage 记。回溯续写段（同一线程 id）照旧累计。
    #[test]
    fn token_timeline_counts_only_the_forks_own_calls() {
        let meta = |id: &str, forked: bool| {
            let extra = if forked { r#","forked_from_id":"parent""# } else { "" };
            format!(r#"{{"timestamp":"2026-12-10T09:00:00.000Z","type":"session_meta","payload":{{"id":"{id}"{extra},"base_instructions":"x"}}}}"#)
        };
        let tc = |at: &str, total: u64, last: u64| {
            format!(
                r#"{{"timestamp":"{at}","type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":{total},"cached_input_tokens":0,"output_tokens":0}},"last_token_usage":{{"input_tokens":{last},"cached_input_tokens":0,"output_tokens":0}}}}}}}}"#
            )
        };
        let ms = |s: &str| crate::codec::iso8601_to_unix_ms(s).unwrap();
        // 拼了父会话前缀的 fork。
        let mut p = CodexParser::default();
        for l in [
            meta("parent", false),
            tc("2026-12-10T09:01:00.000Z", 100, 100),
            meta("parent", false), // 回溯续写段：同一线程，前面的照算
            tc("2026-12-10T09:02:00.000Z", 150, 50),
            meta("fork", true),
            tc("2026-12-10T10:01:00.000Z", 170, 20),
            tc("2026-12-10T10:02:00.000Z", 175, 5),
        ] {
            p.fold_line(&l);
        }
        assert_eq!(p.to_info().token_timeline.buckets(), &[(ms("2026-12-10T10:00:00.000Z"), [25, 0, 0, 0])]);
        // 没拼前缀、只有 fork 自己的 rollout：首个累计值含父会话的 150。
        let mut p = CodexParser::default();
        for l in [meta("fork", true), tc("2026-12-10T10:01:00.000Z", 170, 20), tc("2026-12-10T10:02:00.000Z", 175, 5)] {
            p.fold_line(&l);
        }
        assert_eq!(p.to_info().token_timeline.buckets(), &[(ms("2026-12-10T10:00:00.000Z"), [25, 0, 0, 0])]);
        // 冒号后带空格的写法同样认得。
        let mut p = CodexParser::default();
        for l in [meta("parent", false), tc("2026-12-10T09:01:00.000Z", 100, 100), meta("fork", true).replace("\":", "\": "), tc("2026-12-10T10:01:00.000Z", 120, 20)] {
            p.fold_line(&l);
        }
        assert_eq!(p.to_info().token_timeline.buckets(), &[(ms("2026-12-10T10:00:00.000Z"), [20, 0, 0, 0])]);
        // 同一线程的续写段不清零。
        let mut p = CodexParser::default();
        for l in [meta("a", false), tc("2026-12-10T09:01:00.000Z", 100, 100), meta("a", false), tc("2026-12-10T09:02:00.000Z", 150, 50)] {
            p.fold_line(&l);
        }
        assert_eq!(p.to_info().token_timeline.buckets(), &[(ms("2026-12-10T09:00:00.000Z"), [150, 0, 0, 0])]);
    }

}

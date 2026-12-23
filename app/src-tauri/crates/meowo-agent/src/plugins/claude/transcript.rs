//! claude 的 transcript：`~/.claude/projects/<encode(cwd)>/<session_id>.jsonl` 的路径布局，
//! 与该 JSONL 的增量解析（标题 / 卡死错误 / 上下文占用 / 正文预览）。
//!
//! 这些代码此前住在 `meowo-store`（`analyze.rs` + `title.rs` + `transcript_spec.rs`），于是
//! 「读一个 JSONL 文件」平白拖着 rusqlite 依赖，claude 专属的路径布局也伪装成了通用的 store API。
//! 通用部分（`TranscriptInfo` / trait / `TranscriptCache`）见 `crate::transcript`。

#[cfg(test)]
use crate::transcript::ChatItem;
use crate::transcript::{
    preview_text, BackgroundTask, CompactionDetail, DiffHunk, SubagentOutcome, SubagentRef, SubagentSpec,
    SubagentStream, ToolDetail, ToolFacts, ToolKind, TranscriptEvent, TranscriptInfo,
    TranscriptParser, TranscriptSpec, TurnError,
};
use std::borrow::Cow;
use std::path::{Path, PathBuf};

/// 从 `<tag>值</tag>` 里抠值。task-notification 的格式是 CLI 固定生成的单层标签,
/// 不需要真 XML 解析;取不到返回 None。
pub(super) fn tag_text<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..].find(&format!("</{tag}>"))? + start;
    Some(text[start..end].trim())
}

/// `<task-notification>` user 消息 → 该 tool_use 的合成回执。形态(真实 transcript 取证):
/// `<task-notification><task-id>…<tool-use-id>toolu_x</tool-use-id><output-file>…
/// <status>completed</status><summary>…</summary></task-notification>`。
///
/// **`tool-use-id` 不是恒有的**:forked skill(`/code-review` 等)的通知只带 `<task-id>`
/// (真机取证 2026-08-26:`<task-id>acb7f0cbde2eb991a</task-id>` + `<status>failed</status>`,
/// 整条通知没有 tool-use-id)。此前这里 `?` 直接短路,那条通知被当成普通用户消息丢掉,
/// 于是后台 skill 的委派永远停在「运行中」——实拍:一条 11:36 就失败结束的审查,在会话
/// 剩下的三个半小时里一直挂着运行中。
///
/// 缺 tool-use-id 时改用 `task-id` 当回执的挂载点。`task-id` 一律填进 `task_id`——前端
/// (`collectSubagentReceipts`)按 task_id 归属:启动回执早已用同一个 id 登记过属主
/// (见 [`parse_events`] 给启动回执补 agentId 那段),这条结局便落回原委派。这与
/// `TaskOutput` 拉取结局走的是同一条既有路由,不新增机制。
/// tool-use-id 也不一定是委派本体：SendMessage 续上后那一段的完成通知指向 SendMessage 那次调用,
/// 只有 task-id 能把它归回原委派(做空第三轮 #8,shop 会话实拍)。
///
/// 两者都缺则无从关联,返回 None,调用方按普通 user 文本处理。
fn task_notification_result(
    text: &str,
    base_id: &str,
    timestamp: Option<String>,
) -> Option<TranscriptEvent> {
    if !text.trim_start().starts_with("<task-notification>") {
        return None;
    }
    let tool_use_id = tag_text(text, "tool-use-id")
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let task_id = tag_text(text, "task-id")
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    // 有 tool-use-id 就直连原委派(无需路由);否则靠 task-id 归属。
    let anchor = tool_use_id.clone().or_else(|| task_id.clone())?;
    // status 缺省按 completed:通知本身就意味着「结束了」,分不清成败时宁可少报失败。
    let failed = tag_text(text, "status").is_some_and(|s| s.eq_ignore_ascii_case("failed"));
    // killed / stopped：没跑完就停了（进程被结束、会话关闭后恢复时 Claude 补写 stopped，2026-11-17 实拍），
    // 不是完成也不是失败，按「已中断」报（同 codex interrupt_agent 的口径：三个计数都是 0）。
    let interrupted = tag_text(text, "status")
        .is_some_and(|s| s.eq_ignore_ascii_case("killed") || s.eq_ignore_ascii_case("stopped"));
    let summary = tag_text(text, "summary").unwrap_or("task completed").to_string();
    // 「还在等自己的后台活儿」带 status=completed，结论已经交了，只是它派出的后台活儿还在跑：按完成算，
    // 另标 background_running 让徽标次行提示「后台仍在运行」。不按进行中算：本机实拍 9 次里 4 次之后
    // 再无 finished（做空第二轮），挂进行中会永远占着面板；有 finished 的那条到了就不再带这个标。
    let waiting = !failed && super::subagent_prompt::waiting_task_id(text).is_some();
    Some(TranscriptEvent::ToolResult {
        id: base_id.to_string(),
        timestamp,
        tool_call_id: Some(anchor),
        text: summary,
        is_error: failed,
        subagent: Some(SubagentOutcome {
            running: 0,
            completed: u32::from(!failed && !interrupted),
            failed: u32::from(failed),
            background_running: waiting && !interrupted,
            // 一律带上 task-id,前端按「同 task-id 首见者为委派本体」归回原委派。以前有 tool-use-id
            // 就不带:SendMessage 续上后那一段的完成通知,tool-use-id 指向的是 SendMessage 那次调用
            // (shop 会话实拍两次),结局记到 SendMessage 名下,原委派被续上回执翻回运行中后一直挂着
            // (实拍 02:44 挂到 04:39)。常规委派的 tool-use-id 本来就是委派本体,带上 task-id 路由结果不变。
            task_id,
            interrupted,
        }),
        patch: None,
        facts: ToolFacts::default(),
    })
}

/// 子代理收尾时发回主会话的回报（queued_command，origin.kind = "peer"）→ 该委派的结局回执。
/// 后台委派的启动回执只说「已派出」，真正的结论就在这条回报里；按 senderTaskId（= 启动回执
/// 里的 agentId）挂载，前端经 task_id 路由归回原委派，与 forked skill 的通知同一条路。
///
/// 只认正文以 `[Subagent hand-back]` 起头的收尾回报（行首锚定，见 transcript 引用污染）；
/// 子代理中途发来的普通消息不是结局，也不是用户说的话，返回 None 由调用方丢弃。
fn peer_handback_result(
    origin: &serde_json::Value,
    base_id: &str,
    timestamp: Option<String>,
) -> Option<TranscriptEvent> {
    let body = origin.get("body").and_then(|x| x.as_str())?;
    if !body.trim_start().starts_with("[Subagent hand-back]") {
        return None;
    }
    let task_id = origin
        .get("senderTaskId")
        .or_else(|| origin.get("from"))
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())?
        .to_string();
    // 回报正文前是一段固定的说明框（「The report follows:」），之后每行被统一缩进两格。
    let report = body
        .split_once("The report follows:")
        .map(|(_, rest)| {
            rest.lines()
                .map(|line| line.strip_prefix("  ").unwrap_or(line))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_else(|| body.to_string());
    Some(TranscriptEvent::ToolResult {
        id: base_id.to_string(),
        timestamp,
        tool_call_id: Some(task_id.clone()),
        text: report.trim().to_string(),
        is_error: false,
        subagent: Some(SubagentOutcome {
            running: 0,
            completed: 1,
            failed: 0,
            background_running: false,
            task_id: Some(task_id),
            interrupted: false,
        }),
        patch: None,
        facts: ToolFacts::default(),
    })
}

fn text_from_content(value: &serde_json::Value) -> String {
    if let Some(s) = value.as_str() {
        return s.to_string();
    }
    value
        .as_array()
        .map(|parts| {
            parts
                .iter()
                .filter_map(|part| {
                    part.as_str().map(str::to_string).or_else(|| {
                        part.get("text")
                            .and_then(|v| v.as_str())
                            .map(str::to_string)
                    })
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

/// 工具回执正文。回执里带了内嵌图片块时，CC 会给每张图再补一个只有
/// `[Image: source: <会话目录>\tool-results\mcp-*-blob-*.png]` 的文字块（告诉模型图另存在哪，
/// 2026-12-08 kimi-cu 截图实测）。图已经由图片块落进 images/tool/ 并出引用行
/// （见 [`tool_result_image_refs`]），这些补充块不进正文：否则同一张图出两次，
/// 而且那个路径在 Meowo 可读目录之外，前端只能显示成坏图。
fn tool_result_text(content: &serde_json::Value) -> String {
    let Some(parts) = content.as_array() else {
        return text_from_content(content);
    };
    let has_image = parts
        .iter()
        .any(|part| part.get("type").and_then(|x| x.as_str()) == Some("image"));
    if !has_image {
        return text_from_content(content);
    }
    let kept: Vec<serde_json::Value> = parts
        .iter()
        .filter(|part| {
            let text = part
                .as_str()
                .or_else(|| part.get("text").and_then(|v| v.as_str()));
            !text.is_some_and(is_image_ref_only)
        })
        .cloned()
        .collect();
    text_from_content(&serde_json::Value::Array(kept))
}

/// 整段只有图片引用行（可以多行、可以带空行），没有别的文字。
fn is_image_ref_only(text: &str) -> bool {
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty()).peekable();
    lines.peek().is_some()
        && lines.all(|line| line.starts_with("[Image") && line.contains(": source: ") && line.ends_with(']'))
}

fn compact_json(value: Option<&serde_json::Value>, max: usize) -> String {
    let mut s = value
        .map(|v| {
            if let Some(text) = v.as_str() {
                text.to_string()
            } else {
                v.to_string()
            }
        })
        .unwrap_or_default();
    if s.chars().count() > max {
        s = s.chars().take(max).collect::<String>();
        s.push('…');
    }
    s
}

fn tool_summary(name: &str, input: Option<&serde_json::Value>) -> String {
    // 任务列表工具的摘要是前端的**数据源**,不只是展示:CC 对 TaskCreate/TaskUpdate 这类
    // harness 内部工具不触发 PostToolUse hook(实测,reporter 端手喂事件能落库、真调用
    // 不触发),transcript 是任务列表的唯一来源,前端从 items 里累积重建。
    // TaskUpdate 只留三个关键字段:整包 input 里 metadata/addBlocks 等可能把 JSON 顶过
    // 截断上限,截一刀前端就 parse 不回来了。
    if name == "TaskUpdate" {
        if let Some(input) = input {
            let slim = serde_json::json!({
                "taskId": input.get("taskId"),
                "status": input.get("status"),
                "subject": input.get("subject"),
            });
            return compact_json(Some(&slim), 800);
        }
    }
    // Skill 调用摘要 = 用户敲的那行命令(`/code-review 1692 高强度`)。整包 JSON 兜底
    // (`{"skill":"code-review","args":"…"}`)对用户没有意义;而 forked skill 的委派本体
    // **没有** subagent 信息(见 [`forked_skill_outcome`]),前端的子任务行就靠这个摘要
    // 当标题。刻意与侧车 meta 的 `description` 同形——[`locate_forked`] 拿它做外键。
    if name == "Skill" {
        if let Some(skill) = input.and_then(|v| v.get("skill")).and_then(|v| v.as_str()) {
            return skill_invocation_desc(skill, input.and_then(|v| v.get("args")));
        }
    }
    let key = match name {
        // Windows 上 CC 另有 PowerShell 工具,入参形状与 Bash 相同;漏了它摘要会落到
        // 整包 JSON 兜底(实拍:对话页显示 `PowerShell({"command":"Get-Process …`)。
        "Bash" | "PowerShell" => "command",
        "WebSearch" => "query",
        "Read" | "Write" | "Edit" => "file_path",
        // 子任务委派：摘要取那句任务描述。缺了这条会落到下面的整包 JSON 兜底，
        // 而 prompt 动辄上千字——摘要行会变成一段被截断的 prompt 泥巴。
        "Agent" | "Task" => "description",
        // 任务标题;description 同样动辄几百字,兜底 JSON 会被截坏(见上)。
        "TaskCreate" => "subject",
        _ => "",
    };
    if !key.is_empty() {
        if let Some(s) = input.and_then(|v| v.get(key)).and_then(|v| v.as_str()) {
            return compact_json(Some(&serde_json::Value::String(s.to_string())), 800);
        }
    }
    compact_json(input, 800)
}

/// 详情正文上限（字符）。Write 一次几百行很常见，整段进 IPC 也就几十 KB；再大的
/// （生成的数据文件、长日志）截到这里——前端只做预览，靠 truncated 标注「已截断」。
const DETAIL_TEXT_MAX_CHARS: usize = 16_000;

fn clip_detail(text: &str) -> (String, bool) {
    if text.chars().count() > DETAIL_TEXT_MAX_CHARS {
        (text.chars().take(DETAIL_TEXT_MAX_CHARS).collect(), true)
    } else {
        (text.to_string(), false)
    }
}

/// 工具调用的结构化详情（对话页展开看的那份，见 [`ToolDetail`]）。只认 CC 内置的五类
/// 文件/终端/搜索工具；MCP 与 harness 内部工具（TaskCreate 等）留 None，前端退回摘要。
/// 行数按完整 content 数，与 CC 终端里「Wrote N lines」同口径，截断不影响它。
fn tool_detail(name: &str, input: Option<&serde_json::Value>) -> Option<ToolDetail> {
    let input = input?;
    let text = |key: &str| input.get(key).and_then(|v| v.as_str()).map(str::to_string);
    let num = |key: &str| input.get(key).and_then(|v| v.as_u64()).map(|v| v.min(u32::MAX as u64) as u32);
    match name {
        "Write" => {
            let full = text("content")?;
            let lines = full.lines().count() as u32;
            let (content, truncated) = clip_detail(&full);
            Some(ToolDetail::Write { path: text("file_path")?, content, lines, truncated })
        }
        "Edit" => {
            let (old, old_cut) = clip_detail(&text("old_string")?);
            let (new, new_cut) = clip_detail(&text("new_string")?);
            Some(ToolDetail::Edit {
                path: text("file_path")?,
                old,
                new,
                replace_all: input.get("replace_all").and_then(|v| v.as_bool()).unwrap_or(false),
                truncated: old_cut || new_cut,
            })
        }
        "Bash" | "PowerShell" => Some(ToolDetail::Command { command: text("command")?, description: text("description") }),
        "Read" => Some(ToolDetail::Read { path: text("file_path")?, offset: num("offset"), limit: num("limit") }),
        "Grep" | "Glob" => Some(ToolDetail::Search { pattern: text("pattern")?, path: text("path"), glob: text("glob") }),
        _ => None,
    }
}

/// Meowo 发图工具在 CC 里的全名（`mcp__<服务器>__<工具>`）。
const CLAUDE_SEND_IMAGE: &str = "mcp__meowo__send_image";

/// CC 内置工具 → 语义类别。表里没有的（MCP、harness 内部工具如 TaskCreate / ToolSearch /
/// KillShell / BashOutput）一律 Other，界面显示工具自己的名字——此前前端按名字子串猜，
/// ToolSearch 因含 search 被当成「搜索」，KillShell 因含 shell 被当成「运行」。
fn tool_kind(name: &str) -> ToolKind {
    match name {
        "Bash" | "PowerShell" => ToolKind::Run,
        "Read" | "NotebookRead" => ToolKind::Read,
        "Write" => ToolKind::Write,
        "Edit" | "MultiEdit" | "NotebookEdit" => ToolKind::Edit,
        "Grep" | "Glob" => ToolKind::Search,
        "WebFetch" | "WebSearch" => ToolKind::Web,
        "Agent" | "Task" => ToolKind::Agent,
        "TodoWrite" => ToolKind::Todo,
        _ => ToolKind::Other,
    }
}

/// 回执行上的 `toolUseResult` 里的显式事实：读到的真实行数、搜索命中数、命令是否被打断。
/// 回执正文在下面被截到 4000 字符，前端按正文行数去数，读一个大文件会被严重少报
/// （走查 A5）；CC 自己记了真实数字，直接用。
/// - Read：`file.numLines`（本次读到的行数）。
/// - Grep：`mode == "content"` 时 `numLines`，否则 `numFiles`；Glob：`numFiles`。
/// - Bash：`interrupted`。退出码 CC 不单独记，失败回执正文以 `Exit code N` 起头，从那里取。
fn tool_facts(v: &serde_json::Value, text: &str, is_error: bool) -> ToolFacts {
    let result = v.get("toolUseResult");
    let num = |pointer: &str| {
        result
            .and_then(|r| r.pointer(pointer))
            .and_then(|x| x.as_u64())
            .map(|n| n.min(u32::MAX as u64) as u32)
    };
    let count = num("/file/numLines").or_else(|| {
        let result = result?;
        if result.get("mode").and_then(|x| x.as_str()) == Some("content") {
            num("/numLines")
        } else {
            num("/numFiles")
        }
    });
    let exit_code = is_error
        .then(|| {
            text.trim_start()
                .strip_prefix("Exit code ")?
                .split(|c: char| !c.is_ascii_digit() && c != '-')
                .next()?
                .parse::<i32>()
                .ok()
        })
        .flatten();
    ToolFacts {
        exit_code,
        count,
        interrupted: unfinished_receipt(text)
            || result
                .and_then(|r| r.get("interrupted"))
                .and_then(|x| x.as_bool())
                .unwrap_or(false),
    }
}

/// CC 自己补写的「这次调用没跑完」回执。会话在调用途中结束（进程被杀、窗口被关），下次接续时
/// CC 给那条悬空的调用补一条回执；回复被中途停掉时同理。它们带 `is_error: true`，可这不是
/// 工具失败，是没跑完：标成被打断，前端显示「已中断」而不是红色报错加一段英文。
///
/// 取证（2026-11-14，本机 172 份主链 transcript、41896 次调用）：没有回执的调用只有 3 次，
/// 其余悬空调用都被 CC 用下面两句补上了——会话结束 16 次（2.1.303 到 2.1.323），回复被停 11 次
/// （2.1.302、2.1.322）。所以 claude 的「无回执」在记录里几乎总是这条显式回执。
fn unfinished_receipt(text: &str) -> bool {
    const MARKERS: [&str; 2] = [
        "[Tool call interrupted: the session ended before this call's result was recorded",
        "Interrupted: the response that made this tool call was stopped",
    ];
    let text = text.trim_start();
    MARKERS.iter().any(|marker| text.starts_with(marker))
}

/// Skill 调用的展示形态:`/<skill> <args>`(args 为空则只有 `/<skill>`)。
///
/// 这个串同时是 forked skill 的**外键**:侧车 meta 的 `description` 恰好是同一形态
/// (实测 `{"description":"/code-review 1692 高强度","name":"code-review","spawnDepth":1}`),
/// fork 出的顶层 agent 又偏偏不带 `toolUseId`——没有别的东西能把它连回主链那条 Skill 调用。
fn skill_invocation_desc(skill: &str, args: Option<&serde_json::Value>) -> String {
    match args.and_then(|v| v.as_str()).map(str::trim) {
        Some(args) if !args.is_empty() => format!("/{skill} {args}"),
        _ => format!("/{skill}"),
    }
}

// 排队插话里内嵌图片的落盘上限与粘贴附件共用同一份（fsutil 单点定义）——
// CC 对单图另有更紧的限制，这里只挡异常脏数据把临时目录写爆。
use crate::fsutil::PASTE_MAX_BYTES;

/// 把 user 行 / queued_command 里的内嵌 base64 图片块落成本地文件，返回可写进
/// `[Image: source: …]` 引用的绝对路径。落盘走 fsutil 的共享原语（`$TEMP/meowo-paste/queued/`，
/// 在 asset 协议 scope 内，前端才能渲染缩略图；与粘贴附件同归 TTL 清理，清掉后重解析
/// 会按同名重建；按行 uuid + 块序号命名幂等）。任何失败都返回 None：正文照常显示，
/// 只是这张图退化为不显示。
fn persist_inline_image(base_id: &str, index: usize, ext: &str, data: &str) -> Option<PathBuf> {
    // uuid 之外的 id 形态（回退的 "message" 等）也进得来，过滤成文件名安全字符集。
    let safe_id: String = base_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(64)
        .collect();
    if safe_id.is_empty() {
        return None;
    }
    // 编码后长度 ≈ 4/3 原始大小：先按编码长度挡超大 payload，再解码（同粘贴附件的写法）。
    if data.len() > PASTE_MAX_BYTES / 3 * 4 + 4 {
        return None;
    }
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data.as_bytes())
        .ok()?;
    crate::fsutil::persist_paste_bytes(&format!("{safe_id}-{index}"), ext, &bytes)
}

/// thinking 块是不是 narration(模型说给用户听的过程旁白)。CC 2.1.304 起旁白以 `type:"thinking"`
/// 落盘,终端里却按正文(● 行)显示;区分它的 `narration_block_indexes` 只在 stream 帧包装层,
/// 不进 transcript。磁盘上唯一的判据是签名:base64 的 protobuf 头里带着块种类串,
/// 实测真 thinking 为 `thinking`、旁白为 `narration`(全机 5222 块:有字的 689 块全是后者,
/// 真 thinking 文本一律被隐去为空)。不认识的签名保守地当 thinking——宁可进折叠区,不冒充正文。
fn is_narration_block(block: &serde_json::Value) -> bool {
    use base64::Engine;
    let Some(sig) = block.get("signature").and_then(|x| x.as_str()) else {
        return false;
    };
    // 种类串在头部前 ~30 字节;只解码前 64 字符(4 的倍数,恰好 48 字节),不碰整段签名。
    let head = sig.get(..64).unwrap_or(sig);
    base64::engine::general_purpose::STANDARD
        .decode(head.as_bytes())
        .is_ok_and(|bytes| bytes.windows(9).any(|w| w == b"narration"))
}

/// content 数组里第 `index` 块若是内嵌 base64 图片，落盘并返回 `[Image: source: …]` 引用行。
fn inline_image_ref(base_id: &str, index: usize, block: &serde_json::Value) -> Option<String> {
    if block.get("type").and_then(|x| x.as_str()) != Some("image") {
        return None;
    }
    let source = block.get("source")?;
    if source.get("type").and_then(|x| x.as_str()) != Some("base64") {
        return None;
    }
    // 渲染端按扩展名认图（Message.tsx 的 IMAGE_EXTENSIONS），未知类型不落盘。
    let ext = match source.get("media_type").and_then(|x| x.as_str()) {
        Some("image/png") => "png",
        Some("image/jpeg") => "jpg",
        Some("image/gif") => "gif",
        Some("image/webp") => "webp",
        _ => return None,
    };
    let data = source.get("data").and_then(|x| x.as_str())?;
    let path = persist_inline_image(base_id, index, ext, data)?;
    Some(format!("[Image: source: {}]", path.display()))
}

/// CC 贴图后紧跟一条 `isMeta` 伴随行，只含 `[Image: source: <image-cache 路径>]`（告诉
/// 模型图从哪来）。它不能当图片来源：多账号 profile 下路径落在
/// `~/.meowo/profiles/claude/<账号>/image-cache/`，不在 asset scope 内；且 CC 事后会清空
/// image-cache，历史图必坏（实测本机两处 image-cache 目录均已不存在，终端贴图在对话里
/// 看不到的根因）。图片改由同 promptId 主行的内嵌 base64 落盘提供（实测 412 条伴随行
/// 全部配对到带 image 块的主行），伴随行整条丢弃，否则同一张图出两次。
/// tool_result.content 里的图：MCP browser_screenshot（text + image）、Read 读图片（只有 image）。
/// 沿用用户图片的引用格式，前端拆成缩略图；base64 不进聊天 DTO。
/// 落进持久目录 `images/tool/`（按内容哈希）：不随临时目录清理而裂图，重解析时按同内容
/// 得到同一路径。声明的 media_type 不可信，按文件头判断。
fn tool_result_image_refs(block: &serde_json::Value) -> Vec<String> {
    block
        .get("content")
        .and_then(|content| content.as_array())
        .into_iter()
        .flatten()
        .filter_map(tool_image_ref)
        .collect()
}

fn tool_image_ref(block: &serde_json::Value) -> Option<String> {
    if block.get("type").and_then(|x| x.as_str()) != Some("image") {
        return None;
    }
    let source = block.get("source")?;
    if source.get("type").and_then(|x| x.as_str()) != Some("base64") {
        return None;
    }
    let data = source.get("data").and_then(|x| x.as_str())?;
    let path = crate::images::store_tool_base64(data)?;
    Some(crate::images::image_ref_line(&path))
}

fn is_image_companion(v: &serde_json::Value, content: Option<&serde_json::Value>) -> bool {
    if v.get("isMeta").and_then(|x| x.as_bool()) != Some(true) {
        return false;
    }
    let Some(blocks) = content.and_then(|x| x.as_array()) else {
        return false;
    };
    !blocks.is_empty()
        && blocks.iter().all(|block| {
            block.get("type").and_then(|x| x.as_str()) == Some("text")
                && block
                    .get("text")
                    .and_then(|x| x.as_str())
                    .map(str::trim)
                    .is_some_and(|t| {
                        t.starts_with("[Image: source: ")
                            && t.ends_with(']')
                            && t.matches('[').count() == 1
                    })
        })
}

/// 用户按 Esc 中断回合后 CC 写进 transcript 的标记（2.1.312 实拍两种：回合中途
/// `[Request interrupted by user]`，打断工具调用时 `… for tool use]`，后者与紧跟的新消息
/// 同在一行的不同 text 块里）。它不是用户说的话：原样显示就是一个写着英文方括号的用户
/// 气泡。转成「已中断」分隔标记（对照 Kimi 的 turnInterrupted）。整块恰为标记才认，
/// 用户在消息里引用这句不会被吞（见 transcript 引用污染的教训）。
fn interrupt_marker(text: &str) -> bool {
    matches!(
        text.trim(),
        "[Request interrupted by user]" | "[Request interrupted by user for tool use]"
    )
}

fn interrupted_event(id: String, timestamp: Option<String>) -> TranscriptEvent {
    TranscriptEvent::Metadata {
        id,
        timestamp,
        kind: "interrupted".into(),
        compaction: None,
    }
}

/// 大图被缩小后 CC 补一条 `isMeta` 行告诉模型缩放比例：「[Image: original 2310x1152,
/// displayed at 2000x997. Multiply coordinates by 1.16 to map to original image.]」
/// （2.1.304 实测，纯字符串正文、整条只有这一句）。它是写给模型的，不丢的话对话页显示成
/// 一条用户气泡（用户实拍反馈）。只认整条就是这一句的：混着别的文字的不动。
fn is_image_scale_note(v: &serde_json::Value, content: Option<&serde_json::Value>) -> bool {
    if v.get("isMeta").and_then(|x| x.as_bool()) != Some(true) {
        return false;
    }
    let Some(text) = content.and_then(|x| x.as_str()).map(str::trim) else {
        return false;
    };
    text.starts_with("[Image: original ")
        && text.contains(", displayed at ")
        && text.ends_with(']')
        && text.matches('[').count() == 1
}

/// 行首是「<事件名> hook feedback:」（事件名是 Stop、SubagentStop，或带匹配器的 `PreToolUse:Bash`）。
fn is_hook_feedback(text: &str) -> bool {
    text.trim_start()
        .split_once(" hook feedback:")
        .is_some_and(|(event, _)| !event.is_empty() && event.chars().all(|c| c.is_ascii_alphanumeric() || c == ':'))
}

/// CC 把粘贴的文本按原样落盘，但前后各套一行 `<pasted_content id="6bad">` /
/// `</pasted_content id="6bad">`（2.1.296 实测，id 是 4 位 hex）。这对标签是写给模型的，
/// 不剥的话对话页会把它们当正文显示（用户实拍反馈）。只剥「整行就是标签、且开闭 id
/// 配成对」的行：正文里引用到的标签字面量（行内、或没有配对）原样保留。
fn strip_pasted_content_tags(text: &str) -> Cow<'_, str> {
    if !text.contains("<pasted_content id=\"") {
        return Cow::Borrowed(text);
    }
    fn tag_id<'a>(line: &'a str, open: &str) -> Option<&'a str> {
        line.trim()
            .strip_prefix(open)?
            .strip_suffix("\">")
            .filter(|id| !id.is_empty() && !id.contains('"'))
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let mut drop = vec![false; lines.len()];
    for (i, line) in lines.iter().enumerate() {
        if drop[i] {
            continue;
        }
        let Some(id) = tag_id(line, "<pasted_content id=\"") else {
            continue;
        };
        if let Some(close) = (i + 1..lines.len())
            .find(|&j| !drop[j] && tag_id(lines[j], "</pasted_content id=\"") == Some(id))
        {
            drop[i] = true;
            drop[close] = true;
        }
    }
    if !drop.contains(&true) {
        return Cow::Borrowed(text);
    }
    Cow::Owned(
        lines
            .iter()
            .zip(&drop)
            .filter(|(_, d)| !**d)
            .map(|(l, _)| *l)
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

fn parse_transcript_events(line: &str) -> Vec<TranscriptEvent> {
    parse_events(line, false)
}

/// `allow_sidechain`：读**子任务侧车流**时为 true。侧车文件里每一行都带 `isSidechain`，
/// 主流解析主动丢弃它们（子任务过程不该混进主时间线），但读侧车流时它们正是全部内容。
fn parse_events(line: &str, allow_sidechain: bool) -> Vec<TranscriptEvent> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
        return Vec::new();
    };
    if !allow_sidechain && v.get("isSidechain").and_then(|x| x.as_bool()) == Some(true) {
        return Vec::new();
    }
    let kind = v.get("type").and_then(|x| x.as_str()).unwrap_or("");
    let base_id = v
        .get("uuid")
        .or_else(|| v.pointer("/message/id"))
        .and_then(|x| x.as_str())
        .unwrap_or("message");
    let timestamp = v
        .get("timestamp")
        .and_then(|x| x.as_str())
        .map(str::to_string);
    let content = v.pointer("/message/content");
    match kind {
        "user" => {
            // 压缩后 CC 把整段摘要以 user 行写回（`isCompactSummary`，2.1.301 实测为纯字符串
            // 正文「This session is being continued…」），它是喂模型的上下文、不是用户说的话。
            // 当成用户气泡显示是错的（用户实拍反馈）；但它回答了压缩后最要紧的问题「它还记得
            // 什么」，对照 Kimi 的「查看摘要」改成 compact_summary 标记，前端挂到紧邻在前的
            // 分隔条上、默认收起（2.1.312 实拍：摘要行紧跟 compact_boundary，parentUuid 指向它）。
            if v.get("isCompactSummary").and_then(|x| x.as_bool()) == Some(true) {
                let text = content.map(text_from_content).unwrap_or_default();
                if text.trim().is_empty() {
                    return Vec::new();
                }
                return vec![TranscriptEvent::Metadata {
                    id: base_id.to_string(),
                    timestamp,
                    kind: "compact_summary".into(),
                    compaction: Some(CompactionDetail {
                        summary: Some(text),
                        ..CompactionDetail::default()
                    }),
                }];
            }
            // 子代理收尾回报的第二种落盘形制：主会话空闲时不走排队（queued_command），而是
            // 直接写成 isMeta 的 user 行，`origin` 挂在行顶层（2.1.312 实拍）。同样转成委派
            // 回执，不然又以用户气泡出现（用户实拍反馈）。只认收尾回报：其他 peer 消息
            // （跨会话对话）仍按下面的规则照常显示。
            if let Some(origin) = v
                .get("origin")
                .filter(|o| o.get("kind").and_then(|x| x.as_str()) == Some("peer"))
            {
                if let Some(event) = peer_handback_result(origin, base_id, timestamp.clone()) {
                    return vec![event];
                }
            }
            // 回合中途用户发来的话被 CC 包一层英文说明再喂给模型（isMeta + origin.kind = "human"，
            // 2.1.322 子代理侧车实拍）。剥回用户原话，不然子代理面板里是一大段英文。
            if let Some(text) = super::subagent_prompt::unwrap_interjection(&v) {
                return vec![TranscriptEvent::UserMessage {
                    id: base_id.to_string(),
                    timestamp,
                    text,
                    interjected: true,
                    turn_id: None,
                }];
            }
            // 工具注入给模型的内容：Skill 调用后 CC 把整份技能说明以 user 行写回
            // （`isMeta` + `sourceToolUseID`，2.1.304 实测「Base directory for this skill…」），
            // 不丢的话对话页把它显示成一大块用户气泡，像是用户自己发的（用户实拍反馈）。
            // Skill 调用本身已作为工具卡出现在时间线上。只认带 sourceToolUseID 的：同为
            // isMeta 的跨会话消息是真对话内容，要照常显示。
            if v.get("isMeta").and_then(|x| x.as_bool()) == Some(true)
                && v.get("sourceToolUseID")
                    .and_then(|x| x.as_str())
                    .is_some_and(|id| !id.is_empty())
            {
                return Vec::new();
            }
            if is_image_scale_note(&v, content) {
                return Vec::new();
            }
            // CC 随回合塞给模型的系统提醒（isMeta、正文整段是 `<system-reminder>…`，2.1.312 实拍：
            // 压缩后补一条 `<tools-used-before-summary>`）。它是给模型的上下文，不是用户说的话，
            // 不丢就顶着用户气泡出现（用户实拍反馈）。判据行首锚定 + 限 isMeta：用户自己在消息里
            // 引用这段标签时不会被吞（见 transcript 引用污染的教训）。
            if v.get("isMeta").and_then(|x| x.as_bool()) == Some(true)
                && content
                    .and_then(|x| x.as_str())
                    .is_some_and(|text| text.trim_start().starts_with("<system-reminder>"))
            {
                return Vec::new();
            }
            // hook 同步拦截（Stop hook 的 decision:block / exit 2）的反馈：isMeta 的 user 行，
            // 正文是**无标签**的纯文本「Stop hook feedback:\n<原因>」（2.1.319 实拍 IMG_2095）。
            // 前端的机器标签兜底认不出，就以用户气泡出现、像是用户自己发的。原因对人有用（hook
            // 为什么拦下 agent），不丢：包一层机器标签交给前端收成「Hook 反馈」折叠行。
            // 限 isMeta + 行首锚定：用户自己打这句话不受影响（见 transcript 引用污染的教训）。
            if v.get("isMeta").and_then(|x| x.as_bool()) == Some(true) {
                if let Some(text) = content
                    .and_then(|x| x.as_str())
                    .filter(|text| is_hook_feedback(text))
                {
                    return vec![TranscriptEvent::UserMessage {
                        id: base_id.to_string(),
                        timestamp,
                        text: format!("<hook-feedback>\n{}\n</hook-feedback>", text.trim()),
                        interjected: false,
                        turn_id: None,
                    }];
                }
            }
            if let Some(text) = content
                .and_then(|x| x.as_str())
                .filter(|s| !s.trim().is_empty())
            {
                // 后台任务(Agent 委派/后台 Bash)的完成通知:CLI 以 user 消息注入
                // `<task-notification>…<tool-use-id>…<status>…`。它不是用户说的话,
                // 且携带着后台委派的**真实结局**——主链上唯一的完成信号(启动回执只说
                // launched,侧车 meta 不记结局)。转译成该 tool_use 的合成回执,
                // 折叠徽标/进度面板的「进行中」由此翻转成完成/失败。
                // 「被用户续上」的通知也长这样，但它不是结局（见 subagent_resume_tests），吞掉不计。
                if super::subagent_prompt::resumed_task_id(text).is_some() {
                    return Vec::new();
                }
                if let Some(event) = task_notification_result(text, base_id, timestamp.clone()) {
                    return vec![event];
                }
                if interrupt_marker(text) {
                    return vec![interrupted_event(base_id.to_string(), timestamp)];
                }
                return vec![TranscriptEvent::UserMessage {
                    id: base_id.to_string(),
                    timestamp,
                    text: strip_pasted_content_tags(text).into_owned(),
                    interjected: false,
                    turn_id: None,
                }];
            }
            if is_image_companion(&v, content) {
                return Vec::new();
            }
            let blocks = content.and_then(|x| x.as_array());
            // 终端 Ctrl-V 贴图落成「text 块 + 内嵌 base64 image 块」，没有本地路径——此前
            // image 块被整个丢掉，对话里只剩「[Image #N] …」。落盘后以引用行并入同一条
            // 用户消息（与 queued_command 同款形制），前端缩略图链路直接接住。
            let image_refs: Vec<(usize, String)> = blocks
                .into_iter()
                .flatten()
                .enumerate()
                .filter_map(|(i, block)| inline_image_ref(base_id, i, block).map(|r| (i, r)))
                .collect();
            let mut events: Vec<TranscriptEvent> = blocks
                .into_iter()
                .flatten()
                .enumerate()
                .filter_map(
                    |(i, block)| match block.get("type").and_then(|x| x.as_str()) {
                        Some("text") => block
                            .get("text")
                            .and_then(|x| x.as_str())
                            .filter(|s| !s.trim().is_empty())
                            .map(|text| {
                                let id = format!("{base_id}:{i}");
                                if interrupt_marker(text) {
                                    return interrupted_event(id, timestamp.clone());
                                }
                                TranscriptEvent::UserMessage {
                                    id,
                                    timestamp: timestamp.clone(),
                                    text: strip_pasted_content_tags(text).into_owned(),
                                    interjected: false,
                                    turn_id: None,
                                }
                            }),
                        Some("tool_result") => {
                            let text = tool_result_text(
                                block.get("content").unwrap_or(&serde_json::Value::Null),
                            );
                            // 后台委派的启动回执(`Async agent launched…`)标 running——
                            // 「已回执」在这里只意味着「派出去了」,真结局由 task-notification
                            // 的合成回执(见 user 分支)后到覆盖。同步委派的回执没有结局
                            // 信号,如实留空,前端按「已回执=完成」处理。
                            let mut subagent = CLAUDE_SUBAGENTS.detect_result(&text);
                            // 启动回执补任务 id:forked skill 的回执正文里**没有**任何 id
                            // (`Skill "x" launched (forked execution…)`),而它的完成通知只带
                            // `<task-id>`——两端要靠 CC 记在**行上**的 `toolUseResult.agentId`
                            // 接起来(真机取证:`"status":"forked","agentId":"acb7f0…"`)。
                            // 不补的话这条委派永远等不到结局,面板恒挂「运行中」。
                            // 只补「在跑且尚无 id」的:已从正文抠到 id 的(Async agent launched)
                            // 不动,非启动回执不碰。
                            if let Some(outcome) = subagent.as_mut() {
                                if outcome.running > 0 && outcome.task_id.is_none() {
                                    outcome.task_id = v
                                        .pointer("/toolUseResult/agentId")
                                        .and_then(|x| x.as_str())
                                        .filter(|s| !s.is_empty())
                                        .map(str::to_string);
                                }
                            }
                            // 旧版 GUI 代答 AskUserQuestion 走 PreToolUse deny,CC 把答案记成
                            // error 回执——对用户它是「已作答」不是失败,按哨兵压平,
                            // 否则历史对话流红块 + handoff 标 [失败]。新版走 allow +
                            // updatedInput.answers,回执本就不是 error。在截断前的原始文本上
                            // 判(哨兵在文首,截断本伤不到,防御截断策略变化)。
                            let answered_by_meowo =
                                text.contains(meowo_protocol::broker::QUESTION_ANSWER_MARKER);
                            let is_error = block
                                .get("is_error")
                                .and_then(|x| x.as_bool())
                                .unwrap_or(false)
                                && !answered_by_meowo
                                && !unfinished_receipt(&text);
                            let facts = tool_facts(&v, &text, is_error);
                            let mut result_text = compact_json(Some(&serde_json::Value::String(text)), 4000);
                            for image_ref in tool_result_image_refs(block) {
                                if !result_text.is_empty() { result_text.push('\n'); }
                                result_text.push_str(&image_ref);
                            }
                            Some(TranscriptEvent::ToolResult {
                                id: format!("{base_id}:{i}"),
                                timestamp: timestamp.clone(),
                                tool_call_id: block
                                    .get("tool_use_id")
                                    .and_then(|x| x.as_str())
                                    .map(str::to_string),
                                text: result_text,
                                is_error,
                                subagent,
                                patch: structured_patch(&v),
                                facts,
                            })
                        }
                        _ => None,
                    },
                )
                .collect();
            if !image_refs.is_empty() {
                let refs = image_refs
                    .iter()
                    .map(|(_, r)| r.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                // 挂到最后一条用户正文上；纯贴图无正文时单独成条（id 取首张图的块序号，稳定）。
                match events
                    .iter_mut()
                    .rev()
                    .find_map(|e| match e {
                        TranscriptEvent::UserMessage { text, .. } => Some(text),
                        _ => None,
                    }) {
                    Some(text) => {
                        text.push('\n');
                        text.push_str(&refs);
                    }
                    None => events.push(TranscriptEvent::UserMessage {
                        id: format!("{base_id}:{}", image_refs[0].0),
                        timestamp,
                        text: refs,
                        interjected: false,
                        turn_id: None,
                    }),
                }
            }
            events
        }
        "assistant" => {
            // model=<synthetic> 是 CC 对「非模型产出的系统插入文案」的官方标记（API 错误
            // 全走它）。命中错误分类的 text 块降级为 TurnError——前端渲染成错误气泡；
            // 非错误的 synthetic 文案（如「No response requested.」）仍按普通正文显示。
            let synthetic = v
                .pointer("/message/model")
                .and_then(|x| x.as_str())
                == Some("<synthetic>");
            content
            .and_then(|x| x.as_array())
            .into_iter()
            .flatten()
            .enumerate()
            .filter_map(
                |(i, block)| match block.get("type").and_then(|x| x.as_str()) {
                    Some("text") => block
                        .get("text")
                        .and_then(|x| x.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .map(|text| {
                            if let Some(label) =
                                synthetic.then(|| classify_error(text, true)).flatten()
                            {
                                return TranscriptEvent::TurnError {
                                    id: format!("{base_id}:{i}"),
                                    timestamp: timestamp.clone(),
                                    label: label.to_string(),
                                    text: text.to_string(),
                                };
                            }
                            TranscriptEvent::AssistantMessage {
                                id: format!("{base_id}:{i}"),
                                timestamp: timestamp.clone(),
                                text: text.to_string(),
                            }
                        }),
                    Some("thinking") => block
                        .get("thinking")
                        .and_then(|x| x.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .map(|text| {
                            let id = format!("{base_id}:{i}");
                            let timestamp = timestamp.clone();
                            let text = text.to_string();
                            if is_narration_block(block) {
                                TranscriptEvent::AssistantMessage { id, timestamp, text }
                            } else {
                                TranscriptEvent::Reasoning { id, timestamp, text }
                            }
                        }),
                    Some("tool_use") => {
                        let name = block.get("name").and_then(|x| x.as_str()).unwrap_or("Tool");
                        // Meowo 的发图工具（`mcp__meowo__send_image`）：对话页显示成一条图片消息。
                        if name == CLAUDE_SEND_IMAGE {
                            let empty = serde_json::Value::Null;
                            let (kind, summary, detail) =
                                crate::images::send_image_call(block.get("input").unwrap_or(&empty));
                            return Some(TranscriptEvent::ToolCall {
                                id: block
                                    .get("id")
                                    .and_then(|x| x.as_str())
                                    .unwrap_or(base_id)
                                    .to_string(),
                                timestamp: timestamp.clone(),
                                name: name.to_string(),
                                kind,
                                summary,
                                subagent: None,
                                detail,
                                plan: None,
                            });
                        }
                        Some(TranscriptEvent::ToolCall {
                            id: block
                                .get("id")
                                .and_then(|x| x.as_str())
                                .unwrap_or(base_id)
                                .to_string(),
                            timestamp: timestamp.clone(),
                            name: name.to_string(),
                            kind: tool_kind(name),
                            summary: tool_summary(name, block.get("input")),
                            subagent: CLAUDE_SUBAGENTS.detect_call(name, block.get("input")),
                            detail: tool_detail(name, block.get("input")),
                            plan: None,
                        })
                    }
                    _ => None,
                },
            )
            .collect()
        }
        "system" if v.get("subtype").and_then(|x| x.as_str()) == Some("compact_boundary") => {
            // compactMetadata 带触发方式与压缩前 token（2.1.312 实拍
            // `{"trigger":"auto","preTokens":592064,…}`）：分隔条据此写「已自动压缩」与规模。
            let meta = v.get("compactMetadata");
            let trigger = meta
                .and_then(|m| m.get("trigger"))
                .and_then(|x| x.as_str())
                .map(str::to_string);
            let pre_tokens = meta.and_then(|m| m.get("preTokens")).and_then(|x| x.as_u64());
            let detail = (trigger.is_some() || pre_tokens.is_some()).then_some(CompactionDetail {
                trigger,
                pre_tokens,
                summary: None,
            });
            vec![TranscriptEvent::Metadata {
                id: base_id.to_string(),
                timestamp,
                kind: "compact".into(),
                compaction: detail,
            }]
        }
        // 本地命令（/context、/usage、/model…）的输出：2.1.312 起记成 system/local_command，正文是
        // `<local-command-stdout>…</local-command-stdout>`，和旧版写在 user 行里的同一种标签。按 user
        // 行交出去，对话页照旧画成命令输出；不解析的话对话模式里发了命令只剩一个命令徽章。
        "system" if v.get("subtype").and_then(|x| x.as_str()) == Some("local_command") => v
            .get("content")
            .and_then(|x| x.as_str())
            .filter(|text| !text.trim().is_empty())
            .map(|text| {
                vec![TranscriptEvent::UserMessage {
                    id: base_id.to_string(),
                    timestamp,
                    text: text.to_string(),
                    interjected: false,
                    turn_id: None,
                }]
            })
            .unwrap_or_default(),
        // 运行中排队的插话被 CLI 送入时**不落普通 user 行**：记成 attachment/queued_command，
        // 正文在 attachment.prompt（字符串或 content blocks）。不解析它的话，被处理的插话
        // 在结构化对话里凭空消失——回执消解了、消息却哪儿都看不见（用户实拍反馈）。
        // prompt 里的 image 块是内嵌 base64、没有本地路径（CLI 入队时就把附件行里的路径
        // 吃掉换成了图像块）：落盘成临时文件后以 `[Image: source: …]` 行并入正文——与 CC
        // 记录粘贴图片的形制一致，前端现成的缩略图链路直接接住。
        "attachment" => {
            let attachment = v.get("attachment");
            if attachment.and_then(|a| a.get("type")).and_then(|x| x.as_str())
                != Some("queued_command")
            {
                return Vec::new();
            }
            // 排队送入的不只有用户插话：子代理/队友发回主会话的消息同样记成 queued_command、
            // commandMode 也是 "prompt"，只能靠 origin.kind 区分（2.1.302+ 实拍：用户插话是
            // "human"，子代理回报是 "peer"）。不分的话子代理的长篇回报会顶着用户气泡出现，
            // 像是用户自己发的（用户实拍反馈）。老版本没有 origin，按用户插话处理。
            if let Some(origin) = attachment.and_then(|a| a.get("origin")) {
                match origin.get("kind").and_then(|x| x.as_str()) {
                    None | Some("human") => {}
                    Some("peer") => {
                        return peer_handback_result(origin, base_id, timestamp)
                            .into_iter()
                            .collect();
                    }
                    // task-notification 走下面按正文识别的既有分支；其余未知来源都不是用户说的话。
                    Some("task-notification") => {}
                    Some(_) => return Vec::new(),
                }
            }
            let prompt = attachment.and_then(|a| a.get("prompt"));
            let mut text = match prompt {
                Some(serde_json::Value::String(s)) => s.trim().to_string(),
                Some(serde_json::Value::Array(blocks)) => blocks
                    .iter()
                    .filter_map(|block| {
                        if block.get("type").and_then(|x| x.as_str()) != Some("text") {
                            return None;
                        }
                        block.get("text").and_then(|x| x.as_str())
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
                    .trim()
                    .to_string(),
                _ => String::new(),
            };
            for (i, block) in prompt
                .and_then(|x| x.as_array())
                .into_iter()
                .flatten()
                .enumerate()
            {
                if let Some(image_ref) = inline_image_ref(base_id, i, block) {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(&image_ref);
                }
            }
            if text.is_empty() {
                return Vec::new();
            }
            // 主 agent 正忙时后台任务的完成通知会走**排队**送入——不落普通 user 行,只有
            // 这条 queued_command attachment(实拍:审查子任务完成于回合中途,通知经
            // enqueue → 本行送达)。不认它,该子任务的徽标就永远「运行中」,通知原文还会
            // 以一坨 XML 的样子出现在时间线里。与 user 行同款转译成合成回执。
            // 「被用户续上」的通知走的也是这条（本机实拍 queued_command 形态），它不是结局：
            // 送达行可能比子代理这一段的完成通知还晚落盘，记成在跑会永远挂着，只吞掉不计。
            // 「又在跑」由入队那一行给出（见 subagent_prompt::resumed_agent_prompt）。
            if super::subagent_prompt::resumed_task_id(&text).is_some() {
                return Vec::new();
            }
            if let Some(event) = task_notification_result(&text, base_id, timestamp.clone()) {
                return vec![event];
            }
            vec![TranscriptEvent::UserMessage {
                id: base_id.to_string(),
                timestamp,
                text: strip_pasted_content_tags(&text).into_owned(),
                // 走 queued_command 送入 = 回合进行中被 CLI 在工具边界插进去的话。
                // 前端靠这个结构信号标「回合中插入」并结算插话回执，不必靠文本猜。
                interjected: true,
                turn_id: None,
            }]
        }
        // CLI 正忙时用户发来的话先入队，记一行 queue-operation enqueue（2.1.31x 实拍：入队
        // 当刻写盘；插进回合时再记 remove + attachment/queued_command，回合结束才处理的
        // 落成普通 user 行）。这行是「CLI 收下了」的直接证据，对照 Kimi 的 prompt:accepted：
        // 前端拿它把发出的消息标成「已排队」，不再干等十几秒后报「未确认送达」。
        // 只认人发的话：子代理回报（<agent-message）和后台任务通知（<task-notification>）
        // 同样走这条队列，它们不是用户发的。行上没有 uuid，id 用时间戳加正文长度拼出来。
        "queue-operation" => {
            if v.get("operation").and_then(|x| x.as_str()) != Some("enqueue") {
                return Vec::new();
            }
            let Some(raw) = v.get("content").and_then(|x| x.as_str()) else {
                return Vec::new();
            };
            let head = raw.trim_start();
            // 后台任务的结局通知：入队这一刻结局已定，与 user 行 / queued_command 送达行同款转译成
            // 合成回执（后端运行数 fold_task_signals 早就把 enqueue 当结局）。不认的话，进程在送达前
            // 被结束时（Meowo 重启、会话关闭）就只剩这一行：停靠栏的「后台 Bash」一直挂「运行中」，
            // 直到会话恢复、Claude 补写 stopped 通知才消（2026-11-17 实拍，入队 killed 后挂了一分多钟）。
            // 送达行之后还会再给一条同样的回执，前端按最后一条算，重复无害。
            // 「被用户续上」不是结局，照旧不认（见 subagent_prompt::resumed_task_id）。
            if head.starts_with("<task-notification>") {
                if super::subagent_prompt::resumed_task_id(raw).is_some() {
                    return Vec::new();
                }
                let id = format!("queued-notice:{}:{}", timestamp.as_deref().unwrap_or(""), raw.len());
                return task_notification_result(raw, &id, timestamp).into_iter().collect();
            }
            if head.is_empty() || head.starts_with("<agent-message") {
                return Vec::new();
            }
            let text = strip_pasted_content_tags(raw.trim()).trim().to_string();
            vec![TranscriptEvent::PromptQueued {
                id: format!("queued:{}:{}", timestamp.as_deref().unwrap_or(""), raw.len()),
                timestamp,
                text,
            }]
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
fn parse_chat_items(line: &str) -> Vec<ChatItem> {
    parse_transcript_events(line)
        .into_iter()
        .map(ChatItem::from)
        .collect()
}

/// 上下文窗口基准（标准 200k）。1M-context 变体无法从 transcript 的 model 字段可靠识别，
/// 故统一按 200k 估算并封顶 100%；后续若需精确可按 model 调整。
const CONTEXT_WINDOW: u64 = 200_000;

// ═══ 解析：JSONL 逐行 fold ═══

/// 把 assistant 正文归类为「回合错误」短标签；非错误返回 None。
/// `synthetic` = 该消息的 model 为 `<synthetic>`——CC 对「非模型产出的系统插入文案」的
/// 官方标记，API 错误全部以它写盘。鉴权类规则不依赖它（老 transcript 无 model 字段也要
/// 能判）；**通用 API 错误只在 synthetic 下判**——正常回答里聊到「API Error」字样绝不能
/// 标红，这个标记就是零误报的那道门。长正文（讨论/引用错误日志的正常回答）不判错。
///
/// 529/5xx/连接中断这类「临时」错误此前刻意放过（怕自愈路上误报）——那是只能拿文本猜
/// 的年代的防误报代价。判定的输入本就是**最近一条** assistant：重试成功自会有新正文把
/// 错误顶掉，还挂在末尾就意味着 agent 此刻停在错误上，不提示的话会话就静静挂着，
/// 用户以为还在跑（实拍反馈：API Error 在 meowo 里毫无动静）。
pub(crate) fn classify_error(text: &str, synthetic: bool) -> Option<&'static str> {
    let t = text.trim();
    if t.chars().count() > 200 {
        return None;
    }
    if t.contains("could not be parsed (retry also failed)") {
        return Some("工具调用解析失败");
    }
    if t.starts_with("Please run /login") || t.contains("API Error: 403") {
        return Some("需要重新登录");
    }
    if t.starts_with("Failed to authenticate") || t.contains("API Error: 401") {
        return Some("认证失败");
    }
    // 实拍文案（2026-08 各版本）：「API Error: Overloaded」「API Error: Connection lost
    // mid-response. …」「API Error: upstream stream disconnected: unexpected EOF」
    // 「Unable to connect to API (ECONNRESET)」。都以固定前缀开头，synthetic 门内按前缀分两类。
    if synthetic {
        // 本机 transcript 实拍（2026-11）：未登录时 CC 写「Not logged in · Please run /login」，
        // 不以「Please run /login」开头，上面的规则漏判，会话就静静停着、出错卡也不出。
        // 组织关了订阅入口时写「Your organization has disabled Claude subscription access…」。
        // 两句都是短句开头、容易和正常回答撞上，故放在 synthetic 门内判。
        if t.starts_with("Not logged in") {
            return Some("需要重新登录");
        }
        if t.starts_with("Your organization has disabled") {
            return Some("认证失败");
        }
        if t.starts_with("Unable to connect to API") {
            return Some("无法连接 API");
        }
        if t.starts_with("API Error") {
            return Some("API 请求出错");
        }
    }
    None
}

/// 这一行是不是用户新开的一句（会让回合往前走）：主会话的 user 行，正文是字符串或含
/// text/image 块。斜杠命令的回显（`<command-name>` / `<local-command-…>`）和 isMeta 注入
/// 不算——用户在报错后敲 `/cost` 之类本地命令，模型并没有接着干活，错误不能被它抹掉。
fn is_user_prompt_line(v: &serde_json::Value) -> bool {
    if v.get("type").and_then(|x| x.as_str()) != Some("user")
        || v.get("isSidechain").and_then(|x| x.as_bool()) == Some(true)
        || v.get("isMeta").and_then(|x| x.as_bool()) == Some(true)
    {
        return false;
    }
    let local = |text: &str| {
        let text = text.trim_start();
        text.starts_with("<command-") || text.starts_with("<local-command-")
    };
    match v.pointer("/message/content") {
        Some(serde_json::Value::String(text)) => !text.trim().is_empty() && !local(text),
        Some(serde_json::Value::Array(blocks)) => blocks.iter().any(|block| {
            match block.get("type").and_then(|x| x.as_str()) {
                Some("text") => block
                    .get("text")
                    .and_then(|x| x.as_str())
                    .is_some_and(|text| !text.trim().is_empty() && !local(text)),
                Some("image") => true,
                _ => false,
            }
        }),
        _ => false,
    }
}

/// ScheduleWakeup 回执的两种开头（见 ParseState::fold_wakeup_receipt）。
const WAKEUP_SCHEDULED_PREFIX: &str = "Next wakeup scheduled for";
const LOOP_STOPPED_PREFIX: &str = "Loop stopped";

/// 增量解析的累积状态：标题（custom/ai 分开存，custom 优先）、最近一条 assistant 正文、
/// 最近一条 usage、还在跑的后台子任务集。逐行 fold，故对「只追加」的 transcript 可跨
/// 多次调用累积，无需重头扫。
#[derive(Default, Clone)]
struct ParseState {
    custom: Option<String>,
    ai: Option<String>,
    last_reply_model: Option<String>,
    last_text: Option<(String, bool)>, // (正文, model 是否 <synthetic>)
    /// 最近一条正文之后会话又往前走了（用户发了新的一句、模型又出了 thinking/工具调用）。
    /// 错误只认「停在末尾」的那一条：CC 把 API 错误写成一条 synthetic 正文就结束回合，
    /// 用户回一句「继续」后，新回合要先 thinking、调工具，往往几分钟后才有下一段正文——
    /// 只看 last_text 的话这几分钟里错误一直挂着，侧栏顶着红点、对话页却在正常干活
    /// （实拍 2026-11-18：04:35:18 Connection lost，04:35:19 用户续上，之后全是工具调用）。
    /// 预览仍取 last_text，不受它影响。
    moved_on: bool,
    last_usage: Option<u64>,           // 最近一条 assistant 的上下文已用 token
    /// 主链累计的 token 去向。
    tokens: crate::transcript::TokenTotals,
    /// 上一次记账的调用：(message id, [未缓存输入, 读缓存, 写缓存, 输出])。CC 把一次回复按内容块
    /// 拆成几行写，每行带同一份 usage；同 id 的后一行替换前一行，不重复累加。
    /// 第三项是那一行的时间（没有时间的行为 None，不进时间线）。
    last_call: Option<(String, [u64; 4], Option<i64>)>,
    /// `tokens` 按时间分桶。
    timeline: crate::transcript::TokenTimeline,
    /// 已发启动回执、尚无结局信号的后台任务 id（Agent 委派的 agentId / 后台 Bash 的
    /// shell id）。结局信号有三形:
    /// user 行的 task-notification、排队送入的通知(queue-operation/attachment)、
    /// TaskOutput 拉取回执。主回合结束后这里非空 = 后台还有活儿在跑。
    /// 值：(是不是后台命令, 启动回执那一行的时间)。
    running_tasks: std::collections::HashMap<String, (bool, Option<i64>)>,
    /// 定好的下次唤醒（ScheduleWakeup，即 /loop 自定节奏）的到点时刻，Unix 毫秒。
    /// Claude 定完唤醒就结束本回合，到点再自己接着干——这段空档和后台任务在跑同理，
    /// 不是「等你」。按回执里的「(in Ns)」加该行时间戳算，`stop` 回执清掉。
    /// 到点触发那一刻的写盘形态本机还没实拍到（7 次都在到点前取消），所以不靠触发信号
    /// 收尾：过了到点时刻自然失效，触发后的新回合本来就是运行中。
    wakeup_until_ms: Option<i64>,
}

impl ParseState {
    /// 一条 assistant 行的用量记进累计。同一 message id 的多行只算最后一行。
    fn fold_call_usage(&mut self, v: &serde_json::Value, u: &serde_json::Value) {
        let g = |k: &str| u.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
        let call = [
            g("input_tokens"),
            g("cache_read_input_tokens"),
            g("cache_creation_input_tokens"),
            g("output_tokens"),
        ];
        if call.iter().all(|n| *n == 0) {
            return;
        }
        let id = v
            .get("message")
            .and_then(|m| m.get("id"))
            .and_then(|x| x.as_str())
            .unwrap_or_default()
            .to_string();
        let at = v
            .get("timestamp")
            .and_then(|x| x.as_str())
            .and_then(crate::codec::iso8601_to_unix_ms);
        if let Some((prev_id, prev, prev_at)) = &self.last_call {
            if !id.is_empty() && *prev_id == id {
                self.tokens.sub_call(prev[0], prev[1], prev[2], prev[3]);
                if let Some(t) = prev_at {
                    self.timeline.sub(*t, *prev);
                }
            }
        }
        self.tokens.add_call(call[0], call[1], call[2], call[3]);
        // fork 出来的会话开头复制了父会话的对话：用量已经记在父会话名下，时间线再算一遍，
        // 按账号汇总时就成了双份。会话自身的累计（上下文、费用口径）照旧。复制行有两种标记：
        // `/branch` 带 `forkedFrom`；`--fork-session`（Meowo 对话里的 /fork）带 `requestSessionId`
        // 且不等于本行的 `sessionId`，fork 自己的调用没有这个字段（2.1.332–2.1.340 真机日志）。
        let str_of = |k: &str| v.get(k).and_then(|x| x.as_str());
        let copied = v.get("forkedFrom").is_some()
            || str_of("requestSessionId").is_some_and(|req| str_of("sessionId").is_some_and(|own| own != req));
        let timeline_at = at.filter(|_| !copied);
        if let Some(t) = timeline_at {
            self.timeline.add(t, call);
        }
        self.last_call = Some((id, call, timeline_at));
        if let Some(ms) = at {
            self.tokens.last_call_ms = Some(ms);
        }
        let cc = u.get("cache_creation");
        let ttl = |k: &str| cc.and_then(|c| c.get(k)).and_then(|x| x.as_u64()).unwrap_or(0);
        if ttl("ephemeral_1h_input_tokens") > 0 {
            self.tokens.cache_ttl_secs = Some(3600);
        } else if ttl("ephemeral_5m_input_tokens") > 0 {
            self.tokens.cache_ttl_secs = Some(300);
        }
    }

    /// 折叠一行 JSONL：只关心 title / assistant / 后台任务信号行，其它快速跳过（不解析）。
    fn fold_line(&mut self, line: &str) {
        let has_title = line.contains("-title");
        let has_assistant = line.contains("\"assistant\"");
        // 用户新开口（不含工具回执行：回执之前必有一条工具调用，那条 assistant 行已经算过）。
        // 只在挂着正文、还没被顶掉时才值得解析——不让每条用户行都付 JSON 解析的钱。
        let user_prompt = !self.moved_on
            && self.last_text.is_some()
            && line.contains("\"type\":\"user\"")
            && !line.contains("\"tool_result\"");
        // 后台任务的启动/结局信号:行形态各异(user 回执、排队通知、TaskOutput 回执),
        // 先做廉价子串门卫,命中才付 JSON 解析。
        let has_task_signal = line.contains("Async agent launched")
            || line.contains(BACKGROUND_SHELL_PREFIX)
            || line.contains("<task-notification>")
            || line.contains("<retrieval_status>")
            || line.contains("Successfully stopped task")
            || line.contains(WAKEUP_SCHEDULED_PREFIX)
            || line.contains(LOOP_STOPPED_PREFIX)
            || line.contains("resumedAgentId");
        // 压缩边界：旧前缀的缓存从此作废，卡片的「缓存还剩多久 / 下一条要重写多少」改按压缩后的大小算。
        // 只认 system 行：正文或工具输出里提到这个词的 assistant / user 行照常往下走。
        if line.contains("\"compact_boundary\"") && line.contains("\"system\"") {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
                if v.get("type").and_then(|x| x.as_str()) == Some("system")
                    && v.get("subtype").and_then(|x| x.as_str()) == Some("compact_boundary")
                {
                    self.tokens.last_prompt = v
                        .get("compactMetadata")
                        .and_then(|m| m.get("postTokens"))
                        .and_then(|x| x.as_u64())
                        .unwrap_or(0);
                    self.tokens.last_call_ms = None;
                    self.last_call = None;
                    return;
                }
            }
        }
        if !has_title && !has_assistant && !has_task_signal && !user_prompt {
            return;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            return;
        };
        if has_task_signal {
            self.fold_task_signals(&v);
        }
        if user_prompt && is_user_prompt_line(&v) {
            self.moved_on = true;
        }
        match v.get("type").and_then(|t| t.as_str()) {
            Some("custom-title") => {
                if let Some(s) = v.get("customTitle").and_then(|x| x.as_str()) {
                    if !s.trim().is_empty() {
                        self.custom = Some(s.to_string());
                    }
                }
            }
            Some("ai-title") => {
                if let Some(s) = v.get("aiTitle").and_then(|x| x.as_str()) {
                    if !s.trim().is_empty() {
                        self.ai = Some(s.to_string());
                    }
                }
            }
            Some("assistant") => {
                if v.get("isSidechain").and_then(|x| x.as_bool()) != Some(true) {
                    if let Some(model) = v.pointer("/message/model")
                        .and_then(|value| value.as_str())
                        .map(str::trim)
                        .filter(|model| !model.is_empty() && *model != "<synthetic>")
                    {
                        self.last_reply_model = Some(model.to_owned());
                    }
                }
                // 上下文已用量：每条 assistant（含纯 tool_use）都带 usage，取最新一条。
                if let Some(u) = v.get("message").and_then(|m| m.get("usage")) {
                    let g = |k: &str| u.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
                    let used = g("input_tokens")
                        + g("cache_creation_input_tokens")
                        + g("cache_read_input_tokens")
                        + g("output_tokens");
                    if used > 0 {
                        self.last_usage = Some(used);
                    }
                    if v.get("isSidechain").and_then(|x| x.as_bool()) != Some(true) {
                        self.fold_call_usage(&v, u);
                    }
                }
                // 取该 assistant 消息 content 数组里所有 text 块，空格拼接（对齐 moshi）；无 text 块则 None（如纯 tool_use）。
                let text = v
                    .get("message")
                    .and_then(|m| m.get("content"))
                    .and_then(|c| c.as_array())
                    .and_then(|arr| {
                        let joined = arr
                            .iter()
                            .filter(|x| x.get("type").and_then(|t| t.as_str()) == Some("text"))
                            .filter_map(|x| x.get("text").and_then(|t| t.as_str()))
                            .collect::<Vec<_>>()
                            .join(" ");
                        if joined.is_empty() {
                            None
                        } else {
                            Some(joined)
                        }
                    });
                if let Some(text) = text {
                    // CC 把 API 错误等系统插入文案写成 model=<synthetic> 的 assistant 行，
                    // 这是「这不是模型说的话」的官方标记，供 classify_error 零误报判错。
                    let synthetic = v
                        .get("message")
                        .and_then(|m| m.get("model"))
                        .and_then(|m| m.as_str())
                        == Some("<synthetic>");
                    self.last_text = Some((text, synthetic));
                    self.moved_on = false;
                } else if v.get("isSidechain").and_then(|x| x.as_bool()) != Some(true) {
                    // 纯 thinking / 工具调用：模型又在产出，上一条正文（哪怕是错误）已不是末尾。
                    self.moved_on = true;
                }
            }
            _ => {}
        }
    }

    /// 折叠后台任务的启动/结局信号，维护 running_tasks 集。
    ///
    /// 启动:user 行里的启动回执——`Async agent launched…agentId: xxx`(Agent 委派)
    /// 与 `Command running in background with ID: xxx`(后台 Bash),见 [`is_launch_receipt`]。
    /// 结局(移除):
    /// - user 行的 `<task-notification>`(内容字符串或 text 块);
    /// - **排队形态**的通知——主 agent 正忙时通知不落 user 行,记成 queue-operation
    ///   enqueue(通知生成时结局已定,即为结束信号)与 attachment/queued_command(送达);
    /// - TaskOutput 拉取回执(`<retrieval_status>` + 终态 status);
    /// - TaskStop 成功回执(停掉的任务不再发通知)。
    ///
    /// isSidechain 行不看:子任务自己的委派不算主会话的后台工作。
    fn fold_task_signals(&mut self, v: &serde_json::Value) {
        if v.get("isSidechain").and_then(|x| x.as_bool()) == Some(true) {
            return;
        }
        let line_ms = v
            .get("timestamp")
            .and_then(|x| x.as_str())
            .and_then(crate::codec::iso8601_to_unix_ms);
        match v.get("type").and_then(|t| t.as_str()) {
            Some("user") => {
                let content = v.pointer("/message/content");
                if let Some(text) = content.and_then(|x| x.as_str()) {
                    self.settle_from_notification(text);
                    return;
                }
                for block in content.and_then(|x| x.as_array()).into_iter().flatten() {
                    match block.get("type").and_then(|x| x.as_str()) {
                        Some("tool_result") => {
                            let text = text_from_content(
                                block.get("content").unwrap_or(&serde_json::Value::Null),
                            );
                            self.fold_tool_result_text(&text, line_ms);
                            self.fold_wakeup_receipt(&text, line_ms);
                        }
                        Some("text") => {
                            if let Some(text) = block.get("text").and_then(|x| x.as_str()) {
                                self.settle_from_notification(text);
                            }
                        }
                        _ => {}
                    }
                }
            }
            // enqueue 即结束信号;remove 是队列记账(送达/撤下),不重复处理。
            Some("queue-operation") => {
                if v.get("operation").and_then(|x| x.as_str()) == Some("enqueue") {
                    if let Some(text) = v.get("content").and_then(|x| x.as_str()) {
                        // 被用户续上：入队这一刻子代理又在跑，重新入集，等这一段的完成通知出集。
                        if let Some(id) = super::subagent_prompt::resumed_task_id(text) {
                            self.running_tasks.insert(id.to_string(), (false, line_ms));
                            return;
                        }
                        self.settle_from_notification(text);
                    }
                }
            }
            Some("attachment") => {
                let prompt = v.pointer("/attachment/prompt");
                if let Some(text) = prompt.and_then(|x| x.as_str()) {
                    self.settle_from_notification(text);
                    return;
                }
                for block in prompt.and_then(|x| x.as_array()).into_iter().flatten() {
                    if let Some(text) = block.get("text").and_then(|x| x.as_str()) {
                        self.settle_from_notification(text);
                    }
                }
            }
            _ => {}
        }
    }

    /// `<task-notification>` 正文 → 按 `<task-id>` 移除运行集。必须以标签开头才认——
    /// 用户/助手**引用**通知文案的消息不该误消(讨论这套机制的会话里真会出现)。
    fn settle_from_notification(&mut self, text: &str) {
        // 「被用户续上」不是结局：送达行（user / queued_command）可能晚于这一段的完成通知，
        // 不能拿它出集，也不拿它入集（入集只认入队那一行，见 fold_task_signals）。
        // 「还在等自己的后台活儿」照常出集（coordinator 11-11 定）：之后不一定还有 finished（本机实拍
        // 有一例再没通知），留在集里会让会话永远算「后台在跑」、看板不转等待中，比提前出集更伤。
        // 徽标那边单独显示「等待后台」（task_notification_result）。
        if !text.trim_start().starts_with("<task-notification>") || super::subagent_prompt::resumed_task_id(text).is_some() {
            return;
        }
        if let Some(id) = tag_text(text, "task-id") {
            self.running_tasks.remove(id);
        }
    }

    /// 工具回执正文:启动回执入集,TaskOutput 拉取的终态回执出集(running/timeout 保持)。
    fn fold_tool_result_text(&mut self, text: &str, line_ms: Option<i64>) {
        if is_launch_receipt(text) {
            // 后台 Bash 也入集，但单独记成「后台命令」(busy_shells)：主回合停了、在等 CI 跑完时
            // 会话不该显示成等你输入（2026-12-05 用户反馈：盯 CI 的后台命令跑着，Meowo 上看不到
            // 状态，以为它停了）。11-17 曾因对话页挂着「工作中…(16m)」把它剔除；对话页如今按主回合
            // 判运行条，只剩后台在跑时显示「后台任务还在运行」、不计时，那个症状不会回来。
            let shell = text.trim_start().starts_with(BACKGROUND_SHELL_PREFIX);
            if let Some(id) = launch_agent_id(text) {
                self.running_tasks.insert(id, (shell, line_ms));
            }
            return;
        }
        // 续上已结束的子代理:重新入集,等它下一条完成通知出集(见 resumed_agent_id)。
        if let Some(id) = resumed_agent_id(text) {
            self.running_tasks.insert(id, (false, line_ms));
            return;
        }
        // TaskStop 停掉的任务不会再有通知,停成功即出集。
        if let Some(id) = stopped_task_id(text) {
            self.running_tasks.remove(&id);
            return;
        }
        if !text.trim_start().starts_with("<retrieval_status>") {
            return;
        }
        if let (Some(id), Some(status)) = (tag_text(text, "task_id"), tag_text(text, "status")) {
            if matches!(status, "completed" | "failed" | "killed") {
                self.running_tasks.remove(id);
            }
        }
    }

    /// ScheduleWakeup 的回执（实拍 2.1.3xx）：定时是「Next wakeup scheduled for 23:14:00
    /// (in 1253s). …」，停止是「Loop stopped — …」。必须以前缀开头才认，引用这段文案的
    /// 工具输出（读 transcript、讨论这套机制）不该误设。缺时间戳的行没法换算到点时刻，不设。
    fn fold_wakeup_receipt(&mut self, text: &str, line_ms: Option<i64>) {
        let text = text.trim_start();
        if text.starts_with(LOOP_STOPPED_PREFIX) {
            self.wakeup_until_ms = None;
            return;
        }
        if !text.starts_with(WAKEUP_SCHEDULED_PREFIX) {
            return;
        }
        let delay_secs = text
            .split_once("(in ")
            .and_then(|(_, rest)| rest.split_once("s)"))
            .and_then(|(n, _)| n.trim().parse::<i64>().ok());
        if let (Some(at), Some(secs)) = (line_ms, delay_secs) {
            self.wakeup_until_ms = Some(at + secs * 1000);
        }
    }

    /// 从累积状态产出 TranscriptInfo。
    fn to_info(&self) -> TranscriptInfo {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64);
        self.to_info_at(now_ms)
    }

    /// to_info 的可测版：唤醒是否还没到点取决于「此刻」，测试注入时间。
    fn to_info_at(&self, now_ms: i64) -> TranscriptInfo {
        let error = self.last_text.as_ref().filter(|_| !self.moved_on).and_then(|(text, synthetic)| {
            classify_error(text, *synthetic).map(|label| TurnError {
                label: label.to_string(),
                raw: text.clone(),
                // 指纹取标签而非消息 uuid：CC 自动重试期间每隔几十秒写一条**新 uuid** 的
                // 同类 synthetic 错误（实拍 30s 一条），按 uuid 去重等于每条各弹一次桌面
                // 通知。按标签去重，一轮故障只弹一条；错误消失时 watch 清掉去重条目，
                // 之后再出错（哪怕同标签）照样重新提醒。
                fingerprint: label.to_string(),
            })
        });
        let context_pct = self.last_usage.map(|u| {
            ((u as f64 / CONTEXT_WINDOW as f64) * 100.0)
                .round()
                .min(100.0) as u8
        });
        TranscriptInfo {
            title: self.custom.clone().or_else(|| self.ai.clone()),
            last_reply_model: self.last_reply_model.clone(),
            turn_model: None,
            error,
            context_tokens: self.last_usage,
            context_pct,
            preview: self.last_text.as_ref().and_then(|(t, _)| preview_text(t)),
            // 没到点的唤醒按一件后台工作计：状态判定只看「有没有」，不展示具体数目。
            busy_subagents: self.running_tasks.values().filter(|(shell, _)| !shell).count() as u32
                + u32::from(self.wakeup_until_ms.is_some_and(|at| at > now_ms)),
            busy_shells: self.running_tasks.values().filter(|(shell, _)| *shell).count() as u32,
            background_tasks: {
                let mut tasks: Vec<_> = self
                    .running_tasks
                    .iter()
                    .map(|(id, (shell, since_ms))| BackgroundTask { id: id.clone(), shell: *shell, since_ms: *since_ms })
                    .collect();
                // HashMap 迭代无序；排一下，TranscriptInfo 的相等比较（缓存与测试）才稳定。
                tasks.sort_by(|a, b| a.id.cmp(&b.id));
                tasks
            },
            completed_at: None,
            ended_at: None,
            tokens: Some(self.tokens).filter(|t| !t.is_empty()),
            token_timeline: self.timeline.clone(),
        }
    }
}

/// 单次遍历 transcript（全量）：解析标题（custom-title 优先于 ai-title）、最后一条 assistant
/// 正文（卡死归类）与上下文已用量。读不到/空 → 全 None。热路径请用 [`crate::TranscriptCache`]。
pub fn analyze_transcript(path: &str) -> TranscriptInfo {
    let Ok(content) = std::fs::read_to_string(path) else {
        return TranscriptInfo::default();
    };
    let mut st = ParseState::default();
    for line in content.lines() {
        st.fold_line(line);
    }
    st.to_info()
}

/// ClaudeParser：把私有的 ParseState 包成 TranscriptParser trait 对象（逐字节等价，仅转发）。
struct ClaudeParser(ParseState);

impl TranscriptParser for ClaudeParser {
    fn fold_line(&mut self, line: &str) {
        self.0.fold_line(line);
    }
    fn to_info(&self) -> TranscriptInfo {
        self.0.to_info()
    }
    fn exact_token_times(&mut self) {
        self.0.timeline = crate::transcript::TokenTimeline::exact();
    }
}

// ═══ 路径布局：~/.claude/projects/<encode(cwd)>/<session_id>.jsonl ═══

/// 从 CC transcript JSONL 取会话标题：**全文最后一条** custom-title 优先（哪怕它比最后一条
/// ai-title 更早），否则最后一条 ai-title。读不到/无标题返回 None。
///
/// 从文件尾按块往前扫：reporter 在每次 UserPromptSubmit/Stop/SessionStart 都同步调用本函数、
/// 阻塞 CLI，而 CC 会把 custom-title 反复追加到尾部（本机 285MB 的会话里有 3585 条），
/// 倒扫碰到的第一条 custom-title 就是答案，立刻收工。只有 ai-title 的会话仍须扫到文件头
/// 确认前面没有 custom-title（语义如此，不能猜），但那段只做字节子串查找，不切行不转码。
pub fn title_from_transcript(path: &str) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    title_scan_backward(&mut file, len, 256 * 1024, 4 << 20)
}

/// 一行若是有效标题记录，返回（是否 custom-title, 标题）。判据与旧的顺读实现逐字一致：
/// 行内含 `-title`、整行是合法 UTF-8 与 JSON、`type` 命中、标题去空白后非空。
fn title_record(line: &[u8]) -> Option<(bool, String)> {
    let line = std::str::from_utf8(line).ok()?;
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    let (custom, field) = match v.get("type").and_then(|t| t.as_str())? {
        "custom-title" => (true, "customTitle"),
        "ai-title" => (false, "aiTitle"),
        _ => return None,
    };
    let title = v.get(field).and_then(|x| x.as_str())?;
    (!title.trim().is_empty()).then(|| (custom, title.to_string()))
}

/// [`title_from_transcript`] 的倒扫本体。块大小从 `first_block` 倍增到 `max_block`（测试用
/// 极小块压边界）。跨块的行先把后半截存进 `pending`，等读到它的行首再拼整——每个字节只拷一次，
/// 单行几十 MB 的工具结果也不会退化成平方。读失败按「到此为止」处理，返回已确认的结果。
fn title_scan_backward(
    file: &mut std::fs::File,
    len: u64,
    first_block: u64,
    max_block: u64,
) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let any_title = memchr::memmem::Finder::new(b"-title");
    // 已拿到最后一条 ai-title 后只剩一个问题：前面还有没有 custom-title。
    let custom_only = memchr::memmem::Finder::new(b"custom-title");
    let mut ai: Option<String> = None;
    // 跨块行的后半截，靠后的片段在前。
    let mut pending: Vec<Vec<u8>> = Vec::new();
    let mut end = len;
    let mut block = first_block.max(1);
    let mut buf = Vec::new();
    // 逐条处理（自后向前）：custom-title 一出现即是答案；ai-title 只记第一次见到的（即最后一条）。
    let consider = |line: &[u8], ai: &mut Option<String>| -> Option<String> {
        let finder = if ai.is_some() { &custom_only } else { &any_title };
        finder.find(line)?;
        match title_record(line)? {
            (true, title) => Some(title),
            (false, title) => {
                ai.get_or_insert(title);
                None
            }
        }
    };
    while end > 0 {
        let start = end.saturating_sub(block);
        buf.resize((end - start) as usize, 0);
        if file.seek(SeekFrom::Start(start)).is_err() || file.read_exact(&mut buf).is_err() {
            return ai;
        }
        let Some(last_nl) = memchr::memrchr(b'\n', &buf) else {
            // 整块都在一行里：攒着，等读到行首。
            pending.push(buf.clone());
            end = start;
            block = (block * 2).min(max_block);
            continue;
        };
        // 1) 最后一个换行之后的片段 + 之前攒下的后半截 = 一整行（文件里最靠后的未处理行）。
        let mut line = buf[last_nl + 1..].to_vec();
        for piece in pending.drain(..).rev() {
            line.extend_from_slice(&piece);
        }
        if let Some(title) = consider(&line, &mut ai) {
            return Some(title);
        }
        // 2) 块内完整行：首个换行之前是半截行（块不从文件头开始时），留给下一块。
        let first_nl = memchr::memchr(b'\n', &buf).unwrap_or(last_nl);
        let body_start = if start == 0 { 0 } else { first_nl + 1 };
        let body = &buf[body_start.min(last_nl)..last_nl];
        // 只对子串命中的行求行界，自后向前处理；同一行多处命中只处理一次。
        let finder = if ai.is_some() { &custom_only } else { &any_title };
        let mut hits: Vec<usize> = finder.find_iter(body).collect();
        hits.reverse();
        let mut done_before = usize::MAX; // 已处理行的起点：命中位置 ≥ 它的属于已处理行
        for hit in hits {
            if hit >= done_before {
                continue;
            }
            let line_start = memchr::memrchr(b'\n', &body[..hit]).map_or(0, |i| i + 1);
            let line_end = memchr::memchr(b'\n', &body[hit..]).map_or(body.len(), |i| hit + i);
            done_before = line_start;
            if let Some(title) = consider(&body[line_start..line_end], &mut ai) {
                return Some(title);
            }
        }
        if start > 0 {
            pending.push(buf[..first_nl].to_vec());
        }
        end = start;
        block = (block * 2).min(max_block);
    }
    // 读到文件头时仍攒着的片段就是第一行（整块没有换行的情形）。
    if !pending.is_empty() {
        let mut line = Vec::new();
        for piece in pending.drain(..).rev() {
            line.extend_from_slice(&piece);
        }
        if let Some(title) = consider(&line, &mut ai) {
            return Some(title);
        }
    }
    ai
}

/// 把 cwd 编码成 Claude Code 在 ~/.claude/projects 下的子目录名：
/// 非 ASCII 字母数字的字符一律换成 `-`（与 CC 的 `[^a-zA-Z0-9] -> '-'` 规则一致，
/// 含下划线、中文、括号等）。
pub(super) fn encode_cwd(cwd: &str) -> String {
    cwd.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// 默认账号的 projects 目录。
fn projects_dir() -> Option<std::path::PathBuf> {
    Some(crate::home_dir()?.join(".claude").join("projects"))
}

/// 全部 `CLAUDE_CONFIG_DIR`：默认账号的 `~/.claude` 在前，meowo 管理的各 profile 目录在后。
/// claude 把 `projects/`（transcript）与 `sessions/`（进程索引，见 [`super::fleet`]）都放在
/// 这一层，两者的「扫哪些账号」是同一个问题，故解析只此一处。
pub(super) fn config_dirs() -> Vec<std::path::PathBuf> {
    let Some(home) = crate::home_dir() else {
        return Vec::new();
    };
    std::iter::once(home.join(".claude"))
        .chain(managed_config_dirs())
        .collect()
}

/// 全部账号的图片缓存目录（`<CLAUDE_CONFIG_DIR>/image-cache`）。transcript 里
/// `[Image: source: …]` 指向的粘贴图落在这里，和 `projects/` 一样跟着 `CLAUDE_CONFIG_DIR`
/// 走——只放行 `~/.claude/image-cache` 时，profile 账号会话里的图片一律读不到。
/// 宿主远程 `/file` 据此划定可读范围。
pub fn image_cache_dirs() -> Vec<std::path::PathBuf> {
    config_dirs()
        .into_iter()
        .map(|dir| dir.join("image-cache"))
        .collect()
}

/// Meowo 管理的 Claude 账号数据目录。Claude 会把 transcript 一并放进
/// `CLAUDE_CONFIG_DIR/projects`，所以跨账号查看/恢复时必须把这些目录也纳入候选。
///
/// 账号的 `projects` 已是指向默认目录的链接（Meowo 照 Orca 把会话历史合成一份后）时跳过：
/// 同一批文件再扫一遍只会多花一倍时间，还会让同一个 transcript 以两条路径出现在候选里。
fn managed_projects_dirs() -> Vec<std::path::PathBuf> {
    let default = projects_dir().and_then(|d| std::fs::canonicalize(d).ok());
    managed_config_dirs()
        .into_iter()
        .map(|dir| dir.join("projects"))
        .filter(|dir| default.is_none() || std::fs::canonicalize(dir).ok() != default)
        .collect()
}

/// 数据根解析与目录枚举（含 symlink/junction 解引用）收敛在 `crate::managed_profile_dirs`，
/// 与 kimi 侧共用同一份规则。
fn managed_config_dirs() -> Vec<std::path::PathBuf> {
    crate::managed_profile_dirs(crate::id::CLAUDE.as_str())
}

/// 根据 cwd + session_id 重建 transcript 路径：
/// ~/.claude/projects/<encode(cwd)>/<session_id>.jsonl。
///
/// 默认目录与各 managed profile 目录**一视同仁按 mtime 取最新**，不能「默认目录存在
/// 即返回」：跨 profile 恢复会话时宿主把 transcript 复制进目标 CLAUDE_CONFIG_DIR，
/// 原文件留在默认目录成为不再增长的陈旧副本——偏爱默认目录会让对话页从此只看到
/// 副本的截止时刻，会话明明在跑、新消息却永远不出现。
///
/// **Some ⇒ 文件存在**（对齐 `TranscriptSpec::resolve_transcript_path` 的契约）：所有
/// 候选都不存在时返回 None，而不是回吐一个不存在的默认路径——那会让调用方各自补
/// `.filter(|p| p.exists())`，漏一处就把幻影路径当真（reporter 的测试曾直接 unwrap）。
pub fn reconstruct_transcript_path(cwd: &str, session_id: &str) -> Option<std::path::PathBuf> {
    let relative = std::path::PathBuf::from(encode_cwd(cwd)).join(format!("{session_id}.jsonl"));
    let default = projects_dir()?.join(&relative);
    let candidates = std::iter::once(default)
        .chain(
            managed_projects_dirs()
                .into_iter()
                .map(|projects| projects.join(&relative)),
        )
        .filter(|path| path.exists())
        .collect::<Vec<_>>();
    pick_live_copy(candidates)
}

/// 多份同名副本里挑真正能续上的那份：先排除一条消息都没有的空壳，再按新鲜度取。
///
/// 实拍 2026-11-24：会话所在账号被冻结、换号登录后，新账号目录里冒出同名 transcript，
/// 只有 cost-state / pr-link 等元数据、零条消息，mtime 却比旧账号里 3.4MB 的完整记录新。
/// 纯按新鲜度挑会选中空壳，跨账号恢复把空壳同步过去，`claude --resume` 找不到对话
/// 直接退出码 1，界面只剩「Agent 启动后退出」。
///
/// 只有一份时不做判定：调用方本来就只能用它，省掉看板轮询路径上的一次读文件。
fn pick_live_copy(candidates: Vec<std::path::PathBuf>) -> Option<std::path::PathBuf> {
    if candidates.len() <= 1 {
        return candidates.into_iter().next();
    }
    candidates
        .into_iter()
        .max_by_key(|path| (has_conversation(path), transcript_freshness(path)))
}

/// transcript 里有没有至少一条 user/assistant 消息。真实记录通常前几行就命中；
/// 空壳全是元数据行、体积很小，扫完也不贵。扫过 8 MiB 仍没命中就当作有内容——
/// 宁可退回旧的按新鲜度挑，也不把一份大文件误判成空壳。读不了的文件当空壳。
fn has_conversation(path: &std::path::Path) -> bool {
    use std::io::BufRead;
    const SCAN_LIMIT: u64 = 8 * 1024 * 1024;
    #[derive(serde::Deserialize)]
    struct Line<'a> {
        #[serde(borrow, rename = "type")]
        kind: Option<Cow<'a, str>>,
    }
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let mut reader = std::io::BufReader::new(file);
    let mut line = String::new();
    let mut scanned = 0u64;
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return false,
            Ok(n) => scanned += n as u64,
        }
        if let Ok(Line { kind: Some(kind) }) = serde_json::from_str::<Line>(&line) {
            if kind == "user" || kind == "assistant" {
                return true;
            }
        }
        if scanned > SCAN_LIMIT {
            return true;
        }
    }
}

/// 候选副本的新鲜度：mtime 为主、字节数为副。跨 profile 恢复用 `fs::copy` 同步副本
/// （mtime 原样保留，见 terminal/account.rs 的 sync 注释），两份副本的 mtime **恒平手**——
/// 纯 mtime 的 `max_by_key` 平手取最后一个候选,等于按目录遍历顺序钉死在任意一份上,
/// 之后哪份先被写入还会在轮询间反复翻转（chat 端表现为 reset 全量重载抖动）。
/// transcript 是追加式日志：平手时字节更多的那份才是含后续消息的活副本。
fn transcript_freshness(path: &std::path::Path) -> (Option<std::time::SystemTime>, u64) {
    match path.metadata() {
        Ok(meta) => (meta.modified().ok(), meta.len()),
        Err(_) => (None, 0),
    }
}

/// 在指定 Claude 数据目录中按 cwd 构造 transcript 路径。宿主在跨账号恢复前用它把会话
/// 精确同步到目标 `CLAUDE_CONFIG_DIR`，而不接触该目录里的凭据与设置。
pub fn transcript_path_in(
    data_dir: &std::path::Path,
    cwd: &str,
    session_id: &str,
) -> std::path::PathBuf {
    data_dir
        .join("projects")
        .join(encode_cwd(cwd))
        .join(format!("{session_id}.jsonl"))
}

/// 不依赖 cwd，直接在 ~/.claude/projects/*/ 下按 `<session_id>.jsonl` 找 transcript。
/// transcript 文件名即 session_id（全局唯一），对 cwd 缺失/编码不一致都免疫。
pub fn find_transcript_by_session(session_id: &str) -> Option<std::path::PathBuf> {
    let mut projects = vec![projects_dir()?];
    projects.extend(managed_projects_dirs());
    find_transcript_in_projects(projects, session_id)
}

fn find_transcript_in_projects(
    projects: impl IntoIterator<Item = std::path::PathBuf>,
    session_id: &str,
) -> Option<std::path::PathBuf> {
    let file = format!("{session_id}.jsonl");
    let candidates = projects
        .into_iter()
        .flat_map(|projects| {
            std::fs::read_dir(projects)
                .into_iter()
                .flatten()
                .flatten()
                // path().is_dir() 解引用 symlink/junction（DirEntry::file_type 不会），
                // 与 managed_profile_dirs 的枚举纪律一致。
                .filter(|entry| entry.path().is_dir())
                .map(|entry| entry.path().join(&file))
                .filter(|candidate| candidate.exists())
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    pick_live_copy(candidates)
}

/// 把会话正文复制到 `new_cwd` 对应的项目目录（与原件同一个 projects 根，即同一个账号），
/// 子任务侧车目录一并复制。只复制：原件不动，目标已有的不覆盖（见 [`crate::relocate::copy_record_into`]）。
///
/// 不复制也能 `--resume`（2.1.337 实测会全局找到旧目录那份），但新内容写回旧目录，而 Meowo 按会话的
/// 新目录重建路径，对话页就停在续接之前；复制后 CLI 优先续写当前目录这份（实测原件字节不变）。
pub(crate) fn copy_record_for_cwd(session_id: &str, new_cwd: &str) -> Result<(), String> {
    let source = find_transcript_by_session(session_id).ok_or("relocate/record_missing")?;
    let projects = source
        .parent()
        .and_then(std::path::Path::parent)
        .ok_or("relocate/record_path")?;
    crate::relocate::copy_record_into(&source, &projects.join(encode_cwd(new_cwd)))
}

/// 「全局找不到」负缓存的有效期。看板活跃时每 ~2s 刷新一次，没有 transcript 的 claude 会话
/// （本机实测 102 个未归档里 93 个：只起过进程没发过消息、或已被 cleanupPeriodDays 清掉）
/// 每次都要把各账号 projects 下所有子目录 stat 一遍，合起来约 200ms/次。30s 内文件真冒出来的
/// 情形只剩「cwd 缺失/失真的会话刚写下第一条消息」——cwd 正确的会话走重建路径，不受缓存影响。
const MISSING_TTL: std::time::Duration = std::time::Duration::from_secs(30);
/// 负缓存条目上限：只防长期运行无界增长（每条几十字节）。远大于任何真实的活跃会话数。
const MISSING_CAP: usize = 4096;

/// session_id → 上次全局扫描确认「不存在」的时刻。
#[derive(Default)]
struct MissingCache {
    entries: std::collections::HashMap<String, std::time::Instant>,
}

impl MissingCache {
    /// TTL 内确认过不存在 → true（调用方直接当作找不到）。
    fn fresh_miss(&self, key: &str, now: std::time::Instant) -> bool {
        self.entries
            .get(key)
            .is_some_and(|at| now.saturating_duration_since(*at) < MISSING_TTL)
    }

    fn record(&mut self, key: &str, found: bool, now: std::time::Instant) {
        if found {
            self.entries.remove(key);
            return;
        }
        if !self.entries.contains_key(key) && self.entries.len() >= MISSING_CAP {
            // 先扔过期的；仍然满（短时间内涌入海量不同 id）就整表清空——负缓存丢了只是多扫一次。
            self.entries
                .retain(|_, at| now.saturating_duration_since(*at) < MISSING_TTL);
            if self.entries.len() >= MISSING_CAP {
                self.entries.clear();
            }
        }
        self.entries.insert(key.to_string(), now);
    }
}

/// 带负缓存的全局查找。扫描本身在锁外：多个刷新线程同时扫同一个 id 只是重复劳动，结果一致。
fn find_with_missing_cache(
    cache: &std::sync::Mutex<MissingCache>,
    session_id: &str,
    now: std::time::Instant,
    scan: impl FnOnce() -> Option<std::path::PathBuf>,
) -> Option<std::path::PathBuf> {
    let lock = || cache.lock().unwrap_or_else(|e| e.into_inner());
    if lock().fresh_miss(session_id, now) {
        return None;
    }
    let found = scan();
    lock().record(session_id, found.is_some(), now);
    found
}

static MISSING_TRANSCRIPTS: std::sync::LazyLock<std::sync::Mutex<MissingCache>> =
    std::sync::LazyLock::new(Default::default);

/// 轮询路径的定位（[`TranscriptSpec::resolve_transcript_path_polled`]）：cwd 重建照旧每次实测
/// （几次 stat，新会话的 transcript 一出现就能看到）；只有昂贵的全局扫描走负缓存。
fn resolve_path_polled(cwd: Option<&str>, session_id: &str) -> Option<std::path::PathBuf> {
    if let Some(p) = cwd.and_then(|cwd| reconstruct_transcript_path(cwd, session_id)) {
        return Some(p);
    }
    find_with_missing_cache(&MISSING_TRANSCRIPTS, session_id, std::time::Instant::now(), || {
        find_transcript_by_session(session_id)
    })
}

/// 从 transcript JSONL 里读出会话工作目录(cwd)：取第一条带非空 "cwd" 字段的记录。
/// cwd 在文件靠前的消息记录里，故逐行读、命中即返回，避免把大文件整体读入。
pub fn cwd_from_transcript(path: &str) -> Option<String> {
    use std::io::BufRead;
    let file = std::fs::File::open(path).ok()?;
    for line in std::io::BufReader::new(file).lines() {
        // 单行读失败（如非 UTF-8 字节）只跳过该行，不放弃整个文件。
        let Ok(line) = line else { continue };
        if !line.contains("\"cwd\"") {
            continue;
        }
        let v: serde_json::Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if let Some(c) = v.get("cwd").and_then(|x| x.as_str()) {
            if !c.trim().is_empty() {
                return Some(c.to_string());
            }
        }
    }
    None
}

/// 解析 transcript 文件路径，依次尝试：1) hook 给的 path；2) cwd+session_id 重建；
/// 3) 按 session_id 全局查找。供「同时要标题+错误」的调用方先拿路径再 analyze。
/// 注意：与 resolve_title 不同，本函数只做路径定位，不保证文件内含有标题；
/// 第一个候选文件存在即返回，不会因「文件无标题」继续回落。
fn resolve_path(
    transcript_path: Option<&str>,
    cwd: Option<&str>,
    session_id: &str,
) -> Option<std::path::PathBuf> {
    if let Some(p) = transcript_path {
        let pb = std::path::PathBuf::from(p);
        if pb.exists() {
            return Some(pb);
        }
    }
    if let Some(cwd) = cwd {
        // reconstruct 的 Some 已保证文件存在，不必再验一次。
        if let Some(p) = reconstruct_transcript_path(cwd, session_id) {
            return Some(p);
        }
    }
    find_transcript_by_session(session_id)
}

/// 扫 buf 里**完整行**（到最后一个 `\n` 为止）中的 skill_listing，更新 `latest`，
/// 返回处理到的字节数（最后一个 `\n` 之后的位置；无 `\n` 时为 0）。
/// 按字节找行边界再 lossy 解码：lossy 会把非法序列换成 U+FFFD，先解码再算偏移会错位。
fn scan_complete_lines(buf: &[u8], latest: &mut Option<Vec<crate::SlashCommand>>) -> usize {
    let Some(end) = buf.iter().rposition(|&byte| byte == b'\n') else {
        return 0;
    };
    let text = String::from_utf8_lossy(&buf[..end]);
    for line in text.lines() {
        if let Some(commands) = skill_listing_from_line(line) {
            *latest = Some(commands);
        }
    }
    end + 1
}

/// runtime 能力清单通常在 transcript 开头；恢复会话后 Claude 也可能在末尾写一份更新清单。
/// 各读 4 MiB，避免为了几十个 skill 在打开 ChatWindow 时全量扫描数百 MiB 的长会话。
/// 返回（清单，已扫描到的字节偏移）——偏移落在行首，供增量扫描继续。
fn full_skill_scan(path: &std::path::Path) -> (Option<Vec<crate::SlashCommand>>, u64) {
    use std::io::{Read, Seek, SeekFrom};
    const WINDOW: u64 = 4 * 1024 * 1024;
    let mut latest = None;
    let Ok(mut file) = std::fs::File::open(path) else {
        return (None, 0);
    };
    let Ok(len) = file.metadata().map(|metadata| metadata.len()) else {
        return (None, 0);
    };
    let mut head = Vec::new();
    if file.by_ref().take(WINDOW).read_to_end(&mut head).is_err() {
        return (None, 0);
    }
    let scanned = scan_complete_lines(&head, &mut latest);
    if len <= WINDOW {
        return (latest, scanned as u64);
    }
    let start = len - WINDOW;
    let mut tail = Vec::new();
    if file.seek(SeekFrom::Start(start)).is_err() || file.read_to_end(&mut tail).is_err() {
        return (latest, scanned as u64);
    }
    // 起点可能落在一条 JSON 中间；跳到下一行行首再扫，避免把残片里的换行误当 JSONL 边界。
    let Some(newline) = tail.iter().position(|&byte| byte == b'\n') else {
        return (latest, scanned as u64);
    };
    let offset = newline + 1;
    let scanned = scan_complete_lines(&tail[offset..], &mut latest);
    (latest, start + (offset + scanned) as u64)
}

/// 2.1.311 起 claude 会在会话中途把它转成 daemon 托管的后台会话：fork 出新 id 继续写
/// 新文件，旧文件末尾留一行 `{"type":"continued-in","continuedInSessionId":…}` 后不再写入
/// （实拍 f3686466 → 985116a7）。标记只会出现在文件尾部，读末尾 64 KiB 就够，不扫长会话全文。
///
/// 判定看整行解析后的**顶层** type：工具输出里引用到同样字符串的行（Read/Grep 了这份
/// transcript）只是嵌在别的记录的字段里，顶层 type 不是它，不会喂出幽灵接续。
/// 子串只作解析前的预筛，不依赖字段顺序。
fn continued_in_session(path: &std::path::Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    const WINDOW: u64 = 64 * 1024;
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let start = len.saturating_sub(WINDOW);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail).ok()?;
    continued_in_from_tail(&tail, start > 0)
}

fn continued_in_from_tail(tail: &[u8], starts_mid_line: bool) -> Option<String> {
    let text = String::from_utf8_lossy(tail);
    // 窗口起点可能切在一条记录中间，第一段残片不算一行。
    let lines = text.lines().skip(usize::from(starts_mid_line));
    lines
        .filter(|line| line.contains(r#""continued-in""#))
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|value| value.get("type").and_then(|t| t.as_str()) == Some("continued-in"))
        .filter_map(|value| {
            value
                .get("continuedInSessionId")
                .and_then(|id| id.as_str())
                .filter(|id| !id.trim().is_empty())
                .map(str::to_string)
        })
        .last()
}

/// skill 清单的增量扫描缓存。ChatWindow 在 `runtime_commands_pending` 期间随每次 650ms
/// 轮询重新探测；无缓存时每次都重读最多 8 MiB 窗口 + 重扫。缓存后：文件未变只花一次
/// stat；transcript 追加（流式会话的常态）只读并扫新增的字节——JSONL 只追加不改写，
/// 首次全量扫过的区间不会再长出新清单。文件被截断/替换（len 变小或 mtime 倒退）时全量重扫。
struct SkillScan {
    len: u64,
    mtime: Option<std::time::SystemTime>,
    /// 下一次增量扫描的起点（上一条完整行之后的字节偏移）。
    scanned_to: u64,
    latest: Option<Vec<crate::SlashCommand>>,
}

static SKILL_SCANS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, SkillScan>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// 从 `from` 起读追加的字节并扫完整行；返回新的扫描终点。读不动（文件被并发替换等）返回 None。
fn scan_appended(
    path: &std::path::Path,
    from: u64,
    latest: &mut Option<Vec<crate::SlashCommand>>,
) -> Option<u64> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf).ok()?;
    Some(from + scan_complete_lines(&buf, latest) as u64)
}

fn valid_skill_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b':'))
}

fn skill_listing_from_line(line: &str) -> Option<Vec<crate::SlashCommand>> {
    if !line.contains("\"skill_listing\"") {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    let attachment = value.get("attachment")?;
    if attachment.get("type").and_then(|kind| kind.as_str()) != Some("skill_listing") {
        return None;
    }
    let content = attachment
        .get("content")
        .and_then(|content| content.as_str())
        .unwrap_or("");
    let content_names: Vec<&str> = content
        .lines()
        .filter_map(|line| line.strip_prefix("- ")?.split_once(":"))
        .map(|(name, _)| name.trim())
        .collect();
    let names: Vec<&str> = attachment
        .get("names")
        .and_then(|names| names.as_array())
        .map(|names| names.iter().filter_map(|name| name.as_str()).collect())
        .unwrap_or(content_names);
    let commands = names
        .into_iter()
        .filter(|name| valid_skill_name(name))
        .take(256)
        .map(|name| {
            let prefix = format!("- {name}:");
            let description = content
                .lines()
                .find_map(|line| line.strip_prefix(&prefix))
                .map(|description| {
                    let description = description.trim();
                    let mut text: String = description.chars().take(240).collect();
                    if description.chars().count() > 240 {
                        text.push('…');
                    }
                    text
                });
            crate::SlashCommand::runtime(format!("/{name}"), description)
        })
        .collect();
    Some(commands)
}

fn runtime_skill_commands(path: &std::path::Path) -> Option<Vec<crate::SlashCommand>> {
    let Ok(metadata) = std::fs::metadata(path) else {
        return None;
    };
    let len = metadata.len();
    let mtime = metadata.modified().ok();
    let mut scans = SKILL_SCANS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = scans.get_mut(path) {
        if entry.len == len && entry.mtime == mtime {
            return entry.latest.clone();
        }
        // 只增长 → 增量扫描追加部分；变短或同长不同 mtime（原地改写）/读失败 → 当作被替换，落回全量。
        if len > entry.len {
            let mut latest = entry.latest.take();
            if let Some(scanned_to) = scan_appended(path, entry.scanned_to, &mut latest) {
                *entry = SkillScan {
                    len,
                    mtime,
                    scanned_to,
                    latest,
                };
                return entry.latest.clone();
            }
        }
        scans.remove(path);
    }
    let (latest, scanned_to) = full_skill_scan(path);
    // 条目极小（一个路径 + 几十条命令），上限只为杜绝病态增长。
    if scans.len() >= 32 {
        scans.clear();
    }
    scans.insert(
        path.to_path_buf(),
        SkillScan {
            len,
            mtime,
            scanned_to,
            latest: latest.clone(),
        },
    );
    latest
}

// ═══ SubagentSpec 实现 ═══

/// Claude 的子任务侧车布局（实测 Claude Code 2.x）：
///
/// ```text
/// <projects>/<proj>/<session-id>.jsonl          ← 主 transcript
/// <projects>/<proj>/<session-id>/subagents/
///     agent-<agent-id>.jsonl                    ← 子任务全过程（与主流同格式，行带 isSidechain）
///     agent-<agent-id>.meta.json                ← {agentType, description, toolUseId, spawnDepth}
/// ```
///
/// `meta.json` 的 `toolUseId` 就是主链那条 `Agent` 工具调用的 id——现成外键，
/// 不必靠 `parentUuid` 做图归并。
pub struct ClaudeSubagents;
pub static CLAUDE_SUBAGENTS: ClaudeSubagents = ClaudeSubagents;

impl ClaudeSubagents {
    /// `<dir>/<session>.jsonl` → `<dir>/<session>/subagents/`
    fn stream_dir(main_transcript: &Path) -> Option<PathBuf> {
        let dir = main_transcript.with_extension("").join("subagents");
        dir.is_dir().then_some(dir)
    }
}

impl SubagentSpec for ClaudeSubagents {
    fn detect_call(
        &self,
        tool_name: &str,
        input: Option<&serde_json::Value>,
    ) -> Option<SubagentRef> {
        // `Task` 是旧版名，`Agent` 是当前名；两个都认，历史会话才不会退化成裸工具调用。
        if !matches!(tool_name, "Agent" | "Task") {
            return None;
        }
        let input = input?;
        Some(SubagentRef {
            description: input
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
            agent_type: input
                .get("subagent_type")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            // claude 的一次 Agent 调用恒定对应一个子任务；同时派多个是多条 tool_use。
            count: 1,
        })
    }

    fn locate_streams(&self, main_transcript: &Path, tool_use_id: &str) -> Vec<SubagentStream> {
        // 常规委派靠 meta 的 toolUseId 直连;连不上再试 forked skill(那条路没有外键,
        // 得回主链捞出 `/<skill> <args>` 去对 meta 的 description,见 locate_forked)。
        // 最后按子代理 id 直接找 `agent-<id>.jsonl`：被 SendMessage 续上的子代理，最初那次
        // 委派可能不在对话页已加载的窗口里，面板手里只有它的 agentId（task_id）。
        Self::locate_one(main_transcript, tool_use_id)
            .or_else(|| Self::locate_forked(main_transcript, tool_use_id))
            .or_else(|| Self::locate_by_agent_id(main_transcript, tool_use_id))
            .map(|path| {
                vec![SubagentStream {
                    time_window_ms: None,
                    label: None,
                    // claude 的 meta.json 只记身份不记结局，没有可靠的状态信号。
                    status: None,
                    finished_at: None,
                    path,
                }]
            })
            .unwrap_or_default()
    }

    fn parse_stream_line(&self, line: &str) -> Vec<TranscriptEvent> {
        parse_events(line, true)
    }

    fn stream_tokens(&self, stream: &Path) -> Option<u64> {
        stream_tokens_cached(stream)
    }

    /// `agent-<id>.jsonl` 旁的 `agent-<id>.meta.json`（实拍：`{"agentType":"general-purpose",
    /// "description":"Implement GitHub connection feature","toolUseId":"toolu_…",…}`）。
    fn stream_description(&self, stream: &Path) -> Option<String> {
        let stem = stream.file_name()?.to_str()?.strip_suffix(".jsonl")?;
        let meta = std::fs::read_to_string(stream.with_file_name(format!("{stem}.meta.json"))).ok()?;
        serde_json::from_str::<serde_json::Value>(&meta)
            .ok()?
            .get("description")?
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    }

    /// 后台任务的**启动回执**:`Agent` 现版本默认异步,立即回一句
    /// `Async agent launched successfully. …`;后台 Bash(`run_in_background`)同理回
    /// `Command running in background with ID: …`。两者此时都才刚开跑。没有这个信号,
    /// 前端「已回执=已完成」的兜底会把在跑的后台任务标成完成(实拍反馈)。
    ///
    /// 真结局有两条到达路径,必须都认:
    /// 1. `<task-notification>` 合成回执(见 [`task_notification_result`]),自带 tool-use-id;
    /// 2. 主 agent 用 `TaskOutput` 主动拉取——**拉过之后 CLI 不再注入通知**(实拍:一个会话
    ///    7 次委派 4 次只有启动回执),只认通知会让这些子任务永远显示「运行中」。TaskOutput
    ///    的回执挂在它自己的调用上,靠 `task_id`(= 启动回执里的 `agentId`)归回原委派。
    fn detect_result(&self, output: &str) -> Option<SubagentOutcome> {
        // forked skill(`/code-review` 等):委派本体是条 Skill 调用,fork 与否在调用参数里
        // 完全看不出来,只有回执写着 `(forked execution)`——它是这条链路唯一的委派证据。
        if let Some(outcome) = forked_skill_outcome(output) {
            return Some(outcome);
        }
        if is_launch_receipt(output) {
            return Some(SubagentOutcome {
                running: 1,
                completed: 0,
                failed: 0,
                background_running: false,
                // 启动回执携带任务 id(`agentId: xxx …`),是 task_id → 委派 的映射来源。
                task_id: launch_agent_id(output),
                interrupted: false,
            });
        }
        // 续上已结束的子代理:按 task_id 归回原委派,重新记为在跑(见 resumed_agent_id)。
        if let Some(task_id) = resumed_agent_id(output) {
            return Some(SubagentOutcome {
                running: 1,
                completed: 0,
                failed: 0,
                background_running: false,
                task_id: Some(task_id),
                interrupted: false,
            });
        }
        // 3. 主 agent 用 `TaskStop` 停掉的任务**同样不发通知**(2026-10-22 实拍:停掉的
        //    vite 后台命令在面板上挂了一夜「运行中」)。主动停掉是收尾不是出错,记完成。
        if let Some(task_id) = stopped_task_id(output) {
            return Some(SubagentOutcome {
                running: 0,
                completed: 1,
                failed: 0,
                background_running: false,
                task_id: Some(task_id),
                interrupted: false,
            });
        }
        // TaskOutput 回执(实拍形态):`<retrieval_status>…</retrieval_status>` 开头,
        // 带 `<task_id>` 与 `<status>completed|running|failed</status>`。
        // 没有 task_id 的检索错误(<retrieval_status>error)不认——归不到任何委派。
        if !output.trim_start().starts_with("<retrieval_status>") {
            return None;
        }
        let task_id = tag_text(output, "task_id")?.to_string();
        let status = tag_text(output, "status").unwrap_or("running");
        let (running, completed, failed) = match status {
            "completed" => (0, 1, 0),
            "failed" | "killed" => (0, 0, 1),
            // running / timeout 拉取:仍在跑,如实报 running(与启动回执一致)。
            _ => (1, 0, 0),
        };
        Some(SubagentOutcome {
            running,
            completed,
            failed,
            background_running: false,
            task_id: Some(task_id),
            interrupted: false,
        })
    }
}

/// `TaskStop` 成功回执的固定开头。真机取证(CC 2.1.3xx):回执正文是一段 JSON,
/// `{"message":"Successfully stopped task: bvokc4arn (…)","task_id":"bvokc4arn",…}`。
const TASK_STOP_PREFIX: &str = "{\"message\":\"Successfully stopped task";

/// TaskStop 成功回执 → 被停掉的任务 id。行首锚定(理由同 [`is_launch_receipt`]):
/// 引用这句话的 Read/Grep 结果不能把别人的任务误判成已停。停失败的回执不是这个开头,不认。
fn stopped_task_id(output: &str) -> Option<String> {
    let head = output.trim_start();
    if !head.starts_with(TASK_STOP_PREFIX) {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(head).ok()?;
    v.get("task_id")
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// 一条侧车流的 token 用量（口径见 `SubagentProbeDto::tokens`）：最近一条 assistant 的输入
/// （input + cache_creation + cache_read）+ 每条回复的 output 累加。CC 把一次回复按内容块拆成
/// 几行落盘，每行带同一个 message.id 与同一份 usage，故 output 按 message.id 去重取最后一次。
/// 没有任何 usage 返回 None。
pub(crate) fn stream_tokens(content: &str) -> Option<u64> {
    let mut latest_input: Option<u64> = None;
    let mut outputs: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    let mut anonymous = 0u64;
    for line in content.lines() {
        if !line.contains("\"usage\"") || !line.contains("\"assistant\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if v.get("type").and_then(|x| x.as_str()) != Some("assistant") {
            continue;
        }
        let Some(usage) = v.pointer("/message/usage") else {
            continue;
        };
        let g = |k: &str| usage.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
        latest_input =
            Some(g("input_tokens") + g("cache_creation_input_tokens") + g("cache_read_input_tokens"));
        match v.pointer("/message/id").and_then(|x| x.as_str()) {
            Some(id) => {
                outputs.insert(id.to_string(), g("output_tokens"));
            }
            None => anonymous += g("output_tokens"),
        }
    }
    latest_input.map(|input| input + outputs.values().sum::<u64>() + anonymous)
}

/// [`stream_tokens`] 带缓存：面板开着时每几秒问一次，侧车可达数 MB——文件没变（长度与
/// 修改时间都相同）就直接回上次的数。
fn stream_tokens_cached(stream: &Path) -> Option<u64> {
    use std::sync::{Mutex, OnceLock};
    type Key = (u64, Option<std::time::SystemTime>);
    type Cache = std::collections::HashMap<PathBuf, (Key, Option<u64>)>;
    static CACHE: OnceLock<Mutex<Cache>> =
        OnceLock::new();
    let meta = std::fs::metadata(stream).ok()?;
    let key: Key = (meta.len(), meta.modified().ok());
    let cache = CACHE.get_or_init(Default::default);
    if let Some((seen, tokens)) = cache.lock().ok()?.get(stream) {
        if *seen == key {
            return *tokens;
        }
    }
    let tokens = stream_tokens(&std::fs::read_to_string(stream).ok()?);
    if let Ok(mut cache) = cache.lock() {
        if cache.len() > 256 {
            cache.clear();
        }
        cache.insert(stream.to_path_buf(), (key, tokens));
    }
    tokens
}

/// SendMessage 把一个**已结束**的子代理续上时的回执(CC 2.1.317 实拍):
/// `{"success":true,"message":"Resuming agent a872837","resumedAgentId":"a8728370da5331a1f",…}`。
/// 子代理还在跑时发的消息只是排队(`Message queued for delivery…`),没有 resumedAgentId,不认。
///
/// 续上的子代理不会再发启动回执,完成通知却照旧挂回最初那次委派。不认它的话,第一次完成后
/// 委派就定格在「完成」,续上这段在对话页和看板上都看不见(用户实拍:终端里两个子代理在跑,
/// 对话页一个都没有)。行首锚定 `{`,引用这段 JSON 的 Read/Grep 结果不误判。
fn resumed_agent_id(output: &str) -> Option<String> {
    let head = output.trim_start();
    if !head.starts_with('{') || !head.contains("\"resumedAgentId\"") {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(head).ok()?;
    v.get("resumedAgentId")
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// 后台 Bash(`run_in_background`)启动回执的固定开头,后面紧跟任务 id。
/// 真机取证:`Command running in background with ID: b78nfkj1v. Output is being written to: …`。
const BACKGROUND_SHELL_PREFIX: &str = "Command running in background with ID: ";

/// 这段工具回执是不是后台任务的**启动回执**。两种形态都认(CC 2.1.246 实拍):
///
/// ```text
/// Async agent launched successfully. …agentId: a9b726e3a088bafea …   ← Agent 委派
/// Command running in background with ID: b78nfkj1v. Output is …      ← 后台 Bash
/// ```
///
/// 后台 Bash 与 Agent 委派共用同一条结局通道(`<task-notification>` 的 `<task-id>` 即
/// 这里的 shell id),漏认启动侧的后果是**只减不加**:主回合停了、后台命令还在跑,
/// 会话却报「等你输入」,子任务面板也一片空白(2026-08-27 实拍)。
///
/// 必须**行首锚定**而不是 contains——与 settle_from_notification 对 `<task-notification>`
/// 的纪律同源:讨论/排查这套机制的会话里,Read/Grep 源码或别的 transcript 的工具结果会
/// **引用**这两句话(连同注释里的 `agentId: xxx` 示例),contains 会据此记入幽灵任务,
/// 而幽灵永远等不到结局信号——会话从此恒挂「运行中」(2026-08-18 实拍:本仓 dogfooding
/// 会话查完子任务链路后自己被钉死在运行中)。真回执的正文以这句话开头,行首锚定天然
/// 免疫行号/注释前缀的引用。
fn is_launch_receipt(text: &str) -> bool {
    let head = text.trim_start();
    head.starts_with("Async agent launched") || head.starts_with(BACKGROUND_SHELL_PREFIX)
}

/// forked skill 的回执 → 结局统计。实测三种首行(CC 2.1.246):
///
/// ```text
/// Skill "code-review" launched (forked execution, running in the background).
/// Skill "code-review" completed (forked execution).
/// ```
///
/// 为什么这条回执值钱:`/code-review` 这类 skill 是 **fork 出去跑**的,主链上只有一条
/// `Skill` 工具调用、**没有** `Agent` 委派,侧车 meta 也不带 `toolUseId`——若不认这条回执,
/// 整场审查的十几个 agent 在 GUI 里一个都看不见(实拍:进度面板全空)。
///
/// 与 [`is_launch_receipt`] 同一条纪律:**行首锚定,禁 contains**。排查这套机制的会话里
/// (比如此刻)Read/Grep 源码的工具结果会原样引用上面这几句,contains 会把它们记成幽灵
/// 委派,而幽灵永远等不到结局——会话从此恒挂「运行中」。真回执以这句话开头。
fn forked_skill_outcome(output: &str) -> Option<SubagentOutcome> {
    let head = output.trim_start().lines().next()?;
    if !head.starts_with("Skill \"") || !head.contains("(forked execution") {
        return None;
    }
    // 引号后的动词才是结局。用 `" <verb> (forked` 整体匹配,避免 skill 名字里恰好含
    // "completed" 之类的词把状态带偏。
    let (running, completed, failed) = if head.contains("\" launched (forked execution") {
        (1, 0, 0)
    } else if head.contains("\" completed (forked execution") {
        (0, 1, 0)
    } else if head.contains("\" failed (forked execution") {
        (0, 0, 1)
    } else {
        // 没见过的动词:不猜。宁可这条委派退回「无结局统计」(前端按未回执=在跑处理),
        // 也不谎报成完成。
        return None;
    };
    Some(SubagentOutcome {
        running,
        completed,
        failed,
        background_running: false,
        // forked skill 的回执不带任务 id;委派靠 tool_use_id 直连,不需要 task_id 路由。
        task_id: None,
        interrupted: false,
    })
}

/// 从启动回执正文抠任务 id:Agent 委派取 `agentId: a9b726e3a088bafea (internal ID …)`,
/// 后台 Bash 取行首 `Command running in background with ID: b78nfkj1v.` 里的那串。
/// 手写扫描,取到第一个非字母数字为止;形态变了返回 None,徽标退回纯 running。
///
/// 后台 Bash 这一路**行首锚定**(strip_prefix 而非 find):这句话被引用时不能记成幽灵任务,
/// 理由同 [`is_launch_receipt`]。
fn launch_agent_id(output: &str) -> Option<String> {
    let head = output.trim_start();
    let rest = match head.strip_prefix(BACKGROUND_SHELL_PREFIX) {
        Some(rest) => rest,
        None => &output[output.find("agentId: ")? + "agentId: ".len()..],
    };
    let id: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .collect();
    (!id.is_empty()).then_some(id)
}

impl ClaudeSubagents {
    /// 按子代理 id（Agent 启动回执里的 agentId）找侧车：`subagents/agent-<id>.jsonl`。
    /// id 只收字母数字，防止拼出目录外的路径。
    fn locate_by_agent_id(main_transcript: &Path, agent_id: &str) -> Option<PathBuf> {
        if agent_id.is_empty() || !agent_id.chars().all(|c| c.is_ascii_alphanumeric()) {
            return None;
        }
        let stream = Self::stream_dir(main_transcript)?.join(format!("agent-{agent_id}.jsonl"));
        stream.is_file().then_some(stream)
    }

    fn locate_one(main_transcript: &Path, tool_use_id: &str) -> Option<PathBuf> {
        let dir = Self::stream_dir(main_transcript)?;
        for entry in std::fs::read_dir(&dir).ok()?.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            // meta 只有几行；整读无妨。
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Ok(meta) = serde_json::from_str::<serde_json::Value>(&text) else {
                continue;
            };
            if meta.get("toolUseId").and_then(|v| v.as_str()) != Some(tool_use_id) {
                continue;
            }
            // agent-<id>.meta.json → agent-<id>.jsonl
            let stem = path.file_name()?.to_str()?.strip_suffix(".meta.json")?;
            let stream = dir.join(format!("{stem}.jsonl"));
            return stream.is_file().then_some(stream);
        }
        None
    }

    /// forked skill 的侧车定位。
    ///
    /// fork 出的顶层 agent 的 meta **没有 `toolUseId`**（实测 CC 2.1.246：
    /// `{"agentType":"general-purpose","description":"/code-review 1692 高强度",
    /// "name":"code-review","spawnDepth":1}`），[`Self::locate_one`] 那条外键路走不通。
    /// 唯一可用的关联是 `description` —— 它与主链那条 Skill 调用的 `/<skill> <args>`
    /// 同形（见 [`skill_invocation_desc`]）。
    ///
    /// 同一会话可能把**同一条命令**跑好几次（实拍：`/code-review 1692 高强度` 两次），
    /// 描述就不再唯一。故按**序号**配对：主链里这是第 n 次同款调用，就取第 n 个同款侧车。
    ///
    /// 侧车的先后以 `<stem>.forked-skill.json`(spawn 标记)的修改时间为准。**不能用
    /// `meta.json`**：它并非「写一次就不再动」——真机反证(2026-08-26)`agent-acb7f0cbde2e`
    /// 的 spawn 标记是 11:28:21、meta 却在 11:36:29 被重写，差 487 秒；跨夜 resume 的样本
    /// 差了 15 小时。用它排序会让两次重叠的同款 fork 顺序颠倒，展开第一次看到的是第二次
    /// 那条流的完整记录——**给错记录比给不出记录更糟**。标记文件缺失时退回 meta（聊胜于无）。
    ///
    /// 数量对不上就**拒绝配对**：ordinal 数的是主链调用，而这里只数得到**现存**侧车，
    /// 少一个就整体错位（实测「completed (forked execution)」的内联完成压根不落侧车）。
    /// 此时返回 None，前端显示「该子任务还没有留下记录」——空白是诚实的，错配不是。
    /// 代价：刚派出去、侧车还没落盘的那几秒里，同款的既有委派也一并展不开，随后自愈。
    fn locate_forked(main_transcript: &Path, tool_use_id: &str) -> Option<PathBuf> {
        let dir = Self::stream_dir(main_transcript)?;
        // 先走精确外键：回执行上的 agentId 直接就是侧车文件名。description 配对只留给
        // 回执不带 agentId 的旧会话——CC 2.1.317 起 meta 的 description 会被截成
        // `/code-review https://github.com/Org/re…`，与主链的完整 `/<skill> <args>` 永远
        // 对不上，长参数的 forked skill 一律展开空白（本机真实会话的 live 测试转红）。
        if let Some(stream) = Self::forked_stream_by_agent_id(main_transcript, &dir, tool_use_id) {
            return Some(stream);
        }
        let (desc, ordinal, total) = Self::skill_call_key(main_transcript, tool_use_id)?;
        let mut matches: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
        for entry in std::fs::read_dir(&dir).ok()?.flatten() {
            let path = entry.path();
            let Some(stem) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".meta.json"))
            else {
                continue;
            };
            let Ok(meta) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Ok(meta) = serde_json::from_str::<serde_json::Value>(&meta) else {
                continue;
            };
            // 只认顶层 fork：带 toolUseId 的是常规委派（locate_one 的地盘），
            // spawnDepth > 1 的是 fork 内部再派的孙子——它们**有** toolUseId，
            // 指向 fork 自己那条流里的调用，展开时照常走 locate_one，不该被这里截胡。
            if meta.get("toolUseId").is_some() {
                continue;
            }
            if meta.get("description").and_then(|v| v.as_str()) != Some(desc.as_str()) {
                continue;
            }
            let stream = dir.join(format!("{stem}.jsonl"));
            if !stream.is_file() {
                continue;
            }
            // 出生时刻取 spawn 标记；标记不在(旧会话/被清理)才退回 meta。
            let marker = dir.join(format!("{stem}.forked-skill.json"));
            let born = std::fs::metadata(&marker)
                .or_else(|_| entry.metadata())
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            matches.push((born, stream));
        }
        // 数量对不上 = 配对不可靠(理由见函数注释),宁可不给也不给错的。
        if matches.len() != total {
            return None;
        }
        matches.sort_by_key(|(born, _)| *born);
        matches.into_iter().nth(ordinal).map(|(_, path)| path)
    }

    /// forked skill 启动回执行上的 `toolUseResult.agentId` → `agent-<id>.jsonl`。
    /// 只认结构：tool_result 的 tool_use_id 对得上、且 `toolUseResult.status == "forked"`，
    /// 会话正文里引用同样的字串不算（Read/Grep 读到协议串会喂出幽灵任务，有前科）。id 要拼进文件名，
    /// 只收字母数字，防路径穿越。
    fn forked_stream_by_agent_id(main_transcript: &Path, dir: &Path, tool_use_id: &str) -> Option<PathBuf> {
        let text = std::fs::read_to_string(main_transcript).ok()?;
        for line in text.lines() {
            if !line.contains(tool_use_id) || !line.contains("\"agentId\"") {
                continue;
            }
            let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            let Some(result) = value.get("toolUseResult") else {
                continue;
            };
            if result.get("status").and_then(|v| v.as_str()) != Some("forked") {
                continue;
            }
            let answers_call = value
                .get("message")
                .and_then(|m| m.get("content"))
                .and_then(|c| c.as_array())
                .is_some_and(|blocks| {
                    blocks.iter().any(|block| {
                        block.get("type").and_then(|v| v.as_str()) == Some("tool_result")
                            && block.get("tool_use_id").and_then(|v| v.as_str()) == Some(tool_use_id)
                    })
                });
            if !answers_call {
                continue;
            }
            let id = result.get("agentId").and_then(|v| v.as_str())?;
            if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
                return None;
            }
            let stream = dir.join(format!("agent-{id}.jsonl"));
            return stream.is_file().then_some(stream);
        }
        None
    }

    /// 回主 transcript 捞出这条 `Skill` 调用的 `/<skill> <args>`、它是第几次同款调用
    /// （从 0 起），以及同款调用**总数**（用于判断配对是否可靠，见 [`Self::locate_forked`]）。
    /// 按需路径（用户展开子任务才走），整扫一遍可接受；先用子串预筛，
    /// 真正解析 JSON 的只有含 `"Skill"` 的那几行。
    fn skill_call_key(main_transcript: &Path, tool_use_id: &str) -> Option<(String, usize, usize)> {
        let text = std::fs::read_to_string(main_transcript).ok()?;
        let mut calls: Vec<(String, String)> = Vec::new(); // (tool_use_id, desc)
        for line in text.lines() {
            if !line.contains("\"Skill\"") {
                continue;
            }
            let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            let Some(blocks) = value
                .get("message")
                .and_then(|m| m.get("content"))
                .and_then(|c| c.as_array())
            else {
                continue;
            };
            for block in blocks {
                if block.get("type").and_then(|v| v.as_str()) != Some("tool_use")
                    || block.get("name").and_then(|v| v.as_str()) != Some("Skill")
                {
                    continue;
                }
                let (Some(id), Some(input)) = (
                    block.get("id").and_then(|v| v.as_str()),
                    block.get("input"),
                ) else {
                    continue;
                };
                let Some(skill) = input.get("skill").and_then(|v| v.as_str()) else {
                    continue;
                };
                calls.push((
                    id.to_string(),
                    skill_invocation_desc(skill, input.get("args")),
                ));
            }
        }
        let index = calls.iter().position(|(id, _)| id == tool_use_id)?;
        let desc = calls[index].1.clone();
        let ordinal = calls[..index].iter().filter(|(_, d)| *d == desc).count();
        let total = calls.iter().filter(|(_, d)| *d == desc).count();
        Some((desc, ordinal, total))
    }
}

// ═══ TranscriptSpec 实现 ═══

/// Claude Code 的 transcript 规格。
pub struct ClaudeTranscript;

/// 全局唯一 claude transcript 规格实例，供插件的 transcript 能力槽以 &'static 返回。
pub static CLAUDE_TRANSCRIPT: ClaudeTranscript = ClaudeTranscript;

impl TranscriptSpec for ClaudeTranscript {
    fn new_parser(&self) -> Box<dyn TranscriptParser> {
        Box::new(ClaudeParser(ParseState::default()))
    }

    fn supports_chat(&self) -> bool {
        true
    }

    fn records_agent_modes(&self) -> bool {
        true
    }

    /// 长会话首开只解析尾部一屏（本机最大的会话 285MB / 7.4 万行，整读一次数秒）。
    /// 模式只来自顶层 `permissionMode` 字段（见 agent_modes_from_line），子串必在行内；
    /// claude 从不产出计划（ToolCall.plan 恒 None，计划只有 kimi 带），无计划标记。
    fn tail_read(&self) -> Option<crate::transcript::TailRead> {
        Some(crate::transcript::TailRead {
            mode_markers: &["permissionMode"],
            plan_markers: &[],
        })
    }

    fn subagents(&self) -> Option<&'static dyn SubagentSpec> {
        Some(&CLAUDE_SUBAGENTS)
    }

    fn parse_transcript_line(&self, line: &str) -> Vec<TranscriptEvent> {
        parse_transcript_events(line)
    }

    /// 发给子代理的话正文不在主链上，要按「被用户续上」的通知去侧车取（见 subagent_prompt）。
    fn parse_transcript_line_in(&self, path: &Path, line: &str) -> Vec<TranscriptEvent> {
        super::subagent_prompt::resumed_agent_prompt(path, line)
            .unwrap_or_else(|| parse_transcript_events(line))
    }

    fn agent_modes_from_line(&self, line: &str) -> Vec<crate::AgentMode> {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            return Vec::new();
        };
        value
            .get("permissionMode")
            .and_then(|mode| mode.as_str())
            .filter(|mode| !mode.trim().is_empty())
            .map(|mode| vec![crate::AgentMode::new("permission", mode)])
            .unwrap_or_default()
    }

    /// transcript 是 parentUuid 树：`/rewind`（双击 Esc）回退时零写入，下一条消息从更早的
    /// 节点长出新分支（2.1.314 实测，tests/probe_claude_rewind.rs）。顺序读会把被放弃的分支
    /// 和新分支拼在一起，claude 自己 --resume 时只显示新分支。本机 63 份 transcript 扫出的
    /// 5 处跳接全是这种回退重发（打错字重发、被拦后重试、撤掉没回复的图），故按主链节点
    /// 交给读取层判分叉（见 ChatLineMark::Link）。sidechain 不在主链上。
    fn chat_line_mark(&self, line: &str) -> Option<crate::ChatLineMark> {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Node {
            uuid: Option<String>,
            parent_uuid: Option<String>,
            #[serde(default)]
            is_sidechain: bool,
        }
        let node: Node = serde_json::from_str(line).ok()?;
        if node.is_sidechain {
            return None;
        }
        Some(crate::ChatLineMark::Link {
            id: node.uuid?,
            parent: node.parent_uuid,
        })
    }

    fn supports_runtime_slash_commands(&self) -> bool {
        true
    }

    fn runtime_slash_commands(&self, path: &std::path::Path) -> Option<Vec<crate::SlashCommand>> {
        runtime_skill_commands(path)
    }

    fn continued_in(&self, path: &std::path::Path) -> Option<String> {
        continued_in_session(path)
    }

    fn resolve_transcript_path(
        &self,
        transcript_path: Option<&str>,
        cwd: Option<&str>,
        session_id: &str,
    ) -> Option<std::path::PathBuf> {
        resolve_path(transcript_path, cwd, session_id)
    }

    fn resolve_transcript_for_installation(
        &self,
        installation: &crate::Installation,
        cwd: Option<&str>,
        session_id: &str,
    ) -> Option<std::path::PathBuf> {
        let data_dir = &installation.data_dir;
        if let Some(path) = cwd.and_then(|cwd| {
            let path = transcript_path_in(data_dir, cwd, session_id);
            path.exists().then_some(path)
        }) {
            return Some(path);
        }
        find_transcript_in_projects([data_dir.join("projects")], session_id)
    }

    fn resolve_transcript_path_polled(
        &self,
        cwd: Option<&str>,
        session_id: &str,
    ) -> Option<std::path::PathBuf> {
        resolve_path_polled(cwd, session_id)
    }

    /// 解析会话标题，依次尝试：
    /// 1) hook 给的 transcript_path；2) cwd+session_id 重建路径；3) 按 session_id 全局查找。
    fn resolve_title(
        &self,
        transcript_path: Option<&str>,
        cwd: Option<&str>,
        session_id: &str,
    ) -> Option<String> {
        if let Some(p) = transcript_path {
            if std::path::Path::new(p).exists() {
                if let Some(t) = title_from_transcript(p) {
                    return Some(t);
                }
            }
        }
        if let Some(cwd) = cwd {
            if let Some(p) = reconstruct_transcript_path(cwd, session_id) {
                if let Some(t) = p.to_str().and_then(title_from_transcript) {
                    return Some(t);
                }
            }
        }
        // 兜底：cwd 缺失（旧会话）或编码不一致时，按 session_id 直接找文件。
        let p = find_transcript_by_session(session_id)?;
        title_from_transcript(p.to_str()?)
    }

    /// 已知 cwd（DB 记录）不再盲信：先校验其对应目录下确有该会话的 transcript。DB 的 cwd 可能
    /// 失真——会话早于 hook 接线、SessionStart 丢失、项目目录事后被移动/重命名——盲信会让
    /// `claude --resume` 在错误目录下启动、报「No conversation found」，且只能靠用户在 Claude Code
    /// 里手动 resume 一次（SessionStart hook 重写 cwd）才自愈。校验不过则按 session_id 全局反查
    /// transcript、从其内容读出权威 cwd；全局也找不到（transcript 已被 Claude Code 按
    /// cleanupPeriodDays 清理）时回退 DB cwd。
    fn resolve_cwd(&self, cwd: Option<&str>, session_id: &str) -> Option<String> {
        let known = crate::transcript::default_resolve_cwd(cwd);
        if let Some(c) = &known {
            // reconstruct 的 Some ⇒ 文件存在，即校验通过。
            if reconstruct_transcript_path(c, session_id).is_some() {
                return known;
            }
        }
        find_transcript_by_session(session_id)
            .and_then(|p| cwd_from_transcript(p.to_str()?))
            .or(known)
    }
}

/// 统一 diff 的行数上限：超过就不搬（前端退回旧段/新段展示）。一次 Write 覆盖大文件时
/// structuredPatch 可达上万行，原样进 ChatItem 会把每轮历史轮询的载荷撑大几个数量级。
use crate::transcript::{PATCH_MAX_LINES, PATCH_MAX_LINE_CHARS};

/// 读编辑类回执的 `toolUseResult.structuredPatch`（2.1.303 实测：Edit/Write/MultiEdit 都有，
/// 每段 `oldStart/newStart/lines`，行首 ` `/`-`/`+`）。空数组、缺字段、超限都返回 None。
fn structured_patch(v: &serde_json::Value) -> Option<Vec<DiffHunk>> {
    let hunks = v.pointer("/toolUseResult/structuredPatch")?.as_array()?;
    let mut total = 0usize;
    let mut out = Vec::with_capacity(hunks.len());
    for hunk in hunks {
        let lines: Vec<String> = hunk
            .get("lines")?
            .as_array()?
            .iter()
            .filter_map(|line| line.as_str())
            .map(|line| line.chars().take(PATCH_MAX_LINE_CHARS).collect())
            .collect();
        total += lines.len();
        if total > PATCH_MAX_LINES {
            return None;
        }
        out.push(DiffHunk {
            old_start: u32::try_from(hunk.get("oldStart")?.as_u64()?).ok()?,
            new_start: u32::try_from(hunk.get("newStart")?.as_u64()?).ok()?,
            lines,
        });
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn last_reply_model_comes_from_the_main_conversation() {
        let mut state = super::ParseState::default();
        for line in [
            r#"{"type":"assistant","isSidechain":false,"message":{"model":"older"}}"#,
            r#"{"type":"assistant","isSidechain":false,"message":{"model":"claude-opus-5-5","content":[{"type":"tool_use"}]}}"#,
            r#"{"type":"assistant","isSidechain":true,"message":{"model":"subagent"}}"#,
            r#"{"type":"assistant","message":{"model":"<synthetic>"}}"#,
        ] {
            state.fold_line(line);
        }
        assert_eq!(state.to_info().last_reply_model.as_deref(), Some("claude-opus-5-5"));
    }
    use super::*;

    // 实拍形状（2.1.311，f3686466 末两行）：cost-state 之后紧跟 continued-in。
    const CONTINUED_TAIL: &str = concat!(
        r#"{"type":"cost-state","sessionId":"f3686466","totalCostUSD":8.71}"#,
        "
",
        r#"{"type":"continued-in","timestamp":"2026-10-27T07:23:16.888Z","sessionId":"f3686466","continuedInSessionId":"985116a7"}"#,
        "
",
    );

    #[test]
    fn continued_in_reads_marker_from_tail() {
        assert_eq!(
            continued_in_from_tail(CONTINUED_TAIL.as_bytes(), false).as_deref(),
            Some("985116a7")
        );
    }

    #[test]
    fn continued_in_ignores_marker_quoted_inside_other_records() {
        // 会话里 Read 过别人的 transcript：标记串嵌在工具结果里，顶层 type 是 user。
        let quoted = concat!(
            r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"{"type":"continued-in","continuedInSessionId":"evil"}"}]}}"#,
            "
",
        );
        assert_eq!(continued_in_from_tail(quoted.as_bytes(), false), None);
    }

    #[test]
    fn continued_in_skips_partial_first_line_of_window() {
        // 窗口切在标记行中间：残片不能被当成一整行解析出来。
        let cut = &CONTINUED_TAIL[CONTINUED_TAIL.find("{\"type\":\"continued-in").unwrap() + 1..];
        assert_eq!(continued_in_from_tail(cut.as_bytes(), true), None);
    }

    #[test]
    fn continued_in_absent_for_ordinary_transcript() {
        let tail = r#"{"type":"assistant","message":{"content":[]}}"#;
        assert_eq!(continued_in_from_tail(tail.as_bytes(), false), None);
    }

    #[test]
    fn extracts_permission_mode_from_user_and_mode_records() {
        assert_eq!(
            CLAUDE_TRANSCRIPT.agent_modes_from_line(
                r#"{"type":"user","permissionMode":"acceptEdits","message":{"content":"hi"}}"#,
            ),
            vec![crate::AgentMode::new("permission", "acceptEdits")]
        );
        assert_eq!(
            CLAUDE_TRANSCRIPT
                .agent_modes_from_line(r#"{"type":"permission-mode","permissionMode":"plan"}"#,),
            vec![crate::AgentMode::new("permission", "plan")]
        );
        assert_eq!(
            CLAUDE_TRANSCRIPT
                .agent_modes_from_line(r#"{"type":"user","message":{"permissionMode":"nested"}}"#,),
            Vec::<crate::AgentMode>::new(),
            "只采信 Claude transcript 的顶层权威字段"
        );
    }

    /// 摘要不再以用户气泡出现，改成 compact_summary 标记供分隔条「查看摘要」；分隔条带上
    /// compactMetadata 的触发方式与压缩前 token（2.1.312 实拍形制）。
    #[test]
    fn chat_parser_turns_compact_summary_into_meta_and_keeps_boundary() {
        let summary = r#"{"type":"user","uuid":"s1","isVisibleInTranscriptOnly":true,"isCompactSummary":true,"message":{"role":"user","content":"This session is being continued from a previous conversation that ran out of context."}}"#;
        assert!(matches!(
            parse_transcript_events(summary).as_slice(),
            [TranscriptEvent::Metadata { kind, compaction: Some(CompactionDetail { summary: Some(text), .. }), .. }]
                if kind == "compact_summary" && text.starts_with("This session is being continued")
        ));
        let boundary = r#"{"type":"system","subtype":"compact_boundary","uuid":"b1"}"#;
        assert!(matches!(
            parse_transcript_events(boundary).as_slice(),
            [TranscriptEvent::Metadata { kind, compaction: None, .. }] if kind == "compact"
        ));
        let auto = r#"{"type":"system","subtype":"compact_boundary","uuid":"b2","compactMetadata":{"trigger":"auto","preTokens":592064,"durationMs":57464}}"#;
        assert!(matches!(
            parse_transcript_events(auto).as_slice(),
            [TranscriptEvent::Metadata { kind, compaction: Some(CompactionDetail { trigger: Some(trigger), pre_tokens: Some(592064), summary: None }), .. }]
                if kind == "compact" && trigger == "auto"
        ));
    }

    /// 本地命令的输出（2.1.334 实拍 /context）记在 system/local_command 里，要交成 user 行。
    #[test]
    fn local_command_output_is_kept() {
        let line = r###"{"type":"system","subtype":"local_command","uuid":"c1","timestamp":"2026-12-02T03:39:21.776Z","content":"<local-command-stdout>## Context Usage\n\n**Model:** claude-opus-5-5</local-command-stdout>"}"###;
        assert!(matches!(
            parse_transcript_events(line).as_slice(),
            [TranscriptEvent::UserMessage { text, interjected: false, .. }]
                if text.starts_with("<local-command-stdout>## Context Usage")
        ));
        let empty = r#"{"type":"system","subtype":"local_command","uuid":"c2","content":"  "}"#;
        assert!(parse_transcript_events(empty).is_empty());
    }

    /// 会话在调用途中结束，CC 接续时给悬空的调用补一条回执（本机 16 次，文案一致）；回复被中途
    /// 停掉时同理（11 次）。它们是「没跑完」，不是工具失败。
    #[test]
    fn receipts_cc_writes_for_unfinished_calls_are_interrupted_not_failed() {
        let ended = r#"{"type":"user","uuid":"e1","timestamp":"2026-10-31T16:01:37.759Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_1","is_error":true,"content":"[Tool call interrupted: the session ended before this call's result was recorded, so its outcome is unknown. Check whether it took effect before relying on it or running it again.]"}]},"toolUseResult":"[Tool call interrupted: the session ended before this call's result was recorded, so its outcome is unknown. Check whether it took effect before relying on it or running it again.]"}"#;
        let stopped = r#"{"type":"user","uuid":"e2","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_2","is_error":true,"content":"Interrupted: the response that made this tool call was stopped by a safety classifier while the call was running; it may have partially or fully completed."}]}}"#;
        for line in [ended, stopped] {
            assert!(
                matches!(
                    parse_transcript_events(line).as_slice(),
                    [TranscriptEvent::ToolResult { is_error: false, facts, .. }] if facts.interrupted
                ),
                "{line}"
            );
        }
        // 真正的失败回执不受影响，引用这句话的正文也不算。
        let failed = r#"{"type":"user","uuid":"e3","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_3","is_error":true,"content":"Exit code 1\nnote: [Tool call interrupted: the session ended before this call's result was recorded"}]}}"#;
        let events = parse_transcript_events(failed);
        assert!(
            matches!(
                events.as_slice(),
                [TranscriptEvent::ToolResult { is_error: true, facts, .. }] if !facts.interrupted
            ),
            "{events:?}"
        );
    }

    /// 样本取自 2.1.312 真机：中断标记转成 interrupted 分隔，同一行里紧跟的新消息照常显示；
    /// 用户引用这句话（不是整块恰好等于标记）不吞。
    #[test]
    fn chat_parser_turns_interrupt_marker_into_meta() {
        let plain = r#"{"type":"user","uuid":"i1","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]}}"#;
        assert!(matches!(
            parse_transcript_events(plain).as_slice(),
            [TranscriptEvent::Metadata { kind, .. }] if kind == "interrupted"
        ));
        let string_form = r#"{"type":"user","uuid":"i2","message":{"role":"user","content":"[Request interrupted by user]"}}"#;
        assert!(matches!(
            parse_transcript_events(string_form).as_slice(),
            [TranscriptEvent::Metadata { kind, .. }] if kind == "interrupted"
        ));
        let with_prompt = r#"{"type":"user","uuid":"i3","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_1","is_error":true,"content":"The user doesn't want to proceed."},{"type":"text","text":"[Request interrupted by user for tool use]\n"},{"type":"text","text":"插话在对话里做了吗"}]}}"#;
        let events = parse_transcript_events(with_prompt);
        assert!(events.iter().any(|e| matches!(e, TranscriptEvent::Metadata { kind, .. } if kind == "interrupted")));
        assert!(events.iter().any(|e| matches!(e, TranscriptEvent::UserMessage { text, .. } if text == "插话在对话里做了吗")));
        let quoted = r#"{"type":"user","uuid":"i4","message":{"role":"user","content":"为什么会出现 [Request interrupted by user]"}}"#;
        assert!(matches!(
            parse_transcript_events(quoted).as_slice(),
            [TranscriptEvent::UserMessage { .. }]
        ));
    }

    /// 样本取自 2.1.304 真机：Skill 调用后写回的技能说明行（正文截短）。
    #[test]
    fn chat_parser_drops_tool_injected_meta_but_keeps_cross_session() {
        let skill = r#"{"type":"user","uuid":"k1","isMeta":true,"turnCompanion":true,"sourceToolUseID":"toolu_017zj","message":{"role":"user","content":[{"type":"text","text":"Base directory for this skill: C:\\Users\\me\\.claude\\skills\\pr-description\n\n# pr-description"}]}}"#;
        assert!(parse_transcript_events(skill).is_empty());
        // 随回合注入给模型的系统提醒（isMeta + 行首 <system-reminder>）：丢弃；
        // 用户自己消息里引用这段标签（非 isMeta）照常显示。
        let reminder = r#"{"type":"user","uuid":"r1","isMeta":true,"turnCompanion":true,"message":{"role":"user","content":"<system-reminder>\n<tools-used-before-summary>TaskStop, ToolSearch</tools-used-before-summary>\n</system-reminder>"}}"#;
        assert!(parse_chat_items(reminder).is_empty());
        let quoted = r#"{"type":"user","uuid":"r2","message":{"role":"user","content":"<system-reminder> 这是什么"}}"#;
        assert_eq!(parse_chat_items(quoted).len(), 1);
        // 同为 isMeta、但不是工具注入的跨会话消息：真对话内容，照常出用户消息。
        let cross = r#"{"type":"user","uuid":"x1","isMeta":true,"message":{"role":"user","content":"Another Claude session sent a message:\n<cross-session-message from-name=\"a\">你好</cross-session-message>"}}"#;
        assert!(matches!(
            parse_transcript_events(cross).as_slice(),
            [TranscriptEvent::UserMessage { .. }]
        ));
    }

    /// 样本取自 2.1.319 真机（实拍 IMG_2095）：Stop hook 同步拦截的反馈行，无任何标签。
    #[test]
    fn chat_parser_wraps_meta_hook_feedback() {
        let line = r#"{"type":"user","uuid":"h1","isMeta":true,"message":{"role":"user","content":"Stop hook feedback:\n[lead] 任务 x 还在实施阶段\n#1 a"}}"#;
        match parse_transcript_events(line).as_slice() {
            [TranscriptEvent::UserMessage { text, .. }] => {
                assert_eq!(text, "<hook-feedback>\nStop hook feedback:\n[lead] 任务 x 还在实施阶段\n#1 a\n</hook-feedback>");
            }
            other => panic!("{other:?}"),
        }
        // 用户自己打的同一句（非 isMeta）、或 isMeta 但不在行首：原样不动。
        for line in [
            r#"{"type":"user","uuid":"h2","message":{"role":"user","content":"Stop hook feedback: 是什么"}}"#,
            r#"{"type":"user","uuid":"h3","isMeta":true,"message":{"role":"user","content":"看下 Stop hook feedback: 这行"}}"#,
        ] {
            match parse_transcript_events(line).as_slice() {
                [TranscriptEvent::UserMessage { text, .. }] => assert!(!text.contains("<hook-feedback>")),
                other => panic!("{other:?}"),
            }
        }
    }

    /// 样本取自 2.1.304 真机：大图缩放说明行。
    #[test]
    fn chat_parser_drops_image_scale_note() {
        let note = r#"{"type":"user","uuid":"n1","isMeta":true,"message":{"role":"user","content":"[Image: original 2310x1152, displayed at 2000x997. Multiply coordinates by 1.16 to map to original image.]"}}"#;
        assert!(parse_transcript_events(note).is_empty());
        // 不是 isMeta、或混着正文的，照常显示。
        for line in [
            r#"{"type":"user","uuid":"n2","message":{"role":"user","content":"[Image: original 2310x1152, displayed at 2000x997. Multiply coordinates by 1.16 to map to original image.]"}}"#,
            r#"{"type":"user","uuid":"n3","isMeta":true,"message":{"role":"user","content":"看这张 [Image: original 2310x1152, displayed at 2000x997.]"}}"#,
        ] {
            assert!(matches!(
                parse_transcript_events(line).as_slice(),
                [TranscriptEvent::UserMessage { .. }]
            ));
        }
    }

    #[test]
    fn chat_parser_strips_paired_pasted_content_tags() {
        let line = r#"{"type":"user","uuid":"p1","message":{"role":"user","content":"\n\n<pasted_content id=\"8ac4\">\n需求可能需要改一下\nA + 随机\n</pasted_content id=\"8ac4\">"}}"#;
        assert!(matches!(
            parse_transcript_events(line).as_slice(),
            [TranscriptEvent::UserMessage { text, .. }] if text == "\n\n需求可能需要改一下\nA + 随机"
        ));
        // 行内引用、或开闭 id 不配对的标签字面量是正文内容，不动。
        for text in [
            "看这个 <pasted_content id=\"1\"> 标签",
            "<pasted_content id=\"aaaa\">\n正文\n</pasted_content id=\"bbbb\">",
        ] {
            assert_eq!(strip_pasted_content_tags(text), text);
        }
    }

    /// 签名取自 2.1.304 真机 transcript(demo-app 会话 de5471ea):同一条消息里一块真 thinking
    /// (文本隐去为空)紧跟一块旁白,终端把后者显示成正文。
    #[test]
    fn narration_thinking_block_renders_as_assistant_text() {
        let line = r#"{"type":"assistant","uuid":"n1","message":{"content":[
            {"type":"thinking","thinking":"","signature":"CAQSigoKEAgTGAI4AUIIdGhpbmtpbmcSDA5AYo5pgFn7NHYJmBoMwgXy96URcVSQQyTAIjC94E9/tqTHxc1pOHHiy+M70fGJUDh2"},
            {"type":"thinking","thinking":"GUI 进程已随终端退出","signature":"CAQSmAkKEQgTGAI4AUIJbmFycmF0aW9uEgzDahb4kK1KnbHb8dYaDNjZZ0Qt5S5DCS4xCCIwUt9v1qUUCGHSa4IzgbXYCMZydNb7"},
            {"type":"thinking","thinking":"有字的真 thinking","signature":"CAQSigoKEAgTGAI4AUIIdGhpbmtpbmcSDA5AYo5pgFn7NHYJmBoMwgXy96URcVSQQyTAIjC94E9/tqTHxc1pOHHiy+M70fGJUDh2"},
            {"type":"thinking","thinking":"无签名的旧格式"}
        ]}}"#.replace('\n', "");
        let items = parse_chat_items(&line);
        assert_eq!(items.len(), 3);
        assert!(matches!(&items[0], ChatItem::AssistantText { text, .. } if text == "GUI 进程已随终端退出"));
        assert!(matches!(&items[1], ChatItem::Reasoning { text, .. } if text == "有字的真 thinking"));
        assert!(matches!(&items[2], ChatItem::Reasoning { text, .. } if text == "无签名的旧格式"));
    }

    #[test]
    fn powershell_tool_is_summarized_like_bash() {
        let line = r#"{"type":"assistant","uuid":"a1","message":{"content":[{"type":"tool_use","id":"ps1","name":"PowerShell","input":{"command":"Get-Process -Id 1","description":"查进程"}}]}}"#;
        let ChatItem::ToolUse { summary, detail, .. } = &parse_chat_items(line)[0] else {
            panic!("应解析出工具调用");
        };
        assert_eq!(summary, "Get-Process -Id 1");
        assert!(matches!(detail, Some(ToolDetail::Command { command, .. }) if command == "Get-Process -Id 1"));
    }

    #[test]
    fn chat_parser_extracts_text_tools_and_skips_sidechain() {
        let assistant = r#"{"type":"assistant","uuid":"a1","timestamp":"2026-01-01T00:00:00Z","message":{"content":[{"type":"thinking","thinking":"先检查项目"},{"type":"text","text":"我来处理"},{"type":"tool_use","id":"tool-1","name":"Bash","input":{"command":"cargo test"}}]}}"#;
        let items = parse_chat_items(assistant);
        assert!(matches!(&items[0], ChatItem::Reasoning { text, .. } if text == "先检查项目"));
        assert!(matches!(&items[1], ChatItem::AssistantText { text, .. } if text == "我来处理"));
        assert!(
            matches!(&items[2], ChatItem::ToolUse { name, summary, .. } if name == "Bash" && summary == "cargo test")
        );

        let result = r#"{"type":"user","uuid":"u1","message":{"content":[{"type":"tool_result","tool_use_id":"tool-1","content":"ok","is_error":false}]}}"#;
        assert!(
            matches!(&parse_chat_items(result)[0], ChatItem::ToolResult { tool_use_id: Some(id), text, is_error: false, .. } if id == "tool-1" && text == "ok")
        );

        // 编辑回执的 structuredPatch 原样搬成统一 diff（对话页按真实行号渲染）；空数组不搬。
        let edited = r#"{"type":"user","uuid":"u2","message":{"content":[{"type":"tool_result","tool_use_id":"tool-2","content":"ok"}]},"toolUseResult":{"structuredPatch":[{"oldStart":26,"oldLines":2,"newStart":26,"newLines":2,"lines":[" keep","-old","+new"]}]}}"#;
        let ChatItem::ToolResult { patch: Some(patch), .. } = &parse_chat_items(edited)[0] else {
            panic!("应带上 structuredPatch");
        };
        assert_eq!((patch[0].old_start, patch[0].new_start), (26, 26));
        assert_eq!(patch[0].lines, [" keep", "-old", "+new"]);
        let empty = r#"{"type":"user","uuid":"u3","message":{"content":[{"type":"tool_result","tool_use_id":"tool-3","content":"ok"}]},"toolUseResult":{"structuredPatch":[]}}"#;
        assert!(matches!(&parse_chat_items(empty)[0], ChatItem::ToolResult { patch: None, .. }));

        let sidechain = r#"{"type":"assistant","uuid":"sub","isSidechain":true,"message":{"content":[{"type":"text","text":"hidden"}]}}"#;
        assert!(parse_chat_items(sidechain).is_empty());
    }

    /// GUI 代答 AskUserQuestion 的 deny 回执带哨兵前缀:对用户它是「已作答」不是工具
    /// 失败——is_error 压平(红色错误块与 handoff 的 [失败] 前缀一并消失)。
    /// 无哨兵的真错误不受影响。
    #[test]
    fn meowo_answered_question_receipt_is_not_an_error() {
        let answered = format!(
            r#"{{"type":"user","uuid":"u1","message":{{"content":[{{"type":"tool_result","tool_use_id":"tool-1","content":"{}晚饭吃什么? → 火锅","is_error":true}}]}}}}"#,
            meowo_protocol::broker::QUESTION_ANSWER_MARKER
        );
        assert!(matches!(
            &parse_chat_items(&answered)[0],
            ChatItem::ToolResult { is_error: false, .. }
        ));

        let failed = r#"{"type":"user","uuid":"u2","message":{"content":[{"type":"tool_result","tool_use_id":"tool-2","content":"command not found","is_error":true}]}}"#;
        assert!(matches!(
            &parse_chat_items(failed)[0],
            ChatItem::ToolResult { is_error: true, .. }
        ));
    }

    /// 排队插话被 CLI 送入时不落普通 user 行，而是 attachment/queued_command——
    /// 不解析它，被处理的插话在结构化对话里凭空消失（实拍回归）。图片块是内嵌 base64
    /// 无本地路径：落盘成临时文件后以 `[Image: source: …]` 行并入正文，接上前端现成的
    /// 缩略图链路；其余 attachment 子类型（skill_listing 等）照旧不进时间线。
    #[test]
    fn queued_peer_handback_is_subagent_receipt_not_user_message() {
        // 2.1.312 实拍形制：子代理收尾回报以 origin.kind = "peer" 排队送入。
        let handback = r#"{"type":"attachment","uuid":"p1","timestamp":"2026-10-29T07:32:38Z","isSidechain":false,"attachment":{"type":"queued_command","prompt":"<agent-message from=\"a228\">\n[Subagent hand-back] ...","commandMode":"prompt","origin":{"kind":"peer","from":"a228","senderTaskId":"a228","name":"general-purpose","body":"[Subagent hand-back] The text below is the final report. The report follows:\n  ## 规格\n  \n  - 第一条"}}}"#;
        let items = parse_chat_items(handback);
        assert_eq!(items.len(), 1, "{items:?}");
        match &items[0] {
            ChatItem::ToolResult { tool_use_id, text, subagent, .. } => {
                assert_eq!(tool_use_id.as_deref(), Some("a228"));
                assert_eq!(text, "## 规格\n\n- 第一条");
                let outcome = subagent.as_ref().expect("结局统计");
                assert_eq!((outcome.running, outcome.completed, outcome.task_id.as_deref()), (0, 1, Some("a228")));
            }
            other => panic!("应为子任务回执: {other:?}"),
        }
        // 主会话空闲时的形制：isMeta 的 user 行、origin 挂在行顶层，同样转成回执。
        let idle = r#"{"type":"user","uuid":"p4","isMeta":true,"origin":{"kind":"peer","from":"a228","senderTaskId":"a228","body":"[Subagent hand-back] x. The report follows:\n  结论"},"message":{"role":"user","content":"Another Claude session sent a message:\n<agent-message from=\"a228\">\n[Subagent hand-back] x\n</agent-message>"}}"#;
        assert!(matches!(
            parse_chat_items(idle).as_slice(),
            [ChatItem::ToolResult { text, .. }] if text == "结论"
        ));
        // 子代理中途发来的普通消息既不是结局也不是用户的话：丢弃。
        let chatter = r#"{"type":"attachment","uuid":"p2","attachment":{"type":"queued_command","prompt":"进度更新","commandMode":"prompt","origin":{"kind":"peer","from":"a228","body":"进度更新"}}}"#;
        assert!(parse_chat_items(chatter).is_empty());
        // 用户自己排队的插话（origin.kind = "human"）照旧是用户消息。
        let human = r#"{"type":"attachment","uuid":"p3","attachment":{"type":"queued_command","prompt":"继续","commandMode":"prompt","origin":{"kind":"human"}}}"#;
        assert!(matches!(parse_chat_items(human).as_slice(), [ChatItem::UserText { text, .. }] if text == "继续"));
    }

    /// CLI 正忙时用户的话先入队：enqueue 行解析成送达回执，子代理回报与出队记账不算（后台通知另算，
    /// 见 queued_task_notification_settles_background_shell）。
    #[test]
    fn chat_parser_turns_human_enqueue_into_prompt_queued() {
        let human = r#"{"type":"queue-operation","operation":"enqueue","timestamp":"2026-11-01T04:16:55.516Z","sessionId":"s","content":"<pasted_content id=\"7436\">\n为什么会重复\n</pasted_content id=\"7436\">"}"#;
        let items = parse_chat_items(human);
        assert_eq!(items.len(), 1);
        let ChatItem::PromptQueued { id, timestamp, text } = &items[0] else {
            panic!("应为 PromptQueued：{items:?}");
        };
        assert_eq!(text, "为什么会重复");
        assert_eq!(timestamp.as_deref(), Some("2026-11-01T04:16:55.516Z"));
        assert!(id.starts_with("queued:2026-11-01T04:16:55.516Z:"));
        for skipped in [
            r#"{"type":"queue-operation","operation":"enqueue","timestamp":"t","content":"<agent-message from="a1">
报告"}"#,
            r#"{"type":"queue-operation","operation":"remove","timestamp":"t","content":"继续"}"#,
            r#"{"type":"queue-operation","operation":"dequeue","timestamp":"t"}"#,
        ] {
            assert!(parse_chat_items(skipped).is_empty(), "{skipped}");
        }
    }

    /// 2026-11-17 实拍：Claude 进程在后台命令跑着时被结束（Meowo 重启），只留下排队形态的 killed 通知，
    /// 送达行要等会话恢复后才补写 stopped。修前对话解析不认排队行，停靠栏「后台 Bash」一直挂「运行中」。
    /// 现在入队这一行就结算成「已中断」；被用户续上的通知不是结局，照旧不认。
    #[test]
    fn queued_task_notification_settles_background_shell() {
        let queued = |ts: &str, content: &str| {
            serde_json::json!({"type": "queue-operation", "operation": "enqueue", "timestamp": ts, "sessionId": "s", "content": content}).to_string()
        };
        let killed = queued(
            "2026-11-17T08:51:06.884Z",
            "<task-notification>\n<task-id>brg50q0lh</task-id>\n<tool-use-id>toolu_01EaoXpfHoEB1m79XA31MHdM</tool-use-id>\n<output-file>C:/tmp/brg50q0lh.output</output-file>\n<status>killed</status>\n<summary>Background command \"用最新代码重启测试版\" was stopped</summary>\n</task-notification>",
        );
        let items = parse_chat_items(&killed);
        let [ChatItem::ToolResult { id, tool_use_id, subagent: Some(outcome), is_error, .. }] = items.as_slice() else {
            panic!("排队的结局通知应转成合成回执：{items:?}");
        };
        assert!(id.starts_with("queued-notice:2026-11-17T08:51:06.884Z:"));
        assert_eq!(tool_use_id.as_deref(), Some("toolu_01EaoXpfHoEB1m79XA31MHdM"));
        assert!(!is_error);
        assert_eq!((outcome.running, outcome.completed, outcome.failed, outcome.interrupted), (0, 0, 0, true));

        // 恢复后补写的 stopped（user 行）同样是「已中断」。
        let stopped = serde_json::json!({"type": "user", "uuid": "s1", "message": {"role": "user", "content": "<task-notification>\n<task-id>brg50q0lh</task-id>\n<tool-use-id>toolu_01EaoXpfHoEB1m79XA31MHdM</tool-use-id>\n<status>stopped</status>\n<summary>Background shell command didn't finish before the previous session ended</summary>\n</task-notification>"}}).to_string();
        let stopped_items = parse_chat_items(&stopped);
        let [ChatItem::ToolResult { subagent: Some(outcome), .. }] = stopped_items.as_slice() else {
            panic!("stopped 通知应转成合成回执：{stopped_items:?}");
        };
        assert!(outcome.interrupted && outcome.completed == 0 && outcome.failed == 0);

        // 正常完成的排队通知照旧是「完成」。
        let done = queued("t", "<task-notification>\n<task-id>b1</task-id>\n<tool-use-id>toolu_b1</tool-use-id>\n<status>completed</status>\n<summary>done</summary>\n</task-notification>");
        let done_items = parse_chat_items(&done);
        let [ChatItem::ToolResult { subagent: Some(outcome), .. }] = done_items.as_slice() else {
            panic!("完成通知应转成合成回执：{done_items:?}");
        };
        assert_eq!((outcome.completed, outcome.interrupted), (1, false));

        // 被用户续上：又在跑，不是结局。
        let resumed = queued(
            "2026-11-11T04:38:44.145Z",
            "<task-notification>\n<task-id>a0f1</task-id>\n<summary>Agent \"拆分导入任务\" was resumed by the user</summary>\n<note>The user resumed this agent from its transcript view; it is running again.</note>\n</task-notification>",
        );
        assert!(parse_chat_items(&resumed).is_empty());
    }

    /// 插话走 queued_command 送入，带 interjected 结构标记；普通 user 行（一轮的开头）不带。
    /// 前端靠它标「回合中插入」并结算回执，标错会把每条消息都标成插话。
    #[test]
    fn queued_command_marks_interjected_but_plain_user_line_does_not() {
        let queued = r#"{"type":"attachment","uuid":"p4","attachment":{"type":"queued_command","prompt":"顺便加个测试","commandMode":"prompt","origin":{"kind":"human"}}}"#;
        assert!(matches!(
            parse_chat_items(queued).as_slice(),
            [ChatItem::UserText { interjected: true, .. }]
        ));
        let plain = r#"{"type":"user","uuid":"u5","message":{"role":"user","content":"开始吧"}}"#;
        assert!(matches!(
            parse_chat_items(plain).as_slice(),
            [ChatItem::UserText { interjected: false, .. }]
        ));
    }

    #[test]
    fn queued_command_attachment_becomes_user_message_with_images() {
        let queued = r#"{"type":"attachment","uuid":"q1-test-image","timestamp":"2026-08-11T04:02:17Z","isSidechain":false,"attachment":{"type":"queued_command","prompt":[{"type":"text","text":"这里还要再加一个排序"},{"type":"image","source":{"type":"base64","media_type":"image/png","data":"iVBORw0KGgo="}}]}}"#;
        let items = parse_chat_items(queued);
        assert_eq!(items.len(), 1);
        let ChatItem::UserText { id, text, .. } = &items[0] else {
            panic!("expected UserText, got {:?}", items[0]);
        };
        assert_eq!(id, "q1-test-image");
        let expected_path = std::env::temp_dir()
            .join("meowo-paste")
            .join("queued")
            .join("q1-test-image-1.png");
        assert_eq!(
            text,
            &format!("这里还要再加一个排序\n[Image: source: {}]", expected_path.display())
        );
        assert!(expected_path.exists());
        // 幂等：重解析同一行不重写、结果一致。
        assert_eq!(parse_chat_items(queued), items);
        std::fs::remove_file(&expected_path).ok();

        // prompt 为纯字符串的兼容形状。
        let plain = r#"{"type":"attachment","uuid":"q2","attachment":{"type":"queued_command","prompt":"继续"}}"#;
        assert!(
            matches!(&parse_chat_items(plain)[0], ChatItem::UserText { text, .. } if text == "继续")
        );

        // 解码失败的图片块只丢那张图，正文照常。
        let broken = r#"{"type":"attachment","uuid":"q3","attachment":{"type":"queued_command","prompt":[{"type":"text","text":"看图"},{"type":"image","source":{"type":"base64","media_type":"image/png","data":"!!!"}}]}}"#;
        assert!(
            matches!(&parse_chat_items(broken)[0], ChatItem::UserText { text, .. } if text == "看图")
        );

        let skill = r#"{"type":"attachment","uuid":"s1","attachment":{"type":"skill_listing","content":"..."}}"#;
        assert!(parse_chat_items(skill).is_empty());
    }

    #[test]
    fn browser_tool_result_image_becomes_receipt_reference() {
        let line = r#"{"type":"user","uuid":"browser-shot","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_browser","content":[{"type":"text","text":"面板浏览器截图"},{"type":"image","source":{"type":"base64","media_type":"image/jpeg","data":"/9j/wAARCAABAAEDASIAAhEBAxEB/9k="}}]}]}}"#;
        let items = parse_chat_items(line);
        let ChatItem::ToolResult { text, .. } = &items[0] else { panic!("expected ToolResult") };
        assert!(text.starts_with("面板浏览器截图\n[Image: source: "), "{text}");
        let path = text.split("[Image: source: ").nth(1).and_then(|rest| rest.strip_suffix(']')).map(PathBuf::from).unwrap();
        assert!(path.exists());
        // 回执图进持久目录 images/tool/（按内容哈希去重，别的测试可能存了同一张，故不删）。
        assert!(path.starts_with(crate::images::images_root().unwrap().join("tool")), "{text}");
    }

    /// MCP 截图回执的真实形态（2026-12-08，CC 调 kimi-cu get_app_state，base64 换成 1×1 PNG、路径换成中性名）：
    /// content 是「文字 + image 块 + CC 自己补的一行 `[Image: source: <会话目录>\tool-results\mcp-*-blob-*.png]`」。
    /// 那行指向 CLI 另存的同一张图，在 Meowo 可读目录之外，前端去加载只会得到坏图芯片；
    /// 图已经由 image 块落进 images/tool/，回执里只能留这一条引用行。
    #[test]
    fn mcp_screenshot_receipt_keeps_only_persistent_image_ref() {
        let line = r#"{"type":"user","uuid":"kimi-shot","message":{"role":"user","content":[{"tool_use_id":"toolu_kimi","type":"tool_result","content":[{"type":"text","text":"{\"pid\": 1}"},{"type":"image","source":{"type":"base64","data":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGMAAQAABQABDQottAAAAABJRU5ErkJggg==","media_type":"image/png"}},{"type":"text","text":"[Image: source: C:\\Users\\me\\.meowo\\profiles\\claude\\work\\projects\\C--repo\\0b5f\\tool-results\\mcp-kimi-cu-blob-1796695798923-t8i5mo.png]"}]}]}}"#;
        let items = parse_chat_items(line);
        let ChatItem::ToolResult { text, .. } = &items[0] else { panic!("expected ToolResult") };
        assert!(!text.contains("tool-results"), "{text}");
        let refs: Vec<&str> = text.lines().filter(|l| l.starts_with("[Image: source: ")).collect();
        assert_eq!(refs.len(), 1, "{text}");
        let path = refs[0].strip_prefix("[Image: source: ").and_then(|r| r.strip_suffix(']')).map(PathBuf::from).unwrap();
        assert!(path.starts_with(crate::images::images_root().unwrap().join("tool")), "{text}");
    }

    /// 真机样本（2026-11-21，CC 2.1.329 headless 调 Meowo MCP 的 send_image，探针目录前缀换成
    /// C:\probe）：调用是 Image 类、说明进摘要；回执里的引用行原样留给前端显示图片。
    #[test]
    fn real_send_image_sample_parses_to_image_message() {
        let lines: Vec<&str> = include_str!("../../../tests/fixtures/chat-replay/claude.83386c1d.jsonl").lines().collect();
        let call = parse_chat_items(lines[0]);
        let ChatItem::ToolUse { kind, summary, detail, .. } = &call[0] else { panic!("{call:?}") };
        assert_eq!((*kind, summary.as_str()), (ToolKind::Image, "探针测试图"));
        assert!(matches!(detail, Some(ToolDetail::Image { source, .. }) if source == "chart.png"));
        let result = parse_chat_items(lines[1]);
        let ChatItem::ToolResult { text, is_error, .. } = &result[0] else { panic!("{result:?}") };
        assert!(!is_error);
        assert!(text.lines().any(|l| l == r"[Image: source: C:\probe\images\sent\0c6eebdca4b84ccf186723b705349400.png]"), "{text}");
    }

    /// 发图工具 `mcp__meowo__send_image` → Image 类：摘要是说明，详情带来源；回执里的引用行原样保留。
    #[test]
    fn send_image_tool_use_is_image_kind() {
        let call = r#"{"type":"assistant","uuid":"a-img","message":{"role":"assistant","content":[{"type":"tool_use","id":"toolu_img","name":"mcp__meowo__send_image","input":{"source":"C:/repo/out/chart.png","caption":"本周趋势"}}]}}"#;
        let items = parse_chat_items(call);
        let ChatItem::ToolUse { kind, summary, detail, .. } = &items[0] else { panic!("{items:?}") };
        assert_eq!(*kind, ToolKind::Image);
        assert_eq!(summary, "本周趋势");
        assert_eq!(
            detail,
            &Some(ToolDetail::Image { source: "C:/repo/out/chart.png".into(), caption: Some("本周趋势".into()) })
        );
        let result = r#"{"type":"user","uuid":"u-img","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_img","content":[{"type":"text","text":"图片已发给用户。\n[Image: source: C:\\Users\\me\\.meowo\\images\\sent\\ab.png]"}]}]}}"#;
        let ChatItem::ToolResult { text, .. } = &parse_chat_items(result)[0] else { panic!() };
        assert!(text.ends_with(r"[Image: source: C:\Users\me\.meowo\images\sent\ab.png]"), "{text}");
    }

    /// Read 读 png 的真实形态（本机 CC 2.1.319 transcript，2026-11-09，base64 换成 1×1 PNG）：
    /// tool_result.content 只有一个 image 块，没有文字。回执里要有指向持久目录的引用行，
    /// 不再只剩模型看到的本地路径；重解析得到同一路径（按内容哈希）。
    #[test]
    fn read_image_tool_result_references_persistent_copy() {
        let line = r#"{"parentUuid":"c91b5f03","isSidechain":false,"type":"user","message":{"role":"user","content":[{"tool_use_id":"toolu_01VcPkrq8wg6CEQ2rKUg7Vf8","type":"tool_result","content":[{"type":"image","source":{"type":"base64","data":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGMAAQAABQABDQottAAAAABJRU5ErkJggg==","media_type":"image/png"}}]}]},"uuid":"8d0933f4-9989-4b66-ad99-e7f386af8f9f","timestamp":"2026-11-09T13:28:13.215Z","toolUseResult":{"type":"image","file":{"base64":"iVBORw0KGgo=","type":"image/png","originalSize":1027819,"dimensions":{"originalWidth":1206,"originalHeight":2622,"displayWidth":920,"displayHeight":2000}}},"version":"2.1.319"}"#;
        let items = parse_chat_items(line);
        let ChatItem::ToolResult { text, .. } = &items[0] else { panic!("expected ToolResult") };
        let path = text.strip_prefix("[Image: source: ").and_then(|rest| rest.strip_suffix(']')).map(PathBuf::from).unwrap();
        assert!(path.starts_with(crate::images::images_root().unwrap().join("tool")), "{text}");
        assert_eq!(path.extension().unwrap(), "png");
        assert!(path.exists());
        assert_eq!(parse_chat_items(line), items, "重解析结果一致");
        // 声明是 png、实际是文本：不落盘、不出引用行。
        let fake = line.replace("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGMAAQAABQABDQottAAAAABJRU5ErkJggg==", "aGVsbG8gd29ybGQ=");
        let ChatItem::ToolResult { text, .. } = &parse_chat_items(&fake)[0] else { panic!() };
        assert!(!text.contains("[Image: source:"), "{text}");
    }

    /// 终端 Ctrl-V 贴图的实拍形态：主行「text + 内嵌 base64 image 块」，紧跟一条 isMeta
    /// 伴随行指向 profile 下的 image-cache（asset scope 外、事后被 CC 清掉）。图片须取自
    /// 主行 base64 并入同一条消息；伴随行整条丢弃，否则同图出两次。
    #[test]
    fn pasted_image_blocks_in_user_line_become_image_refs() {
        let main = r#"{"type":"user","uuid":"u-paste-img","message":{"role":"user","content":[{"type":"text","text":"[Image #3] [Image #4] 对吗"},{"type":"image","source":{"type":"base64","media_type":"image/png","data":"iVBORw0KGgo="}},{"type":"image","source":{"type":"base64","media_type":"image/jpeg","data":"/9j/4A=="}}]},"imagePasteIds":[3,4]}"#;
        let items = parse_chat_items(main);
        assert_eq!(items.len(), 1);
        let ChatItem::UserText { id, text, .. } = &items[0] else {
            panic!("expected UserText, got {:?}", items[0]);
        };
        assert_eq!(id, "u-paste-img:0");
        let dir = std::env::temp_dir().join("meowo-paste").join("queued");
        let (png, jpg) = (dir.join("u-paste-img-1.png"), dir.join("u-paste-img-2.jpg"));
        assert_eq!(
            text,
            &format!(
                "[Image #3] [Image #4] 对吗\n[Image: source: {}]\n[Image: source: {}]",
                png.display(),
                jpg.display()
            )
        );
        assert!(png.exists() && jpg.exists());

        // 纯贴图无正文：单独成条，id 取首张图的块序号。
        let only = r#"{"type":"user","uuid":"u-paste-only","message":{"content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"iVBORw0KGgo="}}]}}"#;
        let only_png = dir.join("u-paste-only-0.png");
        assert!(matches!(
            &parse_chat_items(only)[..],
            [ChatItem::UserText { id, text, .. }] if id == "u-paste-only:0"
                && text == &format!("[Image: source: {}]", only_png.display())
        ));

        let companion = r#"{"type":"user","uuid":"m1","isMeta":true,"message":{"role":"user","content":[{"type":"text","text":"[Image: source: C:\\Users\\me\\.meowo\\profiles\\claude\\a\\image-cache\\s\\3.png]"},{"type":"text","text":"[Image: source: C:\\Users\\me\\.meowo\\profiles\\claude\\a\\image-cache\\s\\4.png]"}]}}"#;
        assert!(parse_chat_items(companion).is_empty());
        // 非伴随形态的 isMeta 文本（混有正文）不误吞。
        let meta_text = r#"{"type":"user","uuid":"m2","isMeta":true,"message":{"content":[{"type":"text","text":"看 [Image: source: C:\\x.png]"}]}}"#;
        assert_eq!(parse_chat_items(meta_text).len(), 1);

        for path in [png, jpg, only_png] {
            std::fs::remove_file(path).ok();
        }
    }

    #[test]
    fn chat_delta_waits_for_complete_line_and_resumes_from_offset() {
        use std::io::Write;
        let path = write_tmp(
            "chat-delta",
            r#"{"type":"user","uuid":"u1","message":{"content":"hello"}}"#,
        );
        let first = crate::read_chat_delta(&CLAUDE_TRANSCRIPT, &path, 0, None);
        assert!(first.items.is_empty());
        assert_eq!(first.offset, 0);

        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        writeln!(file).unwrap();
        writeln!(file, r#"{{"type":"assistant","uuid":"a1","message":{{"content":[{{"type":"text","text":"world"}}]}}}}"#).unwrap();
        let second = crate::read_chat_delta(&CLAUDE_TRANSCRIPT, &path, first.offset, first.mtime);
        assert_eq!(second.items.len(), 2);
        let third = crate::read_chat_delta(&CLAUDE_TRANSCRIPT, &path, second.offset, second.mtime);
        assert!(third.items.is_empty());
        assert_eq!(third.offset, second.offset);
        std::fs::remove_file(path).ok();
    }

    /// `/rewind` 回退后重发（2.1.314 真机形态，probe_claude_rewind）：新提示的 parentUuid 指回
    /// 第一轮末尾，被放弃的第二轮整段收回；增量批次读到新提示时标 undone 改走整读。
    #[test]
    fn rewind_fork_retracts_abandoned_branch() {
        use std::io::Write;
        let texts = |items: &[crate::ChatItem]| {
            items
                .iter()
                .filter_map(|item| match item {
                    crate::ChatItem::UserText { text, .. } | crate::ChatItem::AssistantText { text, .. } => Some(text.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let head = concat!(
            r#"{"type":"user","uuid":"u1","parentUuid":null,"message":{"content":"先做甲"}}"#, "\n",
            r#"{"type":"assistant","uuid":"a1","parentUuid":"u1","message":{"content":[{"type":"text","text":"甲好了"}]}}"#, "\n",
            r#"{"type":"system","subtype":"turn_duration","uuid":"d1","parentUuid":"a1"}"#, "\n",
            r#"{"type":"user","uuid":"u2","parentUuid":"d1","message":{"content":"再做乙"}}"#, "\n",
            // 同一轮里的 sidechain 与跳接（只隔了附件）不算分叉。
            r#"{"type":"assistant","uuid":"s1","parentUuid":"zz","isSidechain":true,"message":{"content":[{"type":"text","text":"子任务"}]}}"#, "\n",
            r#"{"type":"attachment","uuid":"t2","parentUuid":"u2"}"#, "\n",
            r#"{"type":"assistant","uuid":"a2","parentUuid":"u2","message":{"content":[{"type":"text","text":"乙好了"}]}}"#, "\n",
        );
        let path = write_tmp("rewind-fork", head);
        let first = crate::read_chat_delta(&CLAUDE_TRANSCRIPT, &path, 0, None);
        assert_eq!(texts(&first.items), ["先做甲", "甲好了", "再做乙", "乙好了"]);
        assert!(!first.undone);

        let fork = concat!(
            r#"{"type":"file-history-snapshot","messageId":"x"}"#, "\n",
            r#"{"type":"user","uuid":"u3","parentUuid":"d1","message":{"content":"改做丙"}}"#, "\n",
        );
        std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(fork.as_bytes()).unwrap();
        let next = crate::read_chat_delta(&CLAUDE_TRANSCRIPT, &path, first.offset, first.mtime);
        assert!(next.reset && next.undone);
        assert_eq!(texts(&next.items), ["先做甲", "甲好了", "改做丙"]);
        // 整读本身也收回（首次打开就是回退过的会话）。
        let whole = crate::read_chat_delta(&CLAUDE_TRANSCRIPT, &path, 0, None);
        assert_eq!(texts(&whole.items), ["先做甲", "甲好了", "改做丙"]);
        // 之后的普通增量不再触发整读。
        std::fs::OpenOptions::new().append(true).open(&path).unwrap()
            .write_all(concat!(r#"{"type":"assistant","uuid":"a3","parentUuid":"u3","message":{"content":[{"type":"text","text":"丙好了"}]}}"#, "\n").as_bytes()).unwrap();
        let tail = crate::read_chat_delta(&CLAUDE_TRANSCRIPT, &path, next.offset, next.mtime);
        assert!(!tail.reset && !tail.undone);
        assert_eq!(texts(&tail.items), ["丙好了"]);
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn classify_matches_stuck_errors() {
        // 鉴权类不依赖 synthetic 标记（老 transcript 无 model 字段也要能判）。
        assert_eq!(
            classify_error("The model's tool call could not be parsed (retry also failed).", false),
            Some("工具调用解析失败")
        );
        assert_eq!(
            classify_error("Please run /login · API Error: 403 Request not allowed", false),
            Some("需要重新登录")
        );
        assert_eq!(
            classify_error("API Error: 403 Request not allowed", false),
            Some("需要重新登录")
        );
        assert_eq!(
            classify_error(
                "Failed to authenticate. API Error: 401 Invalid authentication credentials",
                false
            ),
            Some("认证失败")
        );
        assert_eq!(
            classify_error("API Error: 401 Invalid authentication credentials", false),
            Some("认证失败")
        );
    }

    #[test]
    fn classify_api_errors_only_behind_synthetic_gate() {
        // synthetic 门内：通用 API 错误按前缀分两类（实拍文案）。
        assert_eq!(
            classify_error("API Error: Overloaded", true),
            Some("API 请求出错")
        );
        assert_eq!(
            classify_error(
                "API Error: Connection lost mid-response. The response above may be incomplete.",
                true
            ),
            Some("API 请求出错")
        );
        assert_eq!(
            classify_error("API Error: upstream stream disconnected: unexpected EOF", true),
            Some("API 请求出错")
        );
        assert_eq!(
            classify_error("Unable to connect to API (ECONNRESET)", true),
            Some("无法连接 API")
        );
        // 登录类（实拍文案）：未登录、组织关了订阅入口。门外不判，免得正常回答撞上。
        assert_eq!(
            classify_error("Not logged in · Please run /login", true),
            Some("需要重新登录")
        );
        assert_eq!(
            classify_error(
                "Your organization has disabled Claude subscription access for Claude Code · Use an Anthropic API key instead, or ask your admin to enable access",
                true
            ),
            Some("认证失败")
        );
        assert_eq!(
            classify_error("Not logged in · Please run /login", false),
            None
        );
        // synthetic 的非错误插入文案（如队列消息「No response requested.」）不判错。
        assert_eq!(classify_error("No response requested.", true), None);
        assert_eq!(classify_error("这是一段正常的助手回答。", true), None);
        // 门外：模型正文聊到「API Error」字样绝不能标红——这正是当年放过 5xx 的原因，
        // 现在由 synthetic 标记承担零误报，门外维持 None。
        assert_eq!(
            classify_error("API Error: 529 Overloaded. This is a server-side issue", false),
            None
        );
        assert_eq!(classify_error("API Error: 500 status code (no body)", false), None);
        assert_eq!(classify_error("Unable to connect to API (ECONNRESET)", false), None);
    }

    #[test]
    fn classify_ignores_long_text_quoting_error() {
        // 正常长回答里引用错误文案（如调试 API 的会话）不应被判为卡死。
        let long = format!(
            "{}先看日志里的 API Error: 403 Request not allowed，这是因为……",
            "分析：".repeat(100)
        );
        assert_eq!(classify_error(&long, false), None);
    }

    fn write_tmp(name: &str, content: &str) -> std::path::PathBuf {
        let p =
            std::env::temp_dir().join(format!("cc_analyze_{}_{}.jsonl", std::process::id(), name));
        std::fs::write(&p, content).unwrap();
        p
    }

    #[test]
    fn analyze_detects_parse_abort_and_title() {
        let content = concat!(
            r#"{"type":"ai-title","aiTitle":"做某功能"}"#,
            "\n",
            r#"{"type":"assistant","uuid":"u-err-1","message":{"role":"assistant","content":[{"type":"thinking","thinking":""},{"type":"text","text":"The model's tool call could not be parsed (retry also failed)."}]}}"#,
            "\n",
            r#"{"type":"system","subtype":"turn_duration","durationMs":1000}"#,
            "\n",
        );
        let p = write_tmp("parse", content);
        let info = analyze_transcript(p.to_str().unwrap());
        std::fs::remove_file(&p).ok();
        assert_eq!(info.title.as_deref(), Some("做某功能"));
        let e = info.error.expect("应检测到错误");
        assert_eq!(e.label, "工具调用解析失败");
        // 指纹 = 标签（重试连发同类错误只提醒一次，见 to_info 注释）。
        assert_eq!(e.fingerprint, "工具调用解析失败");
    }

    #[test]
    fn chat_parser_renders_synthetic_api_error_as_turn_error() {
        // synthetic + 错误分类命中 → TurnError（前端错误气泡）；label 与卡片 error_label 同源。
        let line = r#"{"type":"assistant","uuid":"a-err","message":{"role":"assistant","model":"<synthetic>","content":[{"type":"text","text":"API Error: Overloaded"}]}}"#;
        let items = parse_chat_items(line);
        assert!(
            matches!(&items[0], ChatItem::TurnError { label, text, .. }
                if label == "API 请求出错" && text == "API Error: Overloaded"),
            "items={items:?}"
        );
        // 非错误的 synthetic 插入文案仍是普通正文，不套错误皮。
        let benign = r#"{"type":"assistant","uuid":"a-ok","message":{"role":"assistant","model":"<synthetic>","content":[{"type":"text","text":"No response requested."}]}}"#;
        assert!(matches!(
            &parse_chat_items(benign)[0],
            ChatItem::AssistantText { .. }
        ));
        // 模型正文聊到「API Error」（无 synthetic 标记）绝不误判成错误气泡。
        let normal = r#"{"type":"assistant","uuid":"a-talk","message":{"role":"assistant","model":"claude-opus-4","content":[{"type":"text","text":"API Error: 500 的成因通常是……"}]}}"#;
        assert!(matches!(
            &parse_chat_items(normal)[0],
            ChatItem::AssistantText { .. }
        ));
    }

    #[test]
    fn analyze_flags_synthetic_api_error_at_tail() {
        // 实拍：CC 把 API 错误写成 model=<synthetic> 的 assistant 行；停在末尾就该提示
        //（此前被「临时错误」名单放过，meowo 全程无动静——本测试钉住这条回归）。
        let content = concat!(
            r#"{"type":"assistant","uuid":"u1","message":{"role":"assistant","content":[{"type":"text","text":"正在处理。"}]}}"#,
            "\n",
            r#"{"type":"assistant","uuid":"u-api","message":{"role":"assistant","model":"<synthetic>","content":[{"type":"text","text":"API Error: Overloaded"}]}}"#,
            "\n",
        );
        let p = write_tmp("api_err", content);
        let info = analyze_transcript(p.to_str().unwrap());
        std::fs::remove_file(&p).ok();
        let e = info.error.expect("末尾的 synthetic API 错误应被检测");
        assert_eq!(e.label, "API 请求出错");
        assert_eq!(e.raw, "API Error: Overloaded");
        assert_eq!(e.fingerprint, "API 请求出错");
    }

    #[test]
    fn analyze_no_error_on_normal_ending() {
        let content = concat!(
            r#"{"type":"assistant","uuid":"u1","message":{"role":"assistant","content":[{"type":"text","text":"已完成，结果如下。"}]}}"#,
            "\n",
            r#"{"type":"system","subtype":"turn_duration","durationMs":500}"#,
            "\n",
        );
        let p = write_tmp("normal", content);
        let info = analyze_transcript(p.to_str().unwrap());
        std::fs::remove_file(&p).ok();
        assert_eq!(info.error, None);
    }

    #[test]
    fn analyze_recovered_after_error_not_flagged() {
        let content = concat!(
            r#"{"type":"assistant","uuid":"u-err","message":{"role":"assistant","content":[{"type":"text","text":"The model's tool call could not be parsed (retry also failed)."}]}}"#,
            "\n",
            r#"{"type":"system","subtype":"turn_duration","durationMs":100}"#,
            "\n",
            r#"{"type":"user","message":{"role":"user","content":"继续"}}"#,
            "\n",
            r#"{"type":"assistant","uuid":"u-ok","message":{"role":"assistant","content":[{"type":"text","text":"好的，已经修好了。"}]}}"#,
            "\n",
            r#"{"type":"system","subtype":"turn_duration","durationMs":200}"#,
            "\n",
        );
        let p = write_tmp("recover", content);
        let info = analyze_transcript(p.to_str().unwrap());
        std::fs::remove_file(&p).ok();
        assert_eq!(info.error, None);
    }

    /// 错误之后模型又出了工具调用 = 已经恢复在干活，错误不再挂着；预览仍是最后那条正文。
    /// 此前这里断言「错误保留」：只认 last_text，于是恢复后的整段工具调用期间侧栏一直红点。
    #[test]
    fn analyze_tool_use_after_error_clears_error() {
        let content = concat!(
            r#"{"type":"assistant","uuid":"u-err","message":{"role":"assistant","content":[{"type":"text","text":"Please run /login · API Error: 403 Request not allowed"}]}}"#,
            "\n",
            r#"{"type":"assistant","uuid":"u-tool","message":{"role":"assistant","content":[{"type":"tool_use","name":"Bash","input":{}}]}}"#,
            "\n",
        );
        let p = write_tmp("toolonly", content);
        let info = analyze_transcript(p.to_str().unwrap());
        std::fs::remove_file(&p).ok();
        assert_eq!(info.error, None);
        assert_eq!(
            info.preview.as_deref(),
            Some("Please run /login · API Error: 403 Request not allowed")
        );
    }

    /// 实拍形态（2026-11-18 本机 transcript，脱敏）：synthetic 的 Connection lost 结束回合，
    /// 一秒后用户发了新消息（文字 + 图片），随后只有 thinking 与工具调用。用户一开口错误就该
    /// 消失（新回合起跑到出第一条 thinking 可能隔几分钟），新回合里再出错照样标红。
    /// 子代理用量对齐 Claude Code 终端的「↓ N tokens」：最近一条的输入（含缓存）+ 各条输出
    /// 累加；同一回复拆成多行落盘时按 message.id 只算一次（样本照本机侧车行形态，脱敏）。
    /// 被续上的子代理在面板上只剩 agentId（最初委派不在已载入窗口里）：按 id 找到侧车，带回用量与
    /// meta.json 里最初委派的说明（目录与 meta 形状照本机实拍，脱敏）。
    #[test]
    fn probe_by_agent_id_returns_tokens_and_description() {
        let root = std::env::temp_dir().join(format!("meowo-probe-agent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let main = root.join("0ebbc4dc.jsonl");
        let subs = root.join("0ebbc4dc").join("subagents");
        std::fs::create_dir_all(&subs).unwrap();
        std::fs::write(&main, "").unwrap();
        std::fs::write(
            subs.join("agent-acb4b19.jsonl"),
            r#"{"isSidechain":true,"type":"assistant","message":{"id":"m1","role":"assistant","content":[{"type":"text","text":"x"}],"usage":{"input_tokens":2,"cache_creation_input_tokens":100,"cache_read_input_tokens":800,"output_tokens":50}}}"#,
        )
        .unwrap();
        std::fs::write(
            subs.join("agent-acb4b19.meta.json"),
            r#"{"agentType":"general-purpose","isBuiltIn":true,"description":"Implement GitHub connection feature","toolUseId":"toolu_01Vio","spawnDepth":1,"finished":true}"#,
        )
        .unwrap();
        let probe = crate::transcript::probe_subagent_state(&CLAUDE_TRANSCRIPT, &main, "acb4b19")
            .expect("按 agentId 应找到侧车");
        assert_eq!(probe.tokens, Some(952));
        assert_eq!(probe.description.as_deref(), Some("Implement GitHub connection feature"));
        // 拼路径的 id 只收字母数字。
        assert!(crate::transcript::probe_subagent_state(&CLAUDE_TRANSCRIPT, &main, "../x").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn stream_tokens_matches_tui_formula() {
        let line = |id: &str, input: u64, cache_read: u64, cache_write: u64, output: u64| format!(
            r#"{{"isSidechain":true,"type":"assistant","message":{{"id":"{id}","role":"assistant","content":[{{"type":"text","text":"x"}}],"usage":{{"input_tokens":{input},"cache_creation_input_tokens":{cache_write},"cache_read_input_tokens":{cache_read},"output_tokens":{output}}}}}}}"#
        );
        let content = [
            r#"{"isSidechain":true,"type":"user","message":{"role":"user","content":"去查一下"}}"#.to_string(),
            line("msg_1", 3, 0, 12_000, 400),
            // 同一回复的第二个内容块：同 id，不重复计 output。
            line("msg_1", 3, 0, 12_000, 400),
            line("msg_2", 1, 12_000, 2_000, 900),
        ]
        .join("\n");
        // 最近输入 1 + 12000 + 2000 = 14001；输出 400 + 900 = 1300。
        assert_eq!(super::stream_tokens(&content), Some(15_301));
        assert_eq!(super::stream_tokens("{\"type\":\"user\"}"), None);
    }

    #[test]
    fn analyze_new_prompt_after_error_clears_error_until_next_error() {
        let error = r#"{"type":"assistant","isSidechain":false,"timestamp":"2026-11-18T04:35:18.645Z","message":{"model":"<synthetic>","role":"assistant","content":[{"type":"text","text":"API Error: Connection lost mid-response. The response above may be incomplete."}]}}"#;
        let prompt = r#"{"type":"user","isSidechain":false,"timestamp":"2026-11-18T04:35:19.063Z","message":{"role":"user","content":[{"type":"text","text":"看下这两张图"},{"type":"image","source":{"type":"base64","media_type":"image/png","data":"AAAA"}}]}}"#;
        let thinking = r#"{"type":"assistant","isSidechain":false,"timestamp":"2026-11-18T04:35:29.936Z","message":{"model":"claude-opus-5-5","role":"assistant","content":[{"type":"thinking","thinking":"","signature":"x"}]}}"#;
        let mut st = ParseState::default();
        st.fold_line(error);
        assert_eq!(
            st.to_info().error.map(|e| e.label).as_deref(),
            Some("API 请求出错")
        );
        st.fold_line(prompt);
        assert_eq!(st.to_info().error, None, "用户续上一句，错误就不该再挂着");
        st.fold_line(thinking);
        assert_eq!(st.to_info().error, None);
        st.fold_line(error);
        assert!(st.to_info().error.is_some(), "新回合里再出错照样标红");

        // 报错后敲本地斜杠命令、isMeta 注入：模型没接着干活，错误保留。
        let mut st = ParseState::default();
        st.fold_line(error);
        st.fold_line(r#"{"type":"user","message":{"role":"user","content":"<command-name>/cost</command-name>"}}"#);
        st.fold_line(r#"{"type":"user","isMeta":true,"message":{"role":"user","content":"Caveat: local command"}}"#);
        assert!(st.to_info().error.is_some());
    }

    #[test]
    fn preview_text_collapses_and_truncates() {
        assert_eq!(
            preview_text("  hi\n\n  there  "),
            Some("hi there".to_string())
        );
        assert_eq!(preview_text("   \n\t  "), None);
        let long: String = "あ".repeat(200);
        let p = preview_text(&long).unwrap();
        // 按字符截断到 180 + 省略号；多字节字符不会被截半。
        assert_eq!(p.chars().count(), 181);
        assert!(p.ends_with('…'));
    }

    #[test]
    fn analyze_concatenates_multiple_text_blocks_in_one_assistant() {
        let content = concat!(
            r#"{"type":"assistant","uuid":"u1","message":{"role":"assistant","content":[{"type":"text","text":"先说开场白"},{"type":"tool_use","id":"t","name":"Bash","input":{}},{"type":"text","text":"再说结论"}]}}"#,
            "\n",
        );
        let p = write_tmp("concat", content);
        let info = analyze_transcript(p.to_str().unwrap());
        std::fs::remove_file(&p).ok();
        assert_eq!(info.preview.as_deref(), Some("先说开场白 再说结论"));
    }

    #[test]
    fn analyze_exposes_last_assistant_preview() {
        let content = concat!(
            r#"{"type":"assistant","uuid":"u1","message":{"role":"assistant","content":[{"type":"text","text":"first turn"}]}}"#,
            "\n",
            r#"{"type":"assistant","uuid":"u2","message":{"role":"assistant","content":[{"type":"text","text":"  need your\n  confirmation  "}]}}"#,
            "\n",
        );
        let p = write_tmp("preview", content);
        let info = analyze_transcript(p.to_str().unwrap());
        std::fs::remove_file(&p).ok();
        assert_eq!(info.preview.as_deref(), Some("need your confirmation"));
    }

    #[test]
    fn analyze_missing_file_is_empty() {
        let info = analyze_transcript("C:/no/such/file-xyz.jsonl");
        assert_eq!(info, TranscriptInfo::default());
    }

    #[test]
    fn analyze_extracts_latest_context_usage() {
        // 两条 assistant：取最新一条的 usage。50000+50000+0+10000 = 110000 → 55%。
        let content = concat!(
            r#"{"type":"assistant","uuid":"u1","message":{"role":"assistant","usage":{"input_tokens":10,"cache_creation_input_tokens":1000,"cache_read_input_tokens":2000,"output_tokens":500},"content":[{"type":"text","text":"早些的回合"}]}}"#,
            "\n",
            r#"{"type":"assistant","uuid":"u2","message":{"role":"assistant","usage":{"input_tokens":50000,"cache_creation_input_tokens":50000,"cache_read_input_tokens":0,"output_tokens":10000},"content":[{"type":"tool_use","name":"Bash","input":{}}]}}"#,
            "\n",
        );
        let p = write_tmp("usage", content);
        let info = analyze_transcript(p.to_str().unwrap());
        std::fs::remove_file(&p).ok();
        assert_eq!(info.context_tokens, Some(110_000));
        assert_eq!(info.context_pct, Some(55));
    }

    #[test]
    fn analyze_context_pct_caps_at_100() {
        let content = concat!(
            r#"{"type":"assistant","uuid":"u1","message":{"role":"assistant","usage":{"input_tokens":300000,"cache_creation_input_tokens":0,"cache_read_input_tokens":0,"output_tokens":0},"content":[{"type":"text","text":"超长上下文"}]}}"#,
            "\n",
        );
        let p = write_tmp("usage_cap", content);
        let info = analyze_transcript(p.to_str().unwrap());
        std::fs::remove_file(&p).ok();
        assert_eq!(info.context_pct, Some(100));
    }

    #[test]
    fn analyze_no_usage_is_none() {
        let content = concat!(
            r#"{"type":"assistant","uuid":"u1","message":{"role":"assistant","content":[{"type":"text","text":"没有 usage 字段"}]}}"#,
            "\n",
        );
        let p = write_tmp("usage_none", content);
        let info = analyze_transcript(p.to_str().unwrap());
        std::fs::remove_file(&p).ok();
        assert_eq!(info.context_tokens, None);
        assert_eq!(info.context_pct, None);
    }

    /// 增量解析器逐行 fold 的结果须与 analyze_transcript 全量解析逐字段一致。
    #[test]
    fn claude_parser_matches_full_scan() {
        let content = concat!(
            r#"{"type":"ai-title","aiTitle":"标题X"}"#,
            "\n",
            r#"{"type":"assistant","uuid":"u1","message":{"role":"assistant","usage":{"input_tokens":40000,"cache_creation_input_tokens":0,"cache_read_input_tokens":0,"output_tokens":0},"content":[{"type":"text","text":"hi there"}]}}"#,
            "\n",
        );
        let mut parser = CLAUDE_TRANSCRIPT.new_parser();
        for line in content.lines() {
            parser.fold_line(line);
        }
        let p = write_tmp("parser_full", content);
        let full = analyze_transcript(p.to_str().unwrap());
        std::fs::remove_file(&p).ok();
        assert_eq!(parser.to_info(), full);
        assert_eq!(parser.to_info().title.as_deref(), Some("标题X"));
        assert_eq!(parser.to_info().context_tokens, Some(40000));
    }

    /// 累计用量：同一 message id 分几行写只算一次（取最后一行），侧链行不算，缓存时长按写缓存的档位认。
    #[test]
    fn token_totals_dedupe_by_message_id_and_skip_sidechain() {
        let line = |id: &str, side: bool, input: u64, read: u64, write: u64, out: u64, ttl: &str| {
            format!(
                r#"{{"type":"assistant","isSidechain":{side},"timestamp":"2026-12-10T10:00:00.000Z","message":{{"id":"{id}","role":"assistant","usage":{{"input_tokens":{input},"cache_read_input_tokens":{read},"cache_creation_input_tokens":{write},"output_tokens":{out},"cache_creation":{{"{ttl}":{write}}}}},"content":[]}}}}"#
            )
        };
        let mut parser = CLAUDE_TRANSCRIPT.new_parser();
        for l in [
            line("m1", false, 10, 100, 50, 1, "ephemeral_5m_input_tokens"),
            line("m1", false, 10, 100, 50, 7, "ephemeral_5m_input_tokens"),
            line("s1", true, 999, 999, 999, 999, "ephemeral_5m_input_tokens"),
            line("m2", false, 2, 160, 0, 3, "ephemeral_1h_input_tokens"),
            line("m3", false, 1, 0, 200, 4, "ephemeral_1h_input_tokens"),
        ] {
            parser.fold_line(&l);
        }
        let t = parser.to_info().tokens.expect("tokens");
        assert_eq!((t.input, t.cache_read, t.cache_write, t.output), (13, 260, 250, 14));
        assert_eq!(t.last_prompt, 201);
        assert_eq!(t.cache_ttl_secs, Some(3600));
        assert!(t.last_call_ms.is_some());
    }
    /// 时间线：同一 message id 的后一行替换前一行（不重复计），按各行时间落进 15 分钟桶，侧链不算。
    #[test]
    fn token_timeline_buckets_by_call_time_without_double_counting() {
        let line = |id: &str, side: bool, at: &str, input: u64, out: u64| {
            format!(
                r#"{{"type":"assistant","isSidechain":{side},"timestamp":"{at}","message":{{"id":"{id}","role":"assistant","usage":{{"input_tokens":{input},"cache_read_input_tokens":100,"cache_creation_input_tokens":0,"output_tokens":{out}}},"content":[]}}}}"#
            )
        };
        let mut parser = CLAUDE_TRANSCRIPT.new_parser();
        for l in [
            line("m1", false, "2026-12-10T10:01:00.000Z", 10, 1),
            line("m1", false, "2026-12-10T10:01:05.000Z", 10, 7),
            line("s1", true, "2026-12-10T10:02:00.000Z", 999, 999),
            line("m2", false, "2026-12-10T10:20:00.000Z", 2, 3),
            line("m3", false, "2026-12-11T00:00:00.000Z", 1, 4),
        ] {
            parser.fold_line(&l);
        }
        let info = parser.to_info();
        let ms = |s: &str| crate::codec::iso8601_to_unix_ms(s).unwrap();
        assert_eq!(
            info.token_timeline.buckets(),
            &[
                (ms("2026-12-10T10:00:00.000Z"), [10, 100, 0, 7]),
                (ms("2026-12-10T10:15:00.000Z"), [2, 100, 0, 3]),
                (ms("2026-12-11T00:00:00.000Z"), [1, 100, 0, 4]),
            ]
        );
        // 时间线合计与累计值一致。
        let t = info.tokens.unwrap();
        let sum = info.token_timeline.buckets().iter().fold([0u64; 4], |a, (_, b)| [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]);
        assert_eq!(sum, [t.input, t.cache_read, t.cache_write, t.output]);
    }

    /// 精确模式（换过号的会话用）：按调用时刻记，同一 message id 的多行仍只算最后一行。
    #[test]
    fn exact_token_timeline_keeps_call_times() {
        let path = std::env::temp_dir().join(format!("meowo-exact-tl-{}.jsonl", std::process::id()));
        let line = |id: &str, at: &str, input: u64| {
            format!(r#"{{"type":"assistant","timestamp":"{at}","message":{{"id":"{id}","role":"assistant","usage":{{"input_tokens":{input},"cache_read_input_tokens":0,"cache_creation_input_tokens":0,"output_tokens":1}},"content":[]}}}}"#)
        };
        let body = [line("m1", "2026-12-10T10:01:00.000Z", 5), line("m1", "2026-12-10T10:01:02.000Z", 7), line("m2", "2026-12-10T10:03:30.500Z", 2)].join("\n") + "\n";
        std::fs::write(&path, body).unwrap();
        let read = || {
            let t = crate::transcript::exact_token_timeline(&CLAUDE_TRANSCRIPT, path.to_str().unwrap()).unwrap();
            t.buckets().iter().filter(|(_, c)| c.iter().any(|n| *n > 0)).cloned().collect::<Vec<_>>()
        };
        let ms = |s: &str| crate::codec::iso8601_to_unix_ms(s).unwrap();
        assert_eq!(read(), vec![(ms("2026-12-10T10:01:02.000Z"), [7, 0, 0, 1]), (ms("2026-12-10T10:03:30.500Z"), [2, 0, 0, 1])]);
        // 追加：只读新增的行，之前的照旧；没换行的半行先不算。
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        write!(f, "{}\n{}", line("m4", "2026-12-10T10:05:00.000Z", 3), line("m5", "2026-12-10T10:06:00.000Z", 9)).unwrap();
        drop(f);
        assert_eq!(read().len(), 3);
        // 文件被重写得更短：从头来。
        std::fs::write(&path, line("m9", "2026-12-10T11:00:00.000Z", 4) + "\n").unwrap();
        assert_eq!(read(), vec![(ms("2026-12-10T11:00:00.000Z"), [4, 0, 0, 1])]);
        let _ = std::fs::remove_file(&path);
    }

    /// fork 会话开头复制来的父会话调用（`/branch` 带 forkedFrom，`--fork-session` 带外来的
    /// requestSessionId）不进时间线，fork 自己的调用照记。
    #[test]
    fn token_timeline_skips_calls_copied_from_the_fork_parent() {
        let mut parser = CLAUDE_TRANSCRIPT.new_parser();
        parser.fold_line(r#"{"type":"assistant","forkedFrom":{"sessionId":"p","messageUuid":"u1"},"timestamp":"2026-12-10T10:01:00.000Z","message":{"id":"m1","role":"assistant","usage":{"input_tokens":50,"cache_read_input_tokens":0,"cache_creation_input_tokens":0,"output_tokens":5},"content":[]}}"#);
        // --fork-session 的复制行：requestSessionId 是父会话。
        parser.fold_line(r#"{"type":"assistant","sessionId":"f","requestSessionId":"p","timestamp":"2026-12-10T10:05:00.000Z","message":{"id":"m0","role":"assistant","usage":{"input_tokens":70,"cache_read_input_tokens":0,"cache_creation_input_tokens":0,"output_tokens":7},"content":[]}}"#);
        parser.fold_line(r#"{"type":"assistant","sessionId":"f","timestamp":"2026-12-10T10:20:00.000Z","message":{"id":"m2","role":"assistant","usage":{"input_tokens":2,"cache_read_input_tokens":0,"cache_creation_input_tokens":0,"output_tokens":3},"content":[]}}"#);
        // 本会话自己的请求（requestSessionId 等于自己）照记。
        parser.fold_line(r#"{"type":"assistant","sessionId":"f","requestSessionId":"f","timestamp":"2026-12-10T10:21:00.000Z","message":{"id":"m3","role":"assistant","usage":{"input_tokens":1,"cache_read_input_tokens":0,"cache_creation_input_tokens":0,"output_tokens":1},"content":[]}}"#);
        let info = parser.to_info();
        let ms = |s: &str| crate::codec::iso8601_to_unix_ms(s).unwrap();
        assert_eq!(info.token_timeline.buckets(), &[(ms("2026-12-10T10:15:00.000Z"), [3, 0, 0, 4])]);
    }


    /// 压缩之后：缓存时钟清掉，「下一条要写多少」按压缩后的大小算；之后的新调用照常接着记。
    #[test]
    fn compact_boundary_resets_cache_clock_to_post_tokens() {
        let mut parser = CLAUDE_TRANSCRIPT.new_parser();
        parser.fold_line(r#"{"type":"assistant","timestamp":"2026-12-10T10:00:00.000Z","message":{"id":"m1","role":"assistant","usage":{"input_tokens":1,"cache_read_input_tokens":367000,"cache_creation_input_tokens":195,"output_tokens":9,"cache_creation":{"ephemeral_1h_input_tokens":195}},"content":[]}}"#);
        parser.fold_line(r#"{"type":"system","subtype":"compact_boundary","uuid":"b1","compactMetadata":{"trigger":"manual","preTokens":367196,"postTokens":15853}}"#);
        let t = parser.to_info().tokens.expect("tokens");
        assert_eq!((t.last_prompt, t.last_call_ms), (15_853, None));
        assert_eq!(t.cache_read, 367_000, "累计不回退");
        parser.fold_line(r#"{"type":"assistant","timestamp":"2026-12-10T10:01:00.000Z","message":{"id":"m2","role":"assistant","usage":{"input_tokens":3,"cache_read_input_tokens":0,"cache_creation_input_tokens":16000,"output_tokens":5,"cache_creation":{"ephemeral_1h_input_tokens":16000}},"content":[]}}"#);
        let t = parser.to_info().tokens.expect("tokens");
        assert_eq!(t.last_prompt, 16_003);
        assert!(t.last_call_ms.is_some());
    }

    /// 正文里提到 compact_boundary 的 assistant 行照常记用量（redteam-2 复现）。
    #[test]
    fn assistant_line_mentioning_compact_boundary_still_counts() {
        let mut parser = CLAUDE_TRANSCRIPT.new_parser();
        parser.fold_line(r#"{"type":"assistant","timestamp":"2026-12-10T10:00:00.000Z","message":{"id":"m1","role":"assistant","usage":{"input_tokens":1,"cache_read_input_tokens":500,"cache_creation_input_tokens":0,"output_tokens":2},"content":[{"type":"text","text":"解析 \"compact_boundary\" 行"}]}}"#);
        let t = parser.to_info().tokens.expect("tokens");
        assert_eq!(t.cache_read, 500);
    }

    #[test]
    fn resolve_title_reads_custom_title() {
        let p = write_tmp(
            "resolve_title",
            "{\"type\":\"custom-title\",\"customTitle\":\"我的标题\"}\n",
        );
        let path = p.to_str().unwrap();
        let via_spec = CLAUDE_TRANSCRIPT.resolve_title(Some(path), None, "sid");
        let via_fn = title_from_transcript(path);
        std::fs::remove_file(&p).ok();
        assert_eq!(via_spec, via_fn);
        assert_eq!(via_spec.as_deref(), Some("我的标题"));
    }

    #[test]
    fn encode_cwd_windows_path() {
        assert_eq!(encode_cwd(r"C:\Users\me\proj"), "C--Users-me-proj");
    }

    #[test]
    fn encode_cwd_unix_path() {
        assert_eq!(encode_cwd("/tmp/x y"), "-tmp-x-y");
    }

    #[test]
    fn encode_cwd_replaces_all_non_alphanumeric() {
        // CC 规则是 [^a-zA-Z0-9] 全替换：下划线、中文、括号都变 '-'。
        assert_eq!(encode_cwd(r"C:\a_b\my(中文)"), "C--a-b-my----");
    }

    #[test]
    fn cwd_from_transcript_skips_metadata_takes_message() {
        // 模拟真实 transcript：开头元数据无 cwd，消息记录才带 cwd。
        let content = concat!(
            "{\"type\":\"leafUuid\",\"sessionId\":\"s\"}\n",
            "{\"type\":\"permissionMode\",\"sessionId\":\"s\"}\n",
            "{\"type\":\"user\",\"cwd\":\"C:\\\\Users\\\\me\\\\proj\",\"sessionId\":\"s\"}\n",
        );
        let path = write_tmp("cwd_test", content);
        let got = cwd_from_transcript(path.to_str().unwrap());
        std::fs::remove_file(&path).ok();
        assert_eq!(got.as_deref(), Some(r"C:\Users\me\proj"));
    }

    #[test]
    fn resolve_cwd_prefers_known() {
        // 已知 cwd 校验不过（其下无 transcript）且全局也找不到 → 回退已知 cwd（已清理场景）。
        assert_eq!(
            CLAUDE_TRANSCRIPT
                .resolve_cwd(Some(r"C:\a\b"), "anyid")
                .as_deref(),
            Some(r"C:\a\b")
        );
        assert_eq!(
            CLAUDE_TRANSCRIPT.resolve_cwd(Some("  "), "no-such-session-id-xxx"),
            None
        );
    }

    #[test]
    fn resolve_cwd_corrects_stale_db_cwd_via_global_search() {
        // DB 记录的 cwd 已失真（其对应目录下没有该会话的 transcript）时，应按 session_id 全局反查
        // 并从 transcript 内容读出权威 cwd——否则 resume 会在错误目录下启动、报 No conversation found，
        // 用户只能去 Claude Code 手动 resume 一次（hook 重写 cwd）才能自愈。
        let sid = format!("resolve-cwd-stale-{}", std::process::id());
        let home = std::env::temp_dir().join(format!("cc_home_{}", std::process::id()));
        // encode_cwd(r"C:\real\proj") == "C--real-proj"
        let proj = home.join(".claude").join("projects").join("C--real-proj");
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::write(
            proj.join(format!("{sid}.jsonl")),
            format!(
                "{{\"type\":\"user\",\"cwd\":\"C:\\\\real\\\\proj\",\"sessionId\":\"{sid}\"}}\n"
            ),
        )
        .unwrap();
        // 改的是**进程全局**的 USERPROFILE：持锁期间不许别的测试去解析安装路径，
        // 否则它们会在这个窗口里解析不到 claude 而随机变红。见 `crate::env_guard`。
        let _env = crate::env_guard();
        let old_home = std::env::var("USERPROFILE").ok();
        std::env::set_var("USERPROFILE", &home);
        let corrected = CLAUDE_TRANSCRIPT.resolve_cwd(Some(r"C:\stale\gone"), &sid);
        let verified_ok = CLAUDE_TRANSCRIPT.resolve_cwd(Some(r"C:\real\proj"), &sid); // 校验通过 → 原样返回，不做全局扫描
        match old_home {
            Some(v) => std::env::set_var("USERPROFILE", v),
            None => std::env::remove_var("USERPROFILE"),
        }
        let _ = std::fs::remove_dir_all(&home);
        assert_eq!(corrected.as_deref(), Some(r"C:\real\proj"));
        assert_eq!(verified_ok.as_deref(), Some(r"C:\real\proj"));
    }

    #[test]
    fn transcript_lookup_includes_managed_claude_profiles() {
        let sid = format!("profile-shared-{}", std::process::id());
        let home = std::env::temp_dir().join(format!("cc_profile_home_{}", std::process::id()));
        let transcript = home
            .join(".meowo/profiles/claude/work/projects/C--shared-project")
            .join(format!("{sid}.jsonl"));
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(
            &transcript,
            format!(r#"{{"type":"user","sessionId":"{sid}","cwd":"C:\\shared\\project"}}"#),
        )
        .unwrap();

        let _env = crate::env_guard();
        let old_home = std::env::var("USERPROFILE").ok();
        // meowo PTY 里跑测试会带着指向真库的 MEOWO_DB——数据根解析优先读它，
        // 不一并指进临时 home 的话，managed 目录会扫到真实 profile 而不是本用例造的。
        let old_db = std::env::var("MEOWO_DB").ok();
        std::env::set_var("USERPROFILE", &home);
        std::env::set_var("MEOWO_DB", home.join(".meowo").join("board.db"));
        assert_eq!(
            find_transcript_by_session(&sid).as_deref(),
            Some(transcript.as_path())
        );
        assert_eq!(
            reconstruct_transcript_path(r"C:\shared\project", &sid).as_deref(),
            Some(transcript.as_path())
        );
        match old_home {
            Some(value) => std::env::set_var("USERPROFILE", value),
            None => std::env::remove_var("USERPROFILE"),
        }
        match old_db {
            Some(value) => std::env::set_var("MEOWO_DB", value),
            None => std::env::remove_var("MEOWO_DB"),
        }
        let _ = std::fs::remove_dir_all(home);
    }

    /// 换号后新账号目录冒出只有元数据的同名空壳（实拍 2026-11-24），mtime 比旧账号的
    /// 完整记录新：查找必须选完整那份，否则跨账号恢复把空壳同步过去，resume 直接退出。
    #[test]
    fn transcript_lookup_skips_newer_metadata_only_stub() {
        let sid = format!("stub-vs-real-{}", std::process::id());
        let home = std::env::temp_dir().join(format!("cc_stub_home_{}", std::process::id()));
        let project = "C--shared-project";
        let real = home
            .join(".meowo/profiles/claude/old/projects")
            .join(project)
            .join(format!("{sid}.jsonl"));
        let stub = home
            .join(".claude/projects")
            .join(project)
            .join(format!("{sid}.jsonl"));
        for path in [&real, &stub] {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        }
        std::fs::write(
            &real,
            format!(
                "{{\"type\":\"permission-mode\",\"sessionId\":\"{sid}\"}}\n{{\"type\":\"user\",\"sessionId\":\"{sid}\"}}\n"
            ),
        )
        .unwrap();
        // 空壳里嵌套的 "type":"user" 不能算数：只认顶层 type。
        std::fs::write(
            &stub,
            format!(
                "{{\"type\":\"cost-state\",\"sessionId\":\"{sid}\",\"modelUsage\":{{\"type\":\"user\"}}}}\n{{\"type\":\"pr-link\",\"sessionId\":\"{sid}\",\"prNumber\":1,\"note\":\"padding to make the stub larger than the real transcript\"}}\n"
            ),
        )
        .unwrap();
        let older = std::time::SystemTime::now() - std::time::Duration::from_secs(900);
        std::fs::File::options()
            .write(true)
            .open(&real)
            .unwrap()
            .set_modified(older)
            .unwrap();

        let _env = crate::env_guard();
        let old_home = std::env::var("USERPROFILE").ok();
        let old_db = std::env::var("MEOWO_DB").ok();
        std::env::set_var("USERPROFILE", &home);
        std::env::set_var("MEOWO_DB", home.join(".meowo").join("board.db"));
        let found = find_transcript_by_session(&sid);
        let rebuilt = reconstruct_transcript_path(r"C:\shared\project", &sid);
        for (key, old) in [
            ("USERPROFILE", old_home),
            ("MEOWO_DB", old_db),
        ] {
            match old {
                Some(value) => std::env::set_var(key, value),
                None => std::env::remove_var(key),
            }
        }
        let _ = std::fs::remove_dir_all(&home);
        assert_eq!(found.as_deref(), Some(real.as_path()));
        assert_eq!(rebuilt.as_deref(), Some(real.as_path()));
    }

    /// 图片缓存跟着 CLAUDE_CONFIG_DIR 走:profile 账号里粘贴的图落在 profile 目录下,
    /// 只放行 ~/.claude/image-cache 时远程 /file 读不到(手机端图片退化成文件名徽章)。
    #[test]
    fn image_cache_dirs_cover_default_and_managed_profiles() {
        let home = std::env::temp_dir().join(format!("cc_image_cache_home_{}", std::process::id()));
        std::fs::create_dir_all(home.join(".meowo/profiles/claude/work")).unwrap();

        let _env = crate::env_guard();
        let old_home = std::env::var("USERPROFILE").ok();
        let old_db = std::env::var("MEOWO_DB").ok();
        std::env::set_var("USERPROFILE", &home);
        std::env::set_var("MEOWO_DB", home.join(".meowo").join("board.db"));
        let dirs = image_cache_dirs();
        match old_home {
            Some(value) => std::env::set_var("USERPROFILE", value),
            None => std::env::remove_var("USERPROFILE"),
        }
        match old_db {
            Some(value) => std::env::set_var("MEOWO_DB", value),
            None => std::env::remove_var("MEOWO_DB"),
        }
        let _ = std::fs::remove_dir_all(&home);

        assert_eq!(
            dirs,
            vec![
                home.join(".claude").join("image-cache"),
                home.join(".meowo/profiles/claude/work").join("image-cache"),
            ]
        );
    }

    /// 跨 profile 恢复会话后,默认 ~/.claude 里留下的是不再增长的陈旧副本,续写发生在
    /// managed profile 的同名文件里。路径重建必须按 mtime 挑最新,而不是默认目录存在
    /// 即返回——否则对话页从此只看到副本的截止时刻(真实案例:0.5.8 新消息不上屏)。
    #[test]
    fn transcript_reconstruction_prefers_the_freshest_copy_over_the_default_dir() {
        let sid = format!("stale-copy-{}", std::process::id());
        let home = std::env::temp_dir().join(format!("cc_stale_copy_home_{}", std::process::id()));
        let relative = std::path::PathBuf::from("C--shared-project").join(format!("{sid}.jsonl"));
        let stale = home.join(".claude/projects").join(&relative);
        let fresh = home
            .join(".meowo/profiles/claude/work/projects")
            .join(&relative);
        for path in [&stale, &fresh] {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "{}\n").unwrap();
        }
        // 默认目录副本停在一小时前;managed profile 里的延续文件刚刚还在写。
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::options()
            .write(true)
            .open(&stale)
            .unwrap()
            .set_modified(old)
            .unwrap();

        let _env = crate::env_guard();
        let old_home = std::env::var("USERPROFILE").ok();
        // 同 transcript_lookup_includes_managed_claude_profiles：MEOWO_DB 必须跟着指进
        // 临时 home，否则 managed 目录解析到真库旁的 profiles，本用例的 fresh 副本扫不到。
        let old_db = std::env::var("MEOWO_DB").ok();
        std::env::set_var("USERPROFILE", &home);
        std::env::set_var("MEOWO_DB", home.join(".meowo").join("board.db"));
        assert_eq!(
            reconstruct_transcript_path(r"C:\shared\project", &sid).as_deref(),
            Some(fresh.as_path())
        );
        // 反向:默认目录才是最新时仍选默认——不是无脑偏爱 managed 目录。
        std::fs::File::options()
            .write(true)
            .open(&fresh)
            .unwrap()
            .set_modified(old - std::time::Duration::from_secs(3600))
            .unwrap();
        assert_eq!(
            reconstruct_transcript_path(r"C:\shared\project", &sid).as_deref(),
            Some(stale.as_path())
        );
        match old_home {
            Some(value) => std::env::set_var("USERPROFILE", value),
            None => std::env::remove_var("USERPROFILE"),
        }
        match old_db {
            Some(value) => std::env::set_var("MEOWO_DB", value),
            None => std::env::remove_var("MEOWO_DB"),
        }
        let _ = std::fs::remove_dir_all(home);
    }

    /// mtime 平手时按字节数取超集。跨 profile 恢复用 fs::copy 同步副本,mtime 原样保留,
    /// 两份 mtime **恒相同**——纯 mtime 的 max_by_key 平手取最后候选,等于按遍历顺序
    /// 钉死在任意一份上;续写副本随后长大,凭大小才能稳定选中它,且不随目录顺序翻转。
    #[test]
    fn transcript_reconstruction_breaks_mtime_ties_by_size() {
        let sid = format!("tie-copy-{}", std::process::id());
        let home = std::env::temp_dir().join(format!("cc_tie_copy_home_{}", std::process::id()));
        let relative = std::path::PathBuf::from("C--shared-project").join(format!("{sid}.jsonl"));
        let in_default = home.join(".claude/projects").join(&relative);
        let in_managed = home
            .join(".meowo/profiles/claude/work/projects")
            .join(&relative);
        let same = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        let write = |path: &std::path::Path, content: &str| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
            std::fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(same)
                .unwrap();
        };
        // 正向:managed 侧是长出来的续写。
        write(&in_default, "{}\n");
        write(&in_managed, "{}\n{}\n");

        let _env = crate::env_guard();
        let old_home = std::env::var("USERPROFILE").ok();
        // 同上两例：MEOWO_DB 跟着指进临时 home，managed 侧候选才落在本用例的目录里。
        let old_db = std::env::var("MEOWO_DB").ok();
        std::env::set_var("USERPROFILE", &home);
        std::env::set_var("MEOWO_DB", home.join(".meowo").join("board.db"));
        assert_eq!(
            reconstruct_transcript_path(r"C:\shared\project", &sid).as_deref(),
            Some(in_managed.as_path())
        );
        // 反向:默认侧更大时选默认——证明比的是大小,不是目录遍历顺序。
        write(&in_default, "{}\n{}\n{}\n");
        assert_eq!(
            reconstruct_transcript_path(r"C:\shared\project", &sid).as_deref(),
            Some(in_default.as_path())
        );
        match old_home {
            Some(value) => std::env::set_var("USERPROFILE", value),
            None => std::env::remove_var("USERPROFILE"),
        }
        match old_db {
            Some(value) => std::env::set_var("MEOWO_DB", value),
            None => std::env::remove_var("MEOWO_DB"),
        }
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn discovers_runtime_slash_commands_from_claudes_authoritative_skill_listing() {
        let path = std::env::temp_dir().join(format!(
            "claude-runtime-skills-{}.jsonl",
            std::process::id()
        ));
        let line = serde_json::json!({
            "type": "attachment",
            "attachment": {
                "type": "skill_listing",
                "content": "- code-review: Review the current diff\n- frontend-design:frontend-design: Design guidance\n- stale-skill: Must not be shown",
                // names 是 Claude 对**本会话实际启用项**的权威清单；content 可能含兼容说明，
                // 不能反过来把未启用项猜成命令。
                "names": ["code-review", "frontend-design:frontend-design"]
            }
        });
        std::fs::write(&path, format!("{}\n", line)).unwrap();
        let commands = CLAUDE_TRANSCRIPT.runtime_slash_commands(&path).unwrap();
        let _ = std::fs::remove_file(path);

        assert_eq!(
            commands
                .iter()
                .map(|command| command.name.as_str())
                .collect::<Vec<_>>(),
            vec!["/code-review", "/frontend-design:frontend-design"]
        );
        assert_eq!(
            commands[0].description.as_deref(),
            Some("Review the current diff")
        );
        assert_eq!(commands[1].description.as_deref(), Some("Design guidance"));
        assert!(commands
            .iter()
            .all(|command| command.source == crate::SlashSource::Builtin));
    }

    /// 缓存契约：追加走增量扫描（残行不入账），截断/重写落回全量重扫。
    #[test]
    fn runtime_skill_scan_picks_up_appended_listings_incrementally() {
        let path = std::env::temp_dir().join(format!(
            "claude-runtime-skills-append-{}.jsonl",
            std::process::id()
        ));
        let listing = |names: &[&str]| {
            serde_json::json!({
                "type": "attachment",
                "attachment": { "type": "skill_listing", "content": "", "names": names }
            })
        };
        let names_of = |commands: Option<Vec<crate::SlashCommand>>| {
            commands
                .unwrap()
                .iter()
                .map(|command| command.name.clone())
                .collect::<Vec<_>>()
        };
        std::fs::write(&path, format!("{}\n", listing(&["first"]))).unwrap();
        assert_eq!(
            names_of(CLAUDE_TRANSCRIPT.runtime_slash_commands(&path)),
            vec!["/first"]
        );

        // 追加一份更新清单 + 一条未写完的残行；增量扫描应取到新清单、跳过残行。
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        write!(file, "{}\n{{\"partial", listing(&["second"])).unwrap();
        drop(file);
        assert_eq!(
            names_of(CLAUDE_TRANSCRIPT.runtime_slash_commands(&path)),
            vec!["/second"]
        );

        // 文件被截断重写（长度变短）→ 全量重扫，不沿用旧偏移。
        std::fs::write(&path, format!("{}\n", listing(&["third"]))).unwrap();
        assert_eq!(
            names_of(CLAUDE_TRANSCRIPT.runtime_slash_commands(&path)),
            vec!["/third"]
        );
        let _ = std::fs::remove_file(path);
    }

    /// 子任务委派：摘要取描述而非整包 input（prompt 上千字会把摘要行淹掉），
    /// 并带上让前端渲染成可展开条目的 SubagentRef。旧版工具名 `Task` 同样识别。
    #[test]
    fn agent_tool_call_carries_subagent_ref_and_readable_summary() {
        let line = r#"{"type":"assistant","uuid":"a1","message":{"content":[{"type":"tool_use","id":"toolu_1","name":"Agent","input":{"description":"验证审批双轨","subagent_type":"general-purpose","prompt":"You are a code-review VERIFIER. 很长很长的正文……"}}]}}"#;
        let items = parse_chat_items(line);
        let ChatItem::ToolUse {
            summary, subagent, ..
        } = &items[0]
        else {
            panic!("应解析成工具调用，实际：{items:?}");
        };
        assert_eq!(summary, "验证审批双轨", "摘要应是描述，不是整包 input JSON");
        let subagent = subagent.as_ref().expect("Agent 调用应带 SubagentRef");
        assert_eq!(subagent.description, "验证审批双轨");
        assert_eq!(subagent.agent_type.as_deref(), Some("general-purpose"));

        // 旧版名 Task 同样认，否则历史会话里的子任务会退化成裸工具调用。
        let legacy = line.replace("\"name\":\"Agent\"", "\"name\":\"Task\"");
        let ChatItem::ToolUse { subagent, .. } = &parse_chat_items(&legacy)[0] else {
            panic!("Task 也应解析成工具调用");
        };
        assert!(subagent.is_some());

        // 普通工具不该被误判成子任务。
        let bash = r#"{"type":"assistant","uuid":"a2","message":{"content":[{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"cargo test"}}]}}"#;
        let ChatItem::ToolUse { subagent, .. } = &parse_chat_items(bash)[0] else {
            panic!("应解析成工具调用");
        };
        assert!(subagent.is_none());
    }

    /// 任务列表工具的摘要是前端重建任务列表的数据源(CC 对它们不触发 hook):
    /// TaskCreate 必须是纯 subject;TaskUpdate 必须是**没截断的合法 JSON**——
    /// 整包兜底会被 metadata/description 顶过 800 上限,截一刀就 parse 不回来了。
    #[test]
    fn task_tool_summaries_are_frontend_parseable() {
        let long = "很长".repeat(600);
        let create = format!(
            r#"{{"type":"assistant","uuid":"a1","message":{{"content":[{{"type":"tool_use","id":"t1","name":"TaskCreate","input":{{"subject":"生成基线迁移","description":"{long}"}}}}]}}}}"#
        );
        let ChatItem::ToolUse { summary, .. } = &parse_chat_items(&create)[0] else {
            panic!("应解析成工具调用");
        };
        assert_eq!(summary, "生成基线迁移");

        let update = format!(
            r#"{{"type":"assistant","uuid":"a2","message":{{"content":[{{"type":"tool_use","id":"t2","name":"TaskUpdate","input":{{"taskId":"3","status":"completed","metadata":{{"note":"{long}"}}}}}}]}}}}"#
        );
        let ChatItem::ToolUse { summary, .. } = &parse_chat_items(&update)[0] else {
            panic!("应解析成工具调用");
        };
        let parsed: serde_json::Value = serde_json::from_str(summary).expect("摘要应是合法 JSON");
        assert_eq!(parsed["taskId"], "3");
        assert_eq!(parsed["status"], "completed");
    }

    /// 后台委派(`Agent` 现版本默认异步)的立即回执只是「派出去了」,不是完成——
    /// 此前不带结局信号,前端「已回执=完成」的兜底把在跑的后台子任务标成完成(实拍反馈)。
    /// 启动回执须标 running 并带任务 id;真结局由 task-notification 或 TaskOutput 回执覆盖。
    #[test]
    fn async_launch_receipt_marks_subagent_running() {
        let line = r#"{"type":"user","uuid":"u1","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_bg","content":[{"type":"text","text":"Async agent launched successfully. (This tool result is internal metadata — never quote or paste any part of it, including the agentId below, into a user-facing reply.)\nagentId: a9b726e3a088bafea (internal ID - do not mention to user.)\noutput_file: C:\\tmp\\x.output"}]}]}}"#;
        let ChatItem::ToolResult { subagent, .. } = &parse_chat_items(line)[0] else {
            panic!("应解析成工具回执");
        };
        let outcome = subagent.as_ref().expect("启动回执应标 running");
        assert_eq!((outcome.running, outcome.completed, outcome.failed), (1, 0, 0));
        // 任务 id 是 TaskOutput 回执归回原委派的唯一外键。
        assert_eq!(outcome.task_id.as_deref(), Some("a9b726e3a088bafea"));

        // 形态变了(没有 agentId 行)只丢外键,running 信号必须保住。
        let no_id = r#"{"type":"user","uuid":"u1b","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_bg2","content":[{"type":"text","text":"Async agent launched successfully."}]}]}}"#;
        let ChatItem::ToolResult { subagent, .. } = &parse_chat_items(no_id)[0] else {
            panic!("应解析成工具回执");
        };
        let outcome = subagent.as_ref().unwrap();
        assert_eq!(outcome.running, 1);
        assert_eq!(outcome.task_id, None);

        // 同步委派的回执(真实结果文本)不带结局信号——「已回执=完成」的兜底对它成立。
        let sync = r#"{"type":"user","uuid":"u2","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_s","content":"探索完成:共 3 个文件"}]}}"#;
        let ChatItem::ToolResult { subagent, .. } = &parse_chat_items(sync)[0] else {
            panic!("应解析成工具回执");
        };
        assert!(subagent.is_none());

        // 工具结果里**引用**回执文案(Read/Grep 源码的输出,行首是行号)不是启动回执:
        // contains 判据会给这类回执错挂 running 徽标(见 is_launch_receipt 注释)。
        let quoted = r#"{"type":"user","uuid":"u3","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_g","content":[{"type":"text","text":"1184  /// `Async agent launched successfully. …`,此时子任务才刚开跑。"}]}]}}"#;
        let ChatItem::ToolResult { subagent, .. } = &parse_chat_items(quoted)[0] else {
            panic!("应解析成工具回执");
        };
        assert!(subagent.is_none());
    }

    /// 主 agent 用 `TaskOutput` 拉取后台子任务结果时,CLI 不再注入 task-notification
    /// (实拍:一个会话 7 次委派 4 次因此没有完成信号)——这条回执必须也被认成结局,
    /// 靠 task_id 归回原委派,否则那些子任务永远显示「运行中」。
    #[test]
    fn taskoutput_receipt_carries_subagent_outcome() {
        // completed(实拍形态,<output> 里是子任务全文,这里截断)。
        let done = CLAUDE_SUBAGENTS.detect_result(
            "<retrieval_status>success</retrieval_status>\n\n<task_id>a60a5992b1bf8b192</task_id>\n\n<task_type>local_agent</task_type>\n\n<status>completed</status>\n\n<output>\n核完了。\n</output>",
        );
        let done = done.expect("completed 拉取应产出结局");
        assert_eq!((done.running, done.completed, done.failed), (0, 1, 0));
        assert_eq!(done.task_id.as_deref(), Some("a60a5992b1bf8b192"));

        // 超时拉取(任务还在跑):如实报 running,不误标完成。
        let waiting = CLAUDE_SUBAGENTS
            .detect_result("<retrieval_status>timeout</retrieval_status>\n\n<task_id>ad39aeb81d8552d59</task_id>\n\n<task_type>local_agent</task_type>\n\n<status>running</status>")
            .expect("timeout 拉取也应带回执");
        assert_eq!((waiting.running, waiting.completed, waiting.failed), (1, 0, 0));

        // failed 变体。
        let failed = CLAUDE_SUBAGENTS
            .detect_result("<retrieval_status>success</retrieval_status>\n<task_id>abc</task_id>\n<status>failed</status>")
            .expect("failed 拉取应产出结局");
        assert_eq!((failed.running, failed.completed, failed.failed), (0, 0, 1));

        // 检索错误没有 task_id → 归不到委派,不产出结局(宁缺毋错)。
        assert!(CLAUDE_SUBAGENTS
            .detect_result("<retrieval_status>error</retrieval_status>\nNo such task")
            .is_none());
        // 普通工具结果碰巧含尖括号不受影响。
        assert!(CLAUDE_SUBAGENTS.detect_result("cat 输出:<status>completed</status>").is_none());
    }

    /// `<task-notification>` user 消息是后台任务的完成通知,不是用户说的话:
    /// 应转译成该 tool_use 的合成回执(带结局统计),而不是一条用户气泡。
    #[test]
    fn task_notification_becomes_synthetic_tool_result() {
        let line = r#"{"type":"user","uuid":"n1","message":{"content":"<task-notification>\n<task-id>abc</task-id>\n<tool-use-id>toolu_bg</tool-use-id>\n<output-file>C:\\tmp\\x.output</output-file>\n<status>completed</status>\n<summary>Background agent done</summary>\n</task-notification>"}}"#;
        let items = parse_chat_items(line);
        let ChatItem::ToolResult {
            tool_use_id,
            text,
            is_error,
            subagent,
            ..
        } = &items[0]
        else {
            panic!("通知应转译成合成回执，实际：{items:?}");
        };
        assert_eq!(tool_use_id.as_deref(), Some("toolu_bg"));
        assert_eq!(text, "Background agent done");
        assert!(!is_error);
        let outcome = subagent.as_ref().expect("合成回执应带结局统计");
        assert_eq!((outcome.running, outcome.completed, outcome.failed), (0, 1, 0));

        // failed 变体:统计与错误位都翻转。
        let failed = line.replace("<status>completed</status>", "<status>failed</status>");
        let ChatItem::ToolResult { is_error, subagent, .. } = &parse_chat_items(&failed)[0] else {
            panic!("failed 通知也应转译成合成回执");
        };
        assert!(is_error);
        assert_eq!(subagent.as_ref().unwrap().failed, 1);

        // 缺 tool-use-id 关联不上 → 保持普通用户文本,宁可显示原文也不造孤儿回执。
        let orphan = r#"{"type":"user","uuid":"n2","message":{"content":"<task-notification>坏格式</task-notification>"}}"#;
        assert!(matches!(&parse_chat_items(orphan)[0], ChatItem::UserText { .. }));

        // 普通用户消息不受影响。
        let plain = r#"{"type":"user","uuid":"n3","message":{"content":"帮我看看这个"}}"#;
        assert!(matches!(&parse_chat_items(plain)[0], ChatItem::UserText { .. }));
    }

    /// 侧车流按 meta.json 的 toolUseId 外键定位；流内每行都是 sidechain，
    /// 必须**不**被主流那道 sidechain 守卫丢掉，否则展开永远是空的。
    #[test]
    fn locates_subagent_stream_by_tool_use_id_and_parses_sidechain_lines() {
        let root = std::env::temp_dir().join(format!("claude-subagent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let project = root.join("projects/proj");
        let main = project.join("session-1.jsonl");
        let subagents = project.join("session-1/subagents");
        std::fs::create_dir_all(&subagents).unwrap();
        std::fs::write(&main, "").unwrap();
        std::fs::write(
            subagents.join("agent-abc.meta.json"),
            r#"{"agentType":"general-purpose","description":"查一下","toolUseId":"toolu_target","spawnDepth":1}"#,
        )
        .unwrap();
        std::fs::write(
            subagents.join("agent-abc.jsonl"),
            format!(
                "{}\n{}\n",
                r#"{"type":"assistant","uuid":"s1","isSidechain":true,"agentId":"abc","message":{"content":[{"type":"text","text":"子任务结论"}]}}"#,
                r#"{"type":"assistant","uuid":"s2","isSidechain":true,"agentId":"abc","message":{"content":[{"type":"tool_use","id":"st1","name":"Bash","input":{"command":"rg foo"}}]}}"#
            ),
        )
        .unwrap();
        // 另一个子任务，确保是按 toolUseId 精确匹配而不是撞见第一个就返回。
        std::fs::write(
            subagents.join("agent-other.meta.json"),
            r#"{"toolUseId":"toolu_other"}"#,
        )
        .unwrap();
        std::fs::write(subagents.join("agent-other.jsonl"), "").unwrap();

        let runs = crate::transcript::read_subagent_chat(&CLAUDE_TRANSCRIPT, &main, "toolu_target");
        assert_eq!(runs.len(), 1, "claude 一次调用恒对应一个子任务");
        let items = &runs[0].items;
        assert!(
            matches!(&items[0], ChatItem::AssistantText { text, .. } if text == "子任务结论"),
            "sidechain 行必须被解析，实际：{items:?}"
        );
        assert!(matches!(&items[1], ChatItem::ToolUse { name, .. } if name == "Bash"));
        // 主链还没回执时，探测带回它此刻在做的一步（侧车最近的工具调用），对话里折叠的子任务行据此显示。
        let probe = crate::transcript::probe_subagent_state(&CLAUDE_TRANSCRIPT, &main, "toolu_target").expect("有当前一步就有探测结果");
        let step = probe.activity.expect("侧车尾部有工具调用");
        assert_eq!((step.name.as_str(), step.kind), ("Bash", crate::transcript::ToolKind::Run));
        assert!(step.summary.contains("rg foo"), "摘要是命令原文：{}", step.summary);

        // 对不上的 toolUseId 不该硬凑一个流出来。
        assert!(
            crate::transcript::read_subagent_chat(&CLAUDE_TRANSCRIPT, &main, "toolu_missing")
                .is_empty()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// fork 子任务的侧车开头是父链回声（实拍 2.1.317）：派出它的 Agent 调用（与主链同 id）、
    /// 「Fork started」回执、`<fork-boilerplate>` 说明。不去掉的话前端见调用就挂子任务块、
    /// 展开又拉回这份侧车，无限嵌套（用户实拍反馈）。只留子任务自己的输出。
    #[test]
    fn fork_subagent_stream_drops_inherited_launch() {
        let root = std::env::temp_dir().join(format!("claude-fork-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let project = root.join("projects/proj");
        let main = project.join("session-1.jsonl");
        let subagents = project.join("session-1/subagents");
        std::fs::create_dir_all(&subagents).unwrap();
        std::fs::write(&main, "").unwrap();
        std::fs::write(
            subagents.join("agent-f1.meta.json"),
            r#"{"agentType":"fork","isFork":true,"description":"重测","toolUseId":"toolu_fork","spawnDepth":1}"#,
        )
        .unwrap();
        let lines = [
            r#"{"type":"fork-context-ref","agentId":"f1","parentSessionId":"p","parentLastUuid":"u0","contextLength":456}"#,
            r#"{"parentUuid":null,"isSidechain":true,"agentId":"f1","type":"assistant","uuid":"a1","timestamp":"2026-11-03T06:28:09.635Z","message":{"role":"assistant","content":[{"type":"tool_use","id":"toolu_fork","name":"Agent","input":{"description":"重测","subagent_type":"fork","prompt":"重测一下"}}]}}"#,
            r#"{"parentUuid":"a1","isSidechain":true,"agentId":"f1","type":"user","uuid":"u1","timestamp":"2026-11-03T06:28:09.646Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_fork","content":[{"type":"text","text":"Fork started — that fork is you."}]},{"type":"text","text":"<fork-boilerplate>\nYou are a worker fork.\n</fork-boilerplate>"}]}}"#,
            r#"{"parentUuid":"u1","isSidechain":true,"agentId":"f1","type":"assistant","uuid":"a2","timestamp":"2026-11-03T06:28:10.937Z","message":{"role":"assistant","content":[{"type":"text","text":"重测完成"}]}}"#,
        ];
        std::fs::write(subagents.join("agent-f1.jsonl"), lines.join("\n") + "\n").unwrap();

        let runs = crate::transcript::read_subagent_chat(&CLAUDE_TRANSCRIPT, &main, "toolu_fork");
        let items = &runs[0].items;
        assert!(
            !items
                .iter()
                .any(|item| matches!(item, ChatItem::ToolUse { id, .. } if id == "toolu_fork")),
            "派出自己的调用不能留在子任务时间线里，实际：{items:?}"
        );
        assert!(
            matches!(items.as_slice(), [ChatItem::AssistantText { text, .. }] if text == "重测完成"),
            "只剩子任务自己的输出，实际：{items:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 主 agent 正忙时后台任务的完成通知走排队送入——不落 user 行,记成 queued_command
    /// attachment(实拍取证)。必须同款转译成合成回执:不认它,子任务徽标永远「运行中」,
    /// 通知原文还会以一坨 XML 出现在时间线里。
    #[test]
    fn queued_task_notification_becomes_synthetic_receipt() {
        let line = r#"{"type":"attachment","uuid":"qn1","timestamp":"2026-08-18T05:22:59Z","isSidechain":false,"attachment":{"type":"queued_command","prompt":"<task-notification>\n<task-id>a83e4da9cafca253c</task-id>\n<tool-use-id>toolu_q</tool-use-id>\n<status>completed</status>\n<summary>审查完成</summary>\n</task-notification>"}}"#;
        let items = parse_chat_items(line);
        let ChatItem::ToolResult { tool_use_id, subagent, .. } = &items[0] else {
            panic!("排队通知应转译成合成回执,实际:{items:?}");
        };
        assert_eq!(tool_use_id.as_deref(), Some("toolu_q"));
        assert_eq!(subagent.as_ref().unwrap().completed, 1);
    }

    /// 定好的唤醒（ScheduleWakeup）没到点前算后台工作：回合停了也不是「等你」。
    /// 回执文案取自本机 transcript 实拍（2026-10-20）。
    #[test]
    fn pending_wakeup_counts_as_background_work_until_due() {
        let receipt = |ts: &str, text: &str| format!(
            r#"{{"type":"user","timestamp":"{ts}","message":{{"content":[{{"type":"tool_result","tool_use_id":"t_w","content":"{text}"}}]}}}}"#
        );
        let scheduled = receipt(
            "2026-10-20T14:53:06.714Z",
            "Next wakeup scheduled for 23:14:00 (in 1253s). If you owe the user a status update this tick, write it now as ordinary response text; then end the turn.",
        );
        let at = crate::codec::iso8601_to_unix_ms("2026-10-20T14:53:06.714Z").unwrap();
        let mut st = ParseState::default();
        st.fold_line(&scheduled);
        assert_eq!(st.to_info_at(at + 1_000).busy_subagents, 1, "到点前算在跑");
        assert_eq!(st.to_info_at(at + 1_253_000 + 1).busy_subagents, 0, "过了到点自然失效");

        // stop 回执清掉。
        st.fold_line(&receipt(
            "2026-10-20T14:56:08.182Z",
            "Loop stopped — cancelled 1 pending wakeup(s); no further dynamic-loop wakeups scheduled.",
        ));
        assert_eq!(st.to_info_at(at + 1_000).busy_subagents, 0);

        // 引用回执文案的工具输出（不以前缀开头）不误设；缺时间戳的行不设。
        let mut st = ParseState::default();
        st.fold_line(&receipt("2026-10-20T14:53:06.714Z", "     1	Next wakeup scheduled for 23:14:00 (in 1253s)."));
        st.fold_line(&scheduled.replace(r#""timestamp":"2026-10-20T14:53:06.714Z","#, ""));
        assert_eq!(st.to_info_at(at + 1_000).busy_subagents, 0);
    }

    /// busy_subagents:启动回执入集,三种结局信号(user 行通知/排队通知/TaskOutput 终态
    /// 回执)任一到达即出集。主回合 Stop 后它非零 = 后台还有活儿,状态判定据此不把会话
    /// 标成「等待中」。
    #[test]
    fn analyzer_tracks_busy_background_subagents() {
        let launch = |id: &str, agent: &str| format!(
            r#"{{"type":"user","uuid":"{id}","message":{{"content":[{{"type":"tool_result","tool_use_id":"t_{id}","content":[{{"type":"text","text":"Async agent launched successfully.\nagentId: {agent} (internal ID - do not mention to user.)"}}]}}]}}}}"#
        );
        // 两个后台委派在跑。
        let mut content = format!("{}\n{}\n", launch("l1", "aaa111"), launch("l2", "bbb222"));
        let p = write_tmp("busy_track", &content);
        assert_eq!(analyze_transcript(p.to_str().unwrap()).busy_subagents, 2);

        // user 行通知了结 aaa111。
        content.push_str(r#"{"type":"user","uuid":"n1","message":{"content":"<task-notification>\n<task-id>aaa111</task-id>\n<tool-use-id>t_l1</tool-use-id>\n<status>completed</status>\n<summary>done</summary>\n</task-notification>"}}"#);
        content.push('\n');
        std::fs::write(&p, &content).unwrap();
        assert_eq!(analyze_transcript(p.to_str().unwrap()).busy_subagents, 1);

        // 排队形态(enqueue)了结 bbb222——通知生成时结局已定,不必等送达。
        content.push_str(r#"{"type":"queue-operation","operation":"enqueue","timestamp":"2026-08-18T05:22:59Z","content":"<task-notification>\n<task-id>bbb222</task-id>\n<tool-use-id>t_l2</tool-use-id>\n<status>completed</status>\n</task-notification>"}"#);
        content.push('\n');
        std::fs::write(&p, &content).unwrap();
        assert_eq!(analyze_transcript(p.to_str().unwrap()).busy_subagents, 0);
        std::fs::remove_file(&p).ok();
    }

    #[test]
    fn analyzer_busy_settles_via_taskoutput_and_ignores_noise() {
        let mut content = String::from(
            r#"{"type":"user","uuid":"l1","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":[{"type":"text","text":"Async agent launched successfully.\nagentId: ccc333 (internal ID)"}]}]}}"#,
        );
        content.push('\n');
        // 噪声一:sidechain 里子任务自己的委派,不算主会话的后台工作。
        content.push_str(r#"{"type":"user","uuid":"sc1","isSidechain":true,"message":{"content":[{"type":"tool_result","tool_use_id":"t9","content":[{"type":"text","text":"Async agent launched successfully.\nagentId: zzz999 (internal ID)"}]}]}}"#);
        content.push('\n');
        // 噪声二:用户**引用**通知文案聊天(非开头),不得误消 ccc333。
        content.push_str(r#"{"type":"user","uuid":"quote","message":{"content":"我看到日志里有 <task-notification><task-id>ccc333</task-id></task-notification> 这样的行"}}"#);
        content.push('\n');
        // 噪声三:Read/Grep 源码或别的 transcript 的工具结果**引用**了启动回执文案
        // (行首是行号/注释,不是回执本身)——contains 判据会把 xxx 记成幽灵任务且
        // 永远等不到结局,会话恒挂「运行中」(2026-08-18 dogfooding 实拍)。
        content.push_str(r#"{"type":"user","uuid":"srcread","message":{"content":[{"type":"tool_result","tool_use_id":"tr1","content":[{"type":"text","text":"586  /// 启动:user 行里 `Async agent launched…agentId: xxx` 的工具回执。"}]}]}}"#);
        content.push('\n');
        let p = write_tmp("busy_taskout", &content);
        assert_eq!(analyze_transcript(p.to_str().unwrap()).busy_subagents, 1);

        // TaskOutput 的 running 拉取不了结;completed 拉取了结。
        content.push_str(r#"{"type":"user","uuid":"r1","message":{"content":[{"type":"tool_result","tool_use_id":"to1","content":"<retrieval_status>timeout</retrieval_status>\n<task_id>ccc333</task_id>\n<status>running</status>"}]}}"#);
        content.push('\n');
        std::fs::write(&p, &content).unwrap();
        assert_eq!(analyze_transcript(p.to_str().unwrap()).busy_subagents, 1);
        content.push_str(r#"{"type":"user","uuid":"r2","message":{"content":[{"type":"tool_result","tool_use_id":"to2","content":"<retrieval_status>success</retrieval_status>\n<task_id>ccc333</task_id>\n<status>completed</status>\n<output>done</output>"}]}}"#);
        content.push('\n');
        std::fs::write(&p, &content).unwrap();
        assert_eq!(analyze_transcript(p.to_str().unwrap()).busy_subagents, 0);
        std::fs::remove_file(&p).ok();
    }

    /// 后台 Bash(`run_in_background`)单独计入 busy_shells,不混进 busy_subagents:主回合停了、
    /// 在等 CI 的会话不算闲着(2026-12-05 用户反馈),但「回合完成」提醒与改设置的重启拦截只看子任务。
    #[test]
    fn analyzer_counts_background_shell_separately() {
        // 真机回执原文(id 后紧跟句点,不是空格)。
        let mut content = String::from(
            r#"{"type":"user","uuid":"l1","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"Command running in background with ID: b78nfkj1v. Output is being written to: C:\tmp\tasks\b78nfkj1v.output. You will be notified when it completes."}]}}"#,
        );
        content.push('\n');
        // 噪声:Read/Grep 源码时**引用**这句话(行首是行号),行首锚定必须挡住——
        // 记成幽灵任务的话它永远等不到结局,会话恒挂「运行中」。
        content.push_str(r#"{"type":"user","uuid":"srcread","message":{"content":[{"type":"tool_result","tool_use_id":"t9","content":"1296  /// Command running in background with ID: ghost1. …"}]}}"#);
        content.push('\n');
        let p = write_tmp("busy_bg_shell", &content);
        let info = analyze_transcript(p.to_str().unwrap());
        assert_eq!((info.busy_subagents, info.busy_shells), (0, 1), "引用的那句不能记成第二个任务");
        assert_eq!(info.background_tasks.len(), 1);
        assert!(info.background_tasks[0].shell);
        assert_eq!(info.background_tasks[0].id, "b78nfkj1v");

        // 完成通知出集。
        content.push_str(r#"{"type":"user","uuid":"n1","message":{"content":"<task-notification>\n<task-id>b78nfkj1v</task-id>\n<tool-use-id>t1</tool-use-id>\n<status>completed</status>\n<summary>Background command \"gh run watch\" completed (exit code 0)</summary>\n</task-notification>"}}"#);
        content.push('\n');
        std::fs::write(&p, &content).unwrap();
        let info = analyze_transcript(p.to_str().unwrap());
        assert_eq!((info.busy_subagents, info.busy_shells), (0, 0));
        assert!(info.background_tasks.is_empty());
        std::fs::remove_file(&p).ok();
    }

    /// TaskStop 停掉的后台任务不会再有 task-notification:停成功的回执本身就是结局,
    /// 否则会话结束后面板上那条仍挂「运行中」(2026-10-22 实拍)。
    /// SendMessage 续上已结束的子代理(CC 2.1.317 实拍回执):重新记为在跑,直到它下一条
    /// 完成通知。不认的话续上这段在对话页、看板都看不见(用户实拍反馈)。
    #[test]
    fn send_message_resume_marks_subagent_running_again() {
        let resume = r#"{"success":true,"message":"Resuming agent a872837","resumedAgentId":"a8728370da5331a1f","pin":{"id":"a8728370da5331a1f","name":"a8728370da5331a1f","ref":"6212ac"}}"#;
        let outcome = CLAUDE_SUBAGENTS.detect_result(resume).expect("续上应产出结局");
        assert_eq!((outcome.running, outcome.completed, outcome.failed), (1, 0, 0));
        assert_eq!(outcome.task_id.as_deref(), Some("a8728370da5331a1f"));
        // 子代理还在跑时的消息只是排队,没有 resumedAgentId,不认;引用这段 JSON 的输出不认。
        let queued = r#"{"success":true,"message":"Message queued for delivery to a8728370da5331a1f at its next tool round.","pin":{"id":"a8728370da5331a1f"}}"#;
        assert!(CLAUDE_SUBAGENTS.detect_result(queued).is_none());
        assert!(CLAUDE_SUBAGENTS
            .detect_result(r#"12  {"message":"Resuming agent a872837","resumedAgentId":"a8728370da5331a1f"}"#)
            .is_none());

        // 后端计数:启动 → 完成通知出集 → 续上重新入集 → 再次完成通知出集。
        let receipt = |uuid: &str, text: &str| {
            serde_json::json!({
                "type": "user",
                "uuid": uuid,
                "message": {"content": [{"type": "tool_result", "tool_use_id": format!("t_{uuid}"), "content": text}]},
            })
            .to_string()
        };
        let notify = |uuid: &str| {
            serde_json::json!({
                "type": "user",
                "uuid": uuid,
                "message": {"content": "<task-notification>\n<task-id>a8728370da5331a1f</task-id>\n<tool-use-id>t_l1</tool-use-id>\n<status>completed</status>\n</task-notification>"},
            })
            .to_string()
        };
        let mut st = ParseState::default();
        st.fold_line(&receipt(
            "l1",
            "Async agent launched successfully.\nagentId: a8728370da5331a1f (internal ID - do not mention to user.)",
        ));
        assert_eq!(st.to_info().busy_subagents, 1);
        st.fold_line(&notify("n1"));
        assert_eq!(st.to_info().busy_subagents, 0);
        st.fold_line(&receipt("r1", resume));
        assert_eq!(st.to_info().busy_subagents, 1, "续上后重新算在跑");
        st.fold_line(&notify("n2"));
        assert_eq!(st.to_info().busy_subagents, 0);
    }

    #[test]
    fn task_stop_receipt_settles_background_task() {
        // 真机回执原文(CC 把 JSON 串当工具回执正文)。
        let stop = r#"{"message":"Successfully stopped task: bvokc4arn (bunx vite --port 5199)","task_id":"bvokc4arn","task_type":"local_bash","command":"bunx vite --port 5199"}"#;
        let outcome = CLAUDE_SUBAGENTS.detect_result(stop).expect("停成功应产出结局");
        assert_eq!((outcome.running, outcome.completed, outcome.failed), (0, 1, 0));
        // task_id 是前端把这条回执归回原后台调用的外键。
        assert_eq!(outcome.task_id.as_deref(), Some("bvokc4arn"));
        // 引用这句话的源码/日志不认(行首锚定)。
        assert!(CLAUDE_SUBAGENTS
            .detect_result(r#"12  /// {"message":"Successfully stopped task: x","task_id":"x"}"#)
            .is_none());

        // 后台 Bash 不入集(见 analyzer_ignores_background_shell),停成功出集的路径用后台 Agent 验。
        let mut content = String::from(
            r#"{"type":"user","uuid":"l1","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"Async agent launched successfully.\nagentId: bvokc4arn (internal ID - do not mention to user.)"}]}}"#,
        );
        content.push('\n');
        let p = write_tmp("busy_bg_stopped", &content);
        assert_eq!(analyze_transcript(p.to_str().unwrap()).busy_subagents, 1);
        let line = serde_json::json!({
            "type": "user",
            "uuid": "s1",
            "message": {"content": [{"type": "tool_result", "tool_use_id": "t2", "content": stop}]},
        });
        content.push_str(&line.to_string());
        content.push('\n');
        std::fs::write(&p, &content).unwrap();
        assert_eq!(analyze_transcript(p.to_str().unwrap()).busy_subagents, 0);
        std::fs::remove_file(&p).ok();
    }

    /// 后台 Bash 的启动回执 → running 结局统计 + 任务 id(前端据此把这条 Bash 调用
    /// 显示成「后台运行中」,并让完成通知归回它)。
    #[test]
    fn background_shell_launch_receipt_is_running() {
        let outcome = CLAUDE_SUBAGENTS
            .detect_result("Command running in background with ID: bw3x4fnve. Output is being written to: /tmp/bw3x4fnve.output.")
            .expect("后台 Bash 启动回执应识别为在跑");
        assert_eq!(outcome.running, 1);
        assert_eq!(outcome.task_id.as_deref(), Some("bw3x4fnve"));
        // 引用(非行首)不认。
        assert!(CLAUDE_SUBAGENTS
            .detect_result("注释里写着 Command running in background with ID: ghost1.")
            .is_none());
    }

    /// forked skill 的回执识别。真机取证(CC 2.1.246,`/code-review` 后台审查):
    /// 主链只有 Skill 调用,fork 与否只写在回执里。
    #[test]
    fn forked_skill_receipt_maps_to_outcome() {
        let launched = forked_skill_outcome(
            "Skill \"code-review\" launched (forked execution, running in the background).\n\nRunning in the background as @code-review",
        )
        .expect("启动回执应认出");
        assert_eq!((launched.running, launched.completed), (1, 0));
        // forked skill 的回执不带任务 id:委派靠 tool_use_id 直连。
        assert_eq!(launched.task_id, None);

        let done = forked_skill_outcome("Skill \"code-review\" completed (forked execution).\n\nResult:\n…")
            .expect("完成回执应认出");
        assert_eq!((done.running, done.completed), (0, 1));

        let failed = forked_skill_outcome("Skill \"x\" failed (forked execution).")
            .expect("失败回执应认出");
        assert_eq!(failed.failed, 1);
    }

    /// 幽灵免疫:排查这套机制的会话(比如写这段代码的这次)里,Read/Grep 的工具结果会
    /// **引用**回执原文。contains 判据会把引用记成委派,而幽灵永远等不到结局——
    /// 会话从此恒挂「运行中」。与启动回执同一条行首锚定纪律。
    #[test]
    fn quoted_forked_receipt_is_not_a_delegation() {
        // 行首是行号/注释,回执文案在中段。
        assert!(forked_skill_outcome(
            "1278  /// 形如 Skill \"code-review\" launched (forked execution, running in the background)."
        )
        .is_none());
        // 普通 skill(未 fork)的回执不带 (forked execution),不认。
        assert!(forked_skill_outcome("Skill \"run\" completed.").is_none());
        // 没见过的动词不猜:宁可退回「无结局统计」,也不谎报成完成。
        assert!(forked_skill_outcome("Skill \"x\" queued (forked execution).").is_none());
    }

    /// Skill 调用的摘要 = 用户敲的那行命令。它同时是 forked skill 的外键(见 locate_forked),
    /// 形态必须与侧车 meta 的 description 严格一致。
    #[test]
    fn tool_detail_covers_builtin_file_and_shell_tools() {
        let write = serde_json::json!({"file_path": "src/a.ts", "content": "a
b
c"});
        assert_eq!(
            tool_detail("Write", Some(&write)),
            Some(ToolDetail::Write { path: "src/a.ts".into(), content: "a
b
c".into(), lines: 3, truncated: false })
        );
        let edit = serde_json::json!({"file_path": "x.rs", "old_string": "foo", "new_string": "bar", "replace_all": true});
        assert_eq!(
            tool_detail("Edit", Some(&edit)),
            Some(ToolDetail::Edit { path: "x.rs".into(), old: "foo".into(), new: "bar".into(), replace_all: true, truncated: false })
        );
        let bash = serde_json::json!({"command": "cargo test", "description": "跑测试"});
        assert_eq!(
            tool_detail("Bash", Some(&bash)),
            Some(ToolDetail::Command { command: "cargo test".into(), description: Some("跑测试".into()) })
        );
        let read = serde_json::json!({"file_path": "a.md", "offset": 10, "limit": 20});
        assert_eq!(
            tool_detail("Read", Some(&read)),
            Some(ToolDetail::Read { path: "a.md".into(), offset: Some(10), limit: Some(20) })
        );
        let grep = serde_json::json!({"pattern": "fn main", "path": "src", "glob": "*.rs"});
        assert_eq!(
            tool_detail("Grep", Some(&grep)),
            Some(ToolDetail::Search { pattern: "fn main".into(), path: Some("src".into()), glob: Some("*.rs".into()) })
        );
        // MCP / harness 内部工具不认，前端退回摘要。
        assert_eq!(tool_detail("TaskCreate", Some(&serde_json::json!({"subject": "x"}))), None);
        assert_eq!(tool_detail("Write", None), None);
    }

    /// 行数按完整正文数、正文本身截到上限并打标——前端只做预览，但「写了多少行」得是真的。
    #[test]
    fn tool_detail_write_keeps_full_line_count_when_content_is_clipped() {
        let body: String = (0..2_000).map(|i| format!("line {i}
")).collect();
        let write = serde_json::json!({"file_path": "big.txt", "content": body});
        let Some(ToolDetail::Write { lines, content, truncated, .. }) = tool_detail("Write", Some(&write)) else {
            panic!("应识别为 Write 详情");
        };
        assert_eq!(lines, 2_000);
        assert!(truncated);
        assert_eq!(content.chars().count(), DETAIL_TEXT_MAX_CHARS);
    }

    #[test]
    fn skill_summary_is_the_slash_command() {
        let input = serde_json::json!({"skill":"code-review","args":"1692 高强度"});
        assert_eq!(tool_summary("Skill", Some(&input)), "/code-review 1692 高强度");
        // 无 args / 空 args 只留命令本体。
        let bare = serde_json::json!({"skill":"run"});
        assert_eq!(tool_summary("Skill", Some(&bare)), "/run");
        let blank = serde_json::json!({"skill":"run","args":"   "});
        assert_eq!(tool_summary("Skill", Some(&blank)), "/run");
    }

    /// forked skill 的侧车定位:meta 没有 toolUseId,只能靠 description 配对;同一命令
    /// 跑多次则按**序号**配对(侧车先后以 meta 的写入时刻为准)。
    /// CC 2.1.317 实拍：meta 的 description 被截成 `/code-review https://github.com/Org/re…`，
    /// 按描述配对永远对不上。回执行上的 `toolUseResult.agentId` 是精确外键，优先用它。
    #[test]
    fn locate_forked_uses_agent_id_from_launch_receipt() {
        let root = std::env::temp_dir().join(format!("cc_forked_aid_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("sess").join("subagents");
        std::fs::create_dir_all(&dir).unwrap();
        let main = root.join("sess.jsonl");
        let call = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t_cr","name":"Skill","input":{"skill":"code-review","args":"https://github.com/Org/repo-with-a-long-name/pull/74"}}]}}"#;
        // 正文里引用了同样的 id 与 agentId 串（用户贴日志），结构不对，不能当回执。
        let quoted = r#"{"type":"user","message":{"content":"t_cr \"agentId\":\"bogus\""}}"#;
        let receipt = r#"{"type":"user","toolUseResult":{"status":"forked","background":true,"agentId":"a108ba9414fa60d87"},"message":{"content":[{"type":"tool_result","tool_use_id":"t_cr","content":"Skill \"code-review\" launched (forked execution, running in the background)."}]}}"#;
        std::fs::write(&main, format!("{call}\n{quoted}\n{receipt}\n")).unwrap();
        std::fs::write(
            dir.join("agent-a108ba9414fa60d87.meta.json"),
            r#"{"agentType":"general-purpose","description":"/code-review https://github.com/Org/repo-with-a…","name":"code-review","spawnDepth":1}"#,
        )
        .unwrap();
        std::fs::write(dir.join("agent-a108ba9414fa60d87.jsonl"), "").unwrap();
        let pick = ClaudeSubagents::locate_forked(&main, "t_cr")
            .map(|p| p.file_stem().unwrap().to_str().unwrap().to_string());
        assert_eq!(pick.as_deref(), Some("agent-a108ba9414fa60d87"));

        // agentId 里带路径字符：拒收，不拼文件名。
        let evil = receipt.replace("a108ba9414fa60d87", "..\\..\\x");
        std::fs::write(&main, format!("{call}\n{evil}\n")).unwrap();
        assert_eq!(ClaudeSubagents::forked_stream_by_agent_id(&main, &dir, "t_cr"), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn locate_forked_pairs_repeated_invocations_in_order() {
        let root = std::env::temp_dir().join(format!("cc_forked_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("sess").join("subagents");
        std::fs::create_dir_all(&dir).unwrap();
        // 主链:同一条命令跑两次,中间夹一次别的命令。
        let main = root.join("sess.jsonl");
        let mut content = String::new();
        for (id, args) in [("t_a", "1692 高强度"), ("t_b", "1719 高强度"), ("t_c", "1692 高强度")] {
            content.push_str(&format!(
                r#"{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"{id}","name":"Skill","input":{{"skill":"code-review","args":"{args}"}}}}]}}}}"#
            ));
            content.push('\n');
        }
        std::fs::write(&main, &content).unwrap();

        let write_meta = |stem: &str, desc: &str| {
            std::fs::write(
                dir.join(format!("{stem}.meta.json")),
                format!(
                    r#"{{"agentType":"general-purpose","description":"{desc}","name":"code-review","spawnDepth":1}}"#
                ),
            )
            .unwrap();
        };
        // spawn 标记(.forked-skill.json)才是出生时刻;sleep 拉开 mtime 免得排序不稳。
        let spawn = |stem: &str, desc: &str| {
            write_meta(stem, desc);
            std::fs::write(dir.join(format!("{stem}.jsonl")), "").unwrap();
            std::fs::write(
                dir.join(format!("{stem}.forked-skill.json")),
                r#"{"skillName":"code-review"}"#,
            )
            .unwrap();
        };
        spawn("agent-first", "/code-review 1692 高强度");
        std::thread::sleep(std::time::Duration::from_millis(20));
        spawn("agent-other", "/code-review 1719 高强度");
        std::thread::sleep(std::time::Duration::from_millis(20));
        spawn("agent-second", "/code-review 1692 高强度");
        // 关键:把先出生那个的 meta **重写**成最新(真机如此,实测差 487 秒)。若排序仍按
        // meta.json,下面 t_a/t_c 的断言会整个对调——这正是要防的「展开第一次看到第二次」。
        std::thread::sleep(std::time::Duration::from_millis(20));
        write_meta("agent-first", "/code-review 1692 高强度");
        // 噪声:fork 内部再派的孙子**带** toolUseId,是 locate_one 的地盘,不得被截胡。
        std::fs::write(
            dir.join("agent-child.meta.json"),
            r#"{"agentType":"general-purpose","description":"/code-review 1692 高强度","toolUseId":"toolu_inner","parentAgentId":"first","spawnDepth":2}"#,
        )
        .unwrap();
        std::fs::write(dir.join("agent-child.jsonl"), "").unwrap();

        let pick = |id: &str| {
            ClaudeSubagents::locate_forked(&main, id)
                .map(|p| p.file_stem().unwrap().to_str().unwrap().to_string())
        };
        // 第一次同款调用 → 第一个同款侧车;第二次 → 第二个(按 spawn 标记,不按 meta)。
        assert_eq!(pick("t_a").as_deref(), Some("agent-first"));
        assert_eq!(pick("t_c").as_deref(), Some("agent-second"));
        assert_eq!(pick("t_b").as_deref(), Some("agent-other"));
        // 主链上没有的 id 配不出东西。
        assert_eq!(pick("toolu_nope"), None);

        // 侧车少一个(内联完成不落盘/被清理)→ 同款的全部拒绝配对。给错记录比给不出更糟:
        // 若仍按序号取,t_a 会拿到 agent-second 那条流,用户对着不属于该次审查的记录做判断。
        for suffix in ["meta.json", "jsonl", "forked-skill.json"] {
            let _ = std::fs::remove_file(dir.join(format!("agent-first.{suffix}")));
        }
        assert_eq!(pick("t_a"), None, "数量对不上时不许配对");
        assert_eq!(pick("t_c"), None, "数量对不上时不许配对");
        // 另一条命令的配对不受牵连(序号与总数都按 desc 分别计)。
        assert_eq!(pick("t_b").as_deref(), Some("agent-other"));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// forked skill 的完成通知**不带** `tool-use-id`,只有 `task-id`(真机取证 2026-08-26)。
    /// 此前这条通知被整条丢弃,后台 skill 的委派于是永远停在「运行中」——实拍:一条 11:36
    /// 就结束的审查,在会话剩下的三个半小时里一直挂着。
    #[test]
    fn task_notification_without_tool_use_id_routes_by_task_id() {
        let forked = task_notification_result(
            "<task-notification>\n<task-id>acb7f0cbde2eb991a</task-id>\n<status>failed</status>\n<summary>Agent 失败</summary>\n</task-notification>",
            "u1",
            None,
        )
        .expect("只有 task-id 的通知也要转成回执");
        let TranscriptEvent::ToolResult {
            tool_call_id,
            subagent,
            is_error,
            ..
        } = forked
        else {
            panic!("应是 ToolResult");
        };
        // 挂载点退回 task-id,并把它填进 task_id 交给前端按属主归回原委派。
        assert_eq!(tool_call_id.as_deref(), Some("acb7f0cbde2eb991a"));
        let outcome = subagent.expect("带结局统计");
        assert_eq!(outcome.failed, 1);
        assert_eq!(outcome.task_id.as_deref(), Some("acb7f0cbde2eb991a"));
        assert!(is_error);

        // 自带 tool-use-id 的(常规 Agent 委派)直连委派;task-id 也带上,归属结果相同。
        let direct = task_notification_result(
            "<task-notification>\n<task-id>a1</task-id>\n<tool-use-id>toolu_x</tool-use-id>\n<status>completed</status>\n</task-notification>",
            "u2",
            None,
        )
        .expect("常规通知照常");
        let TranscriptEvent::ToolResult {
            tool_call_id,
            subagent,
            ..
        } = direct
        else {
            panic!("应是 ToolResult");
        };
        assert_eq!(tool_call_id.as_deref(), Some("toolu_x"));
        // 也带 task-id：SendMessage 续上后 tool-use-id 不再是委派本体，要靠它归回（subagent_resume_tests）。
        assert_eq!(subagent.unwrap().task_id.as_deref(), Some("a1"));

        // 两个 id 都没有 → 无从关联,按普通用户消息处理。
        assert!(task_notification_result(
            "<task-notification>\n<status>completed</status>\n</task-notification>",
            "u3",
            None,
        )
        .is_none());
    }

    /// 启动回执补 agentId:forked skill 的回执正文里没有任何 id,只有行上的
    /// `toolUseResult.agentId` 能把它与只带 task-id 的完成通知接起来。
    #[test]
    fn forked_launch_receipt_picks_up_agent_id_from_the_line() {
        let line = r#"{"type":"user","uuid":"u1","toolUseResult":{"status":"forked","background":true,"agentId":"acb7f0cbde2eb991a"},"message":{"content":[{"type":"tool_result","tool_use_id":"toolu_skill","content":[{"type":"text","text":"Skill \"code-review\" launched (forked execution, running in the background)."}]}]}}"#;
        let events = parse_events(line, false);
        let Some(TranscriptEvent::ToolResult { subagent, .. }) = events.into_iter().next() else {
            panic!("应解析出一条 ToolResult");
        };
        let outcome = subagent.expect("启动回执带结局统计");
        assert_eq!(outcome.running, 1);
        assert_eq!(outcome.task_id.as_deref(), Some("acb7f0cbde2eb991a"));
    }

    /// 改写前的顺读实现，作为倒扫的语义对照（逐字保留）。
    fn title_from_transcript_linear(path: &str) -> Option<String> {
        use std::io::BufRead;
        let file = std::fs::File::open(path).ok()?;
        let mut custom: Option<String> = None;
        let mut ai: Option<String> = None;
        for line in std::io::BufReader::new(file).lines() {
            let Ok(line) = line else { continue };
            if !line.contains("-title") {
                continue;
            }
            let v: serde_json::Value = match serde_json::from_str(&line) {
                Ok(v) => v,
                Err(_) => continue,
            };
            match v.get("type").and_then(|t| t.as_str()) {
                Some("custom-title") => {
                    if let Some(s) = v.get("customTitle").and_then(|x| x.as_str()) {
                        if !s.trim().is_empty() {
                            custom = Some(s.to_string());
                        }
                    }
                }
                Some("ai-title") => {
                    if let Some(s) = v.get("aiTitle").and_then(|x| x.as_str()) {
                        if !s.trim().is_empty() {
                            ai = Some(s.to_string());
                        }
                    }
                }
                _ => {}
            }
        }
        custom.or(ai)
    }

    /// 倒扫与顺读逐案一致：标题在头/尾/跨块边界、无标题、custom 与 ai 交替、空标题、
    /// 非法 UTF-8 与坏 JSON 行、引用了标题串的普通消息、CRLF、无结尾换行、超长单行。
    /// 每份内容都用一组极小块尺寸重扫，覆盖「行跨 1~N 个块」的所有切法。
    #[test]
    fn title_backward_scan_matches_linear_scan() {
        let ai = |t: &str| format!(r#"{{"type":"ai-title","aiTitle":"{t}"}}"#);
        let custom = |t: &str| format!(r#"{{"type":"custom-title","customTitle":"{t}"}}"#);
        let user = |t: &str| format!(r#"{{"type":"user","message":{{"content":"{t}"}}}}"#);
        let long = "y".repeat(3000);
        let cases: Vec<Vec<u8>> = vec![
            b"".to_vec(),
            format!("{}\n", user("hi")).into_bytes(),
            format!("{}\n{}\n{}\n", ai("头部"), user("a"), user("b")).into_bytes(),
            format!("{}\n{}\n{}\n", user("a"), user("b"), ai("尾部")).into_bytes(),
            // custom 比 ai 早：custom 仍然胜出。
            format!("{}\n{}\n{}\n{}\n", custom("早的自定义"), user("a"), ai("晚的 AI"), user("b")).into_bytes(),
            // 交替：取最后一条 custom。
            format!(
                "{}\n{}\n{}\n{}\n{}\n{}\n",
                ai("ai1"), custom("c1"), ai("ai2"), custom("c2"), ai("ai3"), user("x")
            )
            .into_bytes(),
            // 最后一条 custom 为空白：跳过它取更早的有效 custom。
            format!("{}\n{}\n{}\n", custom("c1"), ai("ai1"), custom("   ")).into_bytes(),
            format!("{}\n{}\n", ai(" "), ai("")).into_bytes(),
            // 普通消息里引用了标题串（type 不对）不算。
            format!("{}\n{}\n", ai("真"), user(r#"{\"type\":\"custom-title\",\"customTitle\":\"假\"}"#)).into_bytes(),
            // 无结尾换行、CRLF。
            format!("{}\r\n{}\r\n{}", user("a"), ai("crlf"), custom("末行无换行")).into_bytes(),
            // 超长单行夹在标题之间。
            format!("{}\n{}\n{}\n{}\n", ai("前"), user(&long), custom(&format!("长{long}")), user(&long)).into_bytes(),
            // 坏 JSON 与非法 UTF-8 行只跳过本行。
            [
                format!("{}\n", custom("有效")).into_bytes(),
                b"{\"type\":\"custom-title\",\"customTitle\":\"\xff\xfe\"}\n".to_vec(),
                b"{\"type\":\"custom-title\" broken -title\n".to_vec(),
                format!("{}\n", ai("ai")).into_bytes(),
            ]
            .concat(),
            // 文件只有一行且没有换行。
            custom("唯一").into_bytes(),
        ];
        let dir = std::env::temp_dir().join(format!("cc_title_backward_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (index, content) in cases.iter().enumerate() {
            let path = dir.join(format!("case{index}.jsonl"));
            std::fs::write(&path, content).unwrap();
            let p = path.to_str().unwrap();
            let expected = title_from_transcript_linear(p);
            assert_eq!(title_from_transcript(p), expected, "case {index}");
            for first in [1u64, 2, 3, 5, 7, 16, 31, 64, 100, 257] {
                for max in [first, first * 4, 4096] {
                    let mut file = std::fs::File::open(&path).unwrap();
                    let len = content.len() as u64;
                    assert_eq!(
                        title_scan_backward(&mut file, len, first, max),
                        expected,
                        "case {index} block {first}..{max}"
                    );
                }
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 真实数据核对（只读）：`MEOWO_TAIL_CHECK_DIR` 下全部 transcript 的倒扫标题与顺读一致。
    #[test]
    #[ignore]
    fn title_backward_scan_matches_on_real_transcripts() {
        let Ok(root) = std::env::var("MEOWO_TAIL_CHECK_DIR") else {
            return;
        };
        let (mut n, mut old_ms, mut new_ms) = (0, 0f64, 0f64);
        for dir in std::fs::read_dir(root).unwrap().flatten().filter(|e| e.path().is_dir()) {
            for file in std::fs::read_dir(dir.path()).unwrap().flatten() {
                let path = file.path();
                if path.extension().is_none_or(|x| x != "jsonl") {
                    continue;
                }
                let p = path.to_str().unwrap();
                let at = std::time::Instant::now();
                let expected = title_from_transcript_linear(p);
                old_ms += at.elapsed().as_secs_f64() * 1e3;
                let at = std::time::Instant::now();
                let got = title_from_transcript(p);
                new_ms += at.elapsed().as_secs_f64() * 1e3;
                // 正在写的会话两次读之间可能追加了新标题：不一致时以第二次顺读复核。
                if got != expected {
                    assert_eq!(got, title_from_transcript_linear(p), "{p}");
                }
                n += 1;
            }
        }
        println!("[real] titles {n} files: linear {old_ms:.0} ms vs backward {new_ms:.0} ms");
    }

    /// 负缓存：TTL 内的重复查找不再扫盘；文件后来出现，最多一个 TTL 后就能被发现；
    /// 找到之后条目即删，不会把「已存在」的会话再挡在外面。
    #[test]
    fn missing_cache_rediscovers_transcript_after_ttl() {
        let cache = std::sync::Mutex::new(MissingCache::default());
        let file = std::env::temp_dir().join(format!("cc_missing_ttl_{}.jsonl", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let scans = std::cell::Cell::new(0);
        let scan = || {
            scans.set(scans.get() + 1);
            file.exists().then(|| file.clone())
        };
        let t0 = std::time::Instant::now();
        assert_eq!(find_with_missing_cache(&cache, "sid", t0, scan), None);
        assert_eq!(scans.get(), 1);
        // transcript 在 TTL 内出现：仍按缓存判「无」，且不扫盘。
        std::fs::write(&file, "{}\n").unwrap();
        let mid = t0 + MISSING_TTL / 2;
        assert_eq!(find_with_missing_cache(&cache, "sid", mid, scan), None);
        assert_eq!(scans.get(), 1);
        // 过了一个 TTL：重新扫盘并发现它。
        let later = t0 + MISSING_TTL + std::time::Duration::from_millis(1);
        assert_eq!(find_with_missing_cache(&cache, "sid", later, scan).as_deref(), Some(file.as_path()));
        assert_eq!(scans.get(), 2);
        assert!(!cache.lock().unwrap().entries.contains_key("sid"));
        // 已找到的 id 不受缓存影响，每次都实测（文件被删也能当场反映）。
        assert!(find_with_missing_cache(&cache, "sid", later, scan).is_some());
        assert_eq!(scans.get(), 3);
        std::fs::remove_file(&file).ok();
    }

    #[test]
    fn missing_cache_is_bounded() {
        let mut cache = MissingCache::default();
        let t0 = std::time::Instant::now();
        for i in 0..MISSING_CAP + 100 {
            cache.record(&format!("sid-{i}"), false, t0);
        }
        assert!(cache.entries.len() <= MISSING_CAP);
        // 过期条目在满载时优先清走，新条目照常记入。
        cache.entries.clear();
        for i in 0..MISSING_CAP {
            cache.record(&format!("sid-{i}"), false, t0);
        }
        assert_eq!(cache.entries.len(), MISSING_CAP);
        let later = t0 + MISSING_TTL * 2;
        cache.record("fresh", false, later);
        assert!(cache.fresh_miss("fresh", later));
        assert_eq!(cache.entries.len(), 1);
    }

    /// 轮询定位：cwd 正确时走重建路径，不受全局扫描的负缓存影响——新会话第一条消息落盘后
    /// 下一次刷新就能拿到标题；cwd 缺失的会话在负缓存过期前判「无」。
    #[test]
    fn polled_resolve_bypasses_missing_cache_when_cwd_matches() {
        let sid = format!("polled-resolve-{}", std::process::id());
        let home = std::env::temp_dir().join(format!("cc_polled_home_{}", std::process::id()));
        let proj = home.join(".claude").join("projects").join("C--real-proj");
        std::fs::create_dir_all(&proj).unwrap();
        let _env = crate::env_guard();
        let old_home = std::env::var("USERPROFILE").ok();
        let old_db = std::env::var("MEOWO_DB").ok();
        std::env::set_var("USERPROFILE", &home);
        std::env::set_var("MEOWO_DB", home.join(".meowo").join("board.db"));
        assert_eq!(CLAUDE_TRANSCRIPT.resolve_transcript_path_polled(None, &sid), None);
        assert_eq!(CLAUDE_TRANSCRIPT.resolve_transcript_path_polled(Some(r"C:\real\proj"), &sid), None);
        let transcript = proj.join(format!("{sid}.jsonl"));
        std::fs::write(&transcript, "{}\n").unwrap();
        let by_cwd = CLAUDE_TRANSCRIPT.resolve_transcript_path_polled(Some(r"C:\real\proj"), &sid);
        let no_cwd = CLAUDE_TRANSCRIPT.resolve_transcript_path_polled(None, &sid);
        // 非轮询入口不吃负缓存：一次性动作拿到的是此刻的真相。
        let uncached = CLAUDE_TRANSCRIPT.resolve_transcript_path(None, None, &sid);
        match old_home {
            Some(v) => std::env::set_var("USERPROFILE", v),
            None => std::env::remove_var("USERPROFILE"),
        }
        match old_db {
            Some(v) => std::env::set_var("MEOWO_DB", v),
            None => std::env::remove_var("MEOWO_DB"),
        }
        let _ = std::fs::remove_dir_all(&home);
        assert_eq!(by_cwd.as_deref(), Some(transcript.as_path()));
        assert_eq!(no_cwd, None, "TTL 内 cwd 缺失的查找按负缓存判无");
        assert_eq!(uncached.as_deref(), Some(transcript.as_path()));
    }

    /// 非 claude agent 走默认实现：直接采信 DB cwd，不去翻 ~/.claude/projects。
    #[test]
    fn default_resolve_cwd_trusts_db_value() {
        use crate::transcript::default_resolve_cwd;
        assert_eq!(default_resolve_cwd(Some("/x/y")).as_deref(), Some("/x/y"));
        assert_eq!(default_resolve_cwd(Some("   ")), None);
        assert_eq!(default_resolve_cwd(None), None);
    }
}

/// 性能基准（`#[ignore]`，手动跑：`cargo test -p meowo-agent --release --lib perf_bench -- --ignored --nocapture --test-threads=1`）。
/// 数据全部在临时目录合成，不碰真实 `~/.claude`。
#[cfg(test)]
pub(crate) mod perf_bench {
    use super::*;
    use std::io::Write;
    use std::time::Instant;

    pub(crate) fn bench_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("meowo_perf_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 合成一份约 `target` 字节的 claude transcript：每轮 用户提示 → 助手正文 → 工具调用 →
    /// 带填充的工具结果 → 助手收尾，parentUuid 串成单链；每 50 轮一条 permission-mode，
    /// 每 100 轮一条 ai-title。`tail` 原样追加在文件末尾（例如末尾标题）。
    pub(crate) fn synth_claude_transcript(path: &Path, target: u64, tail: &str) {
        let file = std::fs::File::create(path).unwrap();
        let mut out = std::io::BufWriter::new(file);
        let pad = "x".repeat(8 * 1024);
        let mut written = 0u64;
        let mut prev = String::from("null");
        let mut turn = 0u64;
        while written < target {
            let ts = format!(
                "2026-11-10T{:02}:{:02}:{:02}.000Z",
                (turn / 3600) % 24,
                (turn / 60) % 60,
                turn % 60
            );
            let mut lines = Vec::new();
            if turn.is_multiple_of(50) {
                let mode = if turn.is_multiple_of(100) { "default" } else { "auto" };
                lines.push(format!(
                    r#"{{"type":"permission-mode","permissionMode":"{mode}","sessionId":"s"}}"#
                ));
            }
            if turn % 100 == 7 {
                lines.push(format!(
                    r#"{{"type":"ai-title","aiTitle":"第 {turn} 轮标题","sessionId":"s"}}"#
                ));
            }
            let parent = if prev == "null" { prev.clone() } else { format!("\"{prev}\"") };
            lines.push(format!(r#"{{"parentUuid":{parent},"isSidechain":false,"type":"user","message":{{"role":"user","content":"第 {turn} 轮提示"}},"uuid":"u{turn}","timestamp":"{ts}","permissionMode":"auto"}}"#));
            lines.push(format!(r#"{{"parentUuid":"u{turn}","isSidechain":false,"type":"assistant","message":{{"id":"m{turn}a","role":"assistant","content":[{{"type":"text","text":"好的，第 {turn} 轮"}}]}},"uuid":"a{turn}","timestamp":"{ts}"}}"#));
            lines.push(format!(r#"{{"parentUuid":"a{turn}","isSidechain":false,"type":"assistant","message":{{"id":"m{turn}b","role":"assistant","content":[{{"type":"tool_use","id":"toolu_{turn}","name":"Bash","input":{{"command":"ls {turn}"}}}}]}},"uuid":"t{turn}","timestamp":"{ts}"}}"#));
            lines.push(format!(r#"{{"parentUuid":"t{turn}","isSidechain":false,"type":"user","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"toolu_{turn}","content":"{pad}"}}]}},"uuid":"r{turn}","timestamp":"{ts}"}}"#));
            lines.push(format!(r#"{{"parentUuid":"r{turn}","isSidechain":false,"type":"assistant","message":{{"id":"m{turn}c","role":"assistant","content":[{{"type":"text","text":"第 {turn} 轮完成"}}]}},"uuid":"e{turn}","timestamp":"{ts}"}}"#));
            prev = format!("e{turn}");
            for line in lines {
                written += line.len() as u64 + 1;
                writeln!(out, "{line}").unwrap();
            }
            turn += 1;
        }
        out.write_all(tail.as_bytes()).unwrap();
        out.flush().unwrap();
    }

    fn time<T>(label: &str, runs: usize, mut f: impl FnMut() -> T) -> T {
        let mut out = f(); // 预热一次（页缓存）
        let mut best = std::time::Duration::MAX;
        for _ in 0..runs {
            let at = Instant::now();
            out = f();
            best = best.min(at.elapsed());
        }
        println!("[perf] {label}: best of {runs} = {:.2} ms", best.as_secs_f64() * 1e3);
        out
    }

    /// 第 1 项：93 个查不到 transcript 的 claude 会话，模拟两次看板刷新的定位总耗时。
    #[test]
    #[ignore]
    fn bench_missing_transcript_lookup() {
        let home = bench_dir("lookup_home");
        for i in 0..37 {
            let dir = home.join(".claude/projects").join(format!("C--proj-{i}"));
            std::fs::create_dir_all(&dir).unwrap();
            for j in 0..5 {
                std::fs::write(dir.join(format!("present-{i}-{j}.jsonl")), "{}\n").unwrap();
            }
        }
        for profile in ["work", "alt"] {
            for i in 0..10 {
                let dir = home.join(".meowo/profiles/claude").join(profile).join("projects");
                std::fs::create_dir_all(dir.join(format!("C--p-{i}"))).unwrap();
            }
        }
        let _env = crate::env_guard();
        let old_home = std::env::var("USERPROFILE").ok();
        let old_db = std::env::var("MEOWO_DB").ok();
        std::env::set_var("USERPROFILE", &home);
        std::env::set_var("MEOWO_DB", home.join(".meowo").join("board.db"));
        let rows: Vec<(String, String)> = (0..93)
            .map(|i| (format!(r"C:\gone\proj{i}"), format!("missing-{i:04}")))
            .collect();
        let refresh = |polled: bool| {
            rows.iter()
                .filter(|(cwd, sid)| {
                    if polled {
                        CLAUDE_TRANSCRIPT.resolve_transcript_path_polled(Some(cwd), sid)
                    } else {
                        CLAUDE_TRANSCRIPT.resolve_transcript_path(None, Some(cwd), sid)
                    }
                    .is_some()
                })
                .count()
        };
        for (label, polled) in [("uncached", false), ("polled", true)] {
            for round in 1..=3 {
                let at = Instant::now();
                assert_eq!(refresh(polled), 0);
                println!(
                    "[perf] lookup {label} refresh #{round} (93 rows): {:.2} ms",
                    at.elapsed().as_secs_f64() * 1e3
                );
            }
        }
        match old_home {
            Some(v) => std::env::set_var("USERPROFILE", v),
            None => std::env::remove_var("USERPROFILE"),
        }
        match old_db {
            Some(v) => std::env::set_var("MEOWO_DB", v),
            None => std::env::remove_var("MEOWO_DB"),
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    /// 第 2 项：100MB transcript，标题在尾部（ai-title / custom-title 各一份）。
    #[test]
    #[ignore]
    fn bench_title_tail() {
        let dir = bench_dir("title");
        let ai = dir.join("ai.jsonl");
        synth_claude_transcript(&ai, 100 << 20, "{\"type\":\"ai-title\",\"aiTitle\":\"尾部 AI 标题\"}\n");
        let custom = dir.join("custom.jsonl");
        synth_claude_transcript(
            &custom,
            100 << 20,
            "{\"type\":\"custom-title\",\"customTitle\":\"尾部自定义标题\"}\n",
        );
        let t = time("title ai-tail 100MB", 5, || title_from_transcript(ai.to_str().unwrap()));
        assert_eq!(t.as_deref(), Some("尾部 AI 标题"));
        let t = time("title custom-tail 100MB", 5, || {
            title_from_transcript(custom.to_str().unwrap())
        });
        assert_eq!(t.as_deref(), Some("尾部自定义标题"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 第 3 项：100MB transcript 首屏（offset=0、200 条）与一次「加载更早」。
    #[test]
    #[ignore]
    fn bench_first_page() {
        let dir = bench_dir("first_page");
        let path = dir.join("big.jsonl");
        synth_claude_transcript(&path, 100 << 20, "");
        let first = time("first page 100MB", 3, || {
            crate::read_chat_delta_paged(&CLAUDE_TRANSCRIPT, &path, 0, None, 200)
        });
        assert!(first.start > 0 && !first.items.is_empty());
        let window = time("load earlier 100MB", 3, || {
            crate::read_chat_window(&CLAUDE_TRANSCRIPT, &path, first.start, 200).unwrap()
        });
        assert!(window.has_more);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 第 4 项：8 个线程各自冷读一份 12MB transcript（共享同一把缓存锁）的墙钟时间。
    #[test]
    #[ignore]
    fn bench_shared_cold_analyze() {
        let dir = bench_dir("cold");
        let paths: Vec<String> = (0..8)
            .map(|i| {
                let p = dir.join(format!("t{i}.jsonl"));
                synth_claude_transcript(&p, 12 << 20, "");
                p.to_string_lossy().into_owned()
            })
            .collect();
        let single = std::sync::Mutex::new(crate::transcript::TranscriptCache::new());
        let at = Instant::now();
        crate::transcript::TranscriptCache::analyze_shared(&single, &CLAUDE_TRANSCRIPT, &paths[0]);
        println!("[perf] cold analyze_shared 1x12MB: {:.2} ms", at.elapsed().as_secs_f64() * 1e3);
        for round in 0..3 {
            let cache = std::sync::Mutex::new(crate::transcript::TranscriptCache::new());
            let at = Instant::now();
            std::thread::scope(|scope| {
                for p in &paths {
                    let cache = &cache;
                    scope.spawn(move || {
                        crate::transcript::TranscriptCache::analyze_shared(cache, &CLAUDE_TRANSCRIPT, p)
                    });
                }
            });
            println!(
                "[perf] cold analyze_shared 8x12MB round {round}: {:.2} ms",
                at.elapsed().as_secs_f64() * 1e3
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

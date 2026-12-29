//! ACP 会话 → 中间事件（翻译层）。字段读法、条目 id、回合规则取自 Orca 的
//! `acp-timeline-translator.ts`、`acp-session-update.ts`、`acp-tool-timeline.ts`、`acp-prompt-turns.ts`、
//! `acp-turn-messages.ts`（MIT）。
//!
//! 纯换算，不碰进程和库：宿主把 `session/update`、prompt 的返回或出错、停止交给 [`AcpJournal`]，
//! 这里翻成 [`TimelineEvent`] 交给公共组装器 [`Assembler`]（和 Codex 共用，见 `timeline.rs`），
//! 拿回要写的条目。各家差异只在方言（`acp_dialect.rs`）里。
//!
//! 和 Orca 默认做法不同的两处：
//! - 没有 messageId 的流式文本，思考和正文切换时也另起一行（Orca 只在它的编号模式里这样做）：
//!   否则「思考 → 正文 → 思考」会把后一段思考接到前一段后面，顺序错乱。
//! - 工具 content 里的 diff 合在工具卡上（ToolDetail::Edit/Write），不另起一条：各家的编辑工具一次
//!   改一个文件，拆开会让同一次编辑出两张卡。

use std::collections::HashMap;

use meowo_protocol::ipc::{ToolDetail, ToolKind};
use meowo_protocol::journal::{
    JournalBody, JournalItemState, JournalRole, JournalToolState, JournalTurnState, SubagentLocator,
};
use serde_json::Value;

use super::acp_dialect::{antigravity_subagent_title, error_data_words, Dialect};
use super::timeline::{Assembler, Out, TextItem, TimelineEvent};

/// 用户点停止后这么久之内，回合外来的内容不再另开一个 agent 回合（Orca `STOP_GRACE_MS`）。
const STOP_GRACE_MS: i64 = 5_000;
/// 工具输出在日志里最多留多少字（整段命令输出可能很长）。
const OUTPUT_MAX_CHARS: usize = 64 * 1024;
/// 编辑/写入详情每段文字最多留多少字（同终端会话各插件的 `DETAIL_TEXT_MAX_CHARS`）。
const DETAIL_TEXT_MAX_CHARS: usize = 16_000;
/// ACP 的 diff 给的是整个文件改前、改后的全文，只留改动处前后这么多行上下文。前端 `diffText` 先剥公共
/// 前后缀、每处改动只显示 2 行上下文（ToolActivity.tsx 的 DIFF_CONTEXT_LINES），多留一行余量，渲染结果不变。
const DIFF_KEEP_CONTEXT_LINES: usize = 3;

/// 一个工具调用的合并快照：ACP 的增量更新常缺字段，沿用上一次的（翻译层的事，组装器只收完整快照）。
#[derive(Debug, Clone)]
struct Tool {
    name: String,
    kind: ToolKind,
    detail: Option<ToolDetail>,
    title: String,
    input: Option<String>,
    output: Option<String>,
    exit: Option<i64>,
    state: JournalToolState,
    background: bool,
    subagent: Option<SubagentLocator>,
}

impl Tool {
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
            background: self.background,
            subagent: self.subagent.clone(),
        }
    }
}

const TOOL_PREFIX: &str = "acp:tool:";
/// Meowo 发图工具在对话页上的统一名字（前端 imageTools.ts）。
const MEOWO_SEND_IMAGE: &str = "mcp__meowo__send_image";

/// 旧日志（接 Antigravity 子任务之前写的）里的 `invoke_subagent`：写库时落成了 `toolKind: "other"`、
/// `title: "Run invoke_subagent"`、`subagent: null`。读出时原位补齐，历史会话打开也能显示和展开子任务。
pub(crate) fn fill_legacy_subagent(item_id: &str, body: &mut JournalBody) {
    let Some(raw_call_id) = item_id.strip_prefix(TOOL_PREFIX) else { return };
    let JournalBody::ToolCall { name, tool_kind, title, input, subagent, .. } = body else { return };
    if name != "invoke_subagent" {
        return;
    }
    if *tool_kind == ToolKind::Other {
        *tool_kind = ToolKind::Agent;
    }
    if subagent.is_none() {
        *subagent = Some(SubagentLocator {
            call_id: Some(raw_call_id.to_string()),
            threads: Vec::new(),
        });
    }
    if matches!(title.as_str(), "Run invoke_subagent" | "invoke_subagent" | "") {
        if let Some(parsed) = input.as_deref().and_then(|s| serde_json::from_str::<Value>(s).ok()) {
            if let Some(better) = antigravity_subagent_title(&parsed) {
                *title = better;
            }
        }
    }
}

pub(crate) struct AcpJournal {
    dialect: &'static Dialect,
    asm: Assembler,
    /// 这一回合已经写过失败行（方言认出的回复失败提示）：即使 agent 报 end_turn 也按失败收尾。
    turn_failed: bool,
    /// 还没收尾的工具：toolCallId → 合并快照。
    tools: HashMap<String, Tool>,
    /// 连续重试共用一行：(行 id, 原因列表)。
    retry: Option<(String, Vec<String>)>,
    retry_seq: u32,
    /// 用户最近一次点停止的时间。
    stopped_at: Option<i64>,
    /// 用户点了停止的回合：之后才报失败的工具是被停下的，记「已中断」（Kimi 取消后把在跑的命令报成
    /// failed，2026-12-02 真机）。
    cancelled_turn: Option<String>,
    /// 同一回合内插话、未发送提示的递增序号（防同毫秒 id 碰撞）。
    steer_seq: u32,
}

fn s<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

fn cap(text: String) -> String {
    if text.chars().count() <= OUTPUT_MAX_CHARS {
        return text;
    }
    text.chars().take(OUTPUT_MAX_CHARS).collect()
}

fn kind_of(acp_kind: Option<&str>) -> ToolKind {
    match acp_kind {
        Some("read") => ToolKind::Read,
        Some("edit" | "delete" | "move") => ToolKind::Edit,
        Some("search") => ToolKind::Search,
        Some("execute") => ToolKind::Run,
        Some("fetch") => ToolKind::Web,
        Some("agent") => ToolKind::Agent,
        _ => ToolKind::Other,
    }
}

/// content 里所有文本块用换行拼起来（Orca `outputText` 第 1 档）。
fn content_text(content: &Value) -> Option<String> {
    let parts: Vec<&str> = content
        .as_array()?
        .iter()
        .filter(|b| b["type"] == "content" && b["content"]["type"] == "text")
        .filter_map(|b| b["content"]["text"].as_str())
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n"))
}

/// 工具输出：content 文本 → rawOutput 字符串 → stdout/stderr → JSON 原文。
fn output_text(u: &Value) -> Option<String> {
    if let Some(text) = content_text(&u["content"]) {
        return Some(text);
    }
    let raw = &u["rawOutput"];
    match raw {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        // Antigravity 写文件的 rawOutput 是空对象，显示成「{}」没有意义。
        Value::Object(o) if o.is_empty() => None,
        Value::Object(o) if o.contains_key("stdout") || o.contains_key("stderr") => {
            let parts: Vec<&str> = ["stdout", "stderr"].iter().filter_map(|k| o.get(*k).and_then(Value::as_str)).filter(|t| !t.is_empty()).collect();
            Some(parts.join("\n"))
        }
        other => Some(other.to_string()),
    }
}

fn input_text(raw: &Value) -> Option<String> {
    match raw {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        Value::Object(o) if o.is_empty() => None,
        other => Some(other.to_string()),
    }
}

/// Windows 路径写成 `/C:/x` 的（Antigravity 2026-12-02 实拍）去掉开头的斜杠。
fn local_path(path: &str) -> String {
    let b = path.as_bytes();
    if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
        return path[1..].to_string();
    }
    path.to_string()
}

/// 超长就截断，返回是否截过（同终端会话各插件的 `clip_detail`）。
fn clip_detail(text: &str) -> (String, bool) {
    if text.chars().count() > DETAIL_TEXT_MAX_CHARS {
        (text.chars().take(DETAIL_TEXT_MAX_CHARS).collect(), true)
    } else {
        (text.to_string(), false)
    }
}

/// 改前、改后全文 → 只留改动那一段（含前后几行上下文）。按 `\n` 拆行、比较整行，同前端 `diffText`
/// 的拆法：剥掉的公共前后缀前端本来也不显示，增删行数、预览都不变。
/// 不剥的话改一次大文件存两份全文：2026-12-06 实测改 styles.css 一次 1.6MB，一个对话会话 40 次编辑
/// 10MB，手机打开会话要整份下载、解析（用户：「远程的时候手机页面特别卡」）。
fn trim_to_change(old: &str, new: &str) -> (String, String) {
    let old_lines: Vec<&str> = old.split('\n').collect();
    let new_lines: Vec<&str> = new.split('\n').collect();
    let mut prefix = 0;
    while prefix < old_lines.len() && prefix < new_lines.len() && old_lines[prefix] == new_lines[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old_lines.len() - prefix
        && suffix < new_lines.len() - prefix
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let start = prefix.saturating_sub(DIFF_KEEP_CONTEXT_LINES);
    let cut = |lines: &[&str]| {
        let end = lines.len() - suffix.saturating_sub(DIFF_KEEP_CONTEXT_LINES);
        lines[start..end].join("\n")
    };
    (cut(&old_lines), cut(&new_lines))
}

/// 读历史时再瘦一遍：修好之前写进日志库的编辑详情还是整份全文（见 [`trim_to_change`]），
/// 不改库，读出来时剥成同样的改动段。没超上限的原样返回（终端会话导入的详情早已截过）。
pub(crate) fn slim_detail(detail: ToolDetail) -> ToolDetail {
    match detail {
        ToolDetail::Edit { path, old, new, replace_all, truncated }
            if old.len() > DETAIL_TEXT_MAX_CHARS || new.len() > DETAIL_TEXT_MAX_CHARS =>
        {
            let (old, new) = trim_to_change(&old, &new);
            let (old, old_cut) = clip_detail(&old);
            let (new, new_cut) = clip_detail(&new);
            ToolDetail::Edit { path, old, new, replace_all, truncated: truncated || old_cut || new_cut }
        }
        ToolDetail::Write { path, content, lines, truncated } if content.len() > DETAIL_TEXT_MAX_CHARS => {
            let (content, cut) = clip_detail(&content);
            ToolDetail::Write { path, content, lines, truncated: truncated || cut }
        }
        other => other,
    }
}

/// content 里第一份 diff → 编辑卡详情（oldText 为空是新建文件）。
fn diff_detail(content: &Value) -> Option<(ToolKind, ToolDetail)> {
    let diff = content.as_array()?.iter().find(|b| b["type"] == "diff")?;
    let path = local_path(s(diff, "path")?);
    let new = s(diff, "newText").unwrap_or("");
    match s(diff, "oldText").filter(|t| !t.is_empty()) {
        Some(old) => {
            let (old, new) = trim_to_change(old, new);
            let (old, old_cut) = clip_detail(&old);
            let (new, new_cut) = clip_detail(&new);
            Some((ToolKind::Edit, ToolDetail::Edit { path, old, new, replace_all: false, truncated: old_cut || new_cut }))
        }
        None => {
            let lines = u32::try_from(new.lines().count()).unwrap_or(u32::MAX);
            let (content, truncated) = clip_detail(new);
            Some((ToolKind::Write, ToolDetail::Write { path, content, lines, truncated }))
        }
    }
}

/// 没有 diff 的编辑工具：从工具参数里取路径和内容。Kimi 新建文件时 ACP 只发参数不发 diff
/// （它的 `displayBlockToAcpContent` 只在有改前内容时出 diff，2026-12-02 读 kimi.exe 确认）。
fn input_edit_detail(input: &Value) -> Option<(ToolKind, ToolDetail)> {
    let o = input.as_object()?;
    let text = |keys: &[&str]| keys.iter().find_map(|k| o.get(*k).and_then(Value::as_str)).map(str::to_string);
    let path = local_path(&text(&["path", "file_path", "filePath"])?);
    if let (Some(old), Some(new)) = (text(&["old_string", "oldString", "old"]), text(&["new_string", "newString", "new"])) {
        let replace_all = o.get("replace_all").or_else(|| o.get("replaceAll")).and_then(Value::as_bool).unwrap_or(false);
        let (old, old_cut) = clip_detail(&old);
        let (new, new_cut) = clip_detail(&new);
        return Some((ToolKind::Edit, ToolDetail::Edit { path, old, new, replace_all, truncated: old_cut || new_cut }));
    }
    let content = text(&["content"])?;
    let lines = u32::try_from(content.lines().count()).unwrap_or(u32::MAX);
    let (content, truncated) = clip_detail(&content);
    Some((ToolKind::Write, ToolDetail::Write { path, content, lines, truncated }))
}

impl AcpJournal {
    pub(crate) fn new(dialect: &'static Dialect) -> Self {
        Self {
            dialect,
            asm: Assembler::new("acp"),
            turn_failed: false,
            tools: HashMap::new(),
            retry: None,
            retry_seq: 0,
            stopped_at: None,
            cancelled_turn: None,
            steer_seq: 0,
        }
    }

    fn turn(&self) -> Option<String> {
        self.asm.turn().map(str::to_string)
    }

    fn open_turn(&mut self, turn: String, at: i64) -> Vec<Out> {
        self.turn_failed = false;
        self.retry = None;
        self.asm.apply(TimelineEvent::TurnOpen { turn, at })
    }

    fn item(&mut self, id: String, body: JournalBody, close: bool) -> Vec<Out> {
        self.asm.apply(TimelineEvent::Item { id, body: Box::new(body), close })
    }

    /// 发出一条消息：写用户消息和回合开始，返回回合 id（prompt 返回时凭它收尾）。宿主按回合排队投递，
    /// 这里还有回合开着只会是 agent 自己开的回合，按中断收尾（Orca 的 superseded）。
    pub(crate) fn begin_prompt(&mut self, text: &str, at: i64) -> (String, Vec<Out>) {
        let mut out = Vec::new();
        if self.asm.turn().is_some() {
            out.extend(self.settle(JournalTurnState::Interrupted, false, at));
        }
        let turn = format!("prompt:{at}");
        out.extend(self.open_turn(turn.clone(), at));
        let body = JournalBody::Message { role: JournalRole::User, text: text.to_string(), state: Some(JournalItemState::Completed) };
        let mut user = self.item(format!("acp:user:{turn}"), body, false);
        // 用户消息和回合起点一起立即写（界面马上看到自己发的话）。
        user.iter_mut().for_each(|o| o.now = true);
        out.extend(user);
        (turn, out)
    }

    /// 回合进行中插话（`Dialect::concurrent_steer`，如 `agy acp`）：不关当前 `prompt:` 回合、
    /// 也不把还在跑的工具收成中断（2026-12-29 实测 agy 1.6.4：并发 prompt 发出后旧工具继续跑并把
    /// 结果交给新 prompt）。只把前面正在流式的文字先收尾，让新用户消息接在上面。
    pub(crate) fn begin_prompt_steered(&mut self, text: &str, at: i64) -> (String, Vec<Out>) {
        if !self.asm.turn().is_some_and(|t| t.starts_with("prompt:")) {
            return self.begin_prompt(text, at);
        }
        let mut out = self.asm.flush_texts();
        self.end_retry();
        self.steer_seq += 1;
        let turn = self.asm.turn().unwrap_or_default().to_string();
        let body = JournalBody::Message { role: JournalRole::User, text: text.to_string(), state: Some(JournalItemState::Completed) };
        let mut user = self.item(format!("acp:user:prompt:{at}:{}", self.steer_seq), body, false);
        user.iter_mut().for_each(|o| o.now = true);
        out.extend(user);
        (turn, out)
    }

    /// 并发插话被拒绝（如等审批/提问期间撞上 -32603）：不收尾仍在跑的回合，只记一条未发送提示。
    pub(crate) fn note_unsent(&mut self, text: &str) -> Vec<Out> {
        self.steer_seq += 1;
        let id = format!("unsent:{}:{}", self.turn().unwrap_or_default(), self.steer_seq);
        self.item(
            id,
            JournalBody::Status {
                text: text.to_string(),
                label: Some("未发送".into()),
                presentation: "error".into(),
            },
            false,
        )
    }

    /// prompt 的结果只收它自己的回合：那个回合已经被别的收尾过（停止、进程退出、被顶掉）就不动。
    fn owns(&self, turn: &str) -> bool {
        self.asm.turn() == Some(turn)
    }

    /// 用户点了停止（`session/cancel`）：prompt 回合由 prompt 带 cancelled 返回时收尾，这里只记时间。
    /// agent 自己开的回合没有 prompt 返回可等，这里就按中断收尾：等 transcript 记下回合结束再收
    /// （`on_agent_idle`）要晚一个 liveness 周期，这期间界面还在转。Kimi 可能还没真正退出那一轮，紧跟着
    /// 发的下一句被拒时由 `session::send_prompt` 重发。
    pub(crate) fn on_cancel(&mut self, at: i64) -> Vec<Out> {
        self.stopped_at = Some(at);
        if self.asm.turn().is_some_and(|t| t.starts_with("agent:")) {
            return self.settle(JournalTurnState::Interrupted, false, at);
        }
        self.cancelled_turn = self.turn();
        Vec::new()
    }

    /// 回合外来了实质内容（reactive 的家后台工具跑完、agent 自己接着说）：另开一个 agent 回合装。
    /// 刚点过停止的不开（多半是取消前就在路上的残余）。
    fn ensure_turn(&mut self, at: i64, out: &mut Vec<Out>) -> bool {
        if self.asm.turn().is_some() {
            return true;
        }
        if self.stopped_at.is_some_and(|t| at - t < STOP_GRACE_MS) {
            return false;
        }
        out.extend(self.open_turn(format!("agent:{at}"), at));
        true
    }

    /// 一条 `session/update` 的 params → 要写的条目。
    pub(crate) fn on_update(&mut self, params: &Value, at: i64) -> Vec<Out> {
        // 重开时 agent 回放的历史：之前在 Meowo 里发生的早已写过（导入的旧会话也已导入），不再写一份。
        if params["_meta"]["isReplay"] == true {
            return Vec::new();
        }
        let update = &params["update"];
        let mut out = Vec::new();
        match s(update, "sessionUpdate").unwrap_or("") {
            kind @ ("agent_message_chunk" | "agent_thought_chunk") => {
                let role = if kind == "agent_thought_chunk" { JournalRole::Reasoning } else { JournalRole::Assistant };
                let Some(text) = update["content"]["text"].as_str().filter(|_| update["content"]["type"] == "text") else {
                    return out;
                };
                self.on_text(role, s(update, "messageId"), text, at, &mut out);
            }
            "tool_call" | "tool_call_update" => {
                let mut u = update.clone();
                (self.dialect.normalize_tool)(&mut u);
                self.on_tool(&u, update["sessionUpdate"] == "tool_call", at, &mut out);
            }
            "plan" => {
                self.end_retry();
                if !self.ensure_turn(at, &mut out) {
                    return out;
                }
                let steps: Vec<String> = update["entries"]
                    .as_array()
                    .map(|entries| {
                        entries
                            .iter()
                            .filter_map(|e| Some(format!("[{}] {}", s(e, "status").unwrap_or("pending"), s(e, "content")?)))
                            .collect()
                    })
                    .unwrap_or_default();
                let body = JournalBody::ToolCall {
                    name: "update_plan".into(),
                    tool_kind: ToolKind::Todo,
                    detail: None,
                    title: String::new(),
                    input: None,
                    output: Some(steps.join("\n")),
                    state: JournalToolState::Completed,
                    exit_code: None,
                    background: false,
                    subagent: None,
                };
                let id = format!("plan:{}", self.turn().unwrap_or_default());
                out.extend(self.item(id, body, false));
            }
            "session_info_update" => match (self.dialect.info_retry)(update) {
                Some(Some(cause)) => self.push_retry(cause, &mut out),
                Some(None) => self.end_retry(),
                None => {}
            },
            // 用户消息在发出时已写；命令、模式、配置、标题、用量走各自的通道，不进日志。
            _ => {}
        }
        out
    }

    fn on_text(&mut self, role: JournalRole, message_id: Option<&str>, text: &str, at: i64, out: &mut Vec<Out>) {
        if role == JournalRole::Assistant {
            if let Some(cause) = (self.dialect.reply_retry)(text) {
                self.push_retry(cause, out);
                return;
            }
            if let Some(detail) = (self.dialect.reply_failure)(text) {
                if self.ensure_turn(at, out) {
                    self.turn_failed = true;
                    self.push_error(detail, out);
                }
                return;
            }
        }
        if text.is_empty() {
            return;
        }
        let item = match message_id {
            Some(mid) => {
                let channel = if role == JournalRole::Reasoning { "reasoning" } else { "assistant" };
                TextItem::Named(format!("acp:msg:{mid}:{channel}"))
            }
            None => TextItem::Anon,
        };
        // 回合已经收尾后迟到的同名残余，组装器会丢；这里先别为它另开回合。
        if let TextItem::Named(id) = &item {
            if self.asm.is_settled(id) {
                return;
            }
        }
        if !self.ensure_turn(at, out) {
            return;
        }
        self.end_retry();
        out.extend(self.asm.apply(TimelineEvent::TextDelta { item, role, text: text.to_string() }));
    }

    fn on_tool(&mut self, u: &Value, first: bool, at: i64, out: &mut Vec<Out>) {
        let Some(call_id) = s(u, "toolCallId").map(str::to_string) else { return };
        let id = format!("{TOOL_PREFIX}{call_id}");
        if self.asm.is_settled(&id) {
            return;
        }
        self.end_retry();
        // 回合已结束后才来的、没见过开头的工具更新：不为它另开回合：没有开头的回合画出来只有半截（取自 Orca acp/turns，MIT）。
        if !self.tools.contains_key(&call_id) && self.asm.turn().is_none() && !first {
            return;
        }
        if !self.ensure_turn(at, out) {
            return;
        }
        let prev = self.tools.get(&call_id).cloned();
        let cancelled = self.cancelled_turn.is_some() && self.cancelled_turn.as_deref() == self.asm.turn();
        let state = match s(u, "status") {
            Some("completed") => JournalToolState::Completed,
            Some("failed") if cancelled => JournalToolState::Interrupted,
            Some("failed") => JournalToolState::Failed,
            Some("pending" | "in_progress") => JournalToolState::Running,
            _ => prev.as_ref().map_or(JournalToolState::Running, |p| p.state),
        };
        // 已认出的 MCP 工具名不让后续更新改掉：后续更新常只带状态，方言按 kind 猜的名字会把它改回「execute」。
        let known_mcp = prev.as_ref().map(|p| p.name.clone()).filter(|n| n.starts_with("mcp__"));
        let had_mcp = known_mcp.is_some();
        let name = known_mcp
            .or_else(|| (self.dialect.tool_name)(u))
            .or_else(|| s(u, "name").map(str::to_string))
            // qwen-code 0.29 把真名放在 `_meta.toolName`（MCP 工具是 `mcp__<服务器>__<工具>`），title 是给人看的描述。
            .or_else(|| s(&u["_meta"], "toolName").map(str::to_string))
            .or_else(|| prev.as_ref().map(|p| p.name.clone()))
            .or_else(|| s(u, "title").map(str::to_string))
            .or_else(|| s(u, "kind").map(str::to_string))
            .unwrap_or_else(|| "tool".into());
        // 后续只带状态的更新常仍带 agy 的泛化标题「MCP Tool xxx」，不让它盖掉已提好的参数摘要或发图说明。
        let incoming_title = s(u, "title").filter(|t| !(had_mcp && t.starts_with("MCP Tool ")));
        let mut title = incoming_title
            .map(str::to_string)
            .or_else(|| prev.as_ref().map(|p| p.title.clone()))
            .unwrap_or_else(|| name.clone());
        let mut kind = s(u, "kind").map(|k| kind_of(Some(k))).or_else(|| prev.as_ref().map(|p| p.kind)).unwrap_or(ToolKind::Other);
        if kind == ToolKind::Run && name.starts_with("mcp__") {
            kind = ToolKind::Other;
        }
        let input = input_text(&u["rawInput"]).or_else(|| prev.as_ref().and_then(|p| p.input.clone()));
        let mut detail = prev.as_ref().and_then(|p| p.detail.clone());
        if name == MEOWO_SEND_IMAGE {
            // 发图：对话页按 Image 类画图片消息（与 codex_journal 同一个口径）。
            kind = ToolKind::Image;
            if u["rawInput"].is_object() {
                let (_, summary, d) = meowo_agent::images::send_image_call(&u["rawInput"]);
                if !summary.is_empty() {
                    title = summary;
                }
                detail = d.or(detail);
            }
        } else if let Some((k, d)) = diff_detail(&u["content"]) {
            kind = k;
            detail = Some(d);
        } else if let Some((k, d)) = (kind == ToolKind::Edit && detail.is_none()).then(|| input_edit_detail(&u["rawInput"])).flatten() {
            kind = k;
            detail = Some(d);
        } else if !name.starts_with("mcp__") {
            if let Some(command) = u["rawInput"]["command"].as_str().filter(|c| !c.is_empty()) {
                kind = ToolKind::Run;
                let description = s(&u["rawInput"], "description").map(str::to_string);
                detail = Some(ToolDetail::Command { command: command.to_string(), description });
            }
        }
        let output = output_text(u).map(cap).or_else(|| prev.as_ref().and_then(|p| p.output.clone()));
        let exit = u["rawOutput"]["exitCode"].as_i64().or_else(|| prev.as_ref().and_then(|p| p.exit));
        let subagent = prev.as_ref().and_then(|p| p.subagent.clone()).or_else(|| {
            (kind == ToolKind::Agent).then(|| SubagentLocator {
                call_id: Some(call_id.clone()),
                threads: Vec::new(),
            })
        });
        // Antigravity 的 invoke_subagent 是在后台启动子代理后立刻报 completed（2026-12-13 实测 ~150ms）：
        // 标成后台运行并从当前回合摘离（回合结束时不把它收成失败/中断），真正结局由 transcript/侧车补齐。
        let async_launched = self.dialect.async_subagent
            && kind == ToolKind::Agent
            && state == JournalToolState::Completed
            && !cancelled;
        if async_launched {
            let tool = Tool {
                name,
                kind,
                detail,
                title,
                input,
                output,
                exit,
                state: JournalToolState::Running,
                background: true,
                subagent,
            };
            self.asm.detach(&id);
            self.tools.remove(&call_id);
            out.push(Out { id, turn_id: self.turn(), body: tool.body(), now: false });
            return;
        }
        let tool = Tool { name, kind, detail, title, input, output, exit, state, background: false, subagent };
        let done = state != JournalToolState::Running;
        out.extend(self.item(id, tool.body(), done));
        if done {
            self.tools.remove(&call_id);
        } else {
            self.tools.insert(call_id, tool);
        }
    }

    fn push_retry(&mut self, cause: String, out: &mut Vec<Out>) {
        let (id, causes) = match self.retry.take() {
            Some((id, mut causes)) => {
                causes.push(cause);
                (id, causes)
            }
            None => {
                self.retry_seq += 1;
                (format!("retry:{}:{}", self.turn().unwrap_or_default(), self.retry_seq), vec![cause])
            }
        };
        let text = causes.last().cloned().unwrap_or_default();
        // 只存次数，界面按语言写成「第 N 次」：日志里不写死中文。
        let label = (causes.len() > 1).then(|| causes.len().to_string());
        out.extend(self.item(id.clone(), JournalBody::Status { text, label, presentation: "retry".into() }, false));
        self.retry = Some((id, causes));
    }

    fn end_retry(&mut self) {
        self.retry = None;
    }

    fn push_error(&mut self, detail: String, out: &mut Vec<Out>) {
        let id = format!("error:{}", self.turn().unwrap_or_default());
        let body = JournalBody::Status { text: detail, label: Some("回合出错".into()), presentation: "error".into() };
        out.extend(self.item(id, body, false));
    }

    /// 回合收尾：交给组装器（文字写成已完成，还在跑的工具按结局收，被打断的补中断行，最后写回合行）。
    /// `end_turn` 为 true 是 agent 正常结束（reactive 的家这时工具可能还在后台跑，记完成）。
    fn settle(&mut self, state: JournalTurnState, end_turn: bool, at: i64) -> Vec<Out> {
        let reactive = self.dialect.reactive && end_turn;
        let open_tools = match state {
            JournalTurnState::Interrupted => JournalToolState::Interrupted,
            _ if reactive => JournalToolState::Completed,
            // 回合结束了还没拿到结果的工具当失败，不让它永远转圈（取自 Orca acp/turns，MIT）。
            _ => JournalToolState::Failed,
        };
        // reactive 的家后台还在跑的工具，之后的更新由组装器丢掉（第二期不做后台任务，见 design-p2）。
        self.tools.clear();
        self.retry = None;
        self.turn_failed = false;
        self.cancelled_turn = None;
        self.asm.apply(TimelineEvent::TurnEnd { turn: None, at, state, open_tools, divider: true })
    }

    /// `session/prompt` 返回：按 stopReason 收尾（Orca `acp-prompt-turns.ts` 的映射）。
    pub(crate) fn on_prompt_result(&mut self, turn: &str, stop_reason: Option<&str>, at: i64) -> Vec<Out> {
        let mut out = Vec::new();
        if !self.owns(turn) {
            return out;
        }
        let state = match stop_reason {
            Some("cancelled") => JournalTurnState::Interrupted,
            Some("refusal" | "max_tokens" | "max_turn_requests" | "error" | "rate_limit") => JournalTurnState::Failed,
            _ if self.turn_failed => JournalTurnState::Failed,
            _ => JournalTurnState::Completed,
        };
        if state == JournalTurnState::Failed && !self.turn_failed {
            let detail = match stop_reason {
                Some("refusal") => "Agent 拒绝了这个请求",
                Some("max_tokens") => "回复超出了长度上限",
                Some("max_turn_requests") => "这一轮的请求次数到了上限",
                Some("rate_limit") => "用量到了上限",
                _ => "回合出错",
            };
            self.push_error(detail.into(), &mut out);
        }
        out.extend(self.settle(state, stop_reason == Some("end_turn"), at));
        out
    }

    /// `session/prompt` 出错（RPC 错误）：写失败行，回合按失败收尾。
    pub(crate) fn on_prompt_error(&mut self, turn: &str, label: &str, message: &str, data: Option<&Value>, at: i64) -> Vec<Out> {
        let mut out = Vec::new();
        if !self.owns(turn) {
            return out;
        }
        let detail = (self.dialect.prompt_error_detail)(message, data)
            .or_else(|| error_data_words(data))
            .unwrap_or_else(|| message.to_string());
        let id = format!("error:{}", self.turn().unwrap_or_default());
        out.extend(self.item(id, JournalBody::Status { text: detail, label: Some(label.into()), presentation: "error".into() }, false));
        self.turn_failed = true;
        out.extend(self.settle(JournalTurnState::Failed, false, at));
        out
    }

    /// 进程停了（用户结束、退出）：还开着的条目和回合按中断收尾。
    pub(crate) fn on_stopped(&mut self, at: i64) -> Vec<Out> {
        if self.asm.is_idle() {
            return Vec::new();
        }
        self.settle(JournalTurnState::Interrupted, false, at)
    }

    /// agent 自己开的回合还开着、且这家回合中不收新 prompt（见 `Dialect::self_turns`）。
    pub(crate) fn in_self_turn(&self) -> bool {
        self.dialect.self_turns && self.asm.turn().is_some_and(|t| t.starts_with("agent:"))
    }

    /// prompt 回合 `turn` 还在等 `session/prompt` 被接下：没被别处收尾、用户也没点停止。这家回合中被拒
    /// （`session::send_prompt`）时据此决定要不要接着重发。
    pub(crate) fn awaiting(&self, turn: &str) -> bool {
        self.owns(turn) && self.cancelled_turn.as_deref() != Some(turn)
    }

    /// agent 侧记录说主回合已在 `ended_at` 结束，按 `state` 收掉 agent 自己开的回合；以失败结束时
    /// `error` 是记录里的原因，写一行失败。
    /// 这种回合没有 `session/prompt` 返回可等，ACP 流里也没有结束信号；不收的话对话页一直「工作中」，
    /// 排队的消息也发不出去（实拍 2026-12-07，会话 3600 / Kimi 2.9.0：后台任务完成通知触发的自发回合，
    /// wire 已写 `turn.ended`，界面仍转了约 6 分钟，直到用户插话才被顶掉）。
    /// 回合开始晚于 `ended_at` 的是之后新开的回合，读到的是上一回合的结束，不动；prompt 回合归 prompt 返回管。
    pub(crate) fn on_agent_idle(&mut self, ended_at: i64, state: JournalTurnState, error: Option<&str>) -> Vec<Out> {
        let agent_turn = self.asm.turn().is_some_and(|t| t.starts_with("agent:"));
        if !agent_turn || self.asm.turn_started().is_none_or(|start| start > ended_at) {
            return Vec::new();
        }
        let mut out = Vec::new();
        let state = if self.turn_failed { JournalTurnState::Failed } else { state };
        if state == JournalTurnState::Failed && !self.turn_failed {
            self.push_error(error.unwrap_or("回合出错").to_string(), &mut out);
        }
        out.extend(self.settle(state, state == JournalTurnState::Completed, ended_at));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::super::acp_dialect;
    use super::*;
    use meowo_agent::acp::AcpDialect;
    use serde_json::json;

    fn journal(d: AcpDialect) -> AcpJournal {
        AcpJournal::new(acp_dialect::of(d))
    }

    fn cur(j: &AcpJournal) -> String {
        j.turn().unwrap_or_default()
    }

    #[test]
    fn prompt_result_only_closes_its_own_turn() {
        let mut j = journal(AcpDialect::Kimi);
        let (old, _) = j.begin_prompt("a", 1);
        j.on_stopped(2);
        let (new, _) = j.begin_prompt("b", 3);
        assert!(j.on_prompt_result(&old, Some("end_turn"), 4).is_empty(), "旧回合的返回不动新回合");
        let end = j.on_prompt_result(&new, Some("end_turn"), 5);
        assert!(matches!(end.last().unwrap().body, JournalBody::Turn { state: JournalTurnState::Completed, .. }));
    }

    fn upd(update: Value) -> Value {
        json!({"sessionId": "s", "update": update})
    }

    fn chunk(kind: &str, text: &str) -> Value {
        upd(json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}}))
    }

    fn last_text(outs: &[Out], id: &str) -> Option<String> {
        outs.iter().rev().find(|o| o.id == id).and_then(|o| match &o.body {
            JournalBody::Message { text, .. } => Some(text.clone()),
            _ => None,
        })
    }

    #[test]
    fn prompt_streams_text_and_closes_turn() {
        let mut j = journal(AcpDialect::Kimi);
        let (_, begin) = j.begin_prompt("hi", 1000);
        assert_eq!(begin.len(), 2);
        assert!(begin.iter().all(|o| o.now));
        let turn = "prompt:1000";
        let mut outs = j.on_update(&chunk("agent_message_chunk", "Hel"), 1001);
        outs.extend(j.on_update(&chunk("agent_message_chunk", "lo"), 1002));
        let id = format!("acp:text:{turn}:1");
        assert_eq!(last_text(&outs, &id).as_deref(), Some("Hello"));
        let end = j.on_prompt_result(&cur(&j), Some("end_turn"), 1003);
        assert!(end.iter().any(|o| o.id == id && matches!(o.body, JournalBody::Message { state: Some(JournalItemState::Completed), .. })));
        assert!(matches!(end.last().unwrap().body, JournalBody::Turn { state: JournalTurnState::Completed, .. }));
    }

    #[test]
    fn anonymous_text_splits_on_tools_and_channel_switch() {
        let mut j = journal(AcpDialect::Generic);
        j.begin_prompt("x", 1);
        let mut outs = j.on_update(&chunk("agent_thought_chunk", "think"), 2);
        outs.extend(j.on_update(&chunk("agent_message_chunk", "a"), 3));
        outs.extend(j.on_update(&upd(json!({"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "ls", "kind": "execute", "status": "in_progress"})), 4));
        outs.extend(j.on_update(&chunk("agent_message_chunk", "b"), 5));
        let ids: Vec<&str> = outs.iter().filter(|o| matches!(o.body, JournalBody::Message { .. })).map(|o| o.id.as_str()).collect();
        assert_eq!(ids, ["acp:text:prompt:1:1", "acp:text:prompt:1:2", "acp:text:prompt:1:3"]);
    }

    #[test]
    fn message_id_keeps_one_row_and_late_chunks_are_dropped() {
        let mut j = journal(AcpDialect::Generic);
        j.begin_prompt("x", 1);
        let with_id = |t: &str| upd(json!({"sessionUpdate": "agent_message_chunk", "messageId": "m1", "content": {"type": "text", "text": t}}));
        let mut outs = j.on_update(&with_id("a"), 2);
        outs.extend(j.on_update(&upd(json!({"sessionUpdate": "tool_call", "toolCallId": "t", "title": "x"})), 3));
        outs.extend(j.on_update(&with_id("b"), 4));
        assert_eq!(last_text(&outs, "acp:msg:m1:assistant").as_deref(), Some("ab"));
        j.on_prompt_result(&cur(&j), Some("end_turn"), 5);
        j.begin_prompt("y", 10);
        assert!(j.on_update(&with_id("late"), 11).is_empty());
    }

    #[test]
    fn kimi_shell_tool_carries_command_output_and_exit() {
        let mut j = journal(AcpDialect::Kimi);
        j.begin_prompt("x", 1);
        j.on_update(&upd(json!({"sessionUpdate": "tool_call", "toolCallId": "t", "title": "Shell", "kind": "execute",
            "status": "in_progress", "rawInput": {"command": "echo hi"}})), 2);
        let outs = j.on_update(&upd(json!({"sessionUpdate": "tool_call_update", "toolCallId": "t", "status": "failed",
            "rawOutput": "hi\nCommand failed with exit code: 1."})), 3);
        let JournalBody::ToolCall { tool_kind, detail, output, exit_code, state, .. } = &outs[0].body else { panic!() };
        assert_eq!(*tool_kind, ToolKind::Run);
        assert!(matches!(detail, Some(ToolDetail::Command { command, .. }) if command == "echo hi"));
        assert_eq!(output.as_deref(), Some("hi"));
        assert_eq!((*exit_code, *state), (Some(1), JournalToolState::Failed));
        // 已收尾的不再回退。
        assert!(j.on_update(&upd(json!({"sessionUpdate": "tool_call_update", "toolCallId": "t", "status": "in_progress"})), 4).is_empty());
    }

    #[test]
    fn diff_content_becomes_edit_card() {
        let mut j = journal(AcpDialect::Generic);
        j.begin_prompt("x", 1);
        let outs = j.on_update(&upd(json!({"sessionUpdate": "tool_call", "toolCallId": "e", "title": "Edit a.txt", "kind": "edit",
            "status": "completed", "content": [{"type": "diff", "path": "a.txt", "oldText": "x\n", "newText": "y\n"}]})), 2);
        assert!(matches!(&outs[0].body, JournalBody::ToolCall { tool_kind: ToolKind::Edit, detail: Some(ToolDetail::Edit { path, .. }), .. } if path == "a.txt"));
        let outs = j.on_update(&upd(json!({"sessionUpdate": "tool_call", "toolCallId": "w", "title": "Write b", "kind": "edit",
            "status": "completed", "content": [{"type": "diff", "path": "b", "newText": "1\n2\n"}]})), 3);
        assert!(matches!(&outs[0].body, JournalBody::ToolCall { tool_kind: ToolKind::Write, detail: Some(ToolDetail::Write { lines: 2, .. }), .. }));
        let outs = j.on_update(&upd(json!({"sessionUpdate": "tool_call", "toolCallId": "g", "title": "Write", "kind": "edit",
            "status": "completed", "rawOutput": {}, "content": [{"type": "diff", "path": "/C:/w/c.txt", "newText": "hi"}]})), 4);
        assert!(matches!(&outs[0].body, JournalBody::ToolCall { output: None, detail: Some(ToolDetail::Write { path, .. }), .. } if path == "C:/w/c.txt"));
    }

    #[test]
    fn edit_without_diff_reads_tool_input() {
        let mut j = journal(AcpDialect::Kimi);
        j.begin_prompt("x", 1);
        let outs = j.on_update(&upd(json!({"sessionUpdate": "tool_call", "toolCallId": "w", "title": "WriteFile", "kind": "edit",
            "status": "completed", "rawInput": {"path": "a.txt", "content": "hi\n"}})), 2);
        assert!(matches!(&outs[0].body, JournalBody::ToolCall { tool_kind: ToolKind::Write, detail: Some(ToolDetail::Write { path, lines: 1, .. }), .. } if path == "a.txt"));
    }

    #[test]
    fn cancel_interrupts_running_tools() {
        let mut j = journal(AcpDialect::Kimi);
        j.begin_prompt("x", 1);
        j.on_update(&upd(json!({"sessionUpdate": "tool_call", "toolCallId": "t", "title": "sleep", "status": "in_progress"})), 2);
        j.on_update(&upd(json!({"sessionUpdate": "tool_call", "toolCallId": "k", "title": "ping", "status": "in_progress"})), 2);
        j.on_cancel(3);
        let killed = j.on_update(&upd(json!({"sessionUpdate": "tool_call_update", "toolCallId": "k", "status": "failed"})), 3);
        assert!(matches!(killed[0].body, JournalBody::ToolCall { state: JournalToolState::Interrupted, .. }), "停止后才失败的算中断");
        let outs = j.on_prompt_result(&cur(&j), Some("cancelled"), 4);
        assert!(outs.iter().any(|o| o.id == "acp:tool:t" && matches!(o.body, JournalBody::ToolCall { state: JournalToolState::Interrupted, .. })));
        assert!(outs.iter().any(|o| o.id == "interrupted:prompt:1"));
        // 停止后 5 秒内的残余不另开回合。
        assert!(j.on_update(&chunk("agent_message_chunk", "tail"), 100).is_empty());
    }

    #[test]
    fn end_turn_settles_running_tools_by_dialect() {
        let tool = upd(json!({"sessionUpdate": "tool_call", "toolCallId": "t", "title": "bg", "status": "in_progress"}));
        let mut kimi = journal(AcpDialect::Kimi);
        kimi.begin_prompt("x", 1);
        kimi.on_update(&tool, 2);
        let outs = kimi.on_prompt_result(&cur(&kimi), Some("end_turn"), 3);
        assert!(outs.iter().any(|o| matches!(o.body, JournalBody::ToolCall { state: JournalToolState::Failed, .. })));
        let mut agy = journal(AcpDialect::Antigravity);
        agy.begin_prompt("x", 1);
        agy.on_update(&tool, 2);
        let outs = agy.on_prompt_result(&cur(&agy), Some("end_turn"), 3);
        assert!(outs.iter().any(|o| matches!(o.body, JournalBody::ToolCall { state: JournalToolState::Completed, .. })));
        // 后台工具迟到的更新丢掉，也不另开回合。
        assert!(agy.on_update(&upd(json!({"sessionUpdate": "tool_call_update", "toolCallId": "t", "status": "completed"})), 10_000).is_empty());
    }

    #[test]
    fn agent_turn_opens_for_reactive_wakeup() {
        let mut j = journal(AcpDialect::Antigravity);
        let outs = j.on_update(&chunk("agent_message_chunk", "done in background"), 50_000);
        assert!(outs.iter().any(|o| o.id == "turn:agent:50000"));
        assert_eq!(last_text(&outs, "acp:text:agent:50000:1").as_deref(), Some("done in background"));
    }

    #[test]
    fn agent_idle_settles_only_agent_turn_started_before_it() {
        let mut j = journal(AcpDialect::Kimi);
        assert!(j.on_agent_idle(10, JournalTurnState::Completed, None).is_empty(), "没有回合");
        j.begin_prompt("x", 1);
        assert!(j.on_agent_idle(10, JournalTurnState::Completed, None).is_empty(), "prompt 回合不动");
        j.on_prompt_result(&cur(&j), Some("end_turn"), 2);
        j.on_update(&chunk("agent_message_chunk", "task done"), 50_000);
        assert!(j.on_agent_idle(40_000, JournalTurnState::Completed, None).is_empty(), "上一回合的结束不收新回合");
        let outs = j.on_agent_idle(60_000, JournalTurnState::Completed, None);
        assert!(matches!(outs.last().unwrap().body, JournalBody::Turn { state: JournalTurnState::Completed, completed_at: Some(60_000), .. }));
        assert!(j.turn().is_none());
        assert!(j.on_agent_idle(60_000, JournalTurnState::Completed, None).is_empty());
    }

    #[test]
    fn self_turn_only_for_agent_turns_of_self_turn_dialects() {
        let mut kimi = journal(AcpDialect::Kimi);
        kimi.begin_prompt("x", 1);
        assert!(!kimi.in_self_turn(), "prompt 回合不算");
        kimi.on_prompt_result(&cur(&kimi), Some("end_turn"), 2);
        kimi.on_update(&chunk("agent_message_chunk", "task done"), 50_000);
        assert!(kimi.in_self_turn());
        kimi.on_agent_idle(60_000, JournalTurnState::Completed, None);
        assert!(!kimi.in_self_turn());
        let mut agy = journal(AcpDialect::Antigravity);
        agy.on_update(&chunk("agent_message_chunk", "done in background"), 50_000);
        assert!(!agy.in_self_turn(), "Antigravity 的 agent 回合由下一条 prompt 顶掉，不等");
    }

    #[test]
    fn cancel_settles_agent_turn_but_waits_for_prompt_result() {
        let mut j = journal(AcpDialect::Kimi);
        j.on_update(&chunk("agent_message_chunk", "task done"), 50_000);
        let outs = j.on_cancel(50_100);
        assert!(matches!(outs.last().unwrap().body, JournalBody::Turn { state: JournalTurnState::Interrupted, .. }));
        assert!(!j.in_self_turn());
        j.begin_prompt("x", 60_000);
        assert!(j.awaiting("prompt:60000"));
        assert!(j.on_cancel(60_100).is_empty(), "prompt 回合等 prompt 带 cancelled 返回再收");
        assert!(!j.awaiting("prompt:60000"), "点了停止就不再重发被拒的那句");
        assert_eq!(cur(&j), "prompt:60000");
    }

    #[test]
    fn replay_is_not_written() {
        let mut j = journal(AcpDialect::Generic);
        let mut replay = chunk("agent_message_chunk", "old");
        replay["_meta"] = json!({"isReplay": true});
        assert!(j.on_update(&replay, 1).is_empty());
        assert!(j.on_update(&upd(json!({"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": "q"}})), 2).is_empty());
    }

    #[test]
    fn antigravity_failure_notice_becomes_error_row_and_fails_turn() {
        let mut j = journal(AcpDialect::Antigravity);
        j.begin_prompt("x", 1);
        let outs = j.on_update(&chunk("agent_message_chunk", "⚠ UNAUTHENTICATED (code 401): sign in"), 2);
        assert!(outs.iter().any(|o| o.id == "error:prompt:1"));
        assert!(!outs.iter().any(|o| matches!(o.body, JournalBody::Message { .. })));
        let end = j.on_prompt_result(&cur(&j), Some("end_turn"), 3);
        assert!(matches!(end.last().unwrap().body, JournalBody::Turn { state: JournalTurnState::Failed, .. }));
        assert_eq!(end.iter().filter(|o| o.id.starts_with("error:")).count(), 0, "失败行不重复写");
    }

    #[test]
    fn retries_share_a_row() {
        let mut j = journal(AcpDialect::Opencode);
        j.begin_prompt("x", 1);
        let r = |n: u64| upd(json!({"sessionUpdate": "session_info_update", "_meta": {"opencode/retry": {"attempt": n, "error": {"message": "busy"}}}}));
        let mut outs = j.on_update(&r(1), 2);
        outs.extend(j.on_update(&r(2), 3));
        let ids: std::collections::HashSet<&str> = outs.iter().map(|o| o.id.as_str()).collect();
        assert_eq!(ids.len(), 1);
        assert!(matches!(&outs[1].body, JournalBody::Status { label: Some(l), .. } if l == "2"));
    }

    #[test]
    fn prompt_error_uses_dialect_words() {
        let mut j = journal(AcpDialect::Antigravity);
        j.begin_prompt("x", 1);
        let data = json!("Cloud Code Assist API error (500): {\"error\":{\"message\":\"Backend down\"}}");
        let outs = j.on_prompt_error(&cur(&j), "回合出错", "Internal error", Some(&data), 2);
        assert!(outs.iter().any(|o| matches!(&o.body, JournalBody::Status { text, .. } if text == "Backend down")));
        assert!(matches!(outs.last().unwrap().body, JournalBody::Turn { state: JournalTurnState::Failed, .. }));
    }

    #[test]
    fn stop_closes_open_rows() {
        let mut j = journal(AcpDialect::Kimi);
        j.begin_prompt("x", 1);
        j.on_update(&chunk("agent_message_chunk", "partial"), 2);
        let outs = j.on_stopped(3);
        assert!(outs.iter().any(|o| matches!(o.body, JournalBody::Message { state: Some(JournalItemState::Completed), .. })));
        assert!(matches!(outs.last().unwrap().body, JournalBody::Turn { state: JournalTurnState::Interrupted, .. }));
        assert!(j.on_stopped(4).is_empty());
    }

    #[test]
    fn plan_writes_todo_row() {
        let mut j = journal(AcpDialect::Generic);
        j.begin_prompt("x", 1);
        let outs = j.on_update(&upd(json!({"sessionUpdate": "plan", "entries": [{"content": "读代码", "status": "completed"}]})), 2);
        assert!(matches!(&outs[0].body, JournalBody::ToolCall { tool_kind: ToolKind::Todo, output: Some(o), .. } if o == "[completed] 读代码"));
    }

    /// 大文件里改一行：ACP 给整份改前、改后全文，详情只留改动行和前后三行上下文（2026-12-06 实测一次 1.6MB）。
    #[test]
    fn diff_detail_keeps_only_changed_region_of_full_file() {
        let old: String = (0..20_000).map(|i| format!("line {i}\n")).collect();
        let new = old.replacen("line 10000\n", "line 10000 changed\n", 1);
        let content = json!([{"type": "diff", "path": "/C:/w/big.css", "oldText": old, "newText": new}]);
        let Some((ToolKind::Edit, ToolDetail::Edit { path, old, new, truncated, .. })) = diff_detail(&content) else {
            panic!("应是编辑详情");
        };
        assert_eq!(path, "C:/w/big.css");
        assert!(!truncated);
        assert_eq!(old, "line 9997\nline 9998\nline 9999\nline 10000\nline 10001\nline 10002\nline 10003");
        assert_eq!(new, "line 9997\nline 9998\nline 9999\nline 10000 changed\nline 10001\nline 10002\nline 10003");
    }

    /// 改在开头、结尾、新增行：上下文不越界，改动不丢。
    #[test]
    fn trim_to_change_edges() {
        assert_eq!(trim_to_change("a\nb\nc\n", "x\nb\nc\n"), ("a\nb\nc\n".into(), "x\nb\nc\n".into()));
        let (old, new) = trim_to_change("1\n2\n3\n4\n5\n6\n7\n8\n", "1\n2\n3\n4\n5\n6\n7\n8\n9\n");
        assert_eq!((old.as_str(), new.as_str()), ("6\n7\n8\n", "6\n7\n8\n9\n"));
        assert_eq!(trim_to_change("same", "same"), ("same".into(), "same".into()));
    }

    /// 修好前写进库的整份全文，读历史时剥成改动段；小的原样不动。
    #[test]
    fn slim_detail_trims_stored_full_file_edits_only() {
        let old: String = (0..5_000).map(|i| format!("row {i}\n")).collect();
        let new = old.replacen("row 2500\n", "row 2500 edited\n", 1);
        let big = ToolDetail::Edit { path: "a.css".into(), old, new, replace_all: false, truncated: false };
        let ToolDetail::Edit { old, new, .. } = slim_detail(big) else { panic!() };
        assert!(old.len() < 200 && new.contains("row 2500 edited"), "{old:?}");
        let small = ToolDetail::Edit { path: "a".into(), old: "x".into(), new: "y".into(), replace_all: true, truncated: false };
        assert_eq!(slim_detail(small.clone()), small);
    }

    /// 2026-12-17 真机样本：agy 的 MCP 调用报成 kind=execute、title="MCP Tool show_html"，工具名在
    /// rawInput.ToolName。要拆回 Meowo 统一名，后续只带状态的更新（仍是 execute）不能把名字改回去；发图按 Image 类。
    #[test]
    fn antigravity_mcp_call_keeps_meowo_tool_name() {
        let mut j = journal(AcpDialect::Antigravity);
        j.begin_prompt("发个效果", 1);
        let start = j.on_update(
            &upd(json!({
                "sessionUpdate": "tool_call", "toolCallId": "c1", "name": "call_mcp_tool", "kind": "execute",
                "title": "MCP Tool show_html", "status": "in_progress",
                "rawInput": {"ServerName": "meowo", "ToolName": "show_html", "Arguments": {"html": "<p>x</p>"}}
            })),
            2,
        );
        assert!(matches!(&start[0].body, JournalBody::ToolCall { name, tool_kind: ToolKind::Other, input: Some(i), .. }
            if name == "mcp__meowo__show_html" && i.contains("<p>x</p>") && !i.contains("ServerName")));
        let done = j.on_update(
            &upd(json!({
                "sessionUpdate": "tool_call_update", "toolCallId": "c1", "kind": "execute",
                "status": "completed", "content": [{"type": "content", "content": {"type": "text", "text": "ok"}}]
            })),
            3,
        );
        assert!(matches!(&done[0].body, JournalBody::ToolCall { name, tool_kind: ToolKind::Other, .. } if name == "mcp__meowo__show_html"));

        let image = j.on_update(
            &upd(json!({
                "sessionUpdate": "tool_call", "toolCallId": "c2", "name": "call_mcp_tool", "kind": "execute",
                "title": "MCP Tool send_image", "status": "in_progress",
                "rawInput": {"ServerName": "meowo", "ToolName": "send_image", "Arguments": {"source": "C:/a.png", "caption": "改后"}}
            })),
            4,
        );
        assert!(matches!(&image[0].body, JournalBody::ToolCall { name, tool_kind: ToolKind::Image, title, detail: Some(ToolDetail::Image { source, .. }), .. }
            if name == "mcp__meowo__send_image" && title == "改后" && source == "C:/a.png"));
        let image_done = j.on_update(
            &upd(json!({
                "sessionUpdate": "tool_call_update", "toolCallId": "c2", "kind": "execute",
                "title": "MCP Tool send_image", "status": "completed",
                "content": [{"type": "content", "content": {"type": "text", "text": "[Image: source: C:/a.png]"}}]
            })),
            5,
        );
        assert!(matches!(&image_done[0].body, JournalBody::ToolCall { name, tool_kind: ToolKind::Image, title, detail: Some(ToolDetail::Image { source, .. }), .. }
            if name == "mcp__meowo__send_image" && title == "改后" && source == "C:/a.png"));

        // 早期空 ServerName/ToolName 不锁死名字，后续更新补上真名后恢复识别。
        j.on_update(
            &upd(json!({
                "sessionUpdate": "tool_call", "toolCallId": "c3", "name": "call_mcp_tool", "kind": "execute",
                "title": "MCP Tool show_html", "status": "pending",
                "rawInput": {"ServerName": "", "ToolName": "", "Arguments": {}}
            })),
            6,
        );
        let recovered = j.on_update(
            &upd(json!({
                "sessionUpdate": "tool_call_update", "toolCallId": "c3", "kind": "execute",
                "title": "MCP Tool show_html", "status": "in_progress",
                "rawInput": {"ServerName": "meowo", "ToolName": "show_html", "Arguments": {"html": "<p>ok</p>"}}
            })),
            7,
        );
        assert!(matches!(&recovered[0].body, JournalBody::ToolCall { name, tool_kind: ToolKind::Other, .. } if name == "mcp__meowo__show_html"));

        // 非卡片 MCP 标题取参数 JSON 且不被后续泛化标题覆盖；参数带 command 也不被劫持成命令行工具。
        let nav = j.on_update(
            &upd(json!({
                "sessionUpdate": "tool_call", "toolCallId": "c4", "name": "call_mcp_tool", "kind": "execute",
                "title": "MCP Tool browser_navigate", "status": "in_progress",
                "rawInput": {"ServerName": "meowo", "ToolName": "browser_navigate", "Arguments": {"url": "https://ippure.com/"}}
            })),
            8,
        );
        assert!(matches!(&nav[0].body, JournalBody::ToolCall { name, title, .. }
            if name == "mcp__meowo__browser_navigate" && title == r#"{"url":"https://ippure.com/"}"#));
        let nav_done = j.on_update(
            &upd(json!({
                "sessionUpdate": "tool_call_update", "toolCallId": "c4", "kind": "execute",
                "title": "MCP Tool browser_navigate", "status": "completed"
            })),
            9,
        );
        assert!(matches!(&nav_done[0].body, JournalBody::ToolCall { title, .. }
            if title == r#"{"url":"https://ippure.com/"}"#));

        let mcp_cmd = j.on_update(
            &upd(json!({
                "sessionUpdate": "tool_call", "toolCallId": "c5", "name": "call_mcp_tool", "kind": "execute",
                "title": "MCP Tool exec", "status": "in_progress",
                "rawInput": {"ServerName": "ssh", "ToolName": "exec", "Arguments": {"command": "ls", "host": "box"}}
            })),
            10,
        );
        assert!(matches!(&mcp_cmd[0].body, JournalBody::ToolCall { name, tool_kind: ToolKind::Other, detail: None, .. }
            if name == "mcp__ssh__exec"));
    }

    /// qwen-code 0.29.1 源码（createTranscriptToolCallStartUpdate）：没有 name，真名在 `_meta.toolName`，title 是描述。
    #[test]
    fn generic_tool_name_falls_back_to_meta_tool_name() {
        let mut j = journal(AcpDialect::Generic);
        j.begin_prompt("发个效果", 1);
        let out = j.on_update(
            &upd(json!({
                "sessionUpdate": "tool_call", "toolCallId": "q1", "kind": "other", "status": "in_progress",
                "title": "{\"html\":\"<p>x</p>\"}", "rawInput": {"html": "<p>x</p>"},
                "_meta": {"toolName": "mcp__meowo__show_html", "provenance": "mcp", "serverId": "meowo"}
            })),
            2,
        );
        assert!(matches!(&out[0].body, JournalBody::ToolCall { name, .. } if name == "mcp__meowo__show_html"));
    }

    /// 2026-12-13 真机 ACP 样本（session 4309）：agy 把子代理调用发成 kind=other、title="Run invoke_subagent"，
    /// 且 ~150ms 即报 completed。这里应归类为 Agent、取可读标题、记调用 id 定位、标后台运行中，回合结束时不误收。
    #[test]
    fn antigravity_invoke_subagent_is_background_agent_surviving_turn_end() {
        let mut j = journal(AcpDialect::Antigravity);
        j.begin_prompt("审一下 PR", 1);
        let start = j.on_update(
            &upd(json!({
                "sessionUpdate": "tool_call",
                "toolCallId": "call_102939",
                "name": "invoke_subagent",
                "title": "Run invoke_subagent",
                "kind": "other",
                "status": "in_progress",
                "rawInput": {"Role": "Table Auditor", "TypeName": "research", "Prompt": "请审查表格"}
            })),
            2,
        );
        assert!(matches!(
            &start[0].body,
            JournalBody::ToolCall {
                tool_kind: ToolKind::Agent,
                title,
                state: JournalToolState::Running,
                background: false,
                subagent: Some(loc),
                ..
            } if title == "Table Auditor" && loc.call_id.as_deref() == Some("call_102939")
        ));

        let launched = j.on_update(
            &upd(json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": "call_102939",
                "status": "completed"
            })),
            3,
        );
        assert!(matches!(
            &launched[0].body,
            JournalBody::ToolCall {
                tool_kind: ToolKind::Agent,
                title,
                state: JournalToolState::Running,
                background: true,
                subagent: Some(loc),
                ..
            } if title == "Table Auditor" && loc.call_id.as_deref() == Some("call_102939")
        ));

        // 回合结束时不应把已摘离的后台子代理改成 Failed/Completed。
        let end = j.on_prompt_result(&cur(&j), Some("end_turn"), 4);
        assert!(
            !end.iter().any(|o| o.id == "acp:tool:call_102939"),
            "后台子代理应保持在跑，不随主回合收尾"
        );
    }

    /// 历史 chat-journal.db 里已写库的 Antigravity invoke_subagent（toolKind=other, subagent=None）读出时自动补齐。
    #[test]
    fn fill_legacy_subagent_upgrades_stored_antigravity_rows() {
        let mut body = JournalBody::ToolCall {
            name: "invoke_subagent".into(),
            tool_kind: ToolKind::Other,
            detail: None,
            title: "Run invoke_subagent".into(),
            input: Some(r#"{"Role":"Frontend Auditor","TypeName":"research","Prompt":"audit"}"#.into()),
            output: None,
            state: JournalToolState::Completed,
            exit_code: None,
            background: false,
            subagent: None,
        };
        fill_legacy_subagent("acp:tool:call_999", &mut body);
        assert!(matches!(
            body,
            JournalBody::ToolCall {
                tool_kind: ToolKind::Agent,
                title,
                subagent: Some(loc),
                ..
            } if title == "Frontend Auditor" && loc.call_id.as_deref() == Some("call_999")
        ));
    }

    #[test]
    fn steered_prompt_keeps_turn_and_running_tool_open() {
        let mut j = journal(AcpDialect::Antigravity);
        let (t1, _) = j.begin_prompt("sleep and print", 1000);
        j.on_update(&chunk("agent_message_chunk", "Working"), 1010);
        j.on_update(&upd(json!({"sessionUpdate": "tool_call", "toolCallId": "call_1", "title": "sleep", "kind": "execute", "status": "in_progress"})), 1020);
        let (t2, steer) = j.begin_prompt_steered("include MANGO77", 1500);
        assert_eq!(t2, t1, "插话沿用当前回合");
        assert!(steer.iter().any(|o| o.id == "acp:text:prompt:1000:1" && matches!(o.body, JournalBody::Message { state: Some(JournalItemState::Completed), .. })));
        assert!(steer.iter().any(|o| o.id == "acp:user:prompt:1500:1" && o.now && o.turn_id.as_deref() == Some(t1.as_str())));
        assert!(!steer.iter().any(|o| matches!(&o.body, JournalBody::Status { presentation, .. } if presentation == "interrupted")));
        let tool_done = j.on_update(&upd(json!({"sessionUpdate": "tool_call_update", "toolCallId": "call_1", "status": "completed"})), 2000);
        assert!(tool_done.iter().any(|o| o.id == "acp:tool:call_1" && matches!(o.body, JournalBody::ToolCall { state: JournalToolState::Completed, .. })));
        let reply = j.on_update(&chunk("agent_message_chunk", "FINISH MANGO77"), 2500);
        assert_eq!(reply[0].id, "acp:text:prompt:1000:2", "插话后的回复另起一行");
        let end = j.on_prompt_result(&t2, Some("end_turn"), 3000);
        assert!(matches!(end.last().unwrap().body, JournalBody::Turn { state: JournalTurnState::Completed, .. }));
    }

    #[test]
    fn steered_prompt_falls_back_when_idle_or_in_agent_turn() {
        let mut j = journal(AcpDialect::Antigravity);
        let (t1, _) = j.begin_prompt_steered("first", 100);
        assert_eq!(t1, "prompt:100");
        j.on_prompt_result(&t1, Some("end_turn"), 200);
        j.on_update(&chunk("agent_message_chunk", "wakeup"), 300);
        let (t2, outs) = j.begin_prompt_steered("second", 400);
        assert_eq!(t2, "prompt:400");
        assert!(outs.iter().any(|o| matches!(&o.body, JournalBody::Turn { turn_id, state: JournalTurnState::Interrupted, .. } if turn_id == "agent:300")));
    }

    #[test]
    fn note_unsent_keeps_running_turn_open() {
        let mut j = journal(AcpDialect::Antigravity);
        let (t1, _) = j.begin_prompt("run", 1000);
        let outs = j.note_unsent("等待审批或回答问题，已放回待发送");
        assert!(outs.iter().any(|o| matches!(&o.body, JournalBody::Status { label: Some(l), presentation, .. } if l == "未发送" && presentation == "error")));
        assert_eq!(j.turn().as_deref(), Some(t1.as_str()));
        let end = j.on_prompt_result(&t1, Some("end_turn"), 1500);
        assert!(matches!(end.last().unwrap().body, JournalBody::Turn { state: JournalTurnState::Completed, .. }));
    }
}

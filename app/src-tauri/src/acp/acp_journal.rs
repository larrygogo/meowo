//! ACP 会话 → 对话日志条目。字段读法、条目 id、回合收尾规则取自 Orca 的
//! `acp-timeline-translator.ts`、`acp-session-update.ts`、`acp-tool-timeline.ts`、`acp-prompt-turns.ts`、
//! `acp-turn-messages.ts`、`provider-timeline-text-streams.ts`、`provider-timeline-transition-layout.ts`（MIT）。
//!
//! 纯换算，不碰进程和库：宿主把 `session/update`、prompt 的返回或出错、停止交给 [`AcpJournal`]，
//! 拿回要写的条目。Orca 先翻成中间事件再交给组装器；Meowo 只有一个写入方、写入是同步 upsert，
//! 两层合在这一个结构里（Orca 那层中间事件主要服务多写入方的准入和回压）。
//!
//! 和 Orca 默认做法不同的两处：
//! - 没有 messageId 的流式文本，思考和正文切换时也另起一行（Orca 只在它的编号模式里这样做）：
//!   否则「思考 → 正文 → 思考」会把后一段思考接到前一段后面，顺序错乱。
//! - 工具 content 里的 diff 合在工具卡上（ToolDetail::Edit/Write），不另起一条：各家的编辑工具一次
//!   改一个文件，拆开会让同一次编辑出两张卡。

use std::collections::{HashMap, HashSet, VecDeque};

use meowo_protocol::ipc::{ToolDetail, ToolKind};
use meowo_protocol::journal::{JournalBody, JournalItemState, JournalRole, JournalToolState, JournalTurnState};
use serde_json::Value;

use super::acp_dialect::{error_data_words, Dialect};
use super::codex_journal::Out;

/// 已收尾的工具最多记多少个（防迟到的更新把终态改回去），同 Orca 组装器的上限。
const SETTLED_CAP: usize = 512;
/// 用户点停止后这么久之内，回合外来的内容不再另开一个 agent 回合（Orca `STOP_GRACE_MS`）。
const STOP_GRACE_MS: i64 = 5_000;
/// 工具输出在日志里最多留多少字（整段命令输出可能很长）。
const OUTPUT_MAX_CHARS: usize = 64 * 1024;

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
    turn: Option<String>,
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
        }
    }
}

pub(crate) struct AcpJournal {
    dialect: &'static Dialect,
    turn: Option<String>,
    turn_started: Option<i64>,
    /// 这一回合已经写过失败行（方言认出的回复失败提示）：即使 agent 报 end_turn 也按失败收尾。
    turn_failed: bool,
    /// 还没收尾的工具：toolCallId → 快照（增量更新常缺字段，沿用上一次的）。
    tools: HashMap<String, Tool>,
    /// 已收尾的工具，迟到的更新丢掉。
    settled: VecDeque<String>,
    settled_set: HashSet<String>,
    /// 流式文本：行 id → (角色, 全文)。写出去的永远是全文，重复收到也不多字。
    texts: HashMap<String, (JournalRole, String)>,
    /// 回合内文本行的先后（收尾时按顺序写成已完成）。
    text_order: Vec<String>,
    /// 当前匿名流（没有 messageId 的文本）：(角色, 行 id)。遇到非文本事件、角色切换就断开。
    anon: Option<(JournalRole, String)>,
    anon_seq: u32,
    /// messageId 第一次出现时所在的回合：回合已收尾后迟到的同一条消息丢掉。
    msg_owner: HashMap<String, String>,
    /// 连续重试共用一行：(行 id, 原因列表)。
    retry: Option<(String, Vec<String>)>,
    retry_seq: u32,
    /// 用户最近一次点停止的时间。
    stopped_at: Option<i64>,
    /// 用户点了停止的回合：之后才报失败的工具是被停下的，记「已中断」（Kimi 取消后把在跑的命令报成
    /// failed，2026-12-02 真机）。
    cancelled_turn: Option<String>,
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

/// content 里第一份 diff → 编辑卡详情（oldText 为空是新建文件）。
fn diff_detail(content: &Value) -> Option<(ToolKind, ToolDetail)> {
    let diff = content.as_array()?.iter().find(|b| b["type"] == "diff")?;
    let path = local_path(s(diff, "path")?);
    let new = s(diff, "newText").unwrap_or("").to_string();
    match s(diff, "oldText").filter(|t| !t.is_empty()) {
        Some(old) => Some((ToolKind::Edit, ToolDetail::Edit { path, old: old.to_string(), new, replace_all: false, truncated: false })),
        None => {
            let lines = u32::try_from(new.lines().count()).unwrap_or(u32::MAX);
            Some((ToolKind::Write, ToolDetail::Write { path, content: new, lines, truncated: false }))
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
        return Some((ToolKind::Edit, ToolDetail::Edit { path, old, new, replace_all, truncated: false }));
    }
    let content = text(&["content"])?;
    let lines = u32::try_from(content.lines().count()).unwrap_or(u32::MAX);
    Some((ToolKind::Write, ToolDetail::Write { path, content, lines, truncated: false }))
}

impl AcpJournal {
    pub(crate) fn new(dialect: &'static Dialect) -> Self {
        Self {
            dialect,
            turn: None,
            turn_started: None,
            turn_failed: false,
            tools: HashMap::new(),
            settled: VecDeque::new(),
            settled_set: HashSet::new(),
            texts: HashMap::new(),
            text_order: Vec::new(),
            anon: None,
            anon_seq: 0,
            msg_owner: HashMap::new(),
            retry: None,
            retry_seq: 0,
            stopped_at: None,
            cancelled_turn: None,
        }
    }

    fn out(&self, id: String, body: JournalBody, now: bool) -> Out {
        Out { id, turn_id: self.turn.clone(), body, now }
    }

    fn open_turn(&mut self, turn: String, at: i64) -> Out {
        self.turn = Some(turn.clone());
        self.turn_started = Some(at);
        self.turn_failed = false;
        self.anon = None;
        self.retry = None;
        let body = JournalBody::Turn { turn_id: turn.clone(), state: JournalTurnState::Running, started_at: Some(at), completed_at: None };
        Out { id: format!("turn:{turn}"), turn_id: Some(turn), body, now: true }
    }

    /// 发出一条消息：写用户消息和回合开始，返回回合 id（prompt 返回时凭它收尾）。宿主按回合排队投递，
    /// 这里还有回合开着只会是 agent 自己开的回合，按中断收尾（Orca 的 superseded）。
    pub(crate) fn begin_prompt(&mut self, text: &str, at: i64) -> (String, Vec<Out>) {
        let mut out = Vec::new();
        if self.turn.is_some() {
            out.extend(self.settle(JournalTurnState::Interrupted, false, at));
        }
        let turn = format!("prompt:{at}");
        out.push(self.open_turn(turn.clone(), at));
        let body = JournalBody::Message { role: JournalRole::User, text: text.to_string(), state: Some(JournalItemState::Completed) };
        out.push(self.out(format!("acp:user:{turn}"), body, true));
        (turn, out)
    }

    /// prompt 的结果只收它自己的回合：那个回合已经被别的收尾过（停止、进程退出、被顶掉）就不动。
    fn owns(&self, turn: &str) -> bool {
        self.turn.as_deref() == Some(turn)
    }

    /// 用户点了停止（`session/cancel`）：回合由 prompt 带 cancelled 返回时收尾，这里只记时间。
    pub(crate) fn on_cancel(&mut self, at: i64) {
        self.stopped_at = Some(at);
        self.cancelled_turn = self.turn.clone();
    }

    /// 回合外来了实质内容（reactive 的家后台工具跑完、agent 自己接着说）：另开一个 agent 回合装。
    /// 刚点过停止的不开（多半是取消前就在路上的残余）。
    fn ensure_turn(&mut self, at: i64, out: &mut Vec<Out>) -> bool {
        if self.turn.is_some() {
            return true;
        }
        if self.stopped_at.is_some_and(|t| at - t < STOP_GRACE_MS) {
            return false;
        }
        out.push(self.open_turn(format!("agent:{at}"), at));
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
                self.anon = None;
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
                };
                let id = format!("plan:{}", self.turn.clone().unwrap_or_default());
                out.push(self.out(id, body, false));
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
        // 带 messageId 的消息第一次出现时所在的回合已经收尾：迟到的残余，丢掉。
        if let Some(mid) = message_id {
            if let Some(owner) = self.msg_owner.get(mid) {
                if self.turn.as_deref() != Some(owner.as_str()) {
                    return;
                }
            }
        }
        if !self.ensure_turn(at, out) {
            return;
        }
        self.end_retry();
        let turn = self.turn.clone().unwrap_or_default();
        let id = match message_id {
            Some(mid) => {
                self.msg_owner.entry(mid.to_string()).or_insert_with(|| turn.clone());
                let channel = if role == JournalRole::Reasoning { "reasoning" } else { "assistant" };
                format!("acp:msg:{mid}:{channel}")
            }
            None => match &self.anon {
                Some((r, id)) if *r == role => id.clone(),
                _ => {
                    // 纯空白的开头不建行。
                    if text.trim().is_empty() {
                        return;
                    }
                    self.anon_seq += 1;
                    let id = format!("acp:text:{turn}:{}", self.anon_seq);
                    self.anon = Some((role, id.clone()));
                    id
                }
            },
        };
        if message_id.is_some() {
            // 有名字的流不打断匿名流的判定，但匿名流此后要另起一行。
            self.anon = None;
        }
        let entry = self.texts.entry(id.clone()).or_insert_with(|| {
            self.text_order.push(id.clone());
            (role, String::new())
        });
        entry.1.push_str(text);
        let body = JournalBody::Message { role, text: entry.1.clone(), state: Some(JournalItemState::Running) };
        out.push(self.out(id, body, false));
    }

    fn on_tool(&mut self, u: &Value, first: bool, at: i64, out: &mut Vec<Out>) {
        let Some(call_id) = s(u, "toolCallId").map(str::to_string) else { return };
        if self.settled_set.contains(&call_id) {
            return;
        }
        self.end_retry();
        self.anon = None;
        // 回合已结束后才来的、没见过开头的工具更新：不为它另开回合（Orca 同样不造）。
        if !self.tools.contains_key(&call_id) && self.turn.is_none() && !first {
            return;
        }
        if !self.ensure_turn(at, out) {
            return;
        }
        let turn = self.turn.clone();
        let prev = self.tools.get(&call_id).cloned();
        let state = match s(u, "status") {
            Some("completed") => JournalToolState::Completed,
            Some("failed") if self.cancelled_turn.is_some() && self.cancelled_turn == self.turn => JournalToolState::Interrupted,
            Some("failed") => JournalToolState::Failed,
            Some("pending" | "in_progress") => JournalToolState::Running,
            _ => prev.as_ref().map_or(JournalToolState::Running, |p| p.state),
        };
        let name = (self.dialect.tool_name)(u)
            .or_else(|| s(u, "name").map(str::to_string))
            .or_else(|| prev.as_ref().map(|p| p.name.clone()))
            .or_else(|| s(u, "title").map(str::to_string))
            .or_else(|| s(u, "kind").map(str::to_string))
            .unwrap_or_else(|| "tool".into());
        let title = s(u, "title").map(str::to_string).or_else(|| prev.as_ref().map(|p| p.title.clone())).unwrap_or_else(|| name.clone());
        let mut kind = s(u, "kind").map(|k| kind_of(Some(k))).or_else(|| prev.as_ref().map(|p| p.kind)).unwrap_or(ToolKind::Other);
        let input = input_text(&u["rawInput"]).or_else(|| prev.as_ref().and_then(|p| p.input.clone()));
        let mut detail = prev.as_ref().and_then(|p| p.detail.clone());
        if let Some((k, d)) = diff_detail(&u["content"]) {
            kind = k;
            detail = Some(d);
        } else if let Some((k, d)) = (kind == ToolKind::Edit && detail.is_none()).then(|| input_edit_detail(&u["rawInput"])).flatten() {
            kind = k;
            detail = Some(d);
        } else if let Some(command) = u["rawInput"]["command"].as_str().filter(|c| !c.is_empty()) {
            kind = ToolKind::Run;
            let description = s(&u["rawInput"], "description").map(str::to_string);
            detail = Some(ToolDetail::Command { command: command.to_string(), description });
        }
        let output = output_text(u).map(cap).or_else(|| prev.as_ref().and_then(|p| p.output.clone()));
        let exit = u["rawOutput"]["exitCode"].as_i64().or_else(|| prev.as_ref().and_then(|p| p.exit));
        let tool = Tool { name, kind, detail, title, input, output, exit, state, turn: prev.and_then(|p| p.turn).or(turn) };
        out.push(self.out(format!("acp:tool:{call_id}"), tool.body(), false));
        if state == JournalToolState::Running {
            self.tools.insert(call_id, tool);
        } else {
            self.tools.remove(&call_id);
            self.remember_settled(call_id);
        }
    }

    fn remember_settled(&mut self, call_id: String) {
        if self.settled_set.insert(call_id.clone()) {
            self.settled.push_back(call_id);
            while self.settled.len() > SETTLED_CAP {
                if let Some(old) = self.settled.pop_front() {
                    self.settled_set.remove(&old);
                }
            }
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
                (format!("retry:{}:{}", self.turn.clone().unwrap_or_default(), self.retry_seq), vec![cause])
            }
        };
        let text = causes.last().cloned().unwrap_or_default();
        // 只存次数，界面按语言写成「第 N 次」：日志里不写死中文。
        let label = (causes.len() > 1).then(|| causes.len().to_string());
        out.push(self.out(id.clone(), JournalBody::Status { text, label, presentation: "retry".into() }, false));
        self.retry = Some((id, causes));
    }

    fn end_retry(&mut self) {
        self.retry = None;
    }

    fn push_error(&mut self, detail: String, out: &mut Vec<Out>) {
        let id = format!("error:{}", self.turn.clone().unwrap_or_default());
        let body = JournalBody::Status { text: detail, label: Some("回合出错".into()), presentation: "error".into() };
        out.push(self.out(id, body, false));
    }

    /// 回合收尾：文本写成已完成，还在跑的工具按结局收，最后写回合行。
    /// `end_turn` 为 true 是 agent 正常结束（reactive 的家这时工具可能还在后台跑，记完成）。
    fn settle(&mut self, state: JournalTurnState, end_turn: bool, at: i64) -> Vec<Out> {
        let mut out = Vec::new();
        for id in std::mem::take(&mut self.text_order) {
            if let Some((role, text)) = self.texts.remove(&id) {
                out.push(self.out(id, JournalBody::Message { role, text, state: Some(JournalItemState::Completed) }, false));
            }
        }
        self.texts.clear();
        let reactive = self.dialect.reactive && end_turn;
        let tool_end = match state {
            JournalTurnState::Interrupted => JournalToolState::Interrupted,
            _ if reactive => JournalToolState::Completed,
            // 回合结束了还没拿到结果的工具当失败（Orca 同样处理）。
            _ => JournalToolState::Failed,
        };
        let mut open: Vec<(String, Tool)> = self.tools.drain().collect();
        open.sort_by(|a, b| a.0.cmp(&b.0));
        for (call_id, mut tool) in open {
            tool.state = tool_end;
            out.push(self.out(format!("acp:tool:{call_id}"), tool.body(), false));
            // reactive 的家后台还在跑的工具，之后的更新丢掉（第二期不做后台任务，见 design-p2）。
            self.remember_settled(call_id);
        }
        if state == JournalTurnState::Interrupted {
            let id = format!("interrupted:{}", self.turn.clone().unwrap_or_default());
            out.push(self.out(id, JournalBody::Status { text: String::new(), label: None, presentation: "interrupted".into() }, false));
        }
        if let Some(turn) = self.turn.take() {
            let body = JournalBody::Turn { turn_id: turn.clone(), state, started_at: self.turn_started.take(), completed_at: Some(at) };
            out.push(Out { id: format!("turn:{turn}"), turn_id: Some(turn), body, now: true });
        }
        self.anon = None;
        self.retry = None;
        self.turn_failed = false;
        self.cancelled_turn = None;
        out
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
        let id = format!("error:{}", self.turn.clone().unwrap_or_default());
        out.push(self.out(id, JournalBody::Status { text: detail, label: Some(label.into()), presentation: "error".into() }, false));
        self.turn_failed = true;
        out.extend(self.settle(JournalTurnState::Failed, false, at));
        out
    }

    /// 进程停了（用户结束、退出）：还开着的条目和回合按中断收尾。
    pub(crate) fn on_stopped(&mut self, at: i64) -> Vec<Out> {
        if self.turn.is_none() && self.tools.is_empty() && self.texts.is_empty() {
            return Vec::new();
        }
        self.settle(JournalTurnState::Interrupted, false, at)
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
        j.turn.clone().unwrap_or_default()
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
        let ids: HashSet<&str> = outs.iter().map(|o| o.id.as_str()).collect();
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
}

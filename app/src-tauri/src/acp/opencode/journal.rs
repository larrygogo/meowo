//! OpenCode 原生 SSE 事件流 → 对话日志条目翻译层（复用公共 `Assembler`）。
//!
//! 纯状态机，无网络和 Tauri 依赖：吃 `message.updated`、`message.part.updated`、`message.part.delta`、
//! `session.status`、`session.idle`、`session.error`，吐 `Vec<Out>`。

use std::collections::{HashMap, HashSet};

use meowo_protocol::ipc::ToolKind;
use meowo_protocol::journal::{
    JournalBody, JournalItemState, JournalRole, JournalToolState, JournalTurnState, SubagentLocator,
};
use serde_json::Value;

use crate::acp::timeline::{Assembler, Out, TextItem, TimelineEvent};

const OUTPUT_MAX_CHARS: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PartRole {
    Assistant,
    Reasoning,
    User,
    Tool,
}

pub(crate) struct OpencodeJournal {
    asm: Assembler,
    /// `message_id` → role (`"user"` | `"assistant"`).
    msg_roles: HashMap<String, String>,
    /// `part_id` → 角色（`message.part.delta` 靠它分派增量）。
    part_roles: HashMap<String, PartRole>,
    /// idle 先于 task 终帧时，保留原回合归属，待迟到回执覆盖同一个条目。
    awaiting: HashMap<String, Out>,
    /// 本宿主已乐观写入的 `message_id`（避免 SSE 回显用户消息时重复）。
    echoed_msgs: HashSet<String>,
    /// 最近一条用户消息 id（供 `/undo` 撤回使用）。
    last_user_msg_id: Option<String>,
    /// 回合累计助手正文。
    reply_text: String,
    turn_seq: u32,
    busy: bool,
}

impl OpencodeJournal {
    pub(crate) fn new() -> Self {
        Self {
            asm: Assembler::new("oc"),
            msg_roles: HashMap::new(),
            part_roles: HashMap::new(),
            awaiting: HashMap::new(),
            echoed_msgs: HashSet::new(),
            last_user_msg_id: None,
            reply_text: String::new(),
            turn_seq: 0,
            busy: false,
        }
    }

    pub(crate) fn is_running(&self) -> bool {
        self.busy || self.asm.turn().is_some()
    }

    pub(crate) fn last_reply(&self) -> &str {
        &self.reply_text
    }

    pub(crate) fn last_user_message_id(&self) -> Option<&str> {
        self.last_user_msg_id.as_deref()
    }

    pub(crate) fn on_local_prompt(&mut self, msg_id: &str, text: &str) -> Vec<Out> {
        self.echoed_msgs.insert(msg_id.to_string());
        self.last_user_msg_id = Some(msg_id.to_string());
        vec![Out {
            id: format!("oc:user:{msg_id}"),
            turn_id: self.asm.turn().map(str::to_string),
            body: JournalBody::Message {
                role: JournalRole::User,
                text: text.to_string(),
                state: Some(JournalItemState::Completed),
            },
            now: true,
        }]
    }

    pub(crate) fn on_closed(&mut self, at: i64, state: JournalTurnState) -> Vec<Out> {
        self.busy = false;
        let open_tools = if state == JournalTurnState::Failed {
            JournalToolState::Failed
        } else {
            JournalToolState::Interrupted
        };
        let mut out = self.asm.apply(TimelineEvent::TurnEnd {
            turn: None,
            at,
            state,
            open_tools,
            divider: state == JournalTurnState::Interrupted,
        });
        out.extend(self.awaiting.drain().map(|(_, mut item)| {
            if let JournalBody::ToolCall { state, .. } = &mut item.body {
                *state = open_tools;
            }
            item
        }));
        out
    }

    fn on_idle(&mut self, at: i64) -> (Vec<Out>, bool, Option<String>) {
        let was_active = self.is_running();
        self.busy = false;
        if !was_active {
            return (Vec::new(), false, None);
        }
        // 回合空闲只能确认主回合结束。没有收到终帧的委派沿用原状态，不发布合成的成功回执。
        let out = self.asm.apply(TimelineEvent::TurnEnd {
            turn: None,
            at,
            state: JournalTurnState::Completed,
            open_tools: JournalToolState::Completed,
            divider: false,
        }).into_iter().filter_map(|mut item| {
            if let JournalBody::ToolCall { subagent: Some(_), state, .. } = &mut item.body {
                *state = JournalToolState::Running;
                self.awaiting.insert(item.id.clone(), item);
                None
            } else {
                Some(item)
            }
        }).collect();
        (out, true, None)
    }

    /// 处理一条已过滤为当前会话的 OpenCode SSE 事件，返回 `(日志输出, 回合是否结束, 可选错误原文)`。
    pub(crate) fn on_event(&mut self, ev: &Value, at: i64) -> (Vec<Out>, bool, Option<String>) {
        let kind = ev["type"].as_str().unwrap_or("");
        let props = &ev["properties"];
        match kind {
            "session.status" => self.on_status(&props["status"], at),
            "session.idle" => self.on_idle(at),
            "session.error" => {
                let was_active = self.is_running();
                self.busy = false;
                let msg = extract_error_msg(&props["error"]);
                let mut outs = self.asm.apply(TimelineEvent::Item {
                    id: format!("oc:err:{at}"),
                    body: Box::new(JournalBody::Status {
                        text: msg.clone(),
                        label: Some("回合出错".into()),
                        presentation: "error".into(),
                    }),
                    close: true,
                });
                if was_active {
                    outs.extend(self.asm.apply(TimelineEvent::TurnEnd {
                        turn: None,
                        at,
                        state: JournalTurnState::Failed,
                        open_tools: JournalToolState::Failed,
                        divider: false,
                    }));
                }
                (outs, was_active, Some(msg))
            }
            "message.updated" => {
                if let (Some(id), Some(role)) = (props["info"]["id"].as_str(), props["info"]["role"].as_str()) {
                    self.msg_roles.insert(id.to_string(), role.to_string());
                    if role == "user" {
                        self.last_user_msg_id = Some(id.to_string());
                    }
                }
                (Vec::new(), false, None)
            }
            "message.part.updated" => (self.on_part_updated(&props["part"], at), false, None),
            "message.part.delta" => (self.on_part_delta(props, at), false, None),
            _ => (Vec::new(), false, None),
        }
    }

    fn ensure_turn_open(&mut self, at: i64) -> Vec<Out> {
        if self.asm.turn().is_some() {
            return Vec::new();
        }
        self.turn_seq += 1;
        self.reply_text.clear();
        self.asm.apply(TimelineEvent::TurnOpen { turn: format!("oc-turn-{}", self.turn_seq), at })
    }

    fn on_status(&mut self, status: &Value, at: i64) -> (Vec<Out>, bool, Option<String>) {
        match status["type"].as_str().unwrap_or("") {
            "busy" => {
                self.busy = true;
                (self.ensure_turn_open(at), false, None)
            }
            "idle" => self.on_idle(at),
            "retry" => {
                self.busy = true;
                let mut outs = self.ensure_turn_open(at);
                let attempt = status["attempt"].as_u64().unwrap_or(1);
                let msg = status["message"].as_str().unwrap_or("正在重试");
                outs.extend(self.asm.apply(TimelineEvent::Item {
                    id: format!("oc:retry:{}", self.turn_seq),
                    body: Box::new(JournalBody::Status {
                        text: format!("第 {attempt} 次重试：{msg}"),
                        label: Some("重试".into()),
                        presentation: "retry".into(),
                    }),
                    close: false,
                }));
                (outs, false, None)
            }
            _ => (Vec::new(), false, None),
        }
    }

    fn on_part_updated(&mut self, part: &Value, at: i64) -> Vec<Out> {
        let Some(pid) = part["id"].as_str().filter(|s| !s.is_empty()) else { return Vec::new() };
        let msg_id = part["messageID"].as_str().unwrap_or("");
        let is_user = self.msg_roles.get(msg_id).map(String::as_str) == Some("user");
        let ptype = part["type"].as_str().unwrap_or("");

        match ptype {
            "text" => {
                if part["synthetic"].as_bool() == Some(true) || part["ignored"].as_bool() == Some(true) {
                    return Vec::new();
                }
                let text = part["text"].as_str().unwrap_or("");
                if is_user {
                    self.part_roles.insert(pid.to_string(), PartRole::User);
                    if self.echoed_msgs.contains(msg_id) || text.trim().is_empty() {
                        return Vec::new();
                    }
                    self.echoed_msgs.insert(msg_id.to_string());
                    return self.asm.apply(TimelineEvent::Item {
                        id: format!("oc:user:{msg_id}"),
                        body: Box::new(JournalBody::Message {
                            role: JournalRole::User,
                            text: text.to_string(),
                            state: Some(JournalItemState::Completed),
                        }),
                        close: true,
                    });
                }
                let mut outs = self.ensure_turn_open(at);
                self.part_roles.insert(pid.to_string(), PartRole::Assistant);
                let id = format!("oc:msg:{pid}");
                if part["time"]["end"].is_number() {
                    if !text.is_empty() {
                        self.reply_text = text.to_string();
                    }
                    outs.extend(self.asm.apply(TimelineEvent::TextClose {
                        id,
                        role: JournalRole::Assistant,
                        text: Some(text.to_string()),
                    }));
                } else if !text.is_empty() {
                    self.reply_text = text.to_string();
                    outs.extend(self.asm.apply(TimelineEvent::Item {
                        id,
                        body: Box::new(JournalBody::Message {
                            role: JournalRole::Assistant,
                            text: text.to_string(),
                            state: Some(JournalItemState::Running),
                        }),
                        close: false,
                    }));
                }
                outs
            }
            "reasoning" => {
                let mut outs = self.ensure_turn_open(at);
                self.part_roles.insert(pid.to_string(), PartRole::Reasoning);
                let text = part["text"].as_str().unwrap_or("");
                let id = format!("oc:think:{pid}");
                if part["time"]["end"].is_number() {
                    outs.extend(self.asm.apply(TimelineEvent::TextClose {
                        id,
                        role: JournalRole::Reasoning,
                        text: Some(text.to_string()),
                    }));
                } else if !text.is_empty() {
                    outs.extend(self.asm.apply(TimelineEvent::Item {
                        id,
                        body: Box::new(JournalBody::Message {
                            role: JournalRole::Reasoning,
                            text: text.to_string(),
                            state: Some(JournalItemState::Running),
                        }),
                        close: false,
                    }));
                }
                outs
            }
            "tool" => {
                let id = format!("oc:tool:{pid}");
                let (mut body, close) = parse_tool_part(pid, part);
                if let Some(old) = self.awaiting.get(&id) {
                    if !close {
                        return Vec::new();
                    }
                    let turn_id = old.turn_id.clone();
                    if let (JournalBody::ToolCall { subagent: Some(prev), .. }, JournalBody::ToolCall { subagent: Some(next), .. })
                        = (&old.body, &mut body)
                    {
                        if next.threads.is_empty() { next.threads.clone_from(&prev.threads); }
                        if part["callID"].as_str().is_none_or(str::is_empty) { next.call_id.clone_from(&prev.call_id); }
                    }
                    self.awaiting.remove(&id);
                    return vec![Out { id, turn_id, body, now:true }];
                }
                if self.asm.is_settled(&id) {
                    return Vec::new();
                }
                let mut outs = self.ensure_turn_open(at);
                self.part_roles.insert(pid.to_string(), PartRole::Tool);
                outs.extend(self.asm.apply(TimelineEvent::Item {
                    id,
                    body: Box::new(body),
                    close,
                }));
                outs
            }
            "compaction" => self.asm.apply(TimelineEvent::Item {
                id: format!("oc:compact:{pid}"),
                body: Box::new(JournalBody::Status {
                    text: "已压缩上下文".into(),
                    label: Some("压缩".into()),
                    presentation: "notice".into(),
                }),
                close: true,
            }),
            _ => Vec::new(),
        }
    }

    fn on_part_delta(&mut self, props: &Value, at: i64) -> Vec<Out> {
        let Some(pid) = props["partID"].as_str().filter(|s| !s.is_empty()) else { return Vec::new() };
        let Some(delta) = props["delta"].as_str().filter(|s| !s.is_empty()) else { return Vec::new() };
        let field = props["field"].as_str().unwrap_or("text");
        if field != "text" {
            return Vec::new();
        }
        match self.part_roles.get(pid).copied() {
            Some(PartRole::Assistant) => {
                let mut outs = self.ensure_turn_open(at);
                self.reply_text.push_str(delta);
                outs.extend(self.asm.apply(TimelineEvent::TextDelta {
                    item: TextItem::Named(format!("oc:msg:{pid}")),
                    role: JournalRole::Assistant,
                    text: delta.to_string(),
                }));
                outs
            }
            Some(PartRole::Reasoning) => {
                let mut outs = self.ensure_turn_open(at);
                outs.extend(self.asm.apply(TimelineEvent::TextDelta {
                    item: TextItem::Named(format!("oc:think:{pid}")),
                    role: JournalRole::Reasoning,
                    text: delta.to_string(),
                }));
                outs
            }
            _ => Vec::new(),
        }
    }
}

pub(crate) fn fill_delegation(id: &str, body: &mut JournalBody) {
    let Some(part) = id.strip_prefix("oc:tool:").filter(|p| !p.is_empty()) else { return };
    let JournalBody::ToolCall { name, tool_kind, subagent, .. } = body else { return };
    if *tool_kind == ToolKind::Other && name.eq_ignore_ascii_case("task") {
        *tool_kind = ToolKind::Agent;
        subagent.get_or_insert_with(|| SubagentLocator { call_id: Some(part.to_owned()), threads: vec![] });
    }
}

fn parse_tool_part(pid: &str, part: &Value) -> (JournalBody, bool) {
    let name = part["tool"].as_str().unwrap_or("tool").to_string();
    let st = &part["state"];
    let (kind, detail) = meowo_agent::plugins::opencode::native_tool(&name, &st["input"]);
    let status = st["status"].as_str().unwrap_or("pending");
    let exit_code = meowo_agent::plugins::opencode::tool_exit_code(st);
    let (state, close) = match status {
        "completed" if kind == ToolKind::Run && exit_code.is_some_and(|c| c != 0) => (JournalToolState::Failed, true),
        "completed" => (JournalToolState::Completed, true),
        "error" if st["error"].as_str().is_some_and(meowo_agent::plugins::opencode::tool_aborted) => (JournalToolState::Interrupted, true),
        "error" => (JournalToolState::Failed, true),
        _ => (JournalToolState::Running, false),
    };
    let title = st["title"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| st["input"]["description"].as_str().filter(|s| kind == ToolKind::Agent && !s.trim().is_empty()))
        .map(str::to_string)
        .unwrap_or_else(|| name.clone());
    let input = st
        .get("input")
        .filter(|v| !v.is_null() && !v.as_object().is_some_and(|o| o.is_empty()))
        .map(|v| v.to_string());
    let output = st["output"]
        .as_str()
        .or_else(|| st["error"].as_str())
        .map(|s| s.chars().take(OUTPUT_MAX_CHARS).collect::<String>());
    // 普通工具也可能带有会话元数据，不能把任意 sessionId 当子会话打开。
    let subagent = (kind == ToolKind::Agent).then(|| SubagentLocator {
        call_id: Some(part["callID"].as_str().filter(|s| !s.is_empty()).unwrap_or(pid).to_string()),
        threads: ["sessionId", "sessionID"].iter()
            .filter_map(|k| st["metadata"][*k].as_str().map(str::trim))
            .find(|s| !s.is_empty()).map(str::to_string).into_iter().collect(),
    });
    (
        JournalBody::ToolCall {
            name,
            tool_kind: kind,
            detail,
            title,
            input,
            output,
            state,
            exit_code,
            background: false,
            subagent,
        },
        close,
    )
}

fn extract_error_msg(err: &Value) -> String {
    err["data"]["message"]
        .as_str()
        .or_else(|| err["message"].as_str())
        .or_else(|| err["name"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("回合出错")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn command_parity_nonzero_exit_is_not_success() {
        for metadata in [json!({"exit":7}), json!({"exitCode":7})] {
            for (status, expected) in [("running", JournalToolState::Running), ("completed", JournalToolState::Failed),
                                       ("error", JournalToolState::Interrupted)] {
                let (body, _) = parse_tool_part("p", &json!({"tool":"bash","state":{"input":{"command":"exit 7"},
                    "status":status,"metadata":metadata,"error":"Tool execution aborted"}}));
                assert!(matches!(body, JournalBody::ToolCall { state, exit_code: Some(7), .. } if state == expected));
            }
        }
    }

    #[test]
    fn opencode_native_tools_keep_the_terminal_details_in_chat() {
        use meowo_protocol::ipc::ToolDetail;
        // OpenCode 1.19.6 本机模拟模型产生的五个 part。非零退出也会带 completed。
        let body = |name: &str, input: Value, exit: Option<i64>| {
            parse_tool_part("p", &json!({"tool":name, "state":{"status":"completed","input":input,"metadata":{"exit":exit}}})).0
        };
        let file = "C:/demo/generated.txt";
        let write = body("write", json!({"filePath":file,"content":"FIRST_LINE"}), None);
        assert!(matches!(write, JournalBody::ToolCall { tool_kind: ToolKind::Write,
            detail: Some(ToolDetail::Write { path, content, lines: 1, .. }), .. } if path==file && content=="FIRST_LINE"));
        let read = body("read", json!({"filePath":file}), None);
        assert!(matches!(read, JournalBody::ToolCall { detail: Some(ToolDetail::Read { path, .. }), .. } if path==file));
        let edit = body("edit", json!({"filePath":file,"oldString":"FIRST_LINE","newString":"SECOND_LINE"}), None);
        assert!(matches!(edit, JournalBody::ToolCall { detail: Some(ToolDetail::Edit { old, new, .. }), .. }
            if old=="FIRST_LINE" && new=="SECOND_LINE"));
        for (cmd, code) in [("echo MEOWO_TOOL_PROBE", 0), ("exit 7", 7)] {
            let run = body("bash", json!({"command":cmd}), Some(code));
            assert!(matches!(run, JournalBody::ToolCall { detail: Some(ToolDetail::Command { command, .. }), exit_code: Some(c), .. }
                if command==cmd && c==code));
        }
        let unknown = body("custom", json!({"command":"ignore"}), None);
        assert!(matches!(unknown, JournalBody::ToolCall { detail: None, tool_kind: ToolKind::Other, .. }));
    }

    #[test]
    fn delegation_abort_and_late_receipts_keep_the_original_turn() {
        let event = |status:&str, error:&str| json!({"type":"message.part.updated","properties":{"part":{
            "id":"p", "type":"tool","tool":"task","callID":"a",
            "state":{"status":status,"error":error,"metadata":{"sessionId":"child"}}
        }}});
        for idle in [None, Some("session.idle"), Some("session.status")] {
            let mut j = OpencodeJournal::new();
            j.on_event(&event("running",""), 1);
            if let Some(kind) = idle {
                let (out,_,_) = j.on_event(&json!({"type":kind,"properties":{"status":{"type":"idle"}}}), 2);
                assert!(!out.iter().any(|o| matches!(o.body, JournalBody::ToolCall {state:JournalToolState::Completed,..})));
            }
            let error = if idle.is_none() {"Tool execution aborted"} else {"failed"};
            let expected = if idle.is_none() {JournalToolState::Interrupted} else {JournalToolState::Failed};
            let (out,_,_) = j.on_event(&event("error",error), 3);
            assert!(out.iter().any(|o| o.turn_id.as_deref()==Some("oc-turn-1") &&
                matches!(o.body, JournalBody::ToolCall {state,..} if state==expected)));
            assert!(j.on_event(&event("error",error), 4).0.is_empty());
            assert_eq!(j.is_running(),idle.is_none());
        }
    }

    #[test]
    fn streams_busy_reasoning_tool_reply_and_idle_cleanly() {
        let mut j = OpencodeJournal::new();
        let local = j.on_local_prompt("msg_1", "检查一下");
        assert_eq!(local.len(), 1);

        let (o1, ended, err) = j.on_event(&json!({"type": "session.status", "properties": {"status": {"type": "busy"}}}), 10);
        assert!(!ended && err.is_none() && j.is_running());
        assert!(o1.iter().any(|o| matches!(o.body, JournalBody::Turn { state: JournalTurnState::Running, .. })));

        // 用户消息 SSE 回显应去重
        j.on_event(&json!({"type": "message.updated", "properties": {"info": {"id": "msg_1", "role": "user"}}}), 11);
        let (dup, _, _) = j.on_event(
            &json!({"type": "message.part.updated", "properties": {"part": {"id": "prt_u", "messageID": "msg_1", "type": "text", "text": "检查一下"}}}),
            12,
        );
        assert!(dup.is_empty());

        // 助手回复增量 + 工具调用 + idle
        j.on_event(&json!({"type": "message.updated", "properties": {"info": {"id": "msg_2", "role": "assistant"}}}), 13);
        j.on_event(
            &json!({"type": "message.part.updated", "properties": {"part": {"id": "prt_a", "messageID": "msg_2", "type": "text", "text": ""}}}),
            14,
        );
        let (d, _, _) = j.on_event(
            &json!({"type": "message.part.delta", "properties": {"partID": "prt_a", "field": "text", "delta": "好了"}}),
            15,
        );
        assert!(matches!(&d[0].body, JournalBody::Message { role: JournalRole::Assistant, text, .. } if text == "好了"));

        let (t, _, _) = j.on_event(
            &json!({"type": "message.part.updated", "properties": {"part": {"id": "prt_t", "messageID": "msg_2", "type": "tool", "callID": "c1", "tool": "bash", "state": {"status": "completed", "title": "ls", "output": "ok", "metadata": {"exit": 0}}}}}),
            16,
        );
        assert!(matches!(&t[0].body, JournalBody::ToolCall { state: JournalToolState::Completed, exit_code: Some(0), .. }));

        let (done, ended, _) = j.on_event(&json!({"type": "session.idle", "properties": {}}), 20);
        assert!(ended && !j.is_running());
        assert_eq!(j.last_reply(), "好了");
        assert!(done.iter().any(|o| matches!(o.body, JournalBody::Turn { state: JournalTurnState::Completed, .. })));
    }

    #[test]
    fn part_updated_initial_text_then_delta_close_and_idle_preserves_full_text() {
        let mut j = OpencodeJournal::new();
        j.on_event(&json!({"type": "session.status", "properties": {"status": {"type": "busy"}}}), 1);
        j.on_event(&json!({"type": "message.updated", "properties": {"info": {"id": "msg_2", "role": "assistant"}}}), 2);

        // 先通过 message.part.updated 收到初始片段（无 time.end），再通过 delta 续写。
        let (init, _, _) = j.on_event(
            &json!({"type": "message.part.updated", "properties": {"part": {"id": "prt_a", "messageID": "msg_2", "type": "text", "text": "Hello"}}}),
            3,
        );
        assert!(matches!(&init[0].body, JournalBody::Message { role: JournalRole::Assistant, text, state: Some(JournalItemState::Running) } if text == "Hello"));

        let (delta, _, _) = j.on_event(
            &json!({"type": "message.part.delta", "properties": {"partID": "prt_a", "field": "text", "delta": " world"}}),
            4,
        );
        assert!(matches!(&delta[0].body, JournalBody::Message { role: JournalRole::Assistant, text, state: Some(JournalItemState::Running) } if text == "Hello world"));

        let (closed, _, _) = j.on_event(
            &json!({"type": "message.part.updated", "properties": {"part": {"id": "prt_a", "messageID": "msg_2", "type": "text", "text": "Hello world", "time": {"start": 3, "end": 5}}}}),
            5,
        );
        assert!(matches!(&closed[0].body, JournalBody::Message { role: JournalRole::Assistant, text, state: Some(JournalItemState::Completed) } if text == "Hello world"));

        // 思考条目走同样路径：先初始片段，再带 time.end 关闭。
        j.on_event(
            &json!({"type": "message.part.updated", "properties": {"part": {"id": "prt_r", "messageID": "msg_2", "type": "reasoning", "text": "先看"}}}),
            6,
        );
        let (r_closed, _, _) = j.on_event(
            &json!({"type": "message.part.updated", "properties": {"part": {"id": "prt_r", "messageID": "msg_2", "type": "reasoning", "text": "先看再改", "time": {"start": 6, "end": 7}}}}),
            7,
        );
        assert!(matches!(&r_closed[0].body, JournalBody::Message { role: JournalRole::Reasoning, text, state: Some(JournalItemState::Completed) } if text == "先看再改"));

        let (idle_outs, ended, _) = j.on_event(&json!({"type": "session.idle", "properties": {}}), 8);
        assert!(ended);
        assert_eq!(j.last_reply(), "Hello world");
        assert!(
            !idle_outs.iter().any(|o| matches!(o.body, JournalBody::Message { .. })),
            "session.idle 不应再回写旧的 Hello / 先看 快照: {idle_outs:?}"
        );
    }

    #[test]
    fn duplicate_idle_and_error_events_only_end_turn_once() {
        let mut j = OpencodeJournal::new();

        // 空闲状态下收到多余 session.idle 不应报告结束。
        let (idle0, ended0, _) = j.on_event(&json!({"type": "session.idle", "properties": {}}), 1);
        assert!(!ended0 && idle0.is_empty());

        // 第一轮：busy → status(idle) → trailing session.idle，只应结束一次。
        j.on_event(&json!({"type": "session.status", "properties": {"status": {"type": "busy"}}}), 10);
        let (_, ended1, _) = j.on_event(&json!({"type": "session.status", "properties": {"status": {"type": "idle"}}}), 11);
        assert!(ended1 && !j.is_running());
        let (dup_outs, ended_dup, _) = j.on_event(&json!({"type": "session.idle", "properties": {}}), 12);
        assert!(!ended_dup && dup_outs.is_empty());

        // 第二轮：busy → session.error → status(idle) → session.idle，也只应结束一次。
        j.on_event(&json!({"type": "session.status", "properties": {"status": {"type": "busy"}}}), 20);
        let (_, ended_err, err_msg) = j.on_event(&json!({"type": "session.error", "properties": {"error": {"message": "boom"}}}), 21);
        assert!(ended_err && err_msg.as_deref() == Some("boom") && !j.is_running());
        let (_, ended_after_err1, _) = j.on_event(&json!({"type": "session.status", "properties": {"status": {"type": "idle"}}}), 22);
        let (_, ended_after_err2, _) = j.on_event(&json!({"type": "session.idle", "properties": {}}), 23);
        assert!(!ended_after_err1 && !ended_after_err2);
    }
}

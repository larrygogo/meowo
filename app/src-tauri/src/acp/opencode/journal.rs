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
        self.asm.apply(TimelineEvent::TurnEnd {
            turn: None,
            at,
            state,
            open_tools,
            divider: state == JournalTurnState::Interrupted,
        })
    }

    /// 处理一条已过滤为当前会话的 OpenCode SSE 事件，返回 `(日志输出, 回合是否结束, 可选错误原文)`。
    pub(crate) fn on_event(&mut self, ev: &Value, at: i64) -> (Vec<Out>, bool, Option<String>) {
        let kind = ev["type"].as_str().unwrap_or("");
        let props = &ev["properties"];
        match kind {
            "session.status" => self.on_status(&props["status"], at),
            "session.idle" => {
                self.busy = false;
                let outs = self.asm.apply(TimelineEvent::TurnEnd {
                    turn: None,
                    at,
                    state: JournalTurnState::Completed,
                    open_tools: JournalToolState::Completed,
                    divider: false,
                });
                (outs, true, None)
            }
            "session.error" => {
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
                outs.extend(self.asm.apply(TimelineEvent::TurnEnd {
                    turn: None,
                    at,
                    state: JournalTurnState::Failed,
                    open_tools: JournalToolState::Failed,
                    divider: false,
                }));
                (outs, true, Some(msg))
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
            "idle" => {
                self.busy = false;
                let outs = self.asm.apply(TimelineEvent::TurnEnd {
                    turn: None,
                    at,
                    state: JournalTurnState::Completed,
                    open_tools: JournalToolState::Completed,
                    divider: false,
                });
                (outs, true, None)
            }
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
                let mut outs = self.ensure_turn_open(at);
                self.part_roles.insert(pid.to_string(), PartRole::Tool);
                let (body, close) = parse_tool_part(pid, part);
                outs.extend(self.asm.apply(TimelineEvent::Item {
                    id: format!("oc:tool:{pid}"),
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

fn parse_tool_part(pid: &str, part: &Value) -> (JournalBody, bool) {
    let name = part["tool"].as_str().unwrap_or("tool").to_string();
    let kind = match name.to_ascii_lowercase().as_str() {
        "bash" | "shell" | "execute" => ToolKind::Run,
        "read" | "read_file" => ToolKind::Read,
        "edit" | "write" | "patch" | "apply_patch" => ToolKind::Edit,
        "glob" | "grep" | "search" => ToolKind::Search,
        "webfetch" | "websearch" => ToolKind::Web,
        _ => ToolKind::Other,
    };
    let st = &part["state"];
    let status = st["status"].as_str().unwrap_or("pending");
    let (state, close) = match status {
        "completed" => (JournalToolState::Completed, true),
        "error" => (JournalToolState::Failed, true),
        _ => (JournalToolState::Running, false),
    };
    let title = st["title"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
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
    let exit_code = st["metadata"]["exit"].as_i64().or_else(|| st["metadata"]["exitCode"].as_i64());
    let subagent = st["metadata"]["sessionId"]
        .as_str()
        .or_else(|| st["metadata"]["sessionID"].as_str())
        .filter(|s| !s.is_empty())
        .map(|sid| SubagentLocator {
            call_id: Some(part["callID"].as_str().unwrap_or(pid).to_string()),
            threads: vec![sid.to_string()],
        });
    (
        JournalBody::ToolCall {
            name,
            tool_kind: kind,
            detail: None,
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
}

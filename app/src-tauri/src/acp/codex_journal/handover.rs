//! Codex 0.179 实测，宿主交接和用户停止都收到 interrupted。只认这次工具请求对应的
//! 普通线程、回合和停止确认。底层回合与未完成工具的收尾不变，单独记录交接的结果。
use super::*;

pub(super) struct Handover {
    thread: String,
    turn: String,
    request: String,
    confirmed: bool,
    cancelled: bool,
    expired: bool,
}

impl Handover {
    fn row(&self, presentation: &str) -> Out {
        Out {
            id: format!("delegation:{}", self.request),
            turn_id: Some(self.turn.clone()),
            body: JournalBody::Status {
                text: String::new(),
                label: None,
                presentation: presentation.into(),
            },
            now: self.confirmed,
        }
    }
}

impl CodexJournal {
    pub(crate) fn begin_handover(&mut self, thread: &str, turn: &str, request: &str) -> bool {
        if self.asm.turn() != Some(turn)
            || self.cancelled_turn.as_deref() == Some(turn)
            || self
                .handover
                .as_ref()
                .is_some_and(|h| !h.expired || h.turn == turn)
        {
            return false;
        }
        self.handover = Some(Handover {
            thread: thread.into(),
            turn: turn.into(),
            request: request.into(),
            confirmed: false,
            cancelled: false,
            expired: false,
        });
        true
    }

    pub(crate) fn user_interrupt(&mut self, turn: Option<&str>) {
        if let Some(turn) = turn {
            self.cancelled_turn = Some(turn.into());
        }
        if let Some(h) = &mut self.handover {
            if turn.is_none_or(|id| id == h.turn) {
                h.cancelled = true;
            }
        }
    }

    pub(crate) fn handover_ready(&self, request: &str) -> bool {
        self.handover
            .as_ref()
            .is_some_and(|h| h.request == request && h.confirmed && !h.cancelled && !h.expired)
    }

    pub(crate) fn handover_cancelled(&self, turn: &str) -> bool {
        // 用户可能在工具请求已排队、宿主还没登记交接时就按了停止。
        self.cancelled_turn.as_deref() == Some(turn)
            || self
                .handover
                .as_ref()
                .is_some_and(|h| h.turn == turn && h.cancelled)
    }

    pub(super) fn confirm_handover(&mut self, params: &Value) -> Option<Out> {
        let h = self.handover.as_mut()?;
        if h.cancelled
            || h.confirmed
            || params["threadId"] != h.thread
            || params["turn"]["id"] != h.turn
            || params["turn"]["status"] != "interrupted"
            || self.asm.turn() != Some(h.turn.as_str())
        {
            return None;
        }
        let row = h.row(if h.expired {
            "delegationFailed"
        } else {
            "delegationUnconfirmed"
        });
        h.confirmed = true;
        Some(row)
    }

    pub(crate) fn finish_handover(&mut self, request: &str, presentation: &str) -> Option<Out> {
        let h = self.handover.as_mut().filter(|h| h.request == request)?;
        if !h.confirmed {
            // RPC 超时后仍可能收到迟到的停止通知。它不能重启交接，也不是用户停止。
            h.expired = true;
            return None;
        }
        let row = h.row(if h.cancelled && presentation == "delegationFailed" {
            "interrupted"
        } else {
            presentation
        });
        self.handover = None;
        Some(row)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn started() -> CodexJournal {
        let mut j = CodexJournal::default();
        j.on(
            "turn/started",
            &json!({"threadId":"main","turn":{"id":"t"}}),
            1,
        );
        j.on("item/started", &json!({"item":{"type":"commandExecution","id":"x","command":"ls","status":"inProgress"}}), 2);
        j
    }

    fn completed(j: &mut CodexJournal, thread: &str, turn: &str, status: &str) -> Vec<Out> {
        j.on(
            "turn/completed",
            &json!({"threadId":thread,"turn":{"id":turn,"status":status}}),
            3,
        )
    }

    fn divider(out: &[Out]) -> &str {
        out.iter()
            .find_map(|row| match &row.body {
                JournalBody::Status { presentation, .. } => Some(presentation.as_str()),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn delegation_handover_preserves_turn_and_tool_stop_but_replaces_only_its_divider() {
        for result in [
            "delegated",
            "reassigned",
            "delegationFailed",
            "delegationUnconfirmed",
        ] {
            let mut j = started();
            assert!(j.begin_handover("main", "t", "tool-t-call"));
            assert!(!j.handover_ready("tool-t-call"));
            let out = completed(&mut j, "main", "t", "interrupted");
            assert_eq!(divider(&out), "delegationUnconfirmed");
            assert!(out.iter().any(|row| matches!(
                row.body,
                JournalBody::Turn {
                    state: JournalTurnState::Interrupted,
                    ..
                }
            )));
            assert!(out.iter().any(|row| matches!(
                row.body,
                JournalBody::ToolCall {
                    state: JournalToolState::Interrupted,
                    ..
                }
            )));
            assert!(j.handover_ready("tool-t-call"));
            assert!(!j.handover_ready("other"));
            assert!(j.finish_handover("other", result).is_none());
            let update = j.finish_handover("tool-t-call", result).unwrap();
            assert!(update.now && update.turn_id.as_deref() == Some("t"));
            assert!(out.iter().any(|item| item.id == update.id));
            assert_eq!(divider(&[update]), result);
            assert!(j.finish_handover("tool-t-call", result).is_none());
        }
    }

    #[test]
    fn delegation_handover_rejects_wrong_turn_thread_or_outcome_and_late_confirmations() {
        for (thread, turn, status) in [
            ("worker", "t", "interrupted"),
            ("main", "old", "interrupted"),
            ("main", "t", "failed"),
            ("main", "t", "completed"),
        ] {
            let mut j = started();
            assert!(j.begin_handover("main", "t", "req"));
            completed(&mut j, thread, turn, status);
            assert!(!j.handover_ready("req"));
        }
        let mut j = started();
        assert!(j.begin_handover("main", "t", "req"));
        assert!(j.finish_handover("req", "delegationFailed").is_none());
        assert_eq!(
            divider(&completed(&mut j, "main", "t", "interrupted")),
            "delegationFailed"
        );
        assert!(!j.handover_ready("req"));
    }

    #[test]
    fn delegation_handover_user_interrupt_wins_before_and_during_transition() {
        let mut j = started();
        j.user_interrupt(Some("t"));
        assert!(!j.begin_handover("main", "t", "req"));
        assert!(j.handover_cancelled("t"));
        assert!(!j.handover_cancelled("next"));
        assert_eq!(
            divider(&completed(&mut j, "main", "t", "interrupted")),
            "interrupted"
        );
        let mut j = started();
        assert!(j.begin_handover("main", "t", "req"));
        j.user_interrupt(Some("t"));
        assert_eq!(
            divider(&completed(&mut j, "main", "t", "interrupted")),
            "interrupted"
        );
        assert!(!j.handover_ready("req"));
        let mut j = started();
        assert!(j.begin_handover("main", "t", "req"));
        completed(&mut j, "main", "t", "interrupted");
        j.user_interrupt(None);
        assert!(!j.handover_ready("req"));
        let update = j.finish_handover("req", "delegationFailed").unwrap();
        assert_eq!(divider(&[update]), "interrupted");
    }
}

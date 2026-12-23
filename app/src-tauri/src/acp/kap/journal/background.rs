//! Kimi 2.10.1 在启动回执之前下发 task。只有 detached=true 的主线程任务才跨回合。
//! item.ended 只确认启动成功，task 的 ended 才是后台进程或子任务的结局。
use super::{JournalBody, JournalToolState, KimiJournal, Out, TimelineEvent, ToolKind, Value};

impl KimiJournal {
    pub(super) fn on_task(&mut self, frame: &Value) -> Vec<Out> {
        if frame["agent_id"] != "main" || frame["detached"] != true {
            return Vec::new();
        }
        let kind = match frame["kind"].as_str() {
            Some("shell") => ToolKind::Run,
            Some("subagent") => ToolKind::Agent,
            _ => return Vec::new(),
        };
        let (Some(task), Some(call)) = (
            frame["task_id"].as_str(),
            frame["parent_tool_call_id"].as_str(),
        ) else {
            return Vec::new();
        };
        if task.is_empty() || call.is_empty() {
            return Vec::new();
        }
        let id = format!("kap:tool:{call}");
        if frame["status"] == "ended" {
            let Some(row) = self.detached.get(task) else {
                return Vec::new();
            };
            if row.id != id
                || !matches!(row.body, JournalBody::ToolCall { tool_kind, .. } if tool_kind == kind)
            {
                return Vec::new();
            }
            let state = match frame["outcome"].as_str() {
                Some("completed") => JournalToolState::Completed,
                Some("failed") => JournalToolState::Failed,
                _ => JournalToolState::Interrupted,
            };
            return self
                .detached
                .remove(task)
                .map(|row| finish(row, state))
                .into_iter()
                .collect();
        }
        if frame["status"] != "running"
            || self.detached.contains_key(task)
            || self.asm.is_settled(&id)
        {
            return Vec::new();
        }
        let Some(snap) = self.tools.get(call) else {
            return Vec::new();
        };
        // AgentSwarm 的多条分支共用一个工具调用，单条分支的结束不能代表整组完成。
        if snap.kind != kind
            || (kind == ToolKind::Agent && !snap.name.eq_ignore_ascii_case("Agent"))
        {
            return Vec::new();
        }
        let mut body = snap.body();
        if let JournalBody::ToolCall {
            background,
            subagent,
            ..
        } = &mut body
        {
            *background = true;
            if let (Some(loc), Some(child)) = (subagent, frame["child_agent_id"].as_str()) {
                if loc.threads.is_empty() && !child.is_empty() {
                    loc.threads.push(child.to_owned());
                }
            }
        }
        let rows = self.asm.apply(TimelineEvent::Item {
            id: id.clone(),
            body: Box::new(body),
            close: false,
        });
        if let Some(row) = rows.iter().find(|r| r.id == id) {
            self.detached.insert(task.to_owned(), row.clone());
            self.tools.remove(call);
            self.asm.detach(&id);
        }
        rows
    }
}

pub(super) fn finish(mut row: Out, end: JournalToolState) -> Out {
    if let JournalBody::ToolCall {
        state, background, ..
    } = &mut row.body
    {
        *state = end;
        *background = false;
    }
    row.now = true;
    row
}

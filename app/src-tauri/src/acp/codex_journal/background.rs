//! Codex 0.179.0 的命令可以活过回合（包括被中断的回合）。短命令也有 processId，
//! 运行期间也在 backgroundTerminals 清单里。只认同一条命令的终端交互或回合结束后的在跑清单。

use super::{done_state, item_body, s, CodexJournal, HashMap, JournalBody, JournalToolState, Out, Value};

pub(super) struct Command {
    turn: String,
    item_id: String,
    process: Option<String>,
    body: JournalBody,
}

impl Command {
    fn accepts(&self, process: &str) -> bool {
        !process.is_empty() && self.process.as_deref().is_none_or(|id| id == process)
    }

    fn confirmed(&self) -> bool {
        matches!(self.body, JournalBody::ToolCall { background: true, .. })
    }

    fn confirm(&mut self, process: &str) {
        self.process = Some(process.to_string());
        if let JournalBody::ToolCall { background, .. } = &mut self.body {
            *background = true;
        }
    }

    fn snapshot(&self, id: &str, now: bool) -> Out {
        Out { id: id.to_string(), turn_id: Some(self.turn.clone()), body: self.body.clone(), now }
    }

    fn interrupt(&mut self, id: &str) -> Out {
        if let JournalBody::ToolCall { state, background, .. } = &mut self.body {
            *state = JournalToolState::Interrupted;
            *background = false;
        }
        self.snapshot(id, true)
    }
}

impl CodexJournal {
    fn detach_command(&mut self, turn: &str, item_id: &str, process: Option<&str>) -> Option<Out> {
        let item = self.started.get(item_id)?;
        let id = self.key(item_id);
        if self.asm.turn() != Some(turn) || self.asm.is_settled(&id) || item["type"] != "commandExecution" {
            return None;
        }
        let stream = self.streams.get(item_id).map(|(_, t)| t.as_str());
        let mut command = Command {
            turn: turn.to_string(),
            item_id: item_id.to_string(),
            process: s(item, "processId").map(str::to_string),
            body: item_body(item, stream, false)?,
        };
        if let Some(pid) = process {
            if !command.accepts(pid) {
                return None;
            }
            command.confirm(pid);
        }
        self.asm.detach(&id);
        self.streams.remove(item_id);
        self.started.remove(item_id);
        let out = process.map(|_| command.snapshot(&id, false));
        self.commands.insert(id, command);
        out
    }

    /// 已结束回合的候选命令先保留原状态，等宿主核对；没有信号的老版本仍按原规则收尾。
    pub(super) fn keep_open_commands(&mut self, turn: &str) {
        let pending: Vec<_> = self
            .started
            .iter()
            .filter(|(_, item)| {
                item["type"] == "commandExecution"
                    && item["status"] == "inProgress"
                    && matches!(s(item, "source"), Some("agent" | "unifiedExecStartup"))
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in pending {
            self.detach_command(turn, &id, None);
        }
    }

    pub(crate) fn needs_terminal_list(&self, turn: &str) -> bool {
        self.commands.values().any(|c| c.turn == turn && !c.confirmed())
    }

    /// 清单只有 itemId 和 processId，限本次查询的原回合。查询期间已收到退出或交互的条目不再动。
    pub(crate) fn reconcile_terminals(&mut self, turn: &str, terminals: &HashMap<String, String>) -> Vec<Out> {
        let mut out = Vec::new();
        self.commands.retain(|id, command| {
            if command.turn != turn || command.confirmed() {
                return true;
            }
            if let Some(pid) = terminals.get(&command.item_id).filter(|pid| command.accepts(pid)) {
                command.confirm(pid);
                out.push(command.snapshot(id, false));
                true
            } else {
                // 没有可信的存活或退出信号，按失去跟踪收尾，不能无限转圈或报成功。
                self.awaiting_exit.insert(id.clone(), command.process.take());
                out.push(command.interrupt(id));
                false
            }
        });
        self.awaiting_exit.retain(|id, _| self.asm.is_settled(id));
        out
    }

    pub(super) fn interrupt_commands(&mut self) -> Vec<Out> {
        self.awaiting_exit.clear();
        self.commands.drain().map(|(id, mut c)| c.interrupt(&id)).collect()
    }

    /// None 交给普通前台流程；已转入后台的行始终用启动时的键，不能让迟到的输出串进新回合。
    pub(super) fn command_event(&mut self, method: &str, params: &Value) -> Option<Vec<Out>> {
        let item = &params["item"];
        let item_id = match method {
            "item/commandExecution/terminalInteraction" | "item/commandExecution/outputDelta" => s(params, "itemId")?,
            "item/started" | "item/completed" if item["type"] == "commandExecution" => s(item, "id")?,
            _ => return None,
        };
        let turn = s(params, "turnId")?;
        let id = format!("codex:{turn}:{item_id}");
        if method == "item/commandExecution/terminalInteraction" {
            let pid = s(params, "processId")?;
            if let Some(c) = self.commands.get_mut(&id) {
                if c.confirmed() || !c.accepts(pid) {
                    return Some(Vec::new());
                }
                c.confirm(pid);
                return Some(vec![c.snapshot(&id, false)]);
            }
            return Some(self.detach_command(turn, item_id, Some(pid)).into_iter().collect());
        }
        let Some(command) = self.commands.get_mut(&id) else {
            if method == "item/completed"
                && self
                    .awaiting_exit
                    .get(&id)
                    .is_some_and(|expected| expected.as_deref().is_none_or(|pid| s(item, "processId") == Some(pid)))
            {
                self.awaiting_exit.remove(&id);
                let body = item_body(item, None, true)?;
                return Some(vec![Out { id, turn_id: Some(turn.to_string()), body, now: true }]);
            }
            return (self.asm.turn() != Some(turn) || self.asm.is_settled(&id)).then(Vec::new);
        };
        match method {
            "item/commandExecution/outputDelta" => {
                if let JournalBody::ToolCall { output, .. } = &mut command.body {
                    output.get_or_insert_with(String::new).push_str(params["delta"].as_str().unwrap_or_default());
                }
                Some(vec![command.snapshot(&id, false)])
            }
            "item/completed" => {
                if s(item, "processId").is_some_and(|pid| !command.accepts(pid)) {
                    return Some(Vec::new());
                }
                if let JournalBody::ToolCall { state, output, exit_code, background, .. } = &mut command.body {
                    *state = done_state(item, true);
                    *background = false;
                    *exit_code = item["exitCode"].as_i64();
                    if let Some(full) = s(item, "aggregatedOutput").or_else(|| s(item, "aggregated_output")) {
                        *output = Some(full.to_string());
                    }
                }
                let out = command.snapshot(&id, true);
                self.commands.remove(&id);
                Some(vec![out])
            }
            _ => Some(Vec::new()),
        }
    }
}

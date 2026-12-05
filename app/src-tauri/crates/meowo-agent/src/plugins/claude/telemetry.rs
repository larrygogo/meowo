//! claude 的会话遥测：Stop 正文来自 hook 负载，标题与重命名回写走 transcript。
//! 上下文占用不在此——claude 经 statusline 上报（见 meowo-reporter 的 `statusline`）。

use crate::caps::{HookContext, StopOutputs, TelemetryCap};
use crate::transcript::TranscriptSpec;

use super::transcript::{self as ct, CLAUDE_TRANSCRIPT};

pub struct ClaudeTelemetry;
pub static TELEMETRY: ClaudeTelemetry = ClaudeTelemetry;

impl TelemetryCap for ClaudeTelemetry {
    fn stop_outputs(&self, ctx: &HookContext) -> StopOutputs {
        // Claude 的 Stop hook 直接带 AI 正文；模型走 statusline（不在此处）。
        StopOutputs {
            last_ai: ctx.last_assistant_message.map(str::to_string),
            model: None,
            effort: None,
        }
    }

    fn transcript(&self) -> Option<&'static dyn TranscriptSpec> {
        Some(&CLAUDE_TRANSCRIPT)
    }

    fn resolves_transcript_title(&self) -> bool {
        true
    }

    fn write_rename(&self, session_id: &str, cwd: Option<&str>, title: &str) -> bool {
        write_custom_title(session_id, cwd, title)
    }

    /// Stop hook 的 `background_tasks`：CLI 自己任务表里还在跑 / 排队 / 转后台的项，什么都没有时是
    /// 空数组（字段说明原文见 cli_text.rs 的 record:stop-hook-background-tasks）。每项 id 即任务 id，
    /// 与 task-notification 的 task-id、transcript 启动回执里的 agentId / shell id 同值。
    /// 子代理自己的 Stop（带 agent_id）不算：那是子代理的清单，不是主会话的。
    fn stop_background_inventory(
        &self,
        payload: &serde_json::Value,
    ) -> Option<(String, std::collections::HashSet<String>)> {
        if payload.get("hook_event_name").and_then(|x| x.as_str()) != Some("Stop") {
            return None;
        }
        if payload.get("agent_id").and_then(|x| x.as_str()).is_some_and(|s| !s.is_empty()) {
            return None;
        }
        let session_id = payload.get("session_id").and_then(|x| x.as_str()).filter(|s| !s.is_empty())?;
        let tasks = payload.get("background_tasks")?.as_array()?;
        let in_flight = tasks
            .iter()
            .filter(|task| !task.get("status").and_then(|x| x.as_str()).is_some_and(is_terminal_task_status))
            .filter_map(|task| task.get("id").and_then(|x| x.as_str()))
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .collect();
        Some((session_id.to_string(), in_flight))
    }
}

/// 明确的终态。CLI 只报在途项（2.1.337 程序文件里构造清单前先按「在途」过滤），这里再挡一道：
/// 哪天它连已结束的也报进来，带终态的不算在跑。
fn is_terminal_task_status(status: &str) -> bool {
    matches!(
        status.trim().to_ascii_lowercase().as_str(),
        "completed" | "complete" | "done" | "finished" | "success" | "succeeded" | "failed" | "error"
            | "killed" | "stopped" | "cancelled" | "canceled" | "aborted" | "terminated" | "exited"
            | "timed_out" | "expired"
    )
}

/// 往会话 transcript 追加一条 custom-title 记录（与 Claude Code `/rename` 写入格式一致），
/// 使 `claude --resume` 列表与贴纸都显示新名。定位失败/打开失败/写失败返回 false。
/// session_id 已由命令层校验为安全形态（无路径分隔符/穿越），此处直接拼路径。
fn write_custom_title(session_id: &str, cwd: Option<&str>, title: &str) -> bool {
    use std::io::Write;
    // reconstruct 的 Some ⇒ 文件存在，无需再 filter(exists)。
    let Some(path) = CLAUDE_TRANSCRIPT
        .resolve_cwd(cwd, session_id)
        .and_then(|c| ct::reconstruct_transcript_path(&c, session_id))
        .or_else(|| ct::find_transcript_by_session(session_id))
    else {
        return false;
    };
    let record = serde_json::json!({
        "type": "custom-title",
        "customTitle": title,
        "sessionId": session_id,
    });
    let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(&path) else {
        return false;
    };
    // 先缓冲成完整一行再一次性 write_all：该 transcript 同时被运行中的 claude 进程追加。
    //
    // 保证不撕裂的**不是**「单次 write」，而是 `O_APPEND`（上面 `.append(true)`）——它让每一次
    // write 系统调用都是「原子地定位到末尾再写入」。于是即便 write_all 因短写循环了多次，每次
    // 底层 write 仍各自原子，最坏也只是插在对方两行**之间**，绝不会插进对方**一行的中间**。
    // （`writeln!(f, "{record}")` 则相反：它经 Display 把一行拆成多次小块写，每块之间都是别人
    // 可趁虚而入的窗口，两边的行都会被撕成非法 JSON。故必须先拼成整行再一次交出去。）
    let mut line = record.to_string();
    line.push('\n');
    f.write_all(line.as_bytes()).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn stop_background_inventory_reads_only_main_stop() {
        let inv = |payload: serde_json::Value| TELEMETRY.stop_background_inventory(&payload);
        // 字段形态取自 CC 2.1.337 程序文件里构造清单的函数：id/type/status/description，
        // 后台命令另带 command，子代理另带 agent_type。
        let (sid, ids) = inv(serde_json::json!({
            "hook_event_name": "Stop",
            "session_id": "s1",
            "background_tasks": [
                {"id": "a6e19629d0552878c", "type": "local_agent", "status": "running", "agent_type": "general-purpose"},
                {"id": "baxnnnlvr", "type": "local_bash", "status": "running", "command": "gh run watch"},
                {"id": "bdone0000", "type": "local_bash", "status": "completed"},
            ],
        }))
        .unwrap();
        assert_eq!(sid, "s1");
        assert_eq!(ids, HashSet::from(["a6e19629d0552878c".to_string(), "baxnnnlvr".to_string()]));

        // 空数组是「什么都不在跑」，要报出来。
        let empty = inv(serde_json::json!({"hook_event_name": "Stop", "session_id": "s1", "background_tasks": []}));
        assert!(empty.unwrap().1.is_empty());

        // 没带字段（老版本）、子代理的 Stop、别的事件：都不当清单。
        assert!(inv(serde_json::json!({"hook_event_name": "Stop", "session_id": "s1"})).is_none());
        assert!(inv(serde_json::json!({"hook_event_name": "Stop", "session_id": "s1", "agent_id": "a1", "background_tasks": []})).is_none());
        assert!(inv(serde_json::json!({"hook_event_name": "SubagentStop", "session_id": "s1", "background_tasks": []})).is_none());
    }
}

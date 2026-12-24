//! 单独停下一个子任务或后台命令（控制请求 `stop_task`）。主回合和别的任务照常进行。
use super::*;

const WAIT: Duration = Duration::from_secs(10);

pub(crate) fn stop_task(sid: i64, item: &str) -> Result<(), String> {
    let session = get(sid).ok_or("对话界面会话已结束")?;
    let task = session.journal.lock().ok().and_then(|j| j.running_task(item));
    let task = task.ok_or("chat/task_not_running")?;
    // CLI 对不认识的任务也回成功，结局以随后的 `task_notification` 为准。
    session.control(json!({"subtype": "stop_task", "task_id": task}), Some(WAIT)).map(|_| ())
}

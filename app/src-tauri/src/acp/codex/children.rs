//! 单独停下一个子任务：中断子线程正在跑的那一回合。主线程照常进行。
use super::*;

/// 子线程的回合不进主时间线，只记下正在跑的是哪一个。
pub(super) fn observe(session: &CodexSession, method: &str, params: &Value) {
    let (Some(thread), Some(turn)) = (params["threadId"].as_str(), params["turn"]["id"].as_str()) else { return };
    let Ok(mut turns) = session.child_turns.lock() else { return };
    match method {
        "turn/started" => {
            turns.insert(thread.into(), turn.into());
        }
        "turn/completed" if turns.get(thread).is_some_and(|open| open == turn) => {
            turns.remove(thread);
        }
        _ => {}
    }
}

/// 没有收到开始通知时（例如刚恢复的会话），从线程记录里找还在跑的回合。
fn running_turn(thread: &Value) -> Option<String> {
    let turn = thread["turns"].as_array()?.iter().rev().find(|turn| turn["status"] == "inProgress")?;
    turn["id"].as_str().map(String::from)
}

pub(crate) fn stop_task(sid: i64, item: &str) -> Result<(), String> {
    let session = get(sid).ok_or("对话界面会话已结束")?;
    let thread = session.journal.lock().ok().and_then(|j| j.running_child(item));
    let thread = thread.ok_or("chat/task_not_running")?;
    let request = |method: &str, params: Value| {
        session.peer.request(method, params, Some(RPC_TIMEOUT)).map_err(|e| e.to_string())
    };
    let known = session.child_turns.lock().ok().and_then(|turns| turns.get(&thread).cloned());
    let turn = match known {
        Some(turn) => turn,
        None => running_turn(&request("thread/read", json!({"threadId": thread, "includeTurns": true}))?["thread"])
            .ok_or("chat/task_not_running")?,
    };
    request("turn/interrupt", json!({"threadId": thread, "turnId": turn}))?;
    let outs = session.journal.lock().map(|mut j| j.stop_child(&thread)).unwrap_or_default();
    crate::journal::write_outs(&session.app, sid, outs);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_open_turn_can_be_interrupted() {
        let thread = json!({"turns":[{"id":"a","status":"completed"},{"id":"b","status":"inProgress"}]});
        assert_eq!(running_turn(&thread).as_deref(), Some("b"));
        assert_eq!(running_turn(&json!({"turns":[{"id":"a","status":"interrupted"}]})), None);
        assert_eq!(running_turn(&json!({})), None);
    }
}

//! 主会话派出执行者时要核对的几件事：调用是否仍属于当前这一轮、实际用的模型、写入授权。
//! 派出后主会话照常工作，不拦它的工具（2026-12-24 用户要求）。

use super::worker::{concrete_model, LOCKED, MODEL};
use super::*;

/// 派发工具由宿主实现，不经过 CLI 的审批。
pub(super) fn append(args: &mut Vec<String>) {
    args.extend(["--allowedTools".into(), super::coordinator::TOOLS.join(",")]);
}

pub(super) fn resolved(session: &ClaudeSession) -> Option<String> {
    let response = session
        .control(json!({"subtype":"get_settings"}), Some(Duration::from_secs(5)))
        .ok()?;
    concrete_model(response["applied"]["model"].as_str()?).map(str::to_owned)
}

pub(super) fn ready(session: &ClaudeSession, channel: &coordinator::Channel) -> Result<(), String> {
    let model = resolved(session);
    if let Some(worker) = &channel.worker {
        // 指定了确切的模型就必须是它。只写简称或没指定时，记下 CLI 实际选中的那个。
        let pinned = worker.model.as_deref().and_then(concrete_model);
        if model.is_none() || pinned.is_some_and(|m| model.as_deref() != Some(m)) {
            return Err(MODEL.into());
        }
    }
    *channel.model.lock().map_err(|_| LOCKED)? = model;
    Ok(())
}

pub(crate) fn may_dispatch(sid: i64, call_id: &str) -> bool {
    get(sid).is_some_and(|session| live(&session, call_id))
}

fn live(session: &ClaudeSession, call_id: &str) -> bool {
    !session.interrupted.load(Ordering::SeqCst)
        && !session.stopping.load(Ordering::SeqCst)
        && session.coordinator.as_ref().is_some_and(|channel| channel.dispatching(call_id))
}

pub(crate) fn effective_model(sid: i64) -> Option<String> {
    get(sid)?.coordinator.as_ref()?.model.lock().ok()?.clone()
}

fn approval_card(sid: i64, id: &str, goal: &str, directory: &str) -> ApprovalRequest {
    super::approval_request(
        sid,
        &json!({
            "tool_name":"WorkspaceWrite", "tool_use_id":id,
            "description":"允许执行者修改文件、在它的工作目录里执行命令",
            "input":{"goal":goal,"directory":directory}
        }),
    )
}

fn can_approve(session: &ClaudeSession, id: &str) -> bool {
    live(session, id)
        && session.coordinator.as_ref().is_some_and(|channel| !channel.restricted)
        && session.permission_mode.lock().is_ok_and(|mode| {
            matches!(
                mode.as_deref(),
                Some("default" | "auto" | "acceptEdits" | "bypassPermissions")
            )
        })
}

pub(crate) fn approve_write(sid: i64, id: &str, goal: &str) -> Result<bool, String> {
    let session = get(sid).ok_or(LOCKED)?;
    let valid = || get(sid).is_some_and(|s| Arc::ptr_eq(&s, &session) && can_approve(&s, id));
    if !valid() {
        return Err(LOCKED.into());
    }
    let header = crate::open_store(&crate::db_path())
        .map_err(|_| LOCKED)?
        .session_header(sid)
        .map_err(|_| LOCKED)?;
    let directory = header
        .cwd
        .as_deref()
        .filter(|d| !d.is_empty())
        .ok_or(LOCKED)?;
    let card = approval_card(sid, id, goal, directory);
    // 只授权这一项目标，卡片复用常规的中断、退出和日志回收逻辑。等待期间不持有会话输入锁。
    let key = session
        .open_requests
        .reserve(Some(id.into()))
        .ok_or(LOCKED)?;
    if !valid() {
        session.open_requests.release(&key);
        return Err(LOCKED.into());
    }
    let decision = session.open_requests.hold(&key, &card.request_id, || {
        super::super::requests::hold(
            &session.app,
            &session.broker,
            &card,
            super::super::requests::Subject::Tool,
            APPROVAL_TIMEOUT,
        )
    });
    Ok(matches!(decision, ApprovalDecision::Allow) && valid())
}

pub(crate) fn worker_matches_native(sid: i64, native: Option<&str>) -> bool {
    get(sid).is_some_and(|s| {
        !s.stopping.load(Ordering::SeqCst)
            && native == Some(&s.claude_session_id)
            && s.coordinator.as_ref().is_some_and(|c| c.worker.is_some())
    })
}

pub(crate) fn worker_needs_restart(sid: i64) -> bool {
    get(sid).is_some_and(|s| {
        s.coordinator
            .as_ref()
            .is_some_and(|c| c.restart_pending.load(Ordering::SeqCst))
    })
}

pub(crate) fn worker_matches(sid: i64, native: Option<&str>, model: Option<&str>) -> bool {
    get(sid).is_some_and(|s| {
        !s.stopping.load(Ordering::SeqCst)
            && native == Some(&s.claude_session_id)
            && s.coordinator.as_ref().is_some_and(|c| {
                c.worker.is_some() && c.model.lock().is_ok_and(|m| m.is_some() && m.as_deref() == model)
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_card_identifies_single_goal_and_directory() {
        let card = approval_card(7, "operation", "修正日期", "C:/fixture");
        assert_eq!(card.session_id, 7);
        assert_eq!(card.tool_name, "WorkspaceWrite");
        assert!(!card.pre_tool_use && card.permission_suggestions.is_empty());
        assert!(card
            .request_id
            .starts_with(super::super::super::REQUEST_PREFIX));
        assert_eq!(
            serde_json::from_str::<Value>(&card.input).unwrap(),
            json!({"directory":"C:/fixture","goal":"修正日期"})
        );
    }
}

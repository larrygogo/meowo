//! 反向工具请求只认宿主当前持有的 Peer、线程和回合。任务号和需求版本来自投递时
//! 的事件，不从模型读取，也不能在收到旧回合请求时换成数据库里更新的版本。

use super::*;
use serde_json::{json, Value};

pub(crate) fn tools() -> Value {
    json!([
        {"name":"meowo_ask","description":"向主会话提出需要补充的问题，然后结束本轮并等待答复。","inputSchema":{
            "type":"object","properties":{"question":{"type":"string"}},"required":["question"],"additionalProperties":false
        }},
        {"name":"meowo_progress","description":"报告关键进展并继续任务。","inputSchema":{
            "type":"object","properties":{"summary":{"type":"string"}},"required":["summary"],"additionalProperties":false
        }},
        {"name":"meowo_submit","description":"提交成果、验证证据和限制，等待核对。","inputSchema":{
            "type":"object","properties":{"summary":{"type":"string"},"evidence":{"type":"string"}},
            "required":["summary","evidence"],"additionalProperties":false
        }}
    ])
}

pub(crate) fn can_deliver(sid: i64, native: &str) -> bool {
    let Some(lane) = delivery::tracked(sid) else {
        return false;
    };
    let Ok(pending) = lane.receipt.lock() else {
        return false;
    };
    let Some(r) = pending.as_ref().filter(|r| r.turn.is_none()) else {
        return false;
    };
    let Ok(Some(d)) = status(sid) else {
        return false;
    };
    d.child_id == Some(sid)
        && d.child_native_id.as_deref() == Some(native)
        && d.dispatch_id == r.event.dispatch_id
        && d.version == r.event.version
        && d.state == DelegationState::Running
}

// 文件写入与修改要求、暂停、停止共用同一把门锁，取得锁后必须再次核验回合。
pub(crate) fn with_lane<R>(
    sid: i64,
    work: impl FnOnce() -> Result<R, String>,
) -> Result<R, String> {
    let lane = delivery::tracked(sid).ok_or("delegation/locked")?;
    let _guard = lane.gate.lock().map_err(|_| "delegation/locked")?;
    work()
}

pub(crate) fn verify(sid: i64, native: &str, turn: &str, write: bool) -> bool {
    let Some(lane) = delivery::tracked(sid) else {
        return false;
    };
    let Some(receipt) = lane.receipt.lock().ok().and_then(|r| r.clone()) else {
        return false;
    };
    let Ok(Some(d)) = status(sid) else {
        return false;
    };
    d.child_id == Some(sid)
        && d.child_native_id.as_deref() == Some(native)
        && receipt.turn.as_deref() == Some(turn)
        && receipt.event.target_id == Some(sid)
        && d.dispatch_id == receipt.event.dispatch_id
        && d.version == receipt.event.version
        && d.state == DelegationState::Running
        && (!write || d.workspace_write)
        && identity::matches_worker(sid, &d)
}

pub(crate) fn turn_started(app: &AppHandle, sid: i64, turn: &str) {
    let Some(lane) = delivery::tracked(sid) else {
        return;
    };
    let event = lane.receipt.lock().ok().and_then(|mut r| {
        let pending = r.as_mut().filter(|p| p.turn.is_none())?;
        pending.turn = Some(turn.into());
        Some(pending.event.clone())
    });
    if let Some(e) = event {
        delivery::settle(app, sid, &e, DeliveryOutcome::Delivered);
    }
}

fn action(receipt: &delivery::Receipt, native: &str, params: &Value) -> Option<DelegationAction> {
    let turn = receipt.turn.as_deref()?;
    let call_id = params["callId"].as_str()?.trim();
    if params["threadId"] != native || params["turnId"] != turn || call_id.is_empty() {
        return None;
    }
    let args = params["arguments"].as_object()?;
    let (kind, key, evidence) = match params["tool"].as_str()? {
        "meowo_ask" => (DelegationKind::Question, "question", None),
        "meowo_submit" => (
            DelegationKind::Result,
            "summary",
            Some(args.get("evidence")?.as_str()?.to_owned()),
        ),
        "meowo_progress" => (DelegationKind::Progress, "summary", None),
        _ => return None,
    };
    if args.len() != 1 + usize::from(evidence.is_some()) {
        return None;
    }
    Some(DelegationAction {
        id: format!("tool-{turn}-{call_id}"),
        dispatch_id: receipt.event.dispatch_id.clone(),
        version: receipt.event.version,
        kind,
        body: args.get(key)?.as_str()?.to_owned(),
        evidence,
    })
}

pub(super) fn post(
    db: &Store,
    sid: i64,
    lane: &delivery::Lane,
    native: &str,
    params: &Value,
) -> Option<Delegation> {
    let receipt = lane.receipt.lock().ok()?.clone()?;
    if receipt.event.target_id != Some(sid) || db.session_header(sid).ok()?.cc_session_id != native
    {
        return None;
    }
    let action = action(&receipt, native, params)?;
    db.delegate_act(sid, &action).ok()
}

pub(crate) fn tool_call(app: &AppHandle, sid: i64, native: &str, params: &Value) -> Value {
    let updated = store()
        .ok()
        .and_then(|db| post(&db, sid, delivery::tracked(sid)?.as_ref(), native, params));
    let message = if let Some(d) = &updated {
        changed(app, d);
        wake(app, d.parent_id);
        "已记录，等待主会话处理。"
    } else {
        "未记录。请核对参数和当前任务状态。"
    };
    json!({"success": updated.is_some(), "contentItems":[{"type":"inputText","text": message}]})
}

pub(super) fn idle(app: &AppHandle, sid: i64, d: &Delegation, failed: bool) {
    // 普通回复和摘要均不能算交付。没有结构化交付时记下真实状态，让主会话决定下一步。
    if d.state != DelegationState::Running {
        return;
    }
    let action = DelegationAction {
        id: format!("end-{}-{}", d.dispatch_id, d.version),
        dispatch_id: d.dispatch_id.clone(),
        version: d.version,
        kind: if failed {
            DelegationKind::Failure
        } else {
            DelegationKind::Idle
        },
        body: if failed {
            "delegation/turn_failed"
        } else {
            "delegation/no_submission"
        }
        .into(),
        evidence: None,
    };
    let Ok(db) = store() else { return };
    if let Ok(updated) = db.delegate_act(sid, &action) {
        changed(app, &updated);
        wake(app, updated.parent_id);
    }
}

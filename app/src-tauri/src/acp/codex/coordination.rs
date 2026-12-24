//! 主会话派出执行者。派发是这一轮里的一次普通工具调用，不打断回合，也不换线程，
//! 派出后主会话照常工作（2026-12-24 用户要求）。
use super::*;
use crate::delegation::coordinator::{self, Seen};

#[derive(Default)]
pub(super) struct Calls {
    seen: Seen,
    /// 正在申请派发或写入的那次调用（回合、请求号）。
    grant: Option<(String, String)>,
    /// 用户在这一轮拒绝过写入。同一句话不再反复弹审批。
    refused: bool,
}

pub(super) fn tools() -> Value {
    let mut list = coordinator::tools();
    for tool in list.as_array_mut().into_iter().flatten() {
        if let Some(name) = tool["name"].as_str() {
            tool["name"] = json!(format!("meowo_{name}"));
        }
    }
    list
}

pub(super) fn supported(init: &Value) -> bool {
    let Some(version) = init["userAgent"]
        .as_str()
        .and_then(|s| s.split_ascii_whitespace().next())
        .and_then(|s| s.split_once('/'))
        .map(|p| p.1)
    else {
        return false;
    };
    cfg!(windows)
        && meowo_agent::lead_install::parse_version(Some(version)).is_some_and(|v| v >= (0, 179, 0))
}

/// 权限档每一轮按存档带上，所以以存档为准。没在这里选过的（跟着 Codex 自己的配置）按不是处理。
/// 计划模式单独一栏，开着时权限档仍写着完全访问，也不能替用户放行。
pub(crate) fn full_access(sid: i64) -> bool {
    let selected = || crate::open_store(&crate::db_path()).and_then(|db| coordinator::selections(&db, sid));
    get(sid).is_some_and(|session| session.worker_policy.is_none())
        && !coordinator::lowering(sid, "approval", "yolo")
        && selected().is_ok_and(|s| !coordinator::planning(&s) && s.get("approval").is_some_and(|v| v == "yolo"))
}

/// 每一轮开始时记下看到的任务版本。答复只对看过的版本有效，不能套到后来的提问上。
pub(super) fn begin(session: &CodexSession, sid: i64) -> Result<(), String> {
    if session.coordination.is_none() {
        return Ok(());
    }
    let seen = Seen::for_turn(sid)?;
    *session.calls.lock().map_err(|_| "delegation/locked")? = Calls { seen, ..Calls::default() };
    Ok(())
}

fn execute(session: &CodexSession, sid: i64, params: &Value) -> Result<Value, String> {
    let scope = session.coordination.as_ref().ok_or("delegation/unsupported")?;
    let turn = params["turnId"].as_str().ok_or("delegation/invalid")?;
    let call = params["callId"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("delegation/invalid")?;
    // 自带的子代理也在这个进程里，只认主线程当前这一轮的调用。
    let current = || session.turn_id.lock().is_ok_and(|t| t.as_deref() == Some(turn));
    if params["threadId"] != session.thread_id.as_str() || !current() {
        return Err("delegation/conflict".into());
    }
    let name = params["tool"]
        .as_str()
        .and_then(|t| t.strip_prefix("meowo_"))
        .ok_or("delegation/invalid")?;
    let args = &params["arguments"];
    let id = format!("tool-{turn}-{call}");
    if name == "dispatch" {
        coordinator::check_dispatch(sid, args)?;
    }
    let asks = name == "dispatch" || args["action"] == "reassign" || args["needsWrite"] == true;
    let seen = {
        let mut calls = session.calls.lock().map_err(|_| "delegation/locked")?;
        if asks {
            if calls.refused {
                return Err("delegation/locked".into());
            }
            if calls.grant.is_some() {
                return Err("delegation/busy".into());
            }
            calls.grant = Some((turn.to_owned(), id.clone()));
        }
        calls.seen.clone()
    };
    let input = coordinator::Call { sid, native: &session.thread_id, id: &id, name, args, seen: &seen };
    let outcome = coordinator::execute(&session.app, scope, input);
    let current = current();
    let mut calls = session.calls.lock().map_err(|_| "delegation/locked")?;
    if calls.grant.as_ref().is_some_and(|(_, request)| *request == id) {
        calls.grant = None;
    }
    if current && matches!(&outcome, Err(error) if error == "delegation/denied") {
        calls.refused = true;
    }
    let (out, shown) = outcome?;
    if current {
        calls.seen.note(shown);
    }
    Ok(out)
}

pub(super) fn request(session: Arc<CodexSession>, sid: i64, id: Value, params: Value) {
    tauri::async_runtime::spawn_blocking(move || {
        let result = execute(&session, sid, &params);
        let text = match &result {
            Ok(value) => value.to_string(),
            Err(e) => e.clone(),
        };
        let _ = session.peer.respond(
            id,
            Ok(json!({"success":result.is_ok(),"contentItems":[{"type":"inputText","text":text}]})),
        );
    });
}

pub(super) fn cancel(session: &CodexSession) {
    if let Ok(mut calls) = session.calls.lock() {
        calls.grant = None;
    }
}

pub(crate) fn may_dispatch(sid: i64, id: &str) -> bool {
    get(sid).is_some_and(|s| {
        let turn = s.turn_id.lock().ok().and_then(|turn| turn.clone());
        !s.stopping.load(Ordering::SeqCst)
            && s.calls.lock().is_ok_and(|c| {
                c.grant.as_ref().is_some_and(|(at, request)| Some(at) == turn.as_ref() && request == id)
            })
    })
}

pub(crate) fn approve_write(sid: i64, id: &str, goal: &str) -> Result<bool, String> {
    let session = get(sid)
        .filter(|s| s.coordination.is_some() && may_dispatch(sid, id))
        .ok_or("delegation/locked")?;
    let key = session
        .open_requests
        .reserve(None)
        .ok_or("delegation/locked")?;
    let card = ApprovalRequest {
        session_id: sid,
        request_id: format!("{}{sid}-{}", super::super::REQUEST_PREFIX, id),
        provider: meowo_agent::id::CODEX.as_str().into(),
        tool_name: "WorkspaceWrite".into(),
        description: Some("允许执行者修改文件、在它的工作目录里执行命令".into()),
        input: json!({"goal":goal,"directory":session.cwd}).to_string(),
        permission_suggestions: Vec::new(),
        pre_tool_use: false,
    };
    let decision = session.hold(&key, &card);
    session.open_requests.release(&key);
    Ok(matches!(decision, ApprovalDecision::Allow))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delegation_tools_are_the_same_three_for_every_codex_session() {
        let list = tools();
        let names: Vec<_> = list.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["meowo_dispatch", "meowo_reply", "meowo_status"]);
        assert!(list[0]["description"].as_str().unwrap().contains(coordinator::ROUTING));
    }

    #[test]
    fn delegation_native_needs_a_known_codex_version() {
        for ua in ["unknown", "meowo/not-available", "meowo/0.178.0"] {
            assert!(!supported(&json!({"userAgent":ua})));
        }
        assert_eq!(supported(&json!({"userAgent":"meowo/0.179.0 (Windows)"})), cfg!(windows));
    }
}

//! 委派以发起会话为准。旧记录缺失模型时只支持查看和终止，不能照当前账号猜一个执行者。
use super::*;
use meowo_store::store::SessionHeader;

pub(super) fn active(d: &Delegation) -> bool {
    !d.can_reassign
        && !matches!(
            d.state,
            DelegationState::Accepted | DelegationState::Stopped
        )
}

pub(crate) fn coordinating(sid: i64) -> Result<bool, String> {
    Ok(status(sid)?.is_some_and(|d| d.parent_id == sid && active(&d)))
}

/// 这次派发是否已由宿主确认停下。换了新的派发、还在停止中都不算。
pub(crate) fn confirmed_stopped(sid: i64, dispatch: &str) -> bool {
    status(sid).is_ok_and(|d| {
        d.is_some_and(|d| {
            d.parent_id == sid && d.dispatch_id == dispatch && d.state == DelegationState::Stopped
        })
    })
}

pub(super) fn needs_fresh_grant(old: &Delegation, goal: &str, write: bool) -> bool {
    old.can_reassign && old.goal == goal && !old.workspace_write && write
}

pub(crate) fn check_session_change(db: &Store, sid: i64) -> Result<(), String> {
    if let Some(d) = db.delegate_get(sid).map_err(reason)? {
        if d.child_id == Some(sid) {
            return Err("delegation/locked".into());
        }
        if active(&d) {
            return Err("delegation/active".into());
        }
    }
    Ok(())
}

pub(super) fn account(provider: &str, profile: Option<&str>) -> Result<(), String> {
    if crate::profile::active_id(provider).as_deref() != profile
        || profile.is_some_and(|id| !crate::profile::exists(provider, id))
    {
        return Err("delegation/profile".into());
    }
    Ok(())
}

pub(super) fn parent_model(db: &Store, sid: i64, h: &SessionHeader) -> Result<String, String> {
    account(&h.provider, h.profile.as_deref())?;
    let model = match crate::acp::adapter::of(sid).map(|a| a.kind()) {
        Some(Kind::Claude) if h.provider == meowo_agent::id::CLAUDE.as_str() => {
            crate::acp::claude::effective_model(sid)
        }
        Some(Kind::Codex) if h.provider == meowo_agent::id::CODEX.as_str() => {
            crate::acp::codex::effective_model(
                sid,
                &h.cc_session_id,
                &coordinator::selections(db, sid)?,
            )
        }
        _ => return Err("delegation/provider".into()),
    };
    model
        .filter(|id| !id.trim().is_empty() && !id.starts_with('-'))
        .ok_or_else(|| "delegation/model".into())
}

pub(super) fn same(d: &Delegation, h: &SessionHeader, model: &str) -> Result<(), String> {
    if d.provider != h.provider {
        return Err("delegation/provider".into());
    }
    if d.profile_id != h.profile {
        return Err("delegation/profile".into());
    }
    if d.model.as_deref() != Some(model) || model.is_empty() {
        return Err("delegation/model".into());
    }
    if h.cwd.as_deref() != Some(&d.cwd) || h.superseded_by.is_some() {
        return Err("delegation/conflict".into());
    }
    Ok(())
}

pub(super) fn validate(db: &Store, d: &Delegation) -> Result<(), String> {
    let parent = db.session_header(d.parent_id).map_err(reason)?;
    let model = d.model.as_deref().unwrap_or_default();
    same(d, &parent, model)?;
    account(&d.provider, d.profile_id.as_deref())?;
    if crate::acp::is_active(d.parent_id) {
        same(d, &parent, &parent_model(db, d.parent_id, &parent)?)?;
    }
    Ok(())
}

pub(crate) fn pinned(db: &Store, sid: i64) -> Result<Option<Delegation>, String> {
    let Some(d) = db
        .delegate_get(sid)
        .map_err(reason)?
        .filter(|d| d.child_id == Some(sid) || active(d))
    else {
        return Ok(None);
    };
    validate(db, &d)?;
    Ok(Some(d))
}

pub(super) fn matches_worker(sid: i64, d: &Delegation) -> bool {
    let Some(model) = d.model.as_deref() else {
        return false;
    };
    let native = d.child_native_id.as_deref();
    match crate::acp::adapter::of(sid).map(|a| a.kind()) {
        Some(Kind::Claude) if d.provider == meowo_agent::id::CLAUDE.as_str() => {
            crate::acp::claude::worker_matches(sid, native, Some(model))
        }
        Some(Kind::Codex) if d.provider == meowo_agent::id::CODEX.as_str() => {
            crate::acp::codex::worker_matches(sid, native, model)
        }
        _ => false,
    }
}

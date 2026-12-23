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

/// 主会话还有任何一件没结束的任务，就只能协调。
pub(crate) fn coordinating(sid: i64) -> Result<bool, String> {
    store()?.delegate_active(sid).map_err(reason)
}

/// 主会话任意一件没结束的任务。并行的任务派发时已核对过，模型和账号都相同。
pub(crate) fn active_task(db: &Store, sid: i64) -> Result<Option<Delegation>, String> {
    let tasks = db.delegate_tasks(sid).map_err(reason)?;
    Ok(tasks.into_iter().find(active))
}

pub(super) fn needs_fresh_grant(old: &Delegation, goal: &str, write: bool) -> bool {
    old.can_reassign && old.goal == goal && !old.workspace_write && write
}

pub(crate) fn check_session_change(db: &Store, sid: i64) -> Result<(), String> {
    if own_task(db, sid)?.is_some() {
        return Err("delegation/locked".into());
    }
    if db.delegate_active(sid).map_err(reason)? {
        return Err("delegation/active".into());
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
    let host = crate::acp::delegator::of(sid).ok_or("delegation/provider")?;
    let choices = coordinator::selections(db, sid)?;
    let model = host.model(sid, &h.cc_session_id, &choices);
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
    let own = own_task(db, sid)?;
    let Some(d) = own.map_or_else(|| active_task(db, sid), |d| Ok(Some(d)))? else {
        return Ok(None);
    };
    validate(db, &d)?;
    Ok(Some(d))
}

pub(super) fn matches_worker(sid: i64, d: &Delegation) -> bool {
    let Some(model) = d.model.as_deref() else {
        return false;
    };
    crate::acp::delegator::for_provider(&d.provider)
        .is_some_and(|host| host.worker_matches(sid, d.child_native_id.as_deref(), model))
}

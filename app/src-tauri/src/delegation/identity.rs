//! 执行者的家族、账号和模型在派发时定下，之后不随主会话变化。旧记录缺失模型时只支持查看和终止，
//! 不能照当前账号猜一个执行者。
use super::*;
use meowo_store::store::SessionHeader;

/// 派发时没有指定模型。启动后换成实际用的那个，见 `delegate_resolve_model`。
pub(crate) const DEFAULT_MODEL: &str = "default";

/// 还没做完。交付了就算完成，之后仍可以补充要求。
pub(super) fn active(d: &Delegation) -> bool {
    !d.can_reassign
        && !matches!(
            d.state,
            DelegationState::Submitted | DelegationState::Accepted | DelegationState::Stopped
        )
}

pub(super) fn needs_fresh_grant(old: &Delegation, goal: &str, write: bool) -> bool {
    old.can_reassign && old.goal == goal && !old.workspace_write && write
}

/// 换到别家 Agent、转到终端这类会让主会话收不到消息的操作，要等执行者做完。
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

/// 新执行者用哪家、哪个账号和模型。同一家时沿用主会话正在用的模型。主会话的账号已经不是当前账号时，
/// 它的模型在新账号里未必有，改用这家的默认模型。
pub(super) fn placement(
    db: &Store,
    sid: i64,
    h: &SessionHeader,
    agent: Option<&str>,
    model: Option<&str>,
) -> Result<(String, Option<String>, String), String> {
    let provider = agent.unwrap_or(&h.provider);
    if !delegation_capabilities(provider.into()).delegate {
        return Err("delegation/unsupported".into());
    }
    let profile = crate::profile::active_id(provider);
    account(provider, profile.as_deref())?;
    let inherited = || {
        let host = crate::acp::delegator::of(sid)?;
        let choices = coordinator::selections(db, sid).ok()?;
        host.model(sid, &h.cc_session_id, &choices)
            .filter(|id| !id.trim().is_empty() && !id.starts_with('-'))
    };
    let model = match model {
        Some(model) => model.into(),
        None if provider == h.provider && profile == h.profile => {
            inherited().unwrap_or_else(|| DEFAULT_MODEL.into())
        }
        None => DEFAULT_MODEL.into(),
    };
    Ok((provider.into(), profile, model))
}

pub(super) fn validate(d: &Delegation) -> Result<(), String> {
    if d.model.is_none() {
        return Err("delegation/model".into());
    }
    account(&d.provider, d.profile_id.as_deref())
}

/// 执行者会话重开时必须照原来的账号和模型。普通会话没有这一项。
pub(crate) fn pinned(db: &Store, sid: i64) -> Result<Option<Delegation>, String> {
    let own = own_task(db, sid)?;
    if let Some(d) = &own {
        validate(d)?;
    }
    Ok(own)
}

pub(super) fn matches_worker(sid: i64, d: &Delegation) -> bool {
    let Some(model) = d.model.as_deref() else {
        return false;
    };
    crate::acp::delegator::for_provider(&d.provider)
        .is_some_and(|host| host.worker_matches(sid, d.child_native_id.as_deref(), model))
}

pub(super) fn matches_worker_native(sid: i64, d: &Delegation) -> bool {
    crate::acp::delegator::for_provider(&d.provider)
        .is_some_and(|host| host.worker_matches_native(sid, d.child_native_id.as_deref()))
}

//! 只读任务需要新增写入时，审批卡只能授权这一条补充及其当前版本。
//! 宿主确认旧执行进程已退出后才启动有写权限的新一代，不改变旧记录中的权限。
use super::*;

pub(super) fn preflight(d: &Delegation, body: &str) -> Result<(), String> {
    let db = store()?;
    identity::validate(d)?;
    db.delegate_check_upgrade(d.parent_id, &d.dispatch_id, d.version, body)
        .map_err(reason)
}

pub(super) fn after_approval(
    app: &AppHandle,
    d: &Delegation,
    call_id: &str,
    body: &str,
) -> Result<Delegation, String> {
    let parent = d.parent_id;
    let child = d.child_id.ok_or("delegation/conflict")?;
    let parent_lane = delivery::track(parent);
    let child_lane = delivery::track(child);
    let parent_guard = parent_lane.gate.lock().map_err(|_| "delegation/locked")?;
    let child_guard = child_lane.gate.lock().map_err(|_| "delegation/locked")?;
    let db = store()?;
    let host = crate::acp::delegator::of(parent).ok_or("delegation/unsupported")?;
    let authorized = || host.may_dispatch(parent, call_id);
    if !authorized() {
        return Err("delegation/locked".into());
    }
    preflight(d, body)?;
    let current = db.delegate_dispatch(&d.dispatch_id).map_err(reason)?;
    if current.state != d.state
        || current.version != d.version
        || current.child_id != Some(child)
    {
        return Err("delegation/conflict".into());
    }
    let stop = DelegationAction {
        id: format!(
            "upgrade-stop-{}",
            getrandom::u64().map_err(|_| "delegation/failed")?
        ),
        dispatch_id: d.dispatch_id.clone(),
        version: d.version,
        kind: DelegationKind::Stop,
        body: String::new(),
        evidence: None,
        attachments: Vec::new(),
    };
    let stopping = db.delegate_act(parent, &stop).map_err(reason)?;
    changed(app, &stopping);
    launch::finish_writer(&db, &stopping)?;
    launch::reconcile(app, &stopping)?;
    if !authorized() {
        return Err("delegation/locked".into());
    }
    identity::validate(d)?;
    let (new, permit) = db
        .delegate_reserve_upgrade(parent, call_id, &d.dispatch_id, stopping.version, body)
        .map_err(reason)?;
    drop(child_guard);
    drop(parent_guard);
    match permit {
        Some(p) => dispatch::spawn_reserved(app, &db, new, p),
        None => Ok(new),
    }
}

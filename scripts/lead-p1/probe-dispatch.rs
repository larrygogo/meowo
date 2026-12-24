
// 只追加到测试副本的 delegation/dispatch.rs。产品只接受真实工具调用发起的派发，
// 并发冲突和登记中断要精确重放同一个请求号，所以这里跳过工具调用的核对，登记和启动仍走产品代码。
pub(crate) fn probe_dispatch(
    app: &AppHandle,
    parent: i64,
    request: &str,
    goal: &str,
    retry_of: Option<&str>,
) -> Result<Delegation, String> {
    let db = store()?;
    let header = db.session_header(parent).map_err(reason)?;
    let (provider, profile, model) = identity::placement(&db, parent, &header, None, None)?;
    let lane = delivery::track(parent);
    let gate = lane.gate.lock().map_err(|_| "delegation/locked")?;
    let cwd = header.cwd.as_deref().ok_or("delegation/unavailable")?;
    let reserved = db
        .delegate_reserve_bound(parent, request, goal, cwd, profile.as_deref(), retry_of, false, &provider, &model)
        .map_err(reason);
    drop(gate);
    launch_all(vec![reserved], |task, permit| spawn_reserved(app, &store()?, task, permit)).remove(0)
}

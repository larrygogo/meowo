//! 桌面委派的权限入口。请求只能指定当前会话和业务内容，子会话、原生线程、
//! 工作目录和账号都由宿主解析。模型只能经自己的协议通道调用对应角色的操作。

pub(crate) mod coordinator;
mod delivery;
pub(crate) mod handover;
mod identity;
mod launch;
#[cfg(test)]
mod tests;
mod upgrade;
pub(crate) mod worker;

use crate::acp::adapter::Kind;
use meowo_agent::acp::ChatProtocol;
use meowo_protocol::delegation::*;
use meowo_store::{Store, StoreError};
use tauri::{AppHandle, Emitter};

pub(crate) use delivery::{
    closed, completed, profile_changed, reopened, track, track_receipt, turn_done, user_input, wake,
};
pub(crate) use identity::{check_session_change, confirmed_stopped, coordinating, pinned};
pub(crate) use launch::{before_reopen, reject_replacement, reject_worker, worker_policy};
pub(crate) use worker::{can_deliver, tool_call, turn_started};

#[derive(serde::Serialize, Debug, PartialEq)]
pub(crate) struct DelegationCapabilities {
    delegate: bool,
    coordinator: bool,
}

#[tauri::command]
pub(crate) fn delegation_capabilities(provider: String) -> DelegationCapabilities {
    let protocol = meowo_agent::registry::by_id(&provider).and_then(|p| p.chat_protocol());
    let delegate = cfg!(windows)
        && matches!(
            protocol,
            Some(ChatProtocol::ClaudeStreamJson | ChatProtocol::CodexAppServer)
        );
    DelegationCapabilities {
        delegate,
        coordinator: delegate,
    }
}

fn store() -> Result<Store, String> {
    crate::open_store(&crate::db_path()).map_err(|_| "delegation/failed".into())
}

fn reason(e: StoreError) -> String {
    match e {
        StoreError::InvalidInput(s)
            if matches!(
                s.as_str(),
                "delegation/invalid_input" | "delegation/missing_evidence"
            ) =>
        {
            "delegation/invalid".into()
        }
        StoreError::InvalidInput(s) if s == "delegation/unverified" => "delegation/locked".into(),
        StoreError::InvalidInput(s)
            if matches!(
                s.as_str(),
                "delegation/context_limit"
                    | "delegation/active"
                    | "delegation/model"
                    | "delegation/provider"
                    | "delegation/profile"
            ) =>
        {
            s
        }
        StoreError::InvalidInput(_) => "delegation/conflict".into(),
        _ => "delegation/failed".into(),
    }
}

fn changed(app: &AppHandle, d: &Delegation) {
    // 广播只传两个数据库键，其他会话不会收到任务原文和证据。
    let _ = app.emit(
        "delegation-changed",
        serde_json::json!({
            "parentId": d.parent_id, "childId": d.child_id,
        }),
    );
}

pub(crate) fn status(sid: i64) -> Result<Option<Delegation>, String> {
    store()?.delegate_get(sid).map_err(reason)
}

pub(crate) fn dispatch_from(
    app: &AppHandle,
    parent: i64,
    request_id: &str,
    goal: &str,
    retry_of: Option<&str>,
    workspace_write: bool,
    model_call: bool,
) -> Result<Delegation, String> {
    if !cfg!(windows)
        || crate::acp::codex::is_worker(parent)
        || !matches!(
            crate::acp::adapter::of(parent).map(|a| a.kind()),
            Some(Kind::Claude | Kind::Codex)
        )
    {
        return Err("delegation/unsupported".into());
    }
    let lane = delivery::track(parent);
    let _gate = lane.gate.lock().map_err(|_| "delegation/locked")?;
    let db = store()?;
    let header = db.session_header(parent).map_err(reason)?;
    if header.cc_session_id.trim().is_empty()
        || !delegation_capabilities(header.provider.clone()).delegate
    {
        return Err("delegation/unsupported".into());
    }
    let claude = header.provider == meowo_agent::id::CLAUDE.as_str();
    if !claude && !crate::acp::codex::can_coordinate(parent) {
        return Err("delegation/unsupported".into());
    }
    if (!model_call || !claude) && header.status != meowo_store::SessionStatus::Waiting.as_str() {
        return Err("delegation/busy".into());
    }
    let _claude_guard = claude
        .then(|| crate::acp::claude::reserve_dispatch(parent, model_call, request_id))
        .transpose()?;
    let model = identity::parent_model(&db, parent, &header)?;
    if let Some(old) = db.delegate_get(parent).map_err(reason)? {
        if old.child_id == Some(parent) {
            return Err("delegation/locked".into());
        }
        // 同目标同权限的普通派发会命中旧请求去重。重做已停止的工作必须走重派，
        // 否则历史中已有的子会话会被当成本次刚启动的执行者。
        if !claude
            && model_call
            && old.can_reassign
            && retry_of.is_none()
            && old.goal == goal
            && old.workspace_write == workspace_write
        {
            return Err("delegation/conflict".into());
        }
        if retry_of.is_some() || identity::active(&old) {
            identity::same(&old, &header, &model)?;
        }
    }
    let cwd = header
        .cwd
        .as_deref()
        .filter(|s| std::path::Path::new(s).is_dir())
        .ok_or("delegation/unavailable")?;
    let profile = header.profile.as_deref();
    coordinator::check_write(&db, parent, workspace_write, profile)?;
    // 申请写入时可能等用户很久，临近占位再核验一次本轮的停止确认和取消意图。
    if !claude && model_call && !crate::acp::codex::valid_handover(parent, request_id) {
        return Err("delegation/locked".into());
    }
    let (d, permit) = db
        .delegate_reserve_bound(
            parent,
            request_id,
            goal,
            cwd,
            profile,
            retry_of,
            workspace_write,
            &header.provider,
            &model,
        )
        .map_err(reason)?;
    let Some(permit) = permit else { return Ok(d) };
    let durable = if !claude && !model_call && db.session_turns(parent).unwrap_or(0) == 0 {
        crate::acp::codex::persist_parent(parent, &header.cc_session_id)
    } else {
        Ok(())
    };
    // 预留已落库，下一条主会话输入现在只能走协调通道，不必再等待执行者的启动握手。
    drop(_gate);
    spawn_reserved(app, &db, d, permit, durable)
}

fn spawn_reserved(
    app: &AppHandle,
    db: &Store,
    d: Delegation,
    permit: meowo_store::delegation::LaunchPermit,
    durable: Result<(), String>,
) -> Result<Delegation, String> {
    let parent = d.parent_id;
    changed(app, &d);
    // start 本身从不投递回合。握手失败或校验失败会关闭进程；若宿主在 start 和
    // bind 之间退出，数据库只保留启动意图，后续重试没有许可，不会再开一个执行者。
    let sid = match durable.and_then(|_| launch::start(app, &d)) {
        Ok(sid) => sid,
        // 已经取得线程但未能安全登记它时，不能把未知结果改写为「未启动」。
        Err(error) if error == "delegation/locked" => return Err(error),
        Err(error) => {
            let failed = db
                .delegate_launch_failed(parent, &d.dispatch_id, &error, &permit)
                .map_err(reason)?;
            changed(app, &failed);
            return Err(error);
        }
    };
    let mut started = d.clone();
    started.child_native_id = db.session_header(sid).ok().map(|h| h.cc_session_id);
    if !identity::matches_worker(sid, &started) {
        let _ = crate::acp::stop(sid);
        return Err("delegation/locked".into());
    }
    let bound = db
        .delegate_bind(parent, &d.dispatch_id, sid, &permit)
        .map_err(reason)
        .inspect_err(|_| {
            let _ = crate::acp::stop(sid);
        })?;
    delivery::track(sid);
    changed(app, &bound);
    wake(app, sid);
    Ok(bound)
}

fn parent_action(kind: DelegationKind) -> bool {
    use DelegationKind::*;
    matches!(kind, Answer | Revise | Resume | Pause | Stop | Accept)
}

pub(crate) fn reply(
    app: &AppHandle,
    session_id: i64,
    action: &DelegationAction,
) -> Result<Delegation, String> {
    if !parent_action(action.kind) && action.kind != DelegationKind::Complete {
        return Err("delegation/invalid".into());
    }
    let db = store()?;
    let d = db
        .delegate_get(session_id)
        .map_err(reason)?
        .ok_or("delegation/invalid")?;
    let parent = d.parent_id;
    // 子会话视图只允许控制自己的执行者。答复/补充仍由主会话提交，避免把子会话
    // 的原始输出伪装成用户输入；停止、暂停和继续则按该任务的 parent 归属处理。
    if session_id != parent
        && !matches!(
            action.kind,
            DelegationKind::Pause | DelegationKind::Resume | DelegationKind::Stop
        )
    {
        return Err("delegation/wrong_session".into());
    }
    let child = d.child_id.ok_or("delegation/unavailable")?;
    let lane = delivery::track(child);
    let _guard = lane.gate.lock().map_err(|_| "delegation/locked")?;
    if matches!(
        action.kind,
        DelegationKind::Accept | DelegationKind::Complete
    ) {
        let latest = db
            .delegate_get(parent)
            .map_err(reason)?
            .ok_or("delegation/invalid")?;
        // 用户验收后可以立即派下一件。旧会话不能在交付后继续写。
        if latest.dispatch_id != action.dispatch_id
            || latest.version != action.version
            || latest.child_id != Some(child)
            || !matches!(
                latest.state,
                DelegationState::Submitted | DelegationState::Accepted
            )
        {
            return Err("delegation/conflict".into());
        }
        if latest.state == DelegationState::Submitted {
            launch::finish_writer(&db, &latest)?;
        }
    }
    let mut opened = false;
    let updated = commit_reply(&db, parent, action, |current| {
        if current.child_id != Some(child) {
            return Err("delegation/conflict".into());
        }
        identity::validate(&db, current)?;
        let needs_active = matches!(
            action.kind,
            DelegationKind::Answer | DelegationKind::Revise | DelegationKind::Resume
        );
        if needs_active && !crate::acp::is_active(child) {
            launch::resume(app, current)?;
            opened = true;
        }
        if !identity::matches_worker(child, current) {
            return Err("delegation/resume_failed".into());
        }
        Ok(())
    })
    .inspect_err(|_| {
        // 校验期间若另一个客户端先变更了任务，不留未受理操作启动的执行进程。
        if opened {
            let _ = crate::acp::stop(child);
        }
    })?;
    changed(app, &updated);
    if updated.child_id != Some(child) || updated.dispatch_id != action.dispatch_id {
        return Ok(updated);
    }
    match updated.state {
        DelegationState::Pausing | DelegationState::Stopping => {
            launch::request_stop(app, &updated);
        }
        DelegationState::Running => wake(app, child),
        _ => {}
    }
    Ok(updated)
}

fn commit_reply(
    db: &Store,
    parent: i64,
    action: &DelegationAction,
    activate: impl FnOnce(&Delegation) -> Result<(), String>,
) -> Result<Delegation, String> {
    if matches!(
        action.kind,
        DelegationKind::Answer | DelegationKind::Revise | DelegationKind::Resume
    ) {
        let current = db.delegate_preflight(parent, action).map_err(reason)?;
        // 同一请求已递增版本，重放只读取原结果，不能恢复另一个执行者。
        if current.version != action.version {
            return Ok(current);
        }
        activate(&current)?;
    }
    db.delegate_act(parent, action).map_err(reason)
}

#[tauri::command]
pub(crate) async fn delegation_get(
    app: AppHandle,
    session_id: i64,
) -> Result<Option<Delegation>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let Some(d) = status(session_id)? else {
            return Ok(None);
        };
        launch::reconcile(&app, &d)?;
        Ok(status(session_id)?.map(delivery::visible))
    })
    .await
    .map_err(|_| "delegation/failed")?
}

#[tauri::command]
pub(crate) async fn delegation_history(session_id: i64) -> Result<Vec<Delegation>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let db = store()?;
        let parent = db
            .delegate_get(session_id)
            .map_err(reason)?
            .map(|task| task.parent_id)
            .unwrap_or(session_id);
        db.delegate_history(parent).map_err(reason)
    })
    .await
    .map_err(|_| "delegation/failed")?
}

/// 侧栏层级查询。它一次返回所有会话的归属，搜索和重启后仍以 store marker 为准。
#[tauri::command]
pub(crate) async fn delegation_session_links(
) -> Result<Vec<meowo_protocol::delegation::DelegationSessionLink>, String> {
    tauri::async_runtime::spawn_blocking(move || store()?.delegate_session_links().map_err(reason))
        .await
        .map_err(|_| "delegation/failed")?
}

#[tauri::command]
pub(crate) async fn delegation_act(
    app: AppHandle,
    session_id: i64,
    action: DelegationAction,
) -> Result<Delegation, String> {
    if !parent_action(action.kind) {
        return Err("delegation/invalid".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        reply(&app, session_id, &action).map(delivery::visible)
    })
    .await
    .map_err(|_| "delegation/failed")?
}

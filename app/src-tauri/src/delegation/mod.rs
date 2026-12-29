//! 桌面委派的权限入口。请求只能指定当前会话和业务内容，子会话、原生线程、
//! 工作目录和账号都由宿主解析。模型只能经自己的协议通道调用对应角色的操作。

pub(crate) mod coordinator;
mod delivery;
pub(crate) mod dispatch;
pub(crate) mod handover;
mod identity;
mod launch;
#[cfg(test)]
mod parallel_tests;
#[cfg(test)]
mod tests;
mod upgrade;
pub(crate) mod worker;
mod workspace;

use meowo_protocol::delegation::*;
use meowo_store::{Store, StoreError};
use tauri::{AppHandle, Emitter};

pub(crate) use delivery::{
    closed, completed, profile_changed, reopened, track, track_receipt, turn_done, user_input, wake,
};
pub(crate) use identity::{check_session_change, pinned, DEFAULT_MODEL};
pub(crate) use launch::{
    before_reopen, pinned_policy, reject_replacement, reject_worker, worker_policy,
};
pub(crate) use worker::{can_deliver, tool_call, turn_started};

#[derive(serde::Serialize, Debug, PartialEq)]
pub(crate) struct DelegationCapabilities {
    delegate: bool,
    coordinator: bool,
}

#[tauri::command]
pub(crate) fn delegation_capabilities(provider: String) -> DelegationCapabilities {
    let delegate = cfg!(windows) && crate::acp::delegator::for_provider(&provider).is_some();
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
                    | "delegation/duplicate"
                    | "delegation/shared_directory"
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

/// 这个会话自己在执行的任务。主会话和普通会话没有。
fn own_task(db: &Store, sid: i64) -> Result<Option<Delegation>, String> {
    Ok(db
        .delegate_get(sid)
        .map_err(reason)?
        .filter(|d| d.child_id == Some(sid)))
}

/// 同 [`own_task`]，读不到时当作没有，只用来收紧权限。
pub(crate) fn worker_task(sid: i64) -> Option<Delegation> {
    store().and_then(|db| own_task(&db, sid)).ok().flatten()
}

/// 会话名下要跟进的任务：执行者是它自己那件，主会话是还没验收的全部。
fn tasks_of(db: &Store, sid: i64) -> Result<Vec<Delegation>, String> {
    match own_task(db, sid)? {
        Some(own) => Ok(vec![own]),
        None => db.delegate_tasks(sid).map_err(reason),
    }
}

/// 任务名取目标的第一行。编号会随派发增长，只报编号对不上是哪件事。
pub(crate) fn task_name(goal: &str) -> String {
    let line = goal.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default();
    if line.chars().count() <= 60 {
        return line.into();
    }
    line.chars().take(59).chain(['…']).collect()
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
    if !parent_action(action.kind) {
        return Err("delegation/invalid".into());
    }
    let db = store()?;
    // 认准操作里写的那次派发。主会话同时有几件任务，不能拿最近的一件代替。
    let d = db
        .delegate_dispatch(&action.dispatch_id)
        .map_err(|_| "delegation/conflict")?;
    let parent = d.parent_id;
    if session_id != parent && d.child_id != Some(session_id) {
        return Err("delegation/conflict".into());
    }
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
    if d.child_id.is_none() && action.kind == DelegationKind::Stop {
        let stopped = db.delegate_act(parent, action).map_err(reason)?;
        changed(app, &stopped);
        // 读到之后它刚好启动完成，进程要照常关掉。
        if stopped.state == DelegationState::Stopping {
            launch::request_stop(app, &stopped);
        }
        return Ok(stopped);
    }
    let child = d.child_id.ok_or("delegation/unavailable")?;
    let lane = delivery::track(child);
    let _guard = lane.gate.lock().map_err(|_| "delegation/locked")?;
    if action.kind == DelegationKind::Accept {
        let latest = db
            .delegate_dispatch(&action.dispatch_id)
            .map_err(reason)?;
        // 用户验收后可以立即派下一件。旧会话不能在交付后继续写。
        if latest.version != action.version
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
        identity::validate(current)?;
        let needs_active = matches!(
            action.kind,
            DelegationKind::Answer | DelegationKind::Revise | DelegationKind::Resume
        );
        if needs_active && !crate::acp::is_active(child) {
            launch::resume(app, current)?;
            opened = true;
        }
        let native_ok = if current.state == DelegationState::Running
            && crate::acp::worker_needs_restart(child)
        {
            identity::matches_worker_native(child, current)
        } else {
            identity::matches_worker(child, current)
        };
        if !native_ok {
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
        let db = store()?;
        let Some(d) = db.delegate_get(session_id).map_err(reason)? else {
            return Ok(None);
        };
        launch::reconcile(&app, &d)?;
        let latest = db.delegate_get(session_id).map_err(reason)?;
        Ok(latest.map(delivery::visible))
    })
    .await
    .map_err(|_| "delegation/failed")?
}

/// 主会话还没有验收的全部任务，按编号排列。执行者的会话只返回它自己那件。
#[tauri::command]
pub(crate) async fn delegation_tasks(
    app: AppHandle,
    session_id: i64,
) -> Result<Vec<Delegation>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let db = store()?;
        for d in tasks_of(&db, session_id)? {
            launch::reconcile(&app, &d)?;
        }
        let tasks = tasks_of(&db, session_id)?;
        Ok(tasks.into_iter().map(delivery::visible).collect())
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

/// 仅限桌面端执行者输入框调用，不注册到协调或执行者 MCP 工具。
#[tauri::command]
pub(crate) async fn delegation_update_settings(
    app: AppHandle,
    session_id: i64,
    update: DelegationSettingsUpdate,
) -> Result<Delegation, String> {
    tauri::async_runtime::spawn_blocking(move || {
        update_settings(&app, session_id, &update).map(delivery::visible)
    })
    .await
    .map_err(|_| "delegation/failed")?
}

fn update_settings(
    app: &AppHandle,
    session_id: i64,
    update: &DelegationSettingsUpdate,
) -> Result<Delegation, String> {
    if update.permission_mode.as_deref() == Some("plan") {
        return Err("delegation/invalid".into());
    }
    let db = store()?;
    let current = db
        .delegate_dispatch(&update.dispatch_id)
        .map_err(|_| "delegation/conflict")?;
    if session_id != current.parent_id {
        return Err("delegation/wrong_session".into());
    }
    let effort = match update.effort.as_deref() {
        None => None,
        Some("") => Some(None),
        Some(level) => Some(Some(level)),
    };
    let Some(child) = current.child_id else {
        let updated = db
            .delegate_update_settings(
                current.parent_id,
                &update.dispatch_id,
                update.model.as_deref(),
                effort,
                update.permission_mode.as_deref(),
            )
            .map_err(reason)?;
        changed(app, &updated);
        return Ok(updated);
    };
    let lane = delivery::track(child);
    let _guard = lane.gate.lock().map_err(|_| "delegation/locked")?;
    let updated = db
        .delegate_update_settings(
            current.parent_id,
            &update.dispatch_id,
            update.model.as_deref(),
            effort,
            update.permission_mode.as_deref(),
        )
        .map_err(reason)?;
    launch::sync_worker_launch_args(&db, &updated)?;
    if crate::acp::is_active(child) {
        if let Some(host) = crate::acp::delegator::for_provider(&updated.provider) {
            let needs_restart = host.update_worker_settings(child, &updated)?;
            if needs_restart && updated.state != DelegationState::Running {
                let _ = launch::finish_writer(&db, &updated);
            }
        }
        crate::watch::emit_board_changed(app, "delegation-settings");
    }
    changed(app, &updated);
    Ok(updated)
}

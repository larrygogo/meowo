//! 子会话必须能按原账号、原目录和原线程恢复。普通会话的自动换号、空线程替换、
//! 终端降级和再次分叉对已绑定的执行者都不安全。

use super::*;
use meowo_protocol::delegation::DelegationState as State;
use serde_json::Value;
use std::collections::HashMap;
use tauri::Manager;

fn ensure_profile(d: &Delegation) -> Result<(), String> {
    let provider = d.provider.as_str();
    if crate::profile::active_id(provider) != d.profile_id
        || d.profile_id
            .as_deref()
            .is_some_and(|id| !crate::profile::exists(provider, id))
    {
        return Err("delegation/profile".into());
    }
    Ok(())
}

fn selections(write: bool) -> HashMap<String, String> {
    HashMap::from([
        (crate::terminal::CHAT_SESSION_MARKER.into(), "chat".into()),
        (
            "approval".into(),
            if write { "ask" } else { "readOnly" }.into(),
        ),
    ])
}

fn permission_option(provider: &str) -> Option<&'static meowo_agent::LaunchOption> {
    meowo_agent::registry::by_id(provider)?
        .launch_options()
        .iter()
        .find(|o| o.id == "permission" || o.id == "approval")
}

pub(super) fn effective_mode(d: &Delegation) -> &str {
    if let Some(mode) = d.permission_mode.as_deref() {
        return mode;
    }
    let has_read_only = permission_option(&d.provider)
        .is_some_and(|o| o.choices.iter().any(|c| c.id == "readOnly"));
    if has_read_only {
        if d.workspace_write { "ask" } else { "readOnly" }
    } else if d.workspace_write {
        "default"
    } else {
        "dontAsk"
    }
}

pub(super) fn policy_for(mode: &str) -> Result<Value, String> {
    let agent = meowo_agent::registry::by_id(meowo_agent::id::CODEX.as_str())
        .ok_or("delegation/unsupported")?;
    let choice = match mode {
        "readOnly" | "ask" | "approveForMe" | "yolo" => mode,
        _ => return Err("delegation/invalid".into()),
    };
    let sel = HashMap::from([
        (crate::terminal::CHAT_SESSION_MARKER.into(), "chat".into()),
        ("approval".into(), choice.into()),
    ]);
    let mut p = meowo_agent::acp::codex_permission_policy(agent.launch_options(), &sel)
        .ok_or("delegation/unsupported")?;
    p["dynamicTools"] = worker::tools();
    // 0.179 默认另带原生 multi_agent_v1，必须从执行者的工具集合移除，禁止继续分派。
    p["config"] = serde_json::json!({"features.multi_agent":false,"features.multi_agent_v2":false});
    Ok(p)
}

#[cfg(test)]
pub(super) fn policy(write: bool) -> Result<Value, String> {
    policy_for(if write { "ask" } else { "readOnly" })
}

pub(crate) fn worker_policy(sid: i64) -> Result<Option<Value>, String> {
    let Some(d) = own_task(&store()?, sid)? else {
        return Ok(None);
    };
    ensure_profile(&d)?;
    pinned_policy(&d).map(Some)
}

pub(crate) fn pinned_policy(d: &Delegation) -> Result<Value, String> {
    let mut policy = policy_for(effective_mode(d))?;
    let model = d.model.as_deref().ok_or("delegation/model")?;
    // 没有指定时由 Codex 按自己的配置选，启动后再记下它报回的模型。
    if model != identity::DEFAULT_MODEL {
        policy["model"] = Value::String(model.into());
    }
    Ok(policy)
}

pub(super) fn sync_worker_launch_args(db: &Store, d: &Delegation) -> Result<(), String> {
    let Some(sid) = d.child_id else {
        return Ok(());
    };
    let mut choices: HashMap<String, String> = db
        .session_launch_args(sid)
        .map_err(reason)?
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default();
    choices.insert(crate::terminal::CHAT_SESSION_MARKER.into(), "chat".into());
    choices.insert("meowo.worker".into(), "1".into());
    choices.insert(
        "meowo.workerWrite".into(),
        u8::from(d.workspace_write).to_string(),
    );
    match d.model.as_deref() {
        Some(model) if model != identity::DEFAULT_MODEL => {
            choices.insert("model".into(), model.into());
        }
        _ => {
            choices.remove("model");
        }
    }
    match d.effort.as_deref() {
        Some(effort) if !effort.is_empty() => {
            choices.insert("effort".into(), effort.into());
        }
        _ => {
            choices.remove("effort");
        }
    }
    if let Some(mode) = d.permission_mode.as_deref() {
        let key = permission_option(&d.provider).map_or("approval", |o| o.id);
        choices.insert(key.into(), mode.into());
    }
    let args = serde_json::to_string(&choices).map_err(|_| "delegation/failed")?;
    db.set_session_launch_args(sid, &args).map_err(reason)
}

pub(super) fn start(app: &AppHandle, d: &Delegation) -> Result<i64, String> {
    let agent = meowo_agent::registry::by_id(&d.provider).ok_or("delegation/unsupported")?;
    if !meowo_agent::acp::chat_version_ok(
        agent.chat_protocol().and_then(|p| p.min_version()),
        crate::acp::chat_cli_version(agent).as_deref(),
    ) {
        return Err("delegation/unsupported".into());
    }
    ensure_profile(d)?;
    crate::agent_launch::check_command(agent).map_err(|_| "delegation/unavailable")?;
    let mut choices = selections(d.workspace_write);
    let model = d.model.clone().ok_or("delegation/model")?;
    if model != identity::DEFAULT_MODEL {
        choices.insert("model".into(), model);
    }
    if let Some(effort) = d.effort.as_deref().filter(|e| !e.is_empty()) {
        choices.insert("effort".into(), effort.into());
    }
    if let Some(mode) = d.permission_mode.as_deref() {
        let key = permission_option(&d.provider).map_or("approval", |o| o.id);
        choices.insert(key.into(), mode.into());
    }
    choices.insert("meowo.worker".into(), "1".into());
    choices.insert(
        "meowo.workerWrite".into(),
        u8::from(d.workspace_write).to_string(),
    );
    let args = serde_json::to_string(&choices).map_err(|_| "delegation/failed")?;
    let profile = d.profile_id.as_deref();
    let env = crate::terminal::launch_env_for_exact_profile(agent, profile);
    let mut argv = crate::agent_launch::chat_session_argv(agent, &choices);
    argv.extend(crate::session_settings::args_for_selections(
        agent,
        &choices,
        &crate::profile::env_of(agent.id(), profile),
        Some(std::path::Path::new(&d.cwd)),
        false,
    ));
    let argv = crate::profile::argv_of(agent.id(), profile, argv);
    let broker = app.state::<crate::AppState>().ptys.clone();
    let db = store()?;
    ensure_profile(d)?;
    let host = crate::acp::delegator::for_provider(&d.provider).ok_or("delegation/unsupported")?;
    let sid = host
        .start_worker(
            &crate::acp::adapter::Launch {
                app: app.clone(),
                broker,
                provider: &d.provider,
                options: agent.launch_options(),
                argv: &argv,
                cwd: &d.cwd,
                env: &env,
                selections: &choices,
                adopt: None,
            },
            d,
        )
    .map_err(|err| match err.split_whitespace().next().unwrap_or("") {
        "delegation/sandbox" => "delegation/sandbox",
        "delegation/model" => "delegation/model",
        "delegation/config" => "delegation/config",
        "delegation/profile" => "delegation/profile",
        "delegation/locked" => "delegation/locked",
        _ => "delegation/unavailable",
    })?;
    if db.set_session_launch_args(sid, &args).is_err() || !crate::acp::is_active(sid) {
        let _ = crate::acp::stop(sid);
        return Err("delegation/locked".into());
    }
    Ok(sid)
}

pub(crate) fn reject_worker(db: &Store, sid: i64) -> Result<(), String> {
    if own_task(db, sid)?.is_some() {
        return Err("delegation/locked".into());
    }
    Ok(())
}

pub(crate) fn reject_replacement(db: &Store, sid: i64) -> Result<(), String> {
    reject_worker(db, sid)?;
    db.delegate_check_replacement(sid).map_err(reason)
}

// 两个桌面实例可能同时从同一份库恢复子会话。进程锁直到协议握手、登记 PID 后才释放；
// 进程异常退出时操作系统自动释放锁，不按超时猜测旧执行者已经退出。
pub(super) fn resume_lock(path: &std::path::Path, sid: i64) -> Result<std::fs::File, String> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension(format!("delegation-{sid}.lock")))
        .map_err(|_| "delegation/resume_failed")?;
    file.try_lock().map_err(|_| "delegation/locked")?;
    Ok(file)
}

pub(crate) fn before_reopen(
    db: &Store,
    sid: i64,
    intent: Option<&Delegation>,
) -> Result<Option<std::fs::File>, String> {
    let Some(d) = own_task(db, sid)? else {
        return if intent.is_none() {
            Ok(None)
        } else {
            Err("delegation/conflict".into())
        };
    };
    if !(matches!(
        d.state,
        State::Running | State::Waiting | State::Idle | State::Submitted
    ) || (d.state == State::Failed && !d.can_reassign)
        || (intent.is_some() && d.state == State::Paused))
    {
        return Err("delegation/locked".into());
    }
    if d.state == State::Submitted {
        db.delegate_check_directory(&d.dispatch_id).map_err(reason)?;
    }
    let guard = resume_lock(&crate::db_path(), sid)?;
    let expected = intent.unwrap_or(&d);
    // 拿到锁之后重读一次，等锁期间任务可能已被停止或退回。
    let current = db.delegate_dispatch(&d.dispatch_id).map_err(reason)?;
    if expected.dispatch_id != current.dispatch_id
        || expected.version != current.version
        || expected.state != current.state
        || current.child_id != Some(sid)
        || d.child_native_id != current.child_native_id
    {
        return Err("delegation/conflict".into());
    }
    if !offline(db, sid)? {
        return Err("delegation/locked".into());
    }
    let header = db.session_header(sid).map_err(reason)?;
    if header.provider != d.provider
        || header.superseded_by.is_some()
        || header.cwd.as_deref() != Some(d.cwd.as_str())
        || header.profile != d.profile_id
        || d.child_native_id.as_deref() != Some(header.cc_session_id.as_str())
    {
        return Err("delegation/conflict".into());
    }
    ensure_profile(&d)?;
    Ok(Some(guard))
}

pub(super) fn resume(app: &AppHandle, current: &Delegation) -> Result<(), String> {
    let child = current.child_id.ok_or("delegation/conflict")?;
    let broker = app.state::<crate::AppState>().ptys.clone();
    crate::terminal::reopen_checked_chat(app.clone(), broker, child, false, Some(current)).map_err(
        |err| {
            if err.starts_with("delegation/") {
                err
            } else {
                "delegation/resume_failed".into()
            }
        },
    )
}

// 另一台本机客户端也可能持有会话。仅仅「本实例没有进程」不能证明写入方已经退出。
// 上次崩溃时保留了 PID，快照取不到时也不能把没有证据当作已退出。
pub(super) fn offline(db: &Store, sid: i64) -> Result<bool, String> {
    if crate::acp::owns_session(sid) {
        return Ok(false);
    }
    if let Some(_pid) = db.session_pid(sid).map_err(reason)? {
        #[cfg(windows)]
        if let Ok(pid) = u32::try_from(_pid) {
            let processes = crate::proc::snapshot_processes();
            return Ok(processes.contains_key(&std::process::id()) && !processes.contains_key(&pid));
        }
        return Ok(false);
    }
    Ok(db.get_session(sid).map_err(reason)?.status == meowo_store::SessionStatus::Ended.as_str())
}

pub(super) fn finish_writer(db: &Store, d: &Delegation) -> Result<(), String> {
    let sid = d.child_id.ok_or("delegation/unavailable")?;
    if crate::acp::is_active(sid) {
        // turn/interrupt 的应答只说明请求已收到。结束执行进程 并等待它实际退出，
        // 确保后台命令也随进程树收掉；继续时再接上原 thread。
        let _ = crate::acp::cancel(sid);
        let _ = crate::acp::stop(sid);
        for _ in 0..150 {
            if !crate::acp::owns_session(sid) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    if !offline(db, sid)? {
        return Err("delegation/locked".into());
    }
    Ok(())
}

/// 完成后留一会儿，方便接着补充要求，之后关掉进程。会话和内容都在，再发消息会重新打开。
const KEEP_OPEN: std::time::Duration = std::time::Duration::from_secs(120);

pub(super) fn close_when_idle(done: &Delegation) {
    let (dispatch, version) = (done.dispatch_id.clone(), done.version);
    let Some(sid) = done.child_id else { return };
    std::thread::spawn(move || {
        std::thread::sleep(KEEP_OPEN);
        let lane = delivery::track(sid);
        let Ok(_guard) = lane.gate.lock() else { return };
        let Ok(db) = store() else { return };
        // 期间补充过要求的，版本已经变了，等它再次完成时重新计时。
        let same = |d: &Delegation| d.version == version && d.state == State::Submitted;
        if db.delegate_dispatch(&dispatch).is_ok_and(|d| same(&d) && finish_writer(&db, &d).is_err()) {
            eprintln!("[delegation] 执行者完成后没能关闭，留给用户处理");
        }
    });
}

pub(super) fn request_stop(app: &AppHandle, d: &Delegation) {
    let app = app.clone();
    let before = d.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let Some(sid) = before.child_id else { return };
        let lane = delivery::track(sid);
        let Ok(_guard) = lane.gate.lock() else { return };
        let Ok(db) = store() else { return };
        let Ok(now) = db.delegate_dispatch(&before.dispatch_id) else {
            return;
        };
        if now.version != before.version || now.state != before.state {
            return;
        }
        if finish_writer(&db, &now).is_ok() {
            let _ = reconcile(&app, &now);
        }
    });
}

/// 停止要等执行进程真正退出。等到结果再答复，主会话才知道能不能接着自己做。
/// 退出确认最多 3 秒（见 finish_writer），等不到就如实返回「正在停止」。
pub(super) fn await_stopped(db: &Store, d: Delegation) -> Delegation {
    let mut latest = d;
    for _ in 0..100 {
        if latest.state != State::Stopping {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
        match db.delegate_dispatch(&latest.dispatch_id) {
            Ok(now) => latest = now,
            Err(_) => break,
        }
    }
    latest
}

pub(super) fn reconcile(app: &AppHandle, d: &Delegation) -> Result<(), String> {
    let Some(sid) = d.child_id else { return Ok(()) };
    let db = store()?;
    if !offline(&db, sid)? {
        return Ok(());
    }
    if matches!(d.state, State::Pausing | State::Stopping) {
        if let Ok(updated) = db.delegate_terminated(d.parent_id, &d.dispatch_id, sid, d.version) {
            changed(app, &updated);
        }
    } else if d.state == State::Running
        && !d.events.iter().any(|e| {
            e.target_id == Some(sid)
                && matches!(
                    e.delivery,
                    DelegationDelivery::Claimed | DelegationDelivery::Pending
                )
        })
    {
        worker::idle(app, sid, d, false);
    }
    Ok(())
}

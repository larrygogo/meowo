//! 派发和重派。一批任务先逐件登记，再同时启动，其中一件失败不影响其余。

use super::*;
use meowo_store::delegation::LaunchPermit;

pub(crate) struct Order {
    pub(crate) goal: String,
    pub(crate) write: bool,
    pub(crate) placement: Placement,
}

pub(crate) enum Placement {
    New {
        agent: Option<String>,
        model: Option<String>,
        worktree: Option<Worktree>,
    },
    /// 重派停下的那一次。家族、账号、模型和目录都照旧。
    Retry(String),
}

pub(crate) struct Worktree {
    pub(crate) name: Option<String>,
    pub(crate) repo: Option<String>,
}

/// 同一次工具调用里各件任务的请求号。交接记录按同样的规则查回整批。
pub(super) fn request_id(call: &str, index: usize) -> String {
    if index == 0 {
        call.into()
    } else {
        format!("{call}#{index}")
    }
}

/// 整批都不能派时返回 `Err`；否则逐件返回结果，顺序与 `orders` 一致。
pub(crate) fn dispatch(
    app: &AppHandle,
    parent: i64,
    call: &str,
    orders: &[Order],
) -> Result<Vec<Result<Delegation, String>>, String> {
    if !cfg!(windows) || crate::acp::codex::is_worker(parent) {
        return Err("delegation/unsupported".into());
    }
    let host = crate::acp::delegator::of(parent).ok_or("delegation/unsupported")?;
    let lane = delivery::track(parent);
    let gate = lane.gate.lock().map_err(|_| "delegation/locked")?;
    let db = store()?;
    let header = db.session_header(parent).map_err(reason)?;
    if header.cc_session_id.trim().is_empty()
        || !delegation_capabilities(header.provider.clone()).delegate
    {
        return Err("delegation/unsupported".into());
    }
    if own_task(&db, parent)?.is_some() {
        return Err("delegation/locked".into());
    }
    let cwd = header
        .cwd
        .as_deref()
        .filter(|s| std::path::Path::new(s).is_dir())
        .ok_or("delegation/unavailable")?;
    coordinator::check_write(&db, parent, orders.iter().any(|o| o.write), header.profile.as_deref())?;
    // 申请写入时可能等用户很久，临近占位再核验一次本轮没有被取消。
    if !host.may_dispatch(parent, call) {
        return Err("delegation/locked".into());
    }
    let reserved: Vec<_> = orders
        .iter()
        .enumerate()
        .map(|(index, order)| reserve(&db, parent, &header, cwd, &request_id(call, index), order))
        .collect();
    // 预留已落库，主会话的下一句不用等执行者启动。
    drop(gate);
    Ok(launch_all(reserved, |task, permit| {
        spawn_reserved(app, &store()?, task, permit)
    }))
}

type Reserved = Result<(Delegation, Option<LaunchPermit>), String>;

fn reserve(
    db: &Store,
    parent: i64,
    header: &meowo_store::store::SessionHeader,
    cwd: &str,
    request: &str,
    order: &Order,
) -> Reserved {
    let (agent, model, worktree) = match &order.placement {
        Placement::Retry(prior) => {
            let old = db.delegate_dispatch(prior).map_err(reason)?;
            identity::validate(&old)?;
            let model = old.model.as_deref().ok_or("delegation/model")?;
            let profile = old.profile_id.as_deref();
            return db
                .delegate_reserve_bound(
                    parent, request, &order.goal, &old.cwd, profile, Some(prior), order.write,
                    &old.provider, model,
                )
                .map_err(reason);
        }
        Placement::New { agent, model, worktree } => (agent, model, worktree),
    };
    let (provider, profile, model) =
        identity::placement(db, parent, header, agent.as_deref(), model.as_deref())?;
    let bind = |cwd: &str| {
        db.delegate_reserve_bound(
            parent, request, &order.goal, cwd, profile.as_deref(), None, order.write, &provider, &model,
        )
        .map_err(reason)
    };
    let Some(wanted) = worktree else {
        return bind(cwd);
    };
    // 同一件事已经在做时不必建了再删。登记时还会在事务里再核对一次。
    let open = db.delegate_tasks(parent).map_err(reason)?;
    if open.iter().any(|d| d.goal == order.goal && identity::active(d)) {
        return Err("delegation/duplicate".into());
    }
    let made = workspace::create(cwd, wanted)?;
    bind(&made.cwd).inspect_err(|_| made.discard())
}

pub(super) fn launch_all(
    reserved: Vec<Reserved>,
    start: impl Fn(Delegation, LaunchPermit) -> Result<Delegation, String> + Sync,
) -> Vec<Result<Delegation, String>> {
    std::thread::scope(|scope| {
        let start = &start;
        let running: Vec<_> = reserved
            .into_iter()
            .map(|slot| {
                scope.spawn(move || match slot? {
                    (task, Some(permit)) => start(task, permit),
                    // 没有许可说明这次请求登记过，不能再启动第二个执行者。
                    (task, None) => Ok(task),
                })
            })
            .collect();
        running
            .into_iter()
            .map(|job| job.join().unwrap_or_else(|_| Err("delegation/failed".into())))
            .collect()
    })
}

pub(super) fn spawn_reserved(
    app: &AppHandle,
    db: &Store,
    d: Delegation,
    permit: LaunchPermit,
) -> Result<Delegation, String> {
    let parent = d.parent_id;
    changed(app, &d);
    // start 本身从不投递回合。握手失败或校验失败会关闭进程；若宿主在 start 和
    // bind 之间退出，数据库只保留启动意图，后续重试没有许可，不会再开一个执行者。
    let sid = match launch::start(app, &d) {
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
    let started = crate::acp::delegator::for_provider(&d.provider)
        .and_then(|host| host.worker_model(sid))
        .ok_or_else(|| "delegation/model".to_string())
        .and_then(|model| db.delegate_resolve_model(&d.dispatch_id, &model, &permit).map_err(reason))
        .map(|task| Delegation {
            child_native_id: db.session_header(sid).ok().map(|h| h.cc_session_id),
            ..task
        });
    if !started.is_ok_and(|task| identity::matches_worker(sid, &task)) {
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

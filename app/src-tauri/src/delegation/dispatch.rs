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
        /// 主会话明确说了留在当前目录，不管别人是不是也在改。
        shared: bool,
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
    let db = store()?;
    let made = prepare(&db, parent, orders)?;
    let discard = || made.iter().flatten().flatten().for_each(workspace::Made::discard);
    let lane = delivery::track(parent);
    let reserved = lane
        .gate
        .lock()
        .map_err(|_| "delegation/locked".to_string())
        .and_then(|_gate| reserve_all(&db, host, parent, call, orders, &made))
        .inspect_err(|_| discard())?;
    // 预留已落库，主会话的下一句不用等执行者启动。
    Ok(launch_all(reserved, |task, permit| {
        spawn_reserved(app, &store()?, task, permit)
    }))
}

type Prepared = Option<Result<workspace::Made, String>>;

/// 建 worktree 要跑几秒 git，放在占住主会话之前，用户这时仍能发消息。
fn prepare(db: &Store, parent: i64, orders: &[Order]) -> Result<Vec<Prepared>, String> {
    let cwd = db.session_header(parent).map_err(reason)?.cwd.unwrap_or_default();
    let open = db.delegate_tasks(parent).map_err(reason)?;
    let create = |order: &Order| {
        let Placement::New { worktree: Some(wanted), .. } = &order.placement else { return None };
        // 同一件事已经在做时不必建了再删。登记时还会在事务里再核对一次。
        if open.iter().any(|d| d.goal == order.goal && identity::active(d)) {
            return Some(Err("delegation/duplicate".into()));
        }
        Some(workspace::create(&cwd, wanted))
    };
    Ok(orders.iter().map(create).collect())
}

fn reserve_all(
    db: &Store,
    host: &dyn crate::acp::delegator::Delegator,
    parent: i64,
    call: &str,
    orders: &[Order],
    made: &[Prepared],
) -> Result<Vec<Reserved>, String> {
    let header = db.session_header(parent).map_err(reason)?;
    if header.cc_session_id.trim().is_empty()
        || !delegation_capabilities(header.provider.clone()).delegate
    {
        return Err("delegation/unsupported".into());
    }
    if own_task(db, parent)?.is_some() {
        return Err("delegation/locked".into());
    }
    let cwd = header
        .cwd
        .as_deref()
        .filter(|s| std::path::Path::new(s).is_dir())
        .ok_or("delegation/unavailable")?;
    coordinator::check_write(db, parent, orders.iter().any(|o| o.write), header.profile.as_deref())?;
    // 申请写入时可能等用户很久，临近占位再核验一次本轮没有被取消。
    if !host.may_dispatch(parent, call) {
        return Err("delegation/locked".into());
    }
    Ok(orders
        .iter()
        .zip(made)
        .enumerate()
        .map(|(index, (order, made))| {
            reserve(db, parent, &header, cwd, &request_id(call, index), order, made)
        })
        .collect())
}

type Reserved = Result<(Delegation, Option<LaunchPermit>), String>;

fn reserve(
    db: &Store,
    parent: i64,
    header: &meowo_store::store::SessionHeader,
    cwd: &str,
    request: &str,
    order: &Order,
    made: &Prepared,
) -> Reserved {
    let (agent, model, shared) = match &order.placement {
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
        Placement::New { agent, model, shared, .. } => (agent, model, *shared),
    };
    let made = match made {
        Some(Err(error)) => return Err(error.clone()),
        Some(Ok(made)) => Some(made),
        None => None,
    };
    let cwd = made.map_or(cwd, |made| made.cwd.as_str());
    identity::placement(db, parent, header, agent.as_deref(), model.as_deref())
        .and_then(|(provider, profile, model)| {
            let (goal, profile) = (order.goal.as_str(), profile.as_deref());
            // 建 worktree 期间，做完的执行者可能又被叫起来改这个目录，所以登记时还要再核对。
            if made.is_none() && !shared {
                db.delegate_reserve_alone(parent, request, goal, cwd, profile, order.write, &provider, &model)
            } else {
                db.delegate_reserve_bound(parent, request, goal, cwd, profile, None, order.write, &provider, &model)
            }
            .map_err(reason)
        })
        .inspect_err(|_| {
            if let Some(made) = made {
                made.discard();
            }
        })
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

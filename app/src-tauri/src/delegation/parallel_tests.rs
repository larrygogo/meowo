//! 一个主会话同时有多件任务时的派发、投递和锁定。

use super::*;
use delivery::Lane;
use meowo_protocol::delegation::DelegationKind as K;
use meowo_store::SessionStatus;
use std::sync::Barrier;

fn session(db: &Store, native: &str) -> i64 {
    let project = db.upsert_project_by_root("/test", "test", 1).unwrap();
    let (sid, _) = db.start_session(project, native, 1).unwrap();
    db.set_session_cwd(sid, "/test", 2).unwrap();
    db.set_session_provider(sid, "codex").unwrap();
    db.set_session_status(sid, SessionStatus::Waiting, 3).unwrap();
    sid
}

fn reserve(
    db: &Store,
    parent: i64,
    request: &str,
    goal: &str,
) -> Result<(Delegation, Option<meowo_store::delegation::LaunchPermit>), String> {
    db.delegate_reserve_bound(parent, request, goal, "/test", None, None, false, "codex", "m")
        .map_err(reason)
}

/// 派出一件并让执行者收到目标，返回执行者会话。
fn running(db: &Store, parent: i64, goal: &str) -> (i64, Delegation) {
    let (task, permit) = reserve(db, parent, goal, goal).unwrap();
    let child = session(db, &format!("{parent}-{goal}"));
    let task = db.delegate_bind(parent, &task.dispatch_id, child, &permit.unwrap()).unwrap();
    let event = db.delegate_claim(child).unwrap().unwrap();
    let token = event.claim_id.unwrap();
    db.delegate_settle(child, &event.id, &token, DeliveryOutcome::Delivered).unwrap();
    (child, task)
}

fn act(db: &Store, sender: i64, d: &Delegation, kind: K, body: &str) -> Delegation {
    let action = DelegationAction {
        id: format!("{kind:?}-{body}"),
        dispatch_id: d.dispatch_id.clone(),
        version: d.version,
        kind,
        body: body.into(),
        evidence: (kind == K::Result).then(|| "proof".into()),
    };
    db.delegate_act(sender, &action).unwrap()
}

fn deliver(db: &Store, sid: i64) -> Option<String> {
    let lane = Lane::default();
    let mut sent = None;
    delivery::deliver_to(db, sid, &lane, || true, |_| {}, |_, input| {
        sent = Some(input.text);
        Ok(())
    })
    .unwrap();
    if let Some(receipt) = lane.receipt.lock().unwrap().take() {
        let token = receipt.event.claim_id.unwrap();
        db.delegate_settle(sid, &receipt.event.id, &token, DeliveryOutcome::Delivered).unwrap();
    }
    sent
}

#[test]
fn delegation_parallel_batch_starts_together_and_keeps_failures_apart() {
    let db = Store::open_in_memory().unwrap();
    let parent = session(&db, "parent");
    let goals = ["a", "b", "c"];
    let batch = || {
        goals
            .iter()
            .enumerate()
            .map(|(i, goal)| reserve(&db, parent, &dispatch::request_id("call", i), goal))
            .collect::<Vec<_>>()
    };
    // 三件都到齐才放行。逐件启动的话这里会一直等下去。
    let together = Barrier::new(goals.len());
    let results = dispatch::launch_all(batch(), |task, _permit| {
        together.wait();
        if task.goal == "b" {
            return Err("delegation/unavailable".into());
        }
        Ok(task)
    });
    assert_eq!(results[0].as_ref().unwrap().number, 1);
    assert_eq!(results[1].as_ref().unwrap_err(), "delegation/unavailable");
    assert_eq!(results[2].as_ref().unwrap().number, 3);
    // 同一次调用重放只取回原来的任务，不会再启动一遍。
    let again = dispatch::launch_all(batch(), |_, _| panic!("重复启动"));
    let ids = |r: &[Result<Delegation, String>]| {
        [0, 2].map(|i| r[i].as_ref().unwrap().dispatch_id.clone())
    };
    assert_eq!(ids(&again), ids(&results));
    assert_eq!(db.delegate_tasks(parent).unwrap().len(), 3);
    assert_eq!(reserve(&db, parent, "other", "a").err().unwrap(), "delegation/duplicate");
}

#[test]
fn delegation_parallel_updates_name_their_task_and_carry_earlier_progress() {
    let db = Store::open_in_memory().unwrap();
    let parent = session(&db, "parent");
    let (one, first) = running(&db, parent, "修正日期\n细节");
    let (two, second) = running(&db, parent, "补充说明");
    act(&db, one, &first, K::Progress, "已定位");
    assert!(deliver(&db, parent).is_none());
    act(&db, two, &second, K::Question, "用哪种格式");
    act(&db, one, &first, K::Result, "已改好");
    let question = deliver(&db, parent).unwrap();
    assert!(question.contains("任务 2 ") && question.contains(r#""name":"补充说明""#));
    assert!(question.contains("用哪种格式") && !question.contains("已定位"));
    let result = deliver(&db, parent).unwrap();
    assert!(result.contains("任务 1 ") && result.contains(r#""name":"修正日期""#));
    assert!(result.contains(r#""progress":["已定位"]"#));
    // 退回后再次交付，不重复带上次已经送过的进展。
    let revised = act(&db, parent, &first, K::Revise, "再查一遍");
    deliver(&db, one).unwrap();
    act(&db, one, &revised, K::Progress, "已复查");
    act(&db, one, &revised, K::Result, "已复核");
    let result = deliver(&db, parent).unwrap();
    assert!(result.contains(r#""progress":["已复查"]"#) && !result.contains("已定位"));
    assert!(deliver(&db, parent).is_none());
}

#[test]
fn delegation_parallel_parent_stays_locked_until_the_last_task_ends() {
    let db = store().unwrap();
    let parent = session(&db, "parallel-lock");
    let (one, first) = running(&db, parent, "lock a");
    let (two, second) = running(&db, parent, "lock b");
    let locked = || {
        let changing = check_session_change(&db, parent).err();
        assert_eq!(changing.as_deref() == Some("delegation/active"), coordinating(parent).unwrap());
        coordinating(parent).unwrap()
    };
    let stop = |child, task: &Delegation| {
        let stopping = act(&db, parent, task, K::Stop, "stop");
        assert!(locked());
        db.delegate_terminated(parent, &task.dispatch_id, child, stopping.version).unwrap();
    };
    // 先停最新的一件。只看最新一件的话，这里就会误解锁。
    stop(two, &second);
    assert!(locked());
    assert_eq!(pinned_dispatch(&db, parent), Some(first.dispatch_id.clone()));
    assert_eq!(check_session_change(&db, one).unwrap_err(), "delegation/locked");
    stop(one, &first);
    assert!(!locked());
    assert_eq!(pinned_dispatch(&db, parent), None);
}

fn pinned_dispatch(db: &Store, sid: i64) -> Option<String> {
    active_task(db, sid).unwrap().map(|d| d.dispatch_id)
}

#[test]
fn delegation_parallel_handover_reports_the_whole_batch() {
    let db = store().unwrap();
    let parent = session(&db, "parallel-handover");
    let (failed, permit) = reserve(&db, parent, "batch", "handover a").unwrap();
    db.delegate_launch_failed(parent, &failed.dispatch_id, "x", &permit.unwrap()).unwrap();
    assert_eq!(handover::outcome(parent, "batch", true), "delegationFailed");
    let (task, permit) = reserve(&db, parent, "batch#1", "handover b").unwrap();
    assert_eq!(handover::outcome(parent, "batch", true), "delegationUnconfirmed");
    let child = session(&db, "parallel-handover-child");
    db.delegate_bind(parent, &task.dispatch_id, child, &permit.unwrap()).unwrap();
    assert_eq!(handover::outcome(parent, "batch", true), "delegated");
    // 另一次调用的请求号恰好以它开头，不能混进来。
    assert_eq!(handover::outcome(parent, "bat", false), "delegationUnconfirmed");
}

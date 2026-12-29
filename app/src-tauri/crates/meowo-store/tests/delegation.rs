use meowo_store::Store;

#[path = "delegation/identity.rs"]
mod identity;
#[path = "delegation/parallel.rs"]
mod parallel;

#[test]
fn reservation_creates_a_single_launch_permit() {
    let db = Store::open_in_memory().unwrap();
    let project = db.upsert_project_by_root("/work", "work", 1).unwrap();
    let (parent, _) = db.start_session(project, "parent", 2).unwrap();
    db.set_session_cwd(parent, "/work", 3).unwrap();
    db.set_session_provider(parent, "codex").unwrap();
    let reserve = || {
        db.delegate_reserve_bound(
            parent,
            "retry",
            "goal",
            "/work",
            None,
            None,
            false,
            "codex",
            "fixture-model",
        )
        .unwrap()
    };
    let (task, launch) = reserve();
    let (same, retry) = reserve();
    assert!(launch.is_some() && retry.is_none());
    assert_eq!(task.dispatch_id, same.dispatch_id);
    assert_eq!(db.delegate_get(parent).unwrap().unwrap(), task);
}

use meowo_protocol::delegation::{
    Delegation, DelegationAction, DelegationDelivery as Delivery, DelegationEvent,
    DelegationKind as Kind, DelegationState as State, DeliveryOutcome as Outcome,
};
use std::path::PathBuf;
use std::sync::Barrier;
use std::thread;

// 跨实例测试要用真正的文件和彼此独立的 WAL 连接，不能让同一个连接上的互斥锁替我们串行化。
struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        let unique = format!(
            "meowo-delegation-{}-{}-{:?}",
            std::process::id(),
            meowo_store::now_ms(),
            thread::current().id()
        );
        let path = std::env::temp_dir().join(unique);
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn open(&self) -> Store {
        Store::open(self.0.join("test.db")).unwrap()
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        for name in ["test.db", "test.db-shm", "test.db-wal"] {
            let _ = std::fs::remove_file(self.0.join(name));
        }
        std::fs::remove_dir(&self.0).unwrap();
    }
}

fn session(db: &Store, id: &str, provider: &str) -> i64 {
    let project = db.upsert_project_by_root("/same", "same", 1).unwrap();
    let (sid, _) = db.start_session(project, id, 2).unwrap();
    db.set_session_cwd(sid, "/same", 3).unwrap();
    db.set_session_provider(sid, provider).unwrap();
    sid
}

fn start(db: &Store) -> (i64, i64, Delegation) {
    let p = session(db, "parent", "codex");
    let c = session(db, "child", "codex");
    let (d, permit) = db
        .delegate_reserve_bound(
            p,
            "start",
            "goal",
            "/same",
            None,
            None,
            false,
            "codex",
            "fixture-model",
        )
        .unwrap();
    assert!(db.delegate_targets().unwrap().is_empty());
    let bound = db
        .delegate_bind(p, &d.dispatch_id, c, &permit.unwrap())
        .unwrap();
    assert_eq!(bound.child_native_id.as_deref(), Some("child"));
    (p, c, bound)
}

fn action(d: &Delegation, id: &str, kind: Kind) -> DelegationAction {
    DelegationAction {
        id: id.into(),
        dispatch_id: d.dispatch_id.clone(),
        version: d.version,
        kind,
        body: id.into(),
        evidence: (kind == Kind::Result).then(|| format!("proof-{id}")),
        attachments: Vec::new(),
    }
}

fn deliver(db: &Store, target: i64, kind: Kind) -> DelegationEvent {
    let e = db.delegate_claim(target).unwrap().unwrap();
    assert_eq!(e.kind, kind);
    assert_eq!(e.delivery, Delivery::Claimed);
    db.delegate_settle(
        target,
        &e.id,
        e.claim_id.as_deref().unwrap(),
        Outcome::Delivered,
    )
    .unwrap();
    e
}

#[test]
fn duplicate_actions_two_submissions_and_a_new_task() {
    let db = Store::open_in_memory().unwrap();
    let (p, c, d) = start(&db);
    assert_eq!(deliver(&db, c, Kind::Request).body, "goal");
    let q = action(&d, "question", Kind::Question);
    let waiting = db.delegate_act(c, &q).unwrap();
    assert_eq!(waiting.state, State::Waiting);
    assert_eq!(waiting, db.delegate_act(c, &q).unwrap());
    assert!(db
        .delegate_act(
            c,
            &DelegationAction {
                body: "changed".into(),
                ..q
            }
        )
        .is_err());
    assert!(db
        .delegate_act(p, &action(&d, "premature", Kind::Accept))
        .is_err());
    deliver(&db, p, Kind::Question);
    let answer = action(&d, "answer", Kind::Answer);
    let second = db.delegate_act(p, &answer).unwrap();
    assert_eq!(second, db.delegate_act(p, &answer).unwrap());
    assert_eq!(deliver(&db, c, Kind::Answer).version, 2);
    assert!(db
        .delegate_act(c, &action(&d, "old", Kind::Result))
        .is_err());
    let result = action(&second, "v1", Kind::Result);
    assert!(db
        .delegate_act(
            c,
            &DelegationAction {
                evidence: None,
                ..result.clone()
            }
        )
        .is_err());
    let submitted = db.delegate_act(c, &result).unwrap();
    assert_eq!(submitted.state, State::Submitted);
    deliver(&db, p, Kind::Result);
    assert_eq!(db.delegate_get(p).unwrap().unwrap().state, State::Submitted);
    let third = db
        .delegate_act(p, &action(&second, "return", Kind::Revise))
        .unwrap();
    assert_eq!(deliver(&db, c, Kind::Revise).version, 3);
    let resubmit = db
        .delegate_act(c, &action(&third, "v2", Kind::Result))
        .unwrap();
    assert_eq!(
        resubmit
            .events
            .iter()
            .filter_map(|e| e.evidence.as_deref())
            .collect::<Vec<_>>(),
        vec!["proof-v1", "proof-v2"]
    );
    let done = db
        .delegate_act(p, &action(&third, "accept", Kind::Accept))
        .unwrap();
    assert_eq!(done.state, State::Accepted);
    assert!(db.delegate_claim(p).unwrap().is_none());
    let (next, permit) = db
        .delegate_reserve_bound(
            p,
            "next",
            "next",
            "/same",
            None,
            None,
            false,
            "codex",
            "fixture-model",
        )
        .unwrap();
    assert!(permit.is_some());
    assert_ne!(next.run_id, d.run_id);
    assert_eq!(db.delegate_history(p).unwrap(), vec![next, done.clone()]);
    assert_eq!(db.delegate_get(c).unwrap().unwrap(), done);
    assert!(db
        .delegate_reserve_bound(
            p,
            "start",
            "goal",
            "/same",
            None,
            None,
            false,
            "codex",
            "fixture-model"
        )
        .unwrap()
        .1
        .is_none());
}

#[test]
fn old_schema_is_untouched_until_explicit_reservation() {
    let file = Scratch::new();
    let db = file.open();
    let p = session(&db, "legacy", "codex");
    let version = db.user_version().unwrap();
    let conn = rusqlite::Connection::open(file.0.join("test.db")).unwrap();
    let has_tables = || {
        conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE name LIKE 'delegation_%'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
    };
    assert!(db.delegate_get(p).unwrap().is_none());
    assert!(db.delegate_claim(p).unwrap().is_none());
    assert!(db.delegate_history(p).unwrap().is_empty());
    assert_eq!(has_tables(), 0);
    assert!(db
        .delegate_reserve_bound(
            p,
            "bad",
            " ",
            "/same",
            None,
            None,
            false,
            "codex",
            "fixture-model"
        )
        .is_err());
    assert_eq!(has_tables(), 0);
    db.delegate_reserve_bound(
        p,
        "ok",
        "goal",
        "/same",
        None,
        None,
        false,
        "codex",
        "fixture-model",
    )
    .unwrap();
    assert!(has_tables() > 0);
    let reopened = file.open();
    assert_eq!(reopened.user_version().unwrap(), version);
    assert_eq!(reopened.session_header(p).unwrap().cc_session_id, "legacy");
}

#[test]
fn simultaneous_reservation_and_claim_have_a_single_winner() {
    let file = Scratch::new();
    let db = file.open();
    let p = session(&db, "parent", "codex");
    let c = session(&db, "child", "codex");
    let race = Barrier::new(4);
    let permits = thread::scope(|s| {
        let handles = (0..4)
            .map(|_| {
                s.spawn(|| {
                    let conn = file.open();
                    race.wait();
                    conn.delegate_reserve_bound(
                        p,
                        "start",
                        "goal",
                        "/same",
                        None,
                        None,
                        false,
                        "codex",
                        "fixture-model",
                    )
                    .unwrap()
                    .1
                })
            })
            .collect::<Vec<_>>();
        handles
            .into_iter()
            .filter_map(|h| h.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(permits.len(), 1);
    let d = db.delegate_get(p).unwrap().unwrap();
    db.delegate_bind(p, &d.dispatch_id, c, &permits[0]).unwrap();
    assert_eq!(concurrent_claims(&file, [c; 4]).len(), 1);
}

fn concurrent_claims(file: &Scratch, targets: [i64; 4]) -> Vec<(i64, DelegationEvent)> {
    let race = &Barrier::new(targets.len());
    let connections = targets.map(|target| (target, file.open()));
    thread::scope(|s| {
        let handles = connections
            .into_iter()
            .map(|(target, conn)| {
                s.spawn(move || {
                    race.wait();
                    conn.delegate_claim(target).unwrap().map(|e| (target, e))
                })
            })
            .collect::<Vec<_>>();
        handles
            .into_iter()
            .filter_map(|h| h.join().unwrap())
            .collect()
    })
}

#[test]
fn unknown_start_cannot_be_reclaimed_or_attached_with_another_sessions_permit() {
    let file = Scratch::new();
    let (p, d) = {
        let db = file.open();
        let p = session(&db, "p", "codex");
        (
            p,
            db.delegate_reserve_bound(
                p,
                "id",
                "goal",
                "/same",
                None,
                None,
                false,
                "codex",
                "fixture-model",
            )
            .unwrap()
            .0,
        )
    };
    let db = file.open();
    let other = session(&db, "p2", "codex");
    let c = session(&db, "c", "codex");
    assert!(db
        .delegate_reserve_bound(
            p,
            "id",
            "goal",
            "/same",
            None,
            None,
            false,
            "codex",
            "fixture-model"
        )
        .unwrap()
        .1
        .is_none());
    assert!(db
        .delegate_reserve_bound(
            p,
            "another",
            "goal",
            "/same",
            None,
            Some(&d.dispatch_id),
            false,
            "codex",
            "fixture-model"
        )
        .is_err());
    let (d2, p2) = db
        .delegate_reserve_bound(
            other,
            "id",
            "goal",
            "/same",
            None,
            None,
            false,
            "codex",
            "fixture-model",
        )
        .unwrap();
    let permit = p2.unwrap();
    assert!(db.delegate_bind(p, &d.dispatch_id, c, &permit).is_err());
    assert!(db
        .delegate_launch_failed(p, &d.dispatch_id, "wrong", &permit)
        .is_err());
    assert_eq!(db.delegate_get(p).unwrap().unwrap(), d);
    let failed = db
        .delegate_launch_failed(other, &d2.dispatch_id, "preflight", &permit)
        .unwrap();
    assert!(failed.can_reassign);
    assert!(db
        .delegate_bind(other, &d2.dispatch_id, c, &permit)
        .is_err());
    let (retry, p3) = db
        .delegate_reserve_bound(
            other,
            "retry",
            "goal",
            "/same",
            None,
            Some(&d2.dispatch_id),
            false,
            "codex",
            "fixture-model",
        )
        .unwrap();
    assert!(p3.is_some());
    assert_eq!(retry.generation, 2);
}

#[test]
fn same_directory_and_same_event_id_do_not_confer_authority() {
    let file = Scratch::new();
    let db = file.open();
    let (p, c, d) = start(&db);
    let p2 = session(&db, "p2", "codex");
    let c2 = session(&db, "c2", "codex");
    db.set_session_profile(c2, Some("acct")).unwrap();
    let (other, permit) = db
        .delegate_reserve_bound(
            p2,
            "start",
            "goal",
            "/same",
            None,
            None,
            false,
            "codex",
            "fixture-model",
        )
        .unwrap();
    let permit = permit.unwrap();
    assert!(db
        .delegate_bind(p2, &other.dispatch_id, c2, &permit)
        .is_err());
    db.set_session_profile(c2, None).unwrap();
    db.delegate_bind(p2, &other.dispatch_id, c2, &permit)
        .unwrap();
    assert!(db
        .delegate_reserve_bound(
            c,
            "nest",
            "goal",
            "/same",
            None,
            None,
            false,
            "codex",
            "fixture-model"
        )
        .is_err());
    assert!(db
        .delegate_act(p2, &action(&d, "id", Kind::Answer))
        .is_err());
    assert!(db
        .delegate_act(c2, &action(&d, "id", Kind::Result))
        .is_err());
    assert!(db.delegate_act(c, &action(&d, "id", Kind::Answer)).is_err());
    assert!(db.delegate_act(p, &action(&d, "id", Kind::Result)).is_err());
    for (child, task) in [(c, &d), (c2, &other)] {
        deliver(&db, child, Kind::Request);
        db.delegate_act(child, &action(task, "id", Kind::Question))
            .unwrap();
    }
    assert_eq!(db.delegate_targets().unwrap(), [p, p2]);
    drop(db);

    // 同一目录、同一账号、同一问题编号。每个父会话都有两个独立连接争抢收件。
    let claims = concurrent_claims(&file, [p, p, p2, p2]);
    assert_eq!(claims.len(), 2);
    let db = file.open();
    for ((target, e), (parent, child, task, wrong)) in
        claims.iter().zip([(p, c, &d, p2), (p2, c2, &other, p)])
    {
        assert_eq!(*target, parent);
        assert_eq!(e.target_id, Some(parent));
        assert_eq!(e.sender_id, child);
        assert_eq!(e.dispatch_id, task.dispatch_id);
        assert_eq!(e.kind, Kind::Question);
        assert_eq!(e.id, "id");
        let token = e.claim_id.as_deref().unwrap();
        assert!(db
            .delegate_settle(wrong, "id", token, Outcome::Delivered)
            .is_err());
        let current = db.delegate_get(parent).unwrap().unwrap();
        assert_eq!(current.events.last(), Some(e));
        assert_eq!(db.delegate_requests(parent, "start").unwrap(), [current]);
    }
    for (parent, e) in claims {
        db.delegate_settle(
            parent,
            "id",
            e.claim_id.as_deref().unwrap(),
            Outcome::Delivered,
        )
        .unwrap();
        assert!(db.delegate_claim(parent).unwrap().is_none());
    }
    db.set_session_profile(c2, Some("acct")).unwrap();
    assert!(db
        .delegate_act(p2, &action(&other, "changed", Kind::Answer))
        .is_err());
}

#[test]
fn user_queue_precedes_delivery_and_lost_receipt_freezes_replay() {
    let file = Scratch::new();
    let (p, event) = {
        let db = file.open();
        let (p, c, d) = start(&db);
        deliver(&db, c, Kind::Request);
        db.delegate_act(c, &action(&d, "result", Kind::Result))
            .unwrap();
        let prompt = db.enqueue_prompt(p, "{}", 4).unwrap();
        assert!(db.delegate_claim(p).unwrap().is_none());
        let claimed = db.claim_queued_prompt(p, prompt.id, 5).unwrap().unwrap();
        assert!(db.delegate_targets().unwrap().is_empty());
        db.finish_claimed_prompts(&[prompt], true, 6).unwrap();
        assert!(db.delegate_targets().unwrap().is_empty());
        db.finish_claimed_prompts(&[claimed], true, 7).unwrap();
        assert_eq!(db.delegate_targets().unwrap(), vec![p]);
        (p, db.delegate_claim(p).unwrap().unwrap())
    };
    let db = file.open();
    assert!(db.delegate_claim(p).unwrap().is_none());
    let first = event.claim_id.as_deref().unwrap();
    db.delegate_settle(p, &event.id, first, Outcome::Unknown)
        .unwrap();
    assert!(db.delegate_claim(p).unwrap().is_none());
    db.delegate_settle(p, &event.id, first, Outcome::NotDelivered)
        .unwrap();
    let next = db.delegate_claim(p).unwrap().unwrap();
    let current = next.claim_id.as_deref().unwrap();
    assert_ne!(first, current);
    assert!(db
        .delegate_settle(p, &event.id, first, Outcome::Delivered)
        .is_err());
    assert!(db
        .delegate_settle(p, "wrong", current, Outcome::Delivered)
        .is_err());
    db.delegate_settle(p, &event.id, current, Outcome::Delivered)
        .unwrap();
    assert!(db
        .delegate_settle(p, &event.id, current, Outcome::Delivered)
        .is_err());
    let reopened = file.open();
    assert!(reopened.delegate_claim(p).unwrap().is_none());
    assert_eq!(
        reopened.delegate_get(p).unwrap().unwrap().state,
        State::Submitted
    );
}

#[test]
fn late_receipt_after_answer_settles_only_the_original_claim_without_blocking_the_next() {
    let file = Scratch::new();
    let db = file.open();
    let (p, c, d) = start(&db);
    deliver(&db, c, Kind::Request);
    db.delegate_act(c, &action(&d, "q", Kind::Question))
        .unwrap();
    let first = db.delegate_claim(p).unwrap().unwrap().claim_id.unwrap();
    db.delegate_settle(p, "q", &first, Outcome::NotDelivered)
        .unwrap();
    let receipt = db.delegate_claim(p).unwrap().unwrap().claim_id.unwrap();
    let answered = db.delegate_act(p, &action(&d, "a", Kind::Answer)).unwrap();
    deliver(&db, c, Kind::Answer);
    db.delegate_act(c, &action(&answered, "result", Kind::Result))
        .unwrap();
    let next = db.delegate_claim(p).unwrap().unwrap();
    let other = file.open();
    for (target, event, token) in [
        (c, "q", &receipt),
        (p, "result", &receipt),
        (p, "q", &first),
    ] {
        assert!(other
            .delegate_settle(target, event, token, Outcome::Delivered)
            .is_err());
    }
    other
        .delegate_settle(p, "q", &receipt, Outcome::Delivered)
        .unwrap();
    assert!(db
        .delegate_settle(p, "q", &receipt, Outcome::Delivered)
        .is_err());
    let current = db.delegate_get(p).unwrap().unwrap();
    assert_eq!(current.state, State::Submitted);
    assert_eq!(current.version, answered.version);
    assert_eq!(current.events[1].delivery, Delivery::Acked);
    assert!(current.events[1].claim_id.is_none());
    assert_eq!(current.events.last().unwrap(), &next);
    db.delegate_settle(
        p,
        &next.id,
        next.claim_id.as_deref().unwrap(),
        Outcome::Delivered,
    )
    .unwrap();
    assert!(db.delegate_targets().unwrap().is_empty());
}

#[test]
fn late_receipt_after_revision_never_acknowledges_unclaimed_or_undelivered_events() {
    let db = Store::open_in_memory().unwrap();
    let (p, c, d) = start(&db);
    db.delegate_act(c, &action(&d, "progress", Kind::Progress))
        .unwrap();
    db.delegate_act(c, &action(&d, "result", Kind::Result))
        .unwrap();
    let receipt = db.delegate_claim(p).unwrap().unwrap().claim_id.unwrap();
    db.delegate_act(p, &action(&d, "revise", Kind::Revise))
        .unwrap();
    assert!(db
        .delegate_settle(p, "progress", &receipt, Outcome::Delivered)
        .is_err());
    assert!(db
        .delegate_settle(p, "result", &receipt, Outcome::Unknown)
        .is_err());
    db.delegate_settle(p, "result", &receipt, Outcome::Delivered)
        .unwrap();
    let task = db.delegate_get(p).unwrap().unwrap();
    assert_eq!(task.state, State::Running);
    assert_eq!(task.events[1].delivery, Delivery::Recorded);
    assert_eq!(task.events[2].delivery, Delivery::Acked);
    deliver(&db, c, Kind::Revise);
}

#[test]
fn late_receipt_cannot_cross_a_new_generation_or_task_even_with_the_same_event_id() {
    for retry in [true, false] {
        let file = Scratch::new();
        let db = file.open();
        let (p, c, d) = start(&db);
        deliver(&db, c, Kind::Request);
        db.delegate_act(c, &action(&d, "q", Kind::Question))
            .unwrap();
        let receipt = db.delegate_claim(p).unwrap().unwrap().claim_id.unwrap();
        drop(db);
        let db = file.open();
        let stop = db.delegate_act(p, &action(&d, "stop", Kind::Stop)).unwrap();
        db.delegate_terminated(p, &d.dispatch_id, c, stop.version)
            .unwrap();
        let (goal, prior) = if retry {
            ("goal", Some(d.dispatch_id.as_str()))
        } else {
            ("fresh", None)
        };
        let (new, permit) = db
            .delegate_reserve_bound(
                p,
                "next",
                goal,
                "/same",
                None,
                prior,
                false,
                "codex",
                "fixture-model",
            )
            .unwrap();
        assert_eq!(new.task_id == d.task_id, retry);
        assert_eq!(new.generation, if retry { 2 } else { 1 });
        let child = session(&db, "next", "codex");
        db.delegate_bind(p, &new.dispatch_id, child, &permit.unwrap())
            .unwrap();
        deliver(&db, child, Kind::Request);
        db.delegate_act(child, &action(&new, "q", Kind::Question))
            .unwrap();
        let fresh = db.delegate_claim(p).unwrap().unwrap();
        assert_eq!(fresh.dispatch_id, new.dispatch_id);
        let current = db.delegate_get(p).unwrap().unwrap();
        let old = db.delegate_get(c).unwrap().unwrap();
        assert_eq!(old.events[1].delivery, Delivery::Stale);
        drop(db);
        let db = file.open();
        for outcome in [Outcome::Unknown, Outcome::Delivered, Outcome::NotDelivered] {
            // 新代次作废旧回执。另派一件不影响旧任务，它迟到的送达回执只记在自己名下。
            let own = !retry && outcome == Outcome::Delivered;
            assert_eq!(db.delegate_settle(p, "q", &receipt, outcome).is_ok(), own);
            assert_eq!(db.delegate_get(p).unwrap().unwrap(), current);
        }
        let old = db.delegate_get(c).unwrap().unwrap();
        let settled = if retry { Delivery::Stale } else { Delivery::Acked };
        assert_eq!(old.events[1].delivery, settled);
        assert_eq!(db.delegate_requests(p, "start").unwrap(), [old]);
        db.delegate_settle(
            p,
            "q",
            fresh.claim_id.as_deref().unwrap(),
            Outcome::Delivered,
        )
        .unwrap();
        let current = db.delegate_get(p).unwrap().unwrap();
        assert_eq!(current.events.last().unwrap().delivery, Delivery::Acked);
        assert_eq!(db.delegate_requests(p, "next").unwrap(), [current]);
        assert!(db.delegate_claim(p).unwrap().is_none());
    }
}

#[test]
fn stale_claim_cannot_be_resurrected_by_a_negative_acknowledgement() {
    let db = Store::open_in_memory().unwrap();
    let (p, c, d) = start(&db);
    db.delegate_act(c, &action(&d, "question", Kind::Question))
        .unwrap();
    let q = db.delegate_claim(p).unwrap().unwrap();
    let failed = db
        .delegate_act(c, &action(&d, "failure", Kind::Failure))
        .unwrap();
    assert!(!failed.can_reassign);
    assert!(db
        .delegate_settle(
            p,
            &q.id,
            q.claim_id.as_deref().unwrap(),
            Outcome::NotDelivered
        )
        .is_err());
    assert!(db
        .delegate_settle(p, &q.id, q.claim_id.as_deref().unwrap(), Outcome::Delivered)
        .is_err());
    assert_eq!(deliver(&db, p, Kind::Failure).version, d.version);
    assert!(db.delegate_claim(p).unwrap().is_none());
    assert!(db
        .delegate_reserve_bound(
            p,
            "retry",
            "goal",
            "/same",
            None,
            Some(&d.dispatch_id),
            false,
            "codex",
            "fixture-model"
        )
        .is_err());
}

#[test]
fn pause_confirmation_is_not_proof_of_stop_even_after_restart() {
    let file = Scratch::new();
    let db = file.open();
    let (p, c, d) = start(&db);
    let pausing = db
        .delegate_act(p, &action(&d, "pause", Kind::Pause))
        .unwrap();
    assert_eq!(pausing.state, State::Pausing);
    assert!(db
        .delegate_act(p, &action(&pausing, "too-fast", Kind::Resume))
        .is_err());
    assert!(db.delegate_claim(c).unwrap().is_none());
    let stopped_request = db
        .delegate_act(p, &action(&pausing, "stop", Kind::Stop))
        .unwrap();
    drop(db);
    let db = file.open();
    assert!(db
        .delegate_terminated(p, &d.dispatch_id, c, pausing.version)
        .is_err());
    let current = db.delegate_get(p).unwrap().unwrap();
    assert_eq!(current.state, State::Stopping);
    assert!(!current.can_reassign);
    assert!(db
        .delegate_reserve_bound(
            p,
            "retry",
            "goal",
            "/same",
            None,
            Some(&d.dispatch_id),
            false,
            "codex",
            "fixture-model"
        )
        .is_err());
    assert!(db
        .delegate_terminated(p, &d.dispatch_id, p, stopped_request.version)
        .is_err());
    let stopped = db
        .delegate_terminated(p, &d.dispatch_id, c, stopped_request.version)
        .unwrap();
    assert!(stopped.can_reassign);
}

#[test]
fn pause_resume_and_concurrent_retry_retain_prior_submission() {
    let file = Scratch::new();
    let db = file.open();
    let (p, c, d) = start(&db);
    let paused = db
        .delegate_act(p, &action(&d, "pause", Kind::Pause))
        .unwrap();
    let confirmed = db
        .delegate_terminated(p, &d.dispatch_id, c, paused.version)
        .unwrap();
    assert_eq!(confirmed.state, State::Paused);
    assert!(!confirmed.can_reassign);
    let resumed = db
        .delegate_act(p, &action(&confirmed, "resume", Kind::Resume))
        .unwrap();
    assert_eq!(deliver(&db, c, Kind::Resume).version, resumed.version);
    assert!(db
        .delegate_act(c, &action(&d, "stale", Kind::Result))
        .is_err());
    db.delegate_act(c, &action(&resumed, "result", Kind::Result))
        .unwrap();
    let stopping = db
        .delegate_act(p, &action(&resumed, "stop", Kind::Stop))
        .unwrap();
    let stopped = db
        .delegate_terminated(p, &d.dispatch_id, c, stopping.version)
        .unwrap();
    let id = &d.dispatch_id;
    assert!(db
        .delegate_reserve_bound(
            p,
            "retry",
            "goal",
            "/same",
            None,
            Some(id),
            true,
            "codex",
            "fixture-model"
        )
        .is_err());
    assert!(db
        .delegate_reserve_bound(
            p,
            "retry",
            "goal",
            "/same",
            Some("other"),
            Some(id),
            false,
            "codex",
            "fixture-model"
        )
        .is_err());
    let race = &Barrier::new(4);
    let permits = thread::scope(|s| {
        let handles = (0..4)
            .map(|i| {
                let conn = file.open();
                s.spawn(move || {
                    race.wait();
                    conn.delegate_reserve_bound(
                        p,
                        &format!("retry-{i}"),
                        "goal",
                        "/same",
                        None,
                        Some(id),
                        false,
                        "codex",
                        "fixture-model",
                    )
                    .unwrap()
                    .1
                })
            })
            .collect::<Vec<_>>();
        handles
            .into_iter()
            .filter_map(|h| h.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(permits.len(), 1);
    let pending = db.delegate_get(p).unwrap().unwrap();
    let c2 = session(&db, "next", "codex");
    let next = db
        .delegate_bind(p, &pending.dispatch_id, c2, &permits[0])
        .unwrap();
    assert_ne!(next.dispatch_id, d.dispatch_id);
    assert_eq!(next.task_id, d.task_id);
    assert_eq!(next.generation, 2);
    assert!(next
        .events
        .iter()
        .any(|e| e.evidence.as_deref() == Some("proof-result")));
    assert!(db
        .delegate_act(c, &action(&stopped, "late", Kind::Result))
        .is_err());
    assert!(db.delegate_terminated(p, id, c, stopped.version).is_err());
    assert!(db.delegate_claim(c).unwrap().is_none());
    let history = db.delegate_get(c).unwrap().unwrap();
    assert_eq!(history.state, State::Stopped);
    assert!(!history.can_reassign);
    assert_eq!(history.events, stopped.events);
    assert_eq!(
        deliver(&db, c2, Kind::Request).dispatch_id,
        next.dispatch_id
    );
}

#[test]
fn action_wire_rejects_identity_or_target_injection() {
    let mut body = serde_json::json!({"id":"id","dispatchId":"d","version":1,"kind":"answer","body":"ok","evidence":null});
    serde_json::from_value::<DelegationAction>(body.clone()).unwrap();
    for key in [
        "senderId",
        "targetId",
        "parentId",
        "childId",
        "claimId",
        "workspaceWrite",
        "provider",
        "model",
        "profileId",
    ] {
        body[key] = serde_json::json!(1);
        assert!(serde_json::from_value::<DelegationAction>(body.clone()).is_err());
        body.as_object_mut().unwrap().remove(key);
    }
}

#[test]
fn a_goal_that_is_still_open_cannot_be_dispatched_twice() {
    let db = Store::open_in_memory().unwrap();
    let (parent, child, task) = start(&db);
    let start_new = |request, goal| {
        db.delegate_reserve_bound(
            parent,
            request,
            goal,
            "/same",
            None,
            None,
            true,
            "codex",
            "fixture-model",
        )
    };
    let duplicate = |request| start_new(request, "goal").err().unwrap().to_string();
    assert_eq!(duplicate("again"), "delegation/duplicate");
    let stopping = db
        .delegate_act(parent, &action(&task, "stop", Kind::Stop))
        .unwrap();
    // 停止还没有确认，换成可写权限也不能再派同一件。
    assert_eq!(duplicate("again"), "delegation/duplicate");
    let (next, permit) = start_new("second", "new goal").unwrap();
    assert_ne!(task.task_id, next.task_id);
    db.delegate_terminated(parent, &task.dispatch_id, child, stopping.version)
        .unwrap();
    db.delegate_launch_failed(parent, &next.dispatch_id, "launch failed", &permit.unwrap())
        .unwrap();
    let (third, permit) = start_new("third", "another goal").unwrap();
    assert!(permit.is_some());
    assert_ne!(next.task_id, third.task_id);
    assert_eq!(db.delegate_history(parent).unwrap().len(), 3);
    let (_, old_permit) = start_new("second", "new goal").unwrap();
    assert!(old_permit.is_none());
}

#[test]
fn session_links_keep_independent_parent_and_delegated_child_distinct() {
    let db = Store::open_in_memory().unwrap();
    let independent = session(&db, "independent", "codex");
    let parent = session(&db, "parent", "codex");
    let child = session(&db, "child", "codex");
    let (reserved, permit) = db
        .delegate_reserve_bound(
            parent,
            "hierarchy",
            "inspect hierarchy",
            "/same",
            None,
            None,
            false,
            "codex",
            "fixture-model",
        )
        .unwrap();
    db.delegate_bind(parent, &reserved.dispatch_id, child, &permit.unwrap())
        .unwrap();

    let links = db.delegate_session_links().unwrap();
    let kind = |id| {
        links
            .iter()
            .find(|link| link.session_id == id)
            .map(|link| link.kind)
    };
    assert_eq!(kind(independent), Some(meowo_protocol::delegation::DelegationSessionKind::Independent));
    assert_eq!(kind(parent), Some(meowo_protocol::delegation::DelegationSessionKind::Independent));
    let child_link = links.iter().find(|link| link.session_id == child).unwrap();
    assert_eq!(child_link.kind, meowo_protocol::delegation::DelegationSessionKind::DelegatedChild);
    assert_eq!(child_link.parent_id, Some(parent));
    assert_eq!(child_link.dispatch_id.as_deref(), Some(reserved.dispatch_id.as_str()));
}

//! 一个主会话同时有多件任务。

use super::*;

const SINGLE_TASK_SCHEMA: &str = include_str!("single_task.sql");

fn dispatch(db: &Store, parent: i64, goal: &str) -> (i64, Delegation) {
    let (task, permit) = db
        .delegate_reserve_bound(
            parent, goal, goal, "/same", None, None, false, "codex", "fixture-model",
        )
        .unwrap();
    let child = session(db, &format!("child-{goal}"), "codex");
    let task = db
        .delegate_bind(parent, &task.dispatch_id, child, &permit.unwrap())
        .unwrap();
    deliver(db, child, Kind::Request);
    (child, task)
}

fn numbers(tasks: &[Delegation]) -> Vec<(u32, &str)> {
    tasks.iter().map(|d| (d.number, d.goal.as_str())).collect()
}

#[test]
fn tasks_run_side_by_side_with_stable_numbers() {
    let file = Scratch::new();
    let db = file.open();
    let parent = session(&db, "parent", "codex");
    let elsewhere = session(&db, "elsewhere", "codex");
    let (one, first) = dispatch(&db, parent, "a");
    dispatch(&db, elsewhere, "other");
    let (two, second) = dispatch(&db, parent, "b");
    assert_eq!(numbers(&db.delegate_tasks(parent).unwrap()), [(1, "a"), (2, "b")]);
    assert_eq!(db.delegate_tasks(elsewhere).unwrap()[0].number, 1);

    let stopping = db.delegate_act(parent, &action(&first, "stop", Kind::Stop)).unwrap();
    assert!(db.delegate_active(parent).unwrap());
    db.delegate_terminated(parent, &first.dispatch_id, one, stopping.version).unwrap();
    // 停掉一件，另一件照常交付，主会话仍有未结束的任务。
    assert!(db.delegate_active(parent).unwrap());
    db.delegate_act(two, &action(&second, "done", Kind::Result)).unwrap();
    db.delegate_act(parent, &action(&second, "ok", Kind::Accept)).unwrap();
    assert!(!db.delegate_active(parent).unwrap());

    let (again, permit) = db
        .delegate_reserve_bound(
            parent, "again", "a", "/same", None, Some(&first.dispatch_id), false, "codex",
            "fixture-model",
        )
        .unwrap();
    assert_eq!((again.number, again.generation, permit.is_some()), (1, 2, true));
    drop(db);
    let db = file.open();
    assert!(db.delegate_active(parent).unwrap());
    assert_eq!(numbers(&db.delegate_tasks(parent).unwrap()), [(1, "a")]);
    assert_eq!(numbers(&db.delegate_history(parent).unwrap()), [(2, "b"), (1, "a")]);
}

#[test]
fn simultaneous_reports_are_claimed_once_each_and_never_block_one_another() {
    let file = Scratch::new();
    let db = file.open();
    let parent = session(&db, "parent", "codex");
    let tasks = ["a", "b", "c", "d"].map(|goal| dispatch(&db, parent, goal));
    let barrier = Barrier::new(tasks.len());
    thread::scope(|s| {
        for (child, task) in &tasks {
            let (barrier, conn) = (&barrier, file.open());
            s.spawn(move || {
                barrier.wait();
                // 事件号由各执行者自己起，可能相同。
                conn.delegate_act(*child, &action(task, "report", Kind::Question)).unwrap();
            });
        }
    });
    let mut claimed: Vec<_> = concurrent_claims(&file, [parent; 4])
        .into_iter()
        .map(|(_, e)| (e.dispatch_id, e.claim_id.unwrap()))
        .collect();
    claimed.sort();
    let mut expected: Vec<_> = tasks.iter().map(|(_, d)| d.dispatch_id.clone()).collect();
    expected.sort();
    assert_eq!(claimed.iter().map(|c| c.0.clone()).collect::<Vec<_>>(), expected);

    // 第一件的送达情况不明，重启后其余照常确认，它自己也不会重复送。
    drop(db);
    let db = file.open();
    let (unknown, settled) = claimed.split_first().unwrap();
    for (_, receipt) in settled {
        db.delegate_settle(parent, "report", receipt, Outcome::Delivered).unwrap();
    }
    assert!(db.delegate_claim(parent).unwrap().is_none());
    for (_, task) in &tasks {
        let seen = db.delegate_dispatch(&task.dispatch_id).unwrap();
        let expected = if task.dispatch_id == unknown.0 { Delivery::Claimed } else { Delivery::Acked };
        assert_eq!(seen.events.last().unwrap().delivery, expected);
    }
}

#[test]
fn answers_are_checked_against_their_own_task_only() {
    let db = Store::open_in_memory().unwrap();
    let parent = session(&db, "parent", "codex");
    let (one, first) = dispatch(&db, parent, "a");
    let (two, second) = dispatch(&db, parent, "b");
    db.delegate_act(one, &action(&first, "q", Kind::Question)).unwrap();
    db.delegate_act(two, &action(&second, "q", Kind::Question)).unwrap();
    let moved = db.delegate_act(parent, &action(&second, "answer", Kind::Answer)).unwrap();
    assert_ne!(moved.version, second.version);
    // 第二件的版本变了，第一件的答复仍然有效，第二件的旧版本答复被拒。
    let answered = db.delegate_act(parent, &action(&first, "answer", Kind::Answer)).unwrap();
    assert_eq!((answered.number, answered.state), (1, State::Running));
    let late = db.delegate_act(parent, &action(&second, "late", Kind::Pause));
    assert_eq!(late.unwrap_err().to_string(), "delegation/stale");
    assert_eq!(db.delegate_dispatch(&second.dispatch_id).unwrap(), moved);
}

#[test]
fn progress_is_kept_without_waking_the_parent() {
    let file = Scratch::new();
    let db = file.open();
    let parent = session(&db, "parent", "codex");
    let (child, task) = dispatch(&db, parent, "a");
    db.delegate_act(child, &action(&task, "half", Kind::Progress)).unwrap();
    drop(db);
    let db = file.open();
    assert!(!db.delegate_pending(parent).unwrap());
    assert!(db.delegate_claim(parent).unwrap().is_none());
    let saved = db.delegate_dispatch(&task.dispatch_id).unwrap();
    let progress = saved.events.last().unwrap();
    assert_eq!((progress.body.as_str(), progress.delivery), ("half", Delivery::Recorded));
    db.delegate_act(child, &action(&task, "done", Kind::Result)).unwrap();
    deliver(&db, parent, Kind::Result);
}

#[test]
fn a_single_task_database_gains_parallel_tasks_without_losing_anything() {
    let file = Scratch::new();
    let db = file.open();
    let parent = session(&db, "parent", "codex");
    let children = ["old", "live"].map(|id| session(&db, id, "codex"));
    let conn = rusqlite::Connection::open(file.0.join("test.db")).unwrap();
    conn.execute_batch(SINGLE_TASK_SCHEMA).unwrap();
    conn.execute_batch(&format!(
        "INSERT INTO delegation_runs(run_id,protocol,parent_id,task_id,goal,cwd,workspace_write,accepted_at)
           VALUES('r1',1,{parent},'t1','finished','/same',0,9),('r2',1,{parent},'t2','running','/same',1,NULL);
         INSERT INTO delegation_models VALUES('t1','codex','fixture-model'),('t2','codex','fixture-model');
         INSERT INTO delegation_dispatches VALUES
           ('d1','t1',1,NULL,{},'old',1,'accepted',5,8),('d2','t2',1,NULL,{},'live',1,'waiting',6,NULL);
         INSERT INTO delegation_events(dispatch_id,id,input_version,version,kind,body,sender_id,target_id,created_at,delivery)
           VALUES('d1','r',1,1,'result','proof',{},{parent},7,'acked'),
                 ('d2','p',1,1,'progress','half',{},{parent},7,'pending'),
                 ('d2','q',1,1,'question','which',{},{parent},7,'pending');",
        children[0], children[1], children[0], children[1], children[1],
    ))
    .unwrap();
    drop((db, conn));

    let db = file.open();
    let before = db.delegate_history(parent).unwrap();
    assert_eq!(numbers(&before), [(2, "running"), (1, "finished")]);
    let (_, added) = dispatch(&db, parent, "added");
    assert_eq!(added.number, 3);
    assert_eq!(db.delegate_history(parent).unwrap()[1..], before);
    // 升级前就在等答复的问题仍会送达，积压的进展留在记录里。
    assert_eq!(deliver(&db, parent, Kind::Question).body, "which");
    assert!(db.delegate_claim(parent).unwrap().is_none());
    assert_eq!(db.delegate_dispatch("d2").unwrap().events[0].body, "half");

    // 旧版每次派发都会重跑这份建表语句，并行任务在跑时也不能报错。
    rusqlite::Connection::open(file.0.join("test.db"))
        .unwrap()
        .execute_batch(SINGLE_TASK_SCHEMA)
        .unwrap();
    assert_eq!(db.delegate_tasks(parent).unwrap().len(), 2);
}

/// 派一件可写的，绑到自己的会话上。
fn writer(db: &Store, parent: i64, name: &str, cwd: &str) -> Delegation {
    let child = session(db, name, "codex");
    db.set_session_cwd(child, cwd, 4).unwrap();
    let (d, permit) = db
        .delegate_reserve_bound(parent, name, name, cwd, None, None, true, "codex", "m")
        .unwrap();
    db.delegate_bind(parent, &d.dispatch_id, child, &permit.unwrap()).unwrap()
}

#[test]
fn finished_writer_waits_while_another_edits_the_same_directory() {
    let db = Store::open_in_memory().unwrap();
    let p = session(&db, "parent", "codex");
    let a = writer(&db, p, "a", "/same");
    let done = db.delegate_act(a.child_id.unwrap(), &action(&a, "done", Kind::Result)).unwrap();
    let b = writer(&db, p, "b", "/same/");
    for kind in [Kind::Answer, Kind::Revise] {
        let error = db.delegate_act(p, &action(&done, "more", kind)).unwrap_err();
        assert!(error.to_string().contains("shared_directory"), "{error}");
    }
    db.delegate_act(b.child_id.unwrap(), &action(&b, "b-done", Kind::Result)).unwrap();
    let again = db.delegate_act(p, &action(&done, "more", Kind::Answer)).unwrap();
    assert_eq!(again.state, State::Running);
}

#[test]
fn finished_writer_in_its_own_directory_can_go_on() {
    let db = Store::open_in_memory().unwrap();
    let p = session(&db, "parent", "codex");
    let a = writer(&db, p, "a", "/same-a");
    let done = db.delegate_act(a.child_id.unwrap(), &action(&a, "done", Kind::Result)).unwrap();
    writer(&db, p, "b", "/same");
    assert_eq!(db.delegate_act(p, &action(&done, "more", Kind::Answer)).unwrap().state, State::Running);
}

#[test]
fn failed_worker_continues_when_messaged() {
    let db = Store::open_in_memory().unwrap();
    let (p, c, d) = start(&db);
    let failed = db.delegate_act(c, &action(&d, "broke", Kind::Failure)).unwrap();
    assert!(failed.state == State::Failed && !failed.can_reassign);
    assert_eq!(db.delegate_act(p, &action(&failed, "go", Kind::Answer)).unwrap().state, State::Running);
}

#[test]
fn interrupted_launch_can_be_stopped_and_started_again() {
    let db = Store::open_in_memory().unwrap();
    let p = session(&db, "parent", "codex");
    let reserve = |id: &str, prior: Option<&str>| {
        db.delegate_reserve_bound(p, id, "goal", "/same", None, prior, false, "codex", "m").unwrap()
    };
    let (d, permit) = reserve("one", None);
    let stopped = db.delegate_act(p, &action(&d, "stop", Kind::Stop)).unwrap();
    assert!(stopped.state == State::Stopped && stopped.can_reassign);
    assert!(!db.delegate_active(p).unwrap());
    // 迟到的启动不能再绑上来。
    let late = session(&db, "late", "codex");
    assert!(db.delegate_bind(p, &d.dispatch_id, late, &permit.unwrap()).is_err());
    let (next, permit) = reserve("two", Some(&d.dispatch_id));
    assert!(next.generation == 2 && permit.is_some());
}

#[test]
fn new_writer_is_refused_once_a_finished_one_went_back_to_work() {
    let db = Store::open_in_memory().unwrap();
    let p = session(&db, "parent", "codex");
    let a = writer(&db, p, "a", "/same");
    let done = db.delegate_act(a.child_id.unwrap(), &action(&a, "done", Kind::Result)).unwrap();
    db.delegate_check_directory(&done.dispatch_id).unwrap();
    db.delegate_act(p, &action(&done, "more", Kind::Answer)).unwrap();
    let alone = |id: &str, cwd: &str, write| db.delegate_reserve_alone(p, id, id, cwd, None, write, "codex", "m");
    let error = alone("b", "/same", true).err().unwrap();
    assert!(error.to_string().contains("shared_directory"));
    assert_eq!(db.delegate_tasks(p).unwrap().len(), 1, "没登记上的不留记录");
    assert!(alone("look", "/same", false).is_ok());
    assert!(alone("apart", "/same-b", true).is_ok());
}

#[test]
fn stopping_an_unstarted_worker_twice_returns_the_same_result() {
    let db = Store::open_in_memory().unwrap();
    let p = session(&db, "parent", "codex");
    let (d, _) = db.delegate_reserve_bound(p, "one", "goal", "/same", None, None, false, "codex", "m").unwrap();
    let stop = action(&d, "stop", Kind::Stop);
    let first = db.delegate_act(p, &stop).unwrap();
    assert_eq!(db.delegate_act(p, &stop).unwrap(), first);
}

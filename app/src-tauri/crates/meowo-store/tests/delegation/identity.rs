use super::*;
use meowo_store::StoreError;

#[track_caller]
fn rejected<T>(outcome: Result<T, StoreError>, reason: &str) {
    let error = outcome.err().map(|e| e.to_string());
    assert_eq!(error.as_deref(), Some(reason));
}

#[test]
fn mismatched_worker_cannot_authorize_upgrade_or_retry_after_restart() {
    for (provider, profile, reason) in [
        ("codex", Some("other"), "delegation/profile"),
        ("claude", None, "delegation/provider"),
    ] {
        let file = Scratch::new();
        let db = file.open();
        let (parent, child, task) = start(&db);
        deliver(&db, child, Kind::Request);
        let prior = db
            .delegate_act(child, &action(&task, "result", Kind::Result))
            .unwrap();
        assert_eq!(db.delegate_targets().unwrap(), [parent]);
        db.set_session_provider(child, provider).unwrap();
        db.set_session_profile(child, profile).unwrap();
        drop(db);

        let db = file.open();
        let id = &prior.dispatch_id;
        assert!(db.delegate_targets().unwrap().is_empty());
        assert!(!db.delegate_pending(parent).unwrap());
        assert!(db.delegate_claim(parent).unwrap().is_none());
        rejected(
            db.delegate_check_upgrade(parent, id, prior.version, "write"),
            reason,
        );
        rejected(
            db.delegate_preflight(parent, &action(&prior, "redo", Kind::Revise)),
            reason,
        );
        assert_eq!(db.delegate_get(child).unwrap().unwrap(), prior);

        // 来源不符时仍要能停下旧执行者，不能把旧成果交给新账号或另一家。
        let stop = db
            .delegate_act(parent, &action(&prior, "stop", Kind::Stop))
            .unwrap();
        let stopped = db
            .delegate_terminated(parent, id, child, stop.version)
            .unwrap();
        rejected(
            db.delegate_reserve_upgrade(parent, "grant", id, stopped.version, "write"),
            reason,
        );
        rejected(
            db.delegate_reserve_bound(
                parent,
                "retry",
                "goal",
                "/same",
                None,
                Some(id),
                false,
                "codex",
                "fixture-model",
            ),
            reason,
        );
        assert_eq!(db.delegate_history(parent).unwrap(), [stopped]);
    }
}

#[test]
fn claude_cannot_bind_a_codex_worker_in_the_same_project() {
    let db = Store::open_in_memory().unwrap();
    let parent = session(&db, "parent", "claude");
    let child = session(&db, "child", "codex");
    let (d, launch) = db
        .delegate_reserve_bound(
            parent,
            "r",
            "goal",
            "/same",
            None,
            None,
            false,
            "claude",
            "fixture-model",
        )
        .unwrap();
    assert!(db
        .delegate_bind(parent, &d.dispatch_id, child, &launch.unwrap())
        .is_err());
}

#[test]
fn identity_is_fixed_across_retries_claims_and_reopen() {
    for provider in ["claude", "codex"] {
        let file = Scratch::new();
        let db = file.open();
        let parent = session(&db, "parent", provider);
        let child = session(&db, "child", provider);
        let other = if provider == "claude" {
            "codex"
        } else {
            "claude"
        };
        db.set_session_profile(parent, Some("a")).unwrap();
        let reserve = |id, agent, profile, model, prior| {
            db.delegate_reserve_bound(
                parent, id, "goal", "/same", profile, prior, false, agent, model,
            )
        };
        assert!(reserve("a", provider, Some("a"), " ", None).is_err());
        let (d, launch) = reserve("a", provider, Some("a"), "m1", None).unwrap();
        assert_eq!(d.model.as_deref(), Some("m1"));
        assert_eq!(d.provider, provider);
        let permit = launch.unwrap();
        let bind = || db.delegate_bind(parent, &d.dispatch_id, child, &permit);
        assert!(bind().is_err());
        db.set_session_profile(child, Some("a")).unwrap();
        let d = bind().unwrap();
        assert!(reserve("a", other, Some("a"), "m1", None).is_err());
        let reopened = file.open();
        assert_eq!(reopened.delegate_get(child).unwrap().unwrap(), d);
        assert_eq!(reopened.delegate_targets().unwrap(), vec![child]);
        db.set_session_profile(child, Some("b")).unwrap();
        assert!(reopened.delegate_claim(child).unwrap().is_none());
        assert!(db
            .delegate_act(child, &action(&d, "q", Kind::Question))
            .is_err());
        db.set_session_profile(child, Some("a")).unwrap();
        db.set_session_provider(child, other).unwrap();
        assert!(!reopened.delegate_pending(child).unwrap());
        assert!(db
            .delegate_preflight(parent, &action(&d, "a", Kind::Answer))
            .is_err());
        db.set_session_provider(child, provider).unwrap();
        deliver(&db, child, Kind::Request);
        let stopped = db
            .delegate_act(parent, &action(&d, "stop", Kind::Stop))
            .unwrap();
        db.delegate_terminated(parent, &d.dispatch_id, child, stopped.version)
            .unwrap();
        assert!(reserve("b", provider, Some("a"), "m2", Some(&d.dispatch_id)).is_err());
        let (next, launch) = reserve("b", provider, Some("a"), "m1", Some(&d.dispatch_id)).unwrap();
        assert!(launch.is_some());
        assert_eq!(next.model, d.model);
        assert_eq!(next.provider, d.provider);
        assert_eq!(next.task_id, d.task_id);
    }
}

/// 主会话换模型、换账号、换目录、甚至换成另一家，都不影响已经派出的执行者。
#[test]
fn a_worker_keeps_its_own_agent_account_and_directory() {
    let db = Store::open_in_memory().unwrap();
    let parent = session(&db, "parent", "claude");
    let child = session(&db, "child", "codex");
    db.set_session_cwd(child, "/tree", 5).unwrap();
    db.set_session_profile(child, Some("work")).unwrap();
    let (d, permit) = db
        .delegate_reserve_bound(
            parent, "r", "review", "/tree", Some("work"), None, false, "codex", "default",
        )
        .unwrap();
    let permit = permit.unwrap();
    let d = db.delegate_resolve_model(&d.dispatch_id, "gpt-real", &permit).unwrap();
    assert_eq!(d.model.as_deref(), Some("gpt-real"));
    let d = db.delegate_bind(parent, &d.dispatch_id, child, &permit).unwrap();
    // 启动之后模型就定了，不能再改。
    assert!(db.delegate_resolve_model(&d.dispatch_id, "other", &permit).is_err());
    db.set_session_profile(parent, Some("another")).unwrap();
    db.set_session_cwd(parent, "/moved", 6).unwrap();
    deliver(&db, child, Kind::Request);
    let asked = db.delegate_act(child, &action(&d, "q", Kind::Question)).unwrap();
    assert_eq!(deliver(&db, parent, Kind::Question).body, "q");
    db.delegate_act(parent, &action(&asked, "a", Kind::Answer)).unwrap();
    assert_eq!(db.delegate_targets().unwrap(), [child]);
}

/// 交付就算做完：主会话不再被占住，之后仍能在原会话里补充，也能重新派同样的事。
#[test]
fn a_submission_ends_the_task_but_keeps_the_conversation() {
    let db = Store::open_in_memory().unwrap();
    let (parent, child, d) = start(&db);
    deliver(&db, child, Kind::Request);
    assert!(db.delegate_active(parent).unwrap());
    let done = db.delegate_act(child, &action(&d, "result", Kind::Result)).unwrap();
    assert!(!db.delegate_active(parent).unwrap());
    deliver(&db, parent, Kind::Result);
    assert!(db.delegate_check_replacement(parent).is_ok());
    let again = db.delegate_act(parent, &action(&done, "more", Kind::Answer)).unwrap();
    assert_eq!((again.state, again.child_id), (State::Running, Some(child)));
    assert!(db.delegate_active(parent).unwrap());
    deliver(&db, child, Kind::Answer);
    db.delegate_act(child, &action(&again, "result-2", Kind::Result)).unwrap();
    let (next, permit) = db
        .delegate_reserve_bound(
            parent, "same", &d.goal, "/same", None, None, false, "codex", "fixture-model",
        )
        .unwrap();
    assert!(permit.is_some() && next.task_id != d.task_id);
}

#[test]
fn legacy_rows_are_readable_but_never_routed_using_a_guessed_model() {
    let file = Scratch::new();
    let db = file.open();
    let (parent, child, d) = start(&db);
    let version = db.user_version().unwrap();
    drop(db);
    // 即使主、子会话同属 Codex，旧库没有记录模型也不能沿用本次默认值。
    rusqlite::Connection::open(file.0.join("test.db"))
        .unwrap()
        .execute_batch("DROP TABLE delegation_models; DROP TABLE delegation_grants;")
        .unwrap();
    let db = file.open();
    assert_eq!(db.user_version().unwrap(), version);
    let legacy = db.delegate_get(parent).unwrap().unwrap();
    assert_eq!(
        legacy,
        Delegation {
            model: None,
            ..d.clone()
        }
    );
    assert!(db.delegate_targets().unwrap().is_empty());
    assert!(!db.delegate_pending(child).unwrap());
    assert!(db.delegate_claim(child).unwrap().is_none());
    let answer = action(&legacy, "a", Kind::Answer);
    rejected(db.delegate_preflight(parent, &answer), "delegation/model");
    rejected(db.delegate_act(parent, &answer), "delegation/model");
    rejected(
        db.delegate_check_upgrade(parent, &d.dispatch_id, d.version, "write"),
        "delegation/model",
    );
    // 旧版允许 Claude 主会话交给 Codex，不能用父会话的当前模型修补这条记录。
    db.set_session_provider(parent, "claude").unwrap();
    rejected(db.delegate_preflight(parent, &answer), "delegation/model");
    let other = session(&db, "other", "claude");
    db.delegate_reserve_bound(
        other, "r", "goal", "/same", None, None, false, "claude", "m2",
    )
    .unwrap();
    drop(db);
    let db = file.open();
    assert_eq!(db.delegate_history(parent).unwrap(), vec![legacy.clone()]);
    assert_eq!(db.delegate_get(child).unwrap().unwrap(), legacy);
    assert!(db.delegate_targets().unwrap().is_empty());
    assert!(db.delegate_claim(child).unwrap().is_none());
    let stopping = db
        .delegate_act(parent, &action(&legacy, "stop", Kind::Stop))
        .unwrap();
    let stopped = db
        .delegate_terminated(parent, &d.dispatch_id, child, stopping.version)
        .unwrap();
    let retry = |provider| {
        db.delegate_reserve_bound(
            parent,
            "retry",
            "goal",
            "/same",
            None,
            Some(&d.dispatch_id),
            false,
            provider,
            "m2",
        )
    };
    rejected(retry("claude"), "delegation/provider");
    db.set_session_provider(parent, "codex").unwrap();
    rejected(
        db.delegate_reserve_upgrade(parent, "write", &d.dispatch_id, stopped.version, "edit"),
        "delegation/model",
    );
    rejected(retry("codex"), "delegation/model");
    let (fresh, _) = db
        .delegate_reserve_bound(
            parent, "new", "new goal", "/same", None, None, false, "codex", "m2",
        )
        .unwrap();
    drop(db);
    let history = file.open().delegate_history(parent).unwrap();
    assert_eq!(
        history,
        [
            fresh,
            stopped
        ]
    );
}

#[test]
fn changing_access_after_stopping_starts_an_independent_task() {
    let db = Store::open_in_memory().unwrap();
    let (parent, child, task) = start(&db);
    let start_new = |id, write, retry| {
        db.delegate_reserve_bound(
            parent,
            id,
            &task.goal,
            "/same",
            None,
            retry,
            write,
            "codex",
            "fixture-model",
        )
    };
    assert!(start_new("new", true, None).is_err());
    let stopping = db
        .delegate_act(parent, &action(&task, "stop", Kind::Stop))
        .unwrap();
    assert!(start_new("new", true, None).is_err());
    let stopped = db
        .delegate_terminated(parent, &task.dispatch_id, child, stopping.version)
        .unwrap();
    assert!(start_new("start", true, None).is_err());
    assert!(start_new("write", true, Some(&task.dispatch_id)).is_err());
    let (prior, permit) = start_new("start", false, None).unwrap();
    assert_eq!(prior, stopped);
    assert!(permit.is_none());
    let (next, permit) = start_new("new", true, None).unwrap();
    assert!(permit.is_some() && next.workspace_write);
    assert_ne!(next.task_id, prior.task_id);
    assert_eq!(next.generation, 1);
    let history = db.delegate_history(parent).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[1].events, prior.events);
    assert!(!history[1].workspace_write);
    assert!(start_new("start", false, None).unwrap().1.is_none());
    assert!(start_new("new", true, None).unwrap().1.is_none());
}

#[test]
fn only_the_parent_can_complete_a_submitted_task_with_a_review() {
    let db = Store::open_in_memory().unwrap();
    let (parent, child, d) = start(&db);
    let mut review = action(&d, "review", Kind::Complete);
    assert!(db.delegate_act(parent, &review).is_err());
    deliver(&db, child, Kind::Request);
    db.delegate_act(child, &action(&d, "result", Kind::Result))
        .unwrap();
    deliver(&db, parent, Kind::Result);
    assert!(db.delegate_act(child, &review).is_err());
    review.body = "   ".into();
    assert!(db.delegate_act(parent, &review).is_err());
    review.body = "Matched both totals".into();
    let done = db.delegate_act(parent, &review).unwrap();
    assert_eq!(done.state, State::Accepted);
    assert_eq!(done, db.delegate_act(parent, &review).unwrap());
    let last = done.events.last().unwrap();
    assert_eq!(last.kind, Kind::Complete);
    assert_eq!(last.body, review.body);
    assert_eq!(last.sender_id, parent);
    assert!(done.events.iter().all(|e| e.kind != Kind::Accept));
    let (next, permit) = db
        .delegate_reserve_bound(
            parent,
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
    assert_ne!(next.task_id, done.task_id);
}

#[test]
fn write_upgrade_is_fenced_by_identity_version_and_verified_stop() {
    let db = Store::open_in_memory().unwrap();
    let (p, c, d) = start(&db);
    deliver(&db, c, Kind::Request);
    let prior = db
        .delegate_act(p, &action(&d, "prior constraints", Kind::Answer))
        .unwrap();
    let upgrade =
        |version, body| db.delegate_reserve_upgrade(p, "authorize", &d.dispatch_id, version, body);
    assert!(db
        .delegate_check_upgrade(c, &d.dispatch_id, prior.version, "write")
        .is_err());
    assert!(db
        .delegate_check_upgrade(p, &d.dispatch_id, d.version, "write")
        .is_err());
    assert!(db
        .delegate_check_upgrade(p, &d.dispatch_id, prior.version, " ")
        .is_err());
    db.delegate_check_upgrade(p, &d.dispatch_id, prior.version, "write")
        .unwrap();
    assert!(upgrade(prior.version, "write").is_err());
    let stopping = db
        .delegate_act(p, &action(&prior, "stop", Kind::Stop))
        .unwrap();
    assert!(upgrade(stopping.version, "write").is_err());
    let stopped = db
        .delegate_terminated(p, &d.dispatch_id, c, stopping.version)
        .unwrap();
    assert!(upgrade(prior.version, "write").is_err());
    // 主会话换了账号，执行者仍按自己的账号继续。
    db.set_session_profile(p, Some("another")).unwrap();
    let (new, permit) = upgrade(stopped.version, "write").unwrap();
    assert_eq!(
        (new.task_id.as_str(), new.generation, new.version),
        (d.task_id.as_str(), 2, stopped.version + 1)
    );
    assert!(new.workspace_write);
    let (repeat, duplicate) = upgrade(stopped.version, "write").unwrap();
    assert_eq!(repeat, new);
    assert!(duplicate.is_none());
    assert!(upgrade(stopped.version, "different").is_err());
    let next = session(&db, "next", "codex");
    let bound = db
        .delegate_bind(p, &new.dispatch_id, next, &permit.unwrap())
        .unwrap();
    assert!(bound.workspace_write);
    assert!(!db.delegate_get(c).unwrap().unwrap().workspace_write);
    assert_eq!(
        bound
            .instructions()
            .map(|e| e.body.as_str())
            .collect::<Vec<_>>(),
        ["prior constraints", "write"]
    );
    let change = &bound.events[bound.events.len() - 2];
    assert_eq!(change.dispatch_id, bound.dispatch_id);
    assert_eq!(change.delivery, Delivery::Recorded);
    assert_eq!(change.version, bound.version);
    assert_eq!(deliver(&db, next, Kind::Request).version, bound.version);
    assert!(db
        .delegate_check_upgrade(p, &bound.dispatch_id, bound.version, "again")
        .is_err());
    let stop = db
        .delegate_act(p, &action(&bound, "stop", Kind::Stop))
        .unwrap();
    db.delegate_terminated(p, &bound.dispatch_id, next, stop.version)
        .unwrap();
    let (retry, _) = db
        .delegate_reserve_bound(
            p,
            "retry",
            "goal",
            "/same",
            None,
            Some(&bound.dispatch_id),
            true,
            "codex",
            "fixture-model",
        )
        .unwrap();
    assert!(retry.workspace_write);
    assert_eq!(retry.generation, 3);
    assert!(!db.delegate_get(c).unwrap().unwrap().workspace_write);
}

#[test]
fn write_upgrade_checks_all_constraints_before_stopping() {
    let db = Store::open_in_memory().unwrap();
    let (p, _, d) = start(&db);
    let mut constraint = action(&d, "limit", Kind::Answer);
    constraint.body = "甲".repeat(13000);
    let active = db.delegate_act(p, &constraint).unwrap();
    let err = db
        .delegate_check_upgrade(p, &d.dispatch_id, active.version, &constraint.body)
        .unwrap_err();
    assert!(err.to_string().contains("context_limit"));
    assert_eq!(db.delegate_get(p).unwrap().unwrap(), active);
}

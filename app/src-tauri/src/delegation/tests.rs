use super::*;
use delivery::Lane;
use meowo_protocol::delegation::{DelegationKind as K, DelegationState as S};
use meowo_store::SessionStatus;
use serde_json::{json, Value};

#[test]
fn delegation_native_parent_capability_is_symmetric() {
    for provider in ["codex", "claude"] {
        let cap = delegation_capabilities(provider.into());
        assert_eq!(cap.coordinator, cfg!(windows));
        assert_eq!(cap.delegate, cfg!(windows));
    }
    assert!(!delegation_capabilities("unsupported".into()).delegate);
}

#[test]
fn delegation_worker_options_cannot_be_chosen_by_hand() {
    assert!(coordinator::reserved("meowo.worker"));
    assert!(coordinator::reserved("meowo.workerWrite"));
}

#[test]
fn delegation_native_codex_rejects_worker_model_substitution() {
    let mut policy = launch::policy(false).unwrap();
    policy["model"] = json!("expected");
    let wrong = crate::acp::codex::open_thread(
        |_, _| {
            Ok(json!({"thread":{"id":"same"}, "model":"fallback",
            "approvalPolicy":"on-request", "approvalsReviewer":"user", "sandbox":{"type":"readOnly"}}))
        },
        "/test",
        Some(&policy),
        Some("expected"),
        None,
    );
    assert_eq!(wrong.err().as_deref(), Some("delegation/model"));
}

fn session(db: &Store, native: &str, provider: &str) -> i64 {
    let project = db.upsert_project_by_root("/test", "test", 1).unwrap();
    let (sid, _) = db.start_session(project, native, 1).unwrap();
    db.set_session_cwd(sid, "/test", 2).unwrap();
    db.set_session_provider(sid, provider).unwrap();
    db.set_session_status(sid, SessionStatus::Waiting, 3)
        .unwrap();
    sid
}

fn start(db: &Store) -> (i64, i64, Delegation) {
    let parent = session(db, "pc", "codex");
    let (task, permit) = db
        .delegate_reserve_bound(
            parent,
            "start",
            "edit review",
            "/test",
            None,
            None,
            false,
            "codex",
            "model-a",
        )
        .unwrap();
    let child = session(db, "worker", "codex");
    let d = db
        .delegate_bind(parent, &task.dispatch_id, child, &permit.unwrap())
        .unwrap();
    (parent, child, d)
}

#[test]
fn delegation_handover_crash_restores_exact_request_across_reassignments_and_pages() {
    use meowo_protocol::journal::JournalBody;
    use meowo_store::{JournalStore, JournalWrite};
    let db = store().unwrap();
    let sid = session(&db, "handover-account", "codex");
    let other = session(&db, "handover-other", "codex");
    let reserve = |request, retry| {
        db.delegate_reserve_bound(
            sid, request, "verify", "/test", None, retry, false, "codex", "fixture",
        )
        .unwrap()
    };
    let (failed, permit) = reserve("tool-t1-a", None);
    assert_eq!(
        handover::outcome(sid, "tool-t1-a", true),
        "delegationUnconfirmed"
    );
    db.delegate_launch_failed(sid, &failed.dispatch_id, "not started", &permit.unwrap())
        .unwrap();
    let (task, permit) = reserve("tool-t2-b", Some(&failed.dispatch_id));
    let child = session(&db, "handover-child", "codex");
    db.delegate_bind(sid, &task.dispatch_id, child, &permit.unwrap())
        .unwrap();
    let (_, duplicate) = reserve("tool-t5-other", Some(&failed.dispatch_id));
    assert!(duplicate.is_none());
    assert_eq!(
        handover::outcome(other, "tool-t2-b", false),
        "delegationUnconfirmed"
    );
    assert_eq!(
        handover::outcome(sid, "tool-unregistered", true),
        "delegationFailed"
    );
    let write = |turn: &str, request: &str, presentation: &str| JournalWrite {
        item_id: format!("delegation:{request}"),
        kind: "status".into(),
        turn_id: Some(turn.into()),
        at: 5,
        body: serde_json::to_string(&JournalBody::Status {
            presentation: presentation.into(),
            label: None,
            text: String::new(),
        })
        .unwrap(),
    };
    JournalStore::open(crate::journal::journal_path())
        .unwrap()
        .write(
            sid,
            &[
                write("t1", "tool-t1-a", "delegationUnconfirmed"),
                write("t2", "tool-t2-b", "delegationUnconfirmed"),
                write("t3", "tool-t3-c", "interrupted"),
                write("t4", "tool-t5-other", "delegationUnconfirmed"),
            ],
        )
        .unwrap();
    for batch in [
        crate::journal::page(sid, None).unwrap(),
        crate::journal::from_ord(sid, 0).unwrap(),
        crate::journal::snapshot(sid).unwrap(),
        crate::journal::since(sid, 0).unwrap(),
    ] {
        let rows = batch
            .items
            .iter()
            .map(|i| match &i.body {
                JournalBody::Status { presentation, .. } => presentation.as_str(),
                _ => panic!("unexpected item"),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            rows,
            [
                "delegationFailed",
                "reassigned",
                "interrupted",
                "delegationUnconfirmed"
            ]
        );
    }
}

fn action(d: &Delegation, kind: K, body: &str) -> DelegationAction {
    DelegationAction {
        id: format!("{kind:?}-{body}"),
        dispatch_id: d.dispatch_id.clone(),
        version: d.version,
        kind,
        body: body.into(),
        evidence: None,
        attachments: Vec::new(),
    }
}

fn deliver(db: &Store, sid: i64, lane: &Lane, active: bool) -> Option<String> {
    let mut sent = None;
    delivery::deliver_to(
        db,
        sid,
        lane,
        || active,
        |_| {},
        |_, input| {
            sent = Some(input.text);
            Ok(())
        },
    )
    .unwrap();
    sent
}

fn start_turn(db: &Store, child: i64, lane: &Lane, turn: &str) -> String {
    let text = deliver(db, child, lane, true).unwrap();
    let mut guard = lane.receipt.lock().unwrap();
    let receipt = guard.as_mut().unwrap();
    receipt.turn = Some(turn.into());
    db.delegate_settle(
        child,
        &receipt.event.id,
        receipt.event.claim_id.as_deref().unwrap(),
        DeliveryOutcome::Delivered,
    )
    .unwrap();
    text
}

fn call(turn: &str, name: &str, args: Value) -> Value {
    json!({"threadId":"worker","turnId":turn,"callId":format!("call-{name}"),"tool":name,"arguments":args})
}

#[test]
fn delegation_worker_identity_and_two_revisions() {
    let db = Store::open_in_memory().unwrap();
    let (parent, child, _) = start(&db);
    let other = session(&db, "other", "codex");
    let lane = Lane::default();
    let ask = call("one", "meowo_ask", json!({"question":"which field?"}));
    assert!(worker::post(&db, child, &lane, "worker", &ask).is_none());
    assert!(start_turn(&db, child, &lane, "one").contains("edit review"));
    assert!(worker::post(&db, other, &lane, "worker", &ask).is_none());
    assert!(worker::post(&db, child, &lane, "other", &ask).is_none());
    let mut forged = ask.clone();
    forged["threadId"] = json!("other");
    assert!(worker::post(&db, child, &lane, "other", &forged).is_none());
    for bad in [
        call("another", "meowo_ask", json!({"question":"?"})),
        call("one", "meowo_submit", json!({"summary":"done"})),
        call(
            "one",
            "meowo_submit",
            json!({"summary":"done","evidence":" "}),
        ),
        call("one", "meowo_ask", json!({"question":"?","parent":parent})),
        call("one", "meowo_dispatch", json!({"summary":"more work"})),
    ] {
        assert!(worker::post(&db, child, &lane, "worker", &bad).is_none());
    }
    let d = worker::post(&db, child, &lane, "worker", &ask).unwrap();
    assert_eq!(d.state, S::Waiting);
    assert_eq!(
        worker::post(&db, child, &lane, "worker", &ask),
        Some(d.clone())
    );
    db.delegate_act(parent, &action(&d, K::Answer, "title"))
        .unwrap();
    assert!(worker::post(
        &db,
        child,
        &lane,
        "worker",
        &call(
            "one",
            "meowo_submit",
            json!({"summary":"stale","evidence":"v1"})
        )
    )
    .is_none());
    let mut d = d;
    for (turn, proof, instruction) in [("two", "v2", "title"), ("three", "v3", "fix typo")] {
        lane.receipt.lock().unwrap().take();
        assert!(start_turn(&db, child, &lane, turn).contains(instruction));
        let result = call(
            turn,
            "meowo_submit",
            json!({"summary":"updated","evidence":proof}),
        );
        d = worker::post(&db, child, &lane, "worker", &result).unwrap();
        assert_eq!(d.state, S::Submitted);
        if turn == "two" {
            db.delegate_act(parent, &action(&d, K::Revise, "fix typo"))
                .unwrap();
        }
    }
    assert_eq!(
        d.events
            .iter()
            .filter_map(|e| e.evidence.as_deref())
            .collect::<Vec<_>>(),
        ["v2", "v3"]
    );
    assert_eq!(d.version, 3);
}

#[test]
fn delegation_profile_rejection_before_transport_releases_only_that_pending_event() {
    let db = Store::open_in_memory().unwrap();
    let (parent, child, task) = start(&db);
    let lane = Lane::default();
    let mut report = action(&task, K::Result, "review");
    report.evidence = Some("checked".into());
    db.delegate_act(child, &report).unwrap();
    for (error, expected) in [
        ("delegation/profile", DelegationDelivery::Pending),
        ("request timed out", DelegationDelivery::Claimed),
    ] {
        let mut attempts = 0;
        let result = delivery::deliver_to(
            &db,
            parent,
            &lane,
            || true,
            |_| {},
            |_, _| {
                attempts += 1;
                Err(error.into())
            },
        );
        assert_eq!(attempts, 1);
        assert!(result.is_err());
        assert!(lane.receipt.lock().unwrap().is_none());
        let updated = db.delegate_get(parent).unwrap().unwrap();
        assert_eq!(updated.events.last().unwrap().delivery, expected);
    }
    assert!(deliver(&db, parent, &lane, true).is_none());
}

#[test]
fn delegation_profile_queues_only_original_provider_and_account_and_obeys_user_priority() {
    let db = Store::open_in_memory().unwrap();
    let profile = Some("temporary-owner");
    let targets = |provider, account| db.delegate_profile_targets(provider, account).unwrap();
    assert!(targets("codex", profile).is_empty());
    for (provider, owner, kind) in [
        ("codex", profile, K::Question),
        ("claude", profile, K::Result),
        ("codex", None, K::Idle),
    ] {
        let parent = session(&db, &format!("{provider}-{kind:?}-p"), provider);
        let child = session(&db, &format!("{provider}-{kind:?}-c"), provider);
        for sid in [parent, child] {
            db.set_session_profile(sid, owner).unwrap();
        }
        let (reserved, permit) = db
            .delegate_reserve_bound(
                parent, "request", "task", "/test", owner, None, false, provider, "model",
            )
            .unwrap();
        let task = db
            .delegate_bind(parent, &reserved.dispatch_id, child, &permit.unwrap())
            .unwrap();
        assert_eq!(targets(provider, owner), [child]);
        start_turn(&db, child, &Lane::default(), "child");
        let mut report = action(&task, kind, "report");
        report.evidence = Some("proof".into());
        let posted = db.delegate_act(child, &report).unwrap();
        let other = if provider == "codex" {
            "claude"
        } else {
            "codex"
        };
        assert!(targets(other, owner).is_empty());
        assert!(targets(provider, Some("someone-else")).is_empty());
        if owner.is_some() {
            assert!(targets(provider, None).is_empty());
            // 主会话不受执行者账号影响，结果照样送得到。
            assert!(delivery::visible(posted.clone()).delivery_blocked.is_none());
            let blocked = delivery::visible(task.clone()).delivery_blocked;
            assert_eq!(blocked.as_deref(), Some("delegation/profile"));
        } else {
            assert!(targets(provider, profile).is_empty());
            assert!(serde_json::to_value(delivery::visible(posted))
                .unwrap()
                .get("deliveryBlocked")
                .is_none());
        }
        let lane = Lane::default();
        assert_eq!(targets(provider, owner), [parent]);
        db.set_session_status(parent, SessionStatus::Running, 3)
            .unwrap();
        assert!(deliver(&db, parent, &lane, true).is_none());
        db.set_session_status(parent, SessionStatus::Waiting, 4)
            .unwrap();
        let user = db
            .enqueue_prompt(parent, r#"{"prompt":"user"}"#, 5)
            .unwrap();
        assert!(targets(provider, owner).is_empty());
        db.cancel_queued_prompt(parent, user.id, 6).unwrap();
        assert!(deliver(&db, parent, &lane, false).is_none());
        assert_eq!(targets(provider, owner), [parent]);
        assert!(deliver(&db, parent, &lane, true)
            .unwrap()
            .contains("report"));
        assert!(targets(provider, owner).is_empty());
        let receipt = lane.receipt.lock().unwrap().take().unwrap();
        let reread = || delivery::visible(db.delegate_get(parent).unwrap().unwrap());
        assert!(reread().delivery_blocked.is_none());
        assert!(deliver(&db, parent, &Lane::default(), true).is_none());
        db.delegate_settle(
            parent,
            &receipt.event.id,
            receipt.event.claim_id.as_deref().unwrap(),
            DeliveryOutcome::Delivered,
        )
        .unwrap();
        assert!(targets(provider, owner).is_empty());
        assert!(reread().delivery_blocked.is_none());
        assert!(deliver(&db, parent, &lane, true).is_none());
    }
}

#[test]
fn delegation_real_queue_precedes_parent_and_reopen_delivers_only_once() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("delegation.db");
    let db = Store::open(&path).unwrap();
    let (parent, child, task) = start(&db);
    let lane = Lane::default();
    db.delegate_act(child, &action(&task, K::Question, "ask about goal"))
        .unwrap();
    db.set_session_status(parent, SessionStatus::Running, 7)
        .unwrap();
    assert!(deliver(&db, parent, &lane, true).is_none());
    db.set_session_status(parent, SessionStatus::Waiting, 8)
        .unwrap();
    let user = db
        .enqueue_prompt(parent, r#"{"prompt":"user first"}"#, 9)
        .unwrap();
    assert!(deliver(&db, parent, &lane, true).is_none());
    assert!(db.cancel_queued_prompt(parent, user.id, 10).unwrap());
    assert!(deliver(&db, parent, &lane, false).is_none());
    drop(db);
    let db = Store::open(&path).unwrap();
    assert!(deliver(&db, parent, &lane, true)
        .unwrap()
        .contains("ask about goal"));
    assert!(deliver(&db, parent, &Lane::default(), true).is_none());
    lane.receipt.lock().unwrap().as_mut().unwrap().turn = Some("current".into());
    assert!(delivery::matching_receipt(&lane, &json!(["old"])).is_none());
    let receipt = delivery::matching_receipt(&lane, &json!(["prior", "current"])).unwrap();
    assert!(delivery::matching_receipt(&lane, &json!(["current"])).is_none());
    db.delegate_settle(
        parent,
        &receipt.event.id,
        receipt.event.claim_id.as_deref().unwrap(),
        DeliveryOutcome::Delivered,
    )
    .unwrap();
    drop(db);
    let db = Store::open(&path).unwrap();
    assert!(deliver(&db, parent, &Lane::default(), true).is_none());
    assert_eq!(db.delegate_get(parent).unwrap().unwrap().state, S::Waiting);
}

#[test]
fn delegation_adapter_applies_exact_sandbox_and_reuses_thread() {
    for (write, expected, server) in [
        (false, "read-only", "readOnly"),
        (true, "workspace-write", "workspaceWrite"),
    ] {
        let p = launch::policy(write).unwrap();
        assert_eq!(p["config"]["features.multi_agent"], false);
        assert_eq!(p["config"]["features.multi_agent_v2"], false);
        for resume in [false, true] {
            let opened = crate::acp::codex::open_thread(|method, args| {
                if method == "config/read" { return Ok(json!({"config":{"model_provider":"local"}})) }
                assert_eq!(args["sandbox"], expected);
                assert_eq!(args["approvalPolicy"], "on-request");
                assert_eq!(args["approvalsReviewer"], "user");
                if resume {
                    assert_eq!(method, "thread/resume");
                    assert_eq!(args["threadId"], "worker");
                    assert!(args.get("dynamicTools").is_none());
                } else {
                    assert_eq!(method, "thread/start");
                    assert_eq!(args["dynamicTools"], worker::tools());
                }
                Ok(json!({"thread":{"id":"worker"},"sandbox":{"type":server},"approvalPolicy":"on-request","approvalsReviewer":"user"}))
            }, "/test", Some(&p), None, resume.then_some(("worker",true))).unwrap();
            assert_eq!(opened.thread_id, "worker");
            assert!(!opened.superseded);
        }
    }
}

#[cfg(windows)]
#[test]
fn delegation_pause_requires_process_exit_before_retry() {
    use std::os::windows::process::CommandExt;
    let db = Store::open_in_memory().unwrap();
    let (parent, child, task) = start(&db);
    let mut process = std::process::Command::new("powershell.exe")
        .creation_flags(0x0800_0000)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Start-Sleep -Seconds 20",
        ])
        .spawn()
        .unwrap();
    db.set_session_shared_pid(child, i64::from(process.id()), 5)
        .unwrap();
    let pause = db
        .delegate_act(parent, &action(&task, K::Pause, "pause"))
        .unwrap();
    let premature = launch::offline(&db, child).unwrap();
    process.kill().unwrap();
    process.wait().unwrap();
    assert!(!premature);
    assert!(launch::offline(&db, child).unwrap());
    assert!(launch::finish_writer(&db, &pause).is_ok());
    let paused = db
        .delegate_terminated(parent, &pause.dispatch_id, child, pause.version)
        .unwrap();
    assert_eq!(paused.state, S::Paused);
    assert!(launch::before_reopen(&db, child, None).is_err());
    let resumed = db
        .delegate_act(parent, &action(&paused, K::Resume, "resume"))
        .unwrap();
    assert_eq!(resumed.child_id, Some(child));
    assert!(resumed.version > task.version);
    let stop = db
        .delegate_act(parent, &action(&resumed, K::Stop, "stop"))
        .unwrap();
    assert!(db
        .delegate_terminated(parent, &pause.dispatch_id, child, pause.version)
        .is_err());
    assert!(launch::finish_writer(&db, &stop).is_ok());
    db.delegate_terminated(parent, &stop.dispatch_id, child, stop.version)
        .unwrap();
    let (next, permit) = db
        .delegate_reserve_bound(
            parent,
            "new",
            "edit review",
            "/test",
            None,
            Some(&stop.dispatch_id),
            false,
            "codex",
            "model-a",
        )
        .unwrap();
    assert!(permit.is_some());
    assert_ne!(next.dispatch_id, task.dispatch_id);
    assert!(launch::before_reopen(&db, child, None).is_err());
}

#[test]
fn delegation_host_source_never_depends_on_message_content() {
    let db = Store::open_in_memory().unwrap();
    let (_, child, _) = start(&db);
    let mut delivered = false;
    delivery::deliver_to(
        &db,
        child,
        &Lane::default(),
        || true,
        |_| {},
        |_, input| {
            let user = crate::acp::adapter::PromptInput::plain(input.text.clone());
            assert_ne!(input, user, "用户粘贴了完全相同的内容也要保留用户发言");
            delivered = true;
            Ok(())
        },
    )
    .unwrap();
    assert!(delivered);
}

#[test]
fn delegation_host_assigns_child_title_from_the_task() {
    let db = Store::open_in_memory().unwrap();
    let (_, child, _) = start(&db);
    assert_eq!(
        db.session_title(child).unwrap().as_deref(),
        Some("edit review")
    );
}

#[test]
fn delegation_host_history_preserves_user_titles_and_last_message() {
    use crate::acp::adapter::PromptInput;
    let db = Store::open_in_memory().unwrap();
    let (parent, child, _) = start(&db);
    let host = PromptInput::delegation("子会话发来任务更新。\n{\"body\":\"x\"}".into());
    let user = PromptInput::plain(host.text.clone());
    let now = crate::now_ms();
    let placeholder = db.session_title(parent).unwrap();
    host.record_start(&db, parent, now);
    let header = db.session_header(parent).unwrap();
    assert_eq!(header.title, placeholder);
    assert!(header.last_user_text.is_none());
    assert_eq!(header.status, "running");
    user.record_start(&db, parent, now + 1);
    let user_header = db.session_header(parent).unwrap();
    assert_eq!(
        user_header.last_user_text.as_deref(),
        Some("子会话发来任务更新。 {\"body\":\"x\"}")
    );
    assert_ne!(placeholder, user_header.title);
    for sid in [parent, child] {
        let title = "测试 | Review my changes";
        db.rename_session_title(sid, title, now + 2).unwrap();
        let before = db.session_header(sid).unwrap().last_user_text;
        PromptInput::delegation("中文 and English".into()).record_start(&db, sid, now + 3);
        let after = db.session_header(sid).unwrap();
        assert_eq!(after.last_user_text, before);
        assert_eq!(after.title.as_deref(), Some(title));
    }
}

#[test]
fn delegation_host_instruction_source_uses_the_bound_session_not_user_text() {
    let db = Store::open_in_memory().unwrap();
    let (parent, child, task) = start(&db);
    let mut input = action(&task, K::Answer, "delegation/no_submission");
    input.id = "user-direct".into();
    db.delegate_act(parent, &input).unwrap();
    let sent = deliver(&db, child, &Lane::default(), true).unwrap();
    let body: Value = serde_json::from_str(sent.lines().last().unwrap()).unwrap();
    assert_eq!(body["instruction"], input.body);
    assert_eq!(body["source"], "parent");

    let current = db.delegate_get(child).unwrap().unwrap();
    let direct = action(&current, K::Answer, "delegation/turn_failed");
    assert!(db.delegate_act(child, &direct).is_err());
    assert!(db.delegate_child_input(parent, &direct).is_err());
    assert!(db
        .delegate_child_input(child, &action(&current, K::Accept, ""))
        .is_err());
    let updated = db.delegate_child_input(child, &direct).unwrap();
    let event = updated.events.last().unwrap();
    assert_eq!(event.sender_id, child);
    assert_eq!(event.target_id, Some(child));
    assert_eq!(event.body, direct.body);
    let sent = deliver(&db, child, &Lane::default(), true).unwrap();
    let body: Value = serde_json::from_str(sent.lines().last().unwrap()).unwrap();
    assert_eq!(body["instruction"], direct.body);
    assert_eq!(body["source"], "childUser");
}

#[test]
fn delegation_revision_preserves_every_instruction_in_order_across_reassignment() {
    let db = Store::open_in_memory().unwrap();
    let (parent, mut child, mut d) = start(&db);
    let mut instructions = Vec::new();
    for n in 0..6 {
        let text = format!("限制 {n}。");
        d = db
            .delegate_act(parent, &action(&d, K::Answer, &text))
            .unwrap();
        instructions.push(text);
    }
    for generation in 1..=3 {
        let sent = deliver(&db, child, &Lane::default(), true).unwrap();
        let data: Value = serde_json::from_str(sent.lines().last().unwrap()).unwrap();
        assert_eq!(data["goal"], d.goal);
        let mut all: Vec<String> =
            serde_json::from_value(data["previousDecisions"].clone()).unwrap();
        if !data["instruction"].as_str().unwrap().is_empty() {
            all.push(data["instruction"].as_str().unwrap().to_string());
        }
        assert_eq!(all, instructions);
        assert_eq!(d.generation, generation);
        if generation == 3 {
            break;
        }
        if generation == 1 {
            let mut result = action(&d, K::Result, "首版");
            result.evidence = Some("v1.txt".into());
            d = db.delegate_act(child, &result).unwrap();
            d = db
                .delegate_act(parent, &action(&d, K::Revise, "金额列保持原样"))
                .unwrap();
            instructions.push("金额列保持原样".to_string());
        }
        let stop = db
            .delegate_act(parent, &action(&d, K::Stop, "stop"))
            .unwrap();
        db.delegate_terminated(parent, &stop.dispatch_id, child, stop.version)
            .unwrap();
        let (next, permit) = db
            .delegate_reserve_bound(
                parent,
                &format!("retry-{generation}"),
                &d.goal,
                "/test",
                None,
                Some(&stop.dispatch_id),
                false,
                "codex",
                "model-a",
            )
            .unwrap();
        child = session(&db, &format!("worker-{generation}"), "codex");
        d = db
            .delegate_bind(parent, &next.dispatch_id, child, &permit.unwrap())
            .unwrap();
    }
}

#[test]
fn delegation_revision_context_limit_declines_before_invalidating_a_pending_instruction() {
    let db = Store::open_in_memory().unwrap();
    let (parent, child, mut d) = start(&db);
    for n in 0..3 {
        let mut change = action(&d, K::Answer, "x");
        change.id = format!("part-{n}");
        change.body = "a".repeat(16_384);
        d = db.delegate_act(parent, &change).unwrap();
    }
    let mut oversized = action(&d, K::Answer, "last");
    oversized.body = "\u{0001}".repeat(3000);
    assert_eq!(
        db.delegate_act(parent, &oversized)
            .map_err(reason)
            .unwrap_err(),
        "delegation/context_limit"
    );
    assert_eq!(db.delegate_get(child).unwrap().unwrap(), d);
    assert!(db.delegate_pending(child).unwrap());
}

#[test]
fn delegation_revision_supersession_cannot_orphan_an_active_parent() {
    let db = Store::open_in_memory().unwrap();
    let (parent, child, d) = start(&db);
    let replacement = session(&db, "replacement", "claude");
    let next = db
        .delegate_act(parent, &action(&d, K::Answer, "补充"))
        .unwrap();
    assert!(db.supersede_session(parent, replacement, 10).is_err());
    assert!(db.set_session_lineage(replacement, parent).is_err());
    assert!(db.session_header(parent).unwrap().superseded_by.is_none());
    assert!(db.delegate_pending(child).unwrap());
    let stop = db
        .delegate_act(parent, &action(&next, K::Stop, "stop"))
        .unwrap();
    assert!(db.supersede_session(parent, replacement, 11).is_err());
    db.delegate_terminated(parent, &stop.dispatch_id, child, stop.version)
        .unwrap();
    db.supersede_session(parent, replacement, 12).unwrap();
}

#[test]
fn delegation_revision_failed_resume_is_retryable_on_the_original_thread() {
    let db = Store::open_in_memory().unwrap();
    let (parent, child, d) = start(&db);
    let pause = db
        .delegate_act(parent, &action(&d, K::Pause, "pause"))
        .unwrap();
    let paused = db
        .delegate_terminated(parent, &d.dispatch_id, child, pause.version)
        .unwrap();
    let resume = action(&paused, K::Resume, "");
    for why in ["delegation/profile", "delegation/resume_failed"] {
        assert_eq!(
            commit_reply(&db, parent, &resume, |_| Err(why.into())).unwrap_err(),
            why
        );
        assert_eq!(db.delegate_get(parent).unwrap().unwrap(), paused);
        assert!(!db.delegate_pending(child).unwrap());
    }
    let resumed = commit_reply(&db, parent, &resume, |current| {
        assert_eq!(current.child_id, Some(child));
        assert_eq!(db.delegate_get(parent).unwrap().unwrap(), paused);
        Ok(())
    })
    .unwrap();
    assert_eq!(resumed.state, S::Running);
    assert_eq!(resumed.version, paused.version + 1);
    let duplicate = commit_reply(&db, parent, &resume, |_| panic!("不能重复启动")).unwrap();
    assert_eq!(duplicate, resumed);
    assert_eq!(
        resumed
            .events
            .iter()
            .filter(|e| e.kind == K::Resume)
            .count(),
        1
    );
}

#[test]
fn delegation_revision_input_budget_reserves_room_for_reassignment() {
    let db = Store::open_in_memory().unwrap();
    let (parent, child, mut d) = start(&db);
    for n in 0..4 {
        let mut a = action(&d, K::Answer, "context");
        a.id = format!("update-{n}");
        a.body = "x".repeat(16_100);
        d = db.delegate_act(parent, &a).unwrap();
    }
    let stop = db
        .delegate_act(parent, &action(&d, K::Stop, "stop"))
        .unwrap();
    db.delegate_terminated(parent, &stop.dispatch_id, child, stop.version)
        .unwrap();
    let (next, permit) = db
        .delegate_reserve_bound(
            parent,
            "redispatch",
            &d.goal,
            "/test",
            None,
            Some(&stop.dispatch_id),
            false,
            "codex",
            "model-a",
        )
        .unwrap();
    let next_child = session(&db, "retry", "codex");
    let current = db
        .delegate_bind(parent, &next.dispatch_id, next_child, &permit.unwrap())
        .unwrap();
    let sent = deliver(&db, next_child, &Lane::default(), true).unwrap();
    assert!(sent.len() < 64 * 1024);
    assert_eq!(sent.matches(&"x".repeat(16_100)).count(), 4);
    let mut again = action(&current, K::Answer, "a");
    again.id = "update-0".into();
    db.delegate_act(parent, &again).unwrap();
    let sent = deliver(&db, next_child, &Lane::default(), true).unwrap();
    assert_eq!(sent.matches(&"x".repeat(16_100)).count(), 4);
}

#[test]
fn delegation_revision_failed_offline_reply_keeps_original_question_and_version() {
    let db = Store::open_in_memory().unwrap();
    let (parent, child, d) = start(&db);
    let waiting = db
        .delegate_act(child, &action(&d, K::Question, "?"))
        .unwrap();
    let answer = action(&waiting, K::Answer, "keep this");
    assert_eq!(
        commit_reply(&db, parent, &answer, |_| Err("delegation/profile".into())).unwrap_err(),
        "delegation/profile"
    );
    assert_eq!(db.delegate_get(parent).unwrap().unwrap(), waiting);
    assert!(db.delegate_pending(parent).unwrap());
    assert!(
        commit_reply(&db, parent, &action(&d, K::Resume, ""), |_| panic!(
            "无效状态不可开进程"
        ))
        .is_err()
    );
    let next = commit_reply(&db, parent, &answer, |_| Ok(())).unwrap();
    assert_eq!(next.version, waiting.version + 1);
    assert!(db.delegate_pending(child).unwrap());
}

#[test]
fn delegation_revision_active_parent_protected_until_safe_to_replace() {
    let db = Store::open_in_memory().unwrap();
    let parent = session(&db, "primary", "codex");
    let other = session(&db, "elsewhere", "claude");
    let (reservation, permit) = db
        .delegate_reserve_bound(
            parent, "initial", "check", "/test", None, None, false, "codex", "model-a",
        )
        .unwrap();
    assert_eq!(
        reject_replacement(&db, parent).unwrap_err(),
        "delegation/active"
    );
    assert!(reject_replacement(&db, other).is_ok());
    db.delegate_launch_failed(
        parent,
        &reservation.dispatch_id,
        "not started",
        &permit.unwrap(),
    )
    .unwrap();
    assert!(reject_replacement(&db, parent).is_ok());
    let (next, permit) = db
        .delegate_reserve_bound(
            parent,
            "retry",
            "check",
            "/test",
            None,
            Some(&reservation.dispatch_id),
            false,
            "codex",
            "model-a",
        )
        .unwrap();
    let child = session(&db, "next-worker", "codex");
    let d = db
        .delegate_bind(parent, &next.dispatch_id, child, &permit.unwrap())
        .unwrap();
    assert_eq!(
        reject_replacement(&db, child).unwrap_err(),
        "delegation/locked"
    );
    let waiting = db
        .delegate_act(child, &action(&d, K::Question, "?"))
        .unwrap();
    db.delegate_claim(parent).unwrap().unwrap();
    assert_eq!(
        reject_replacement(&db, parent).unwrap_err(),
        "delegation/active"
    );
    let answered = db
        .delegate_act(parent, &action(&waiting, K::Answer, "ok"))
        .unwrap();
    let mut done = action(&answered, K::Result, "result");
    done.evidence = Some("evidence".into());
    let submitted = db.delegate_act(child, &done).unwrap();
    assert!(reject_replacement(&db, parent).is_err());
    db.delegate_act(parent, &action(&submitted, K::Accept, ""))
        .unwrap();
    assert!(reject_replacement(&db, parent).is_ok());
}

#[test]
fn delegation_revision_only_one_worker_can_be_opened_at_a_time() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("board.db");
    let lock = launch::resume_lock(&db, 3).unwrap();
    assert!(launch::resume_lock(&db, 3).is_err());
    assert!(launch::resume_lock(&db, 4).is_ok());
    drop(lock);
    assert!(launch::resume_lock(&db, 3).is_ok());
}

#[test]
fn delegation_revision_launch_option_cannot_replace_a_chat_identity() {
    use crate::session_command::check_launch_key;
    use crate::terminal::CHAT_SESSION_MARKER;
    let db = Store::open_in_memory().unwrap();
    let (parent, child, _) = start(&db);
    assert_eq!(
        check_launch_key(&db, parent, CHAT_SESSION_MARKER).unwrap_err(),
        "delegation/active"
    );
    assert_eq!(
        check_launch_key(&db, child, CHAT_SESSION_MARKER).unwrap_err(),
        "delegation/locked"
    );
    for option in ["model", "approval"] {
        assert!(check_launch_key(&db, parent, option).is_ok());
        assert!(check_launch_key(&db, child, option).is_err());
    }
    for sid in [parent, child] {
        assert!(check_launch_key(&db, sid, "effort").is_ok());
    }
}

#[test]
fn delegation_native_history_cannot_guess_a_model_or_increase_access() {
    let db = Store::open_in_memory().unwrap();
    let (_, _, mut old) = start(&db);
    assert!(identity::validate(&old).is_ok());
    old.profile_id = Some("switched".into());
    assert_eq!(identity::validate(&old).unwrap_err(), "delegation/profile");
    old.model = None;
    assert_eq!(identity::validate(&old).unwrap_err(), "delegation/model");
    old.can_reassign = true;
    assert!(identity::needs_fresh_grant(&old, &old.goal, true));
    assert!(!identity::needs_fresh_grant(&old, &old.goal, false));
}

#[cfg(windows)]
#[test]
fn delegation_worker_can_be_another_agent_with_its_own_default_model() {
    let db = Store::open_in_memory().unwrap();
    let parent = session(&db, "cross", "claude");
    let header = db.session_header(parent).unwrap();
    let place = |agent, model| identity::placement(&db, parent, &header, agent, model);
    let (provider, _, model) = place(Some("codex"), None).unwrap();
    assert_eq!((provider.as_str(), model.as_str()), ("codex", DEFAULT_MODEL));
    assert_eq!(place(None, Some("opus")).unwrap().2, "opus");
    assert_eq!(place(None, None).unwrap().0, "claude");
    assert_eq!(place(Some("gemini"), None).unwrap_err(), "delegation/unsupported");
}

#[test]
fn policy_for_supports_all_four_codex_tiers_and_rejects_plan() {
    for mode in ["readOnly", "ask", "approveForMe", "yolo"] {
        let p = launch::policy_for(mode).unwrap();
        assert!(p["dynamicTools"].is_array(), "{mode}");
        assert_eq!(p["config"]["features.multi_agent"], false, "{mode}");
        assert_eq!(p["config"]["features.multi_agent_v2"], false, "{mode}");
    }
    assert!(launch::policy_for("plan").is_err());
    assert!(launch::policy_for("default").is_err());
    let yolo = launch::policy_for("yolo").unwrap();
    assert_eq!(yolo["approvalPolicy"], "never");
    assert!(yolo.get("approvalsReviewer").is_none());
}

#[test]
fn delivery_forwards_event_attachments() {
    let db = Store::open_in_memory().unwrap();
    let (parent, child, d) = start(&db);
    let mut answer = action(&d, K::Answer, "");
    answer.attachments = vec!["C:/repo/shot.png".into()];
    db.delegate_act(parent, &answer).unwrap();
    let lane = Lane::default();
    let mut sent = None;
    delivery::deliver_to(
        &db,
        child,
        &lane,
        || true,
        |_| {},
        |_, input| {
            sent = Some(input);
            Ok(())
        },
    )
    .unwrap();
    let input = sent.expect("should deliver attachment-only answer");
    assert!(input.is_delegation());
    assert_eq!(input.attachments, vec!["C:/repo/shot.png"]);
}

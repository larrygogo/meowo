use super::*;
use std::fs;

struct Fixture {
    _temp: tempfile::TempDir,
    ctx: Context,
    task: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let task = root.join(".lead/demo");
        fs::create_dir_all(&task).unwrap();
        fs::write(task.join(".owner"), "native-thread").unwrap();
        fs::write(task.join("progress.md"), "phase: implement").unwrap();
        let fixture = Self {
            ctx: Context {
                session_id: "native-thread".into(),
                cwd: root.to_string_lossy().into_owned(),
                provider: "codex".into(),
            },
            _temp: temp,
            task,
        };
        fixture.gate("g1", "pending");
        fixture
    }
    fn gate(&self, id: &str, status: &str) {
        fs::write(self.task.join("gate.json"), json!({"id":id,"type":"Q","status":status,"title":"继续吗", "answer":{"choice":"yes","note":"保留答案"}}).to_string()).unwrap();
    }
    fn call(&self, id: u32) -> Value {
        json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"lead_wait","arguments":{},"_meta":{"threadId":"native-thread"}}})
    }
    fn authenticate(&self, thread: Option<&str>, catalog: bool) -> Result<Context, String> {
        if !catalog && thread != Some("native-thread") {
            return Err("lead/context_thread_mismatch".into());
        }
        Ok(self.ctx.clone())
    }
}

#[test]
fn pending_wait_answers_ping_and_cancellation_without_changing_gate() {
    let f = Fixture::new();
    let auth = |t: Option<&str>, c| f.authenticate(t, c);
    let mut s = Server::default();
    assert!(s.request(f.call(1), &auth).is_none());
    assert_eq!(
        s.request(json!({"id":2,"method":"ping"}), &auth).unwrap()["result"],
        json!({})
    );
    let cancelled = s
        .request(
            json!({"method":"notifications/cancelled","params":{"requestId":1}}),
            &auth,
        )
        .unwrap();
    assert_eq!(cancelled["error"]["code"], -32800);
    assert!(s.active.is_none());
    assert_eq!(gate(&f.task).unwrap().status, "pending");
    assert!(!f.task.join(".delivered").exists());
}

#[test]
fn delivery_is_repeatable_and_only_disk_consumed_means_consumed() {
    let f = Fixture::new();
    f.gate("g1", "answered");
    let auth = |t: Option<&str>, c| f.authenticate(t, c);
    let mut s = Server::default();
    let first = s.request(f.call(1), &auth).unwrap();
    assert_eq!(first["result"]["isError"], false);
    assert!(first.to_string().contains("保留答案"));
    assert_eq!(gate(&f.task).unwrap().status, "answered");
    assert!(!f.task.join(".delivered").exists());
    let second = s.request(f.call(2), &auth).unwrap();
    assert_eq!(first["result"], second["result"]);
    f.gate("g1", "consumed");
    assert_eq!(
        s.request(f.call(3), &auth).unwrap()["result"]["content"][0]["text"],
        "lead/gate_consumed"
    );
}

#[test]
fn changed_gate_and_changed_owner_cannot_deliver_another_answer() {
    let f = Fixture::new();
    let auth = |t: Option<&str>, c| f.authenticate(t, c);
    let mut s = Server::default();
    s.request(f.call(1), &auth);
    f.gate("g2", "answered");
    assert!(s.tick().unwrap().to_string().contains("lead/gate_changed"));
    f.gate("g1", "pending");
    s.request(f.call(2), &auth);
    fs::write(f.task.join(".owner"), "another-native-thread").unwrap();
    f.gate("g1", "answered");
    assert!(s
        .tick()
        .unwrap()
        .to_string()
        .contains("lead/task_owner_changed"));
}

#[test]
fn duplicate_id_keeps_one_wait_and_different_call_conflicts() {
    let f = Fixture::new();
    let auth = |t: Option<&str>, c| f.authenticate(t, c);
    let mut s = Server::default();
    assert!(s.request(f.call(1), &auth).is_none());
    assert!(s.request(f.call(1), &auth).is_none());
    assert!(s
        .request(f.call(2), &auth)
        .unwrap()
        .to_string()
        .contains("lead/wait_busy"));
    f.gate("g1", "answered");
    assert_eq!(s.tick().unwrap()["id"], 1);
    assert!(s.tick().is_none());
}

#[test]
fn timeout_is_explicit_and_leaves_answer_persistent() {
    let f = Fixture::new();
    let auth = |t: Option<&str>, c| f.authenticate(t, c);
    let mut s = Server::default();
    s.request(f.call(1), &auth);
    s.active.as_mut().unwrap().deadline = Some(Instant::now());
    assert!(s.tick().unwrap().to_string().contains("lead/wait_timeout"));
    assert!(s.active.is_none());
    assert_eq!(gate(&f.task).unwrap().status, "pending");
}

#[test]
fn missing_or_spoofed_metadata_and_session_arguments_are_rejected() {
    let f = Fixture::new();
    let auth = |t: Option<&str>, c| f.authenticate(t, c);
    let mut s = Server::default();
    let mut call = f.call(1);
    call["params"]["_meta"] =
        json!({"sessionId":"native-thread","x-codex-turn-metadata":{"threadId":"native-thread"}});
    assert!(s
        .request(call, &auth)
        .unwrap()
        .to_string()
        .contains("lead/context_thread_mismatch"));
    let mut call = f.call(2);
    call["params"]["arguments"] = json!({"sessionId":"native-thread"});
    assert!(s
        .request(call, &auth)
        .unwrap()
        .to_string()
        .contains("lead/invalid_arguments"));
    let mut call = f.call(3);
    call["params"]["arguments"] = json!({"taskSlug":"../demo"});
    assert!(s
        .request(call, &auth)
        .unwrap()
        .to_string()
        .contains("lead/invalid_arguments"));
}

#[test]
fn catalog_does_not_expose_tools_without_host_authentication() {
    let mut s = Server::default();
    let denied = |_: Option<&str>, _: bool| Err("lead/context_unbound".into());
    assert_eq!(
        s.request(json!({"id":1,"method":"tools/list"}), &denied)
            .unwrap()["result"]["tools"],
        json!([])
    );
    let f = Fixture::new();
    let auth = |t: Option<&str>, c| f.authenticate(t, c);
    assert_eq!(
        s.request(json!({"id":2,"method":"tools/list"}), &auth)
            .unwrap()["result"]["tools"][0]["name"],
        "lead_wait"
    );
}

#[test]
fn unowned_task_is_not_implicitly_claimed() {
    let f = Fixture::new();
    fs::remove_file(f.task.join(".owner")).unwrap();
    let auth = |t: Option<&str>, c| f.authenticate(t, c);
    assert!(Server::default()
        .request(f.call(1), &auth)
        .unwrap()
        .to_string()
        .contains("lead/owned_gate_missing"));
}

#[test]
fn oversized_gate_and_request_are_bounded() {
    let f = Fixture::new();
    fs::write(f.task.join("gate.json"), vec![b' '; MAX_FILE + 1]).unwrap();
    assert!(gate(&f.task).is_none());
    let (send, receive) = mpsc::sync_channel(2);
    read_input(std::io::Cursor::new(vec![b'x'; MAX_LINE + 2]), send);
    assert!(matches!(receive.recv().unwrap(), Input::Oversized));
    let denied = |_: Option<&str>, _: bool| Err("lead/context_unbound".into());
    let mut out = Vec::new();
    let (send, receive) = mpsc::sync_channel(2);
    send.send(Input::Oversized).unwrap();
    serve(receive, &mut out, &denied).unwrap();
    assert!(String::from_utf8(out)
        .unwrap()
        .contains("lead/request_too_large"));
}

#[test]
fn eof_and_output_disconnect_end_an_active_wait() {
    let f = Fixture::new();
    let auth = |t: Option<&str>, c| f.authenticate(t, c);
    let (send, receive) = mpsc::sync_channel(2);
    send.send(Input::Request(f.call(1))).unwrap();
    send.send(Input::Eof).unwrap();
    let mut out = Vec::new();
    serve(receive, &mut out, &auth).unwrap();
    assert!(out.is_empty());
    struct Broken;
    impl Write for Broken {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let (send, receive) = mpsc::sync_channel(2);
    send.send(Input::Request(json!({"id":1,"method":"ping"})))
        .unwrap();
    assert_eq!(
        serve(receive, Broken, &auth).unwrap_err().kind(),
        std::io::ErrorKind::BrokenPipe
    );
    assert_eq!(gate(&f.task).unwrap().status, "pending");
}

#[test]
fn revoked_binding_ends_wait_and_late_validation_cannot_cancel_a_new_call() {
    let f = Fixture::new();
    let auth = |t: Option<&str>, c| f.authenticate(t, c);
    let mut s = Server::default();
    s.request(f.call(1), &auth);
    let old = s.active.as_ref().unwrap().generation;
    let revoked = s.validated(old, Err("lead/context_auth".into())).unwrap();
    assert!(revoked.to_string().contains("lead/context_auth"));
    s.request(f.call(2), &auth);
    assert!(s.validated(old, Err("lead/context_auth".into())).is_none());
    let generation = s.active.as_ref().unwrap().generation;
    let mut other = f.ctx.clone();
    other.session_id = "different-native-thread".into();
    assert!(s
        .validated(generation, Ok(other))
        .unwrap()
        .to_string()
        .contains("lead/context_changed"));
    assert_eq!(gate(&f.task).unwrap().status, "pending");
}

#[test]
fn matching_cancellation_only_and_invalid_json_can_recover() {
    let f = Fixture::new();
    let auth = |t: Option<&str>, c| f.authenticate(t, c);
    let mut s = Server::default();
    s.request(f.call(1), &auth);
    assert!(s
        .request(
            json!({"method":"notifications/cancelled","params":{"requestId":99}}),
            &auth
        )
        .is_none());
    assert!(s.active.is_some());
    let (send, receive) = mpsc::sync_channel(4);
    read_input(
        std::io::Cursor::new(b"invalid\n{\"id\":3,\"method\":\"ping\"}\n"),
        send,
    );
    let mut out = Vec::new();
    serve(receive, &mut out, &auth).unwrap();
    let text = String::from_utf8(out).unwrap();
    let replies: Vec<Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(replies[0]["error"]["code"], -32700);
    assert_eq!(replies[1]["id"], 3);
}


#[test]
fn published_wait_ignores_drafts_and_consumes_only_through_protocol() {
    let f = Fixture::new();
    fs::write(f.task.join("gate.json"), json!({"id":"published","type":"A","status":"pending"}).to_string()).unwrap();
    let published = lead::publication::publish(&f.task, None).unwrap();
    let auth = |t: Option<&str>, c| f.authenticate(t, c);
    let mut server = Server::default();
    assert!(server.request(f.call(1), &auth).is_none());
    f.gate("draft-only", "answered");
    assert!(server.tick().is_none());
    lead::answer_gate_checked(&f.task, "published", &meowo_protocol::ipc::LeadGateAnswerDto {choice:"confirm".into(),note:"frozen answer".into(), ..Default::default()}, published.version.as_deref()).unwrap();
    let response = server.tick().unwrap();
    assert_eq!(response["result"]["isError"], false);
    let text = response["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("publication-1") && text.contains("consume") && text.contains("frozen answer"));
    assert!(!text.contains("status 改成 consumed"));
    lead::publication::consume(&f.task, "published", published.version.as_deref().unwrap()).unwrap();
    assert!(server.request(f.call(2), &auth).unwrap().to_string().contains("lead/gate_consumed"));
}

#[test]
fn wait_rejects_same_id_changed_content_and_reports_invalid_publication() {
    let f = Fixture::new();
    let auth = |t: Option<&str>, c| f.authenticate(t, c);
    let mut server = Server::default();
    assert!(server.request(f.call(1), &auth).is_none());
    fs::write(f.task.join("gate.json"), json!({"id":"g1","type":"Q","status":"answered","title":"changed","answer":{"choice":"yes","note":"different"}}).to_string()).unwrap();
    assert!(server.tick().unwrap().to_string().contains("lead/gate_changed"));
    fs::write(f.task.join("gate.json"), json!({"id":"published","type":"A","status":"pending"}).to_string()).unwrap();
    lead::publication::publish(&f.task, None).unwrap();
    assert!(server.request(f.call(2), &auth).is_none());
    fs::write(f.task.join(".gate-publications.json"), "broken").unwrap();
    assert!(server.tick().unwrap().to_string().contains("lead/publication_invalid"));
    assert!(server.request(f.call(3), &auth).unwrap().to_string().contains("lead/publication_invalid"));
}


#[test]
fn unrelated_broken_task_does_not_block_gate_id_lookup() {
    let f = Fixture::new();
    let other = f.task.parent().unwrap().join("broken");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join(".owner"), &f.ctx.session_id).unwrap();
    fs::write(other.join(".gate-publications.json"), "broken").unwrap();
    let auth = |t: Option<&str>, c| f.authenticate(t, c);
    let mut server = Server::default();
    let mut request = f.call(1);
    request["params"]["arguments"] = json!({"gateId":"g1"});
    assert!(server.request(request, &auth).is_none());
    f.gate("g1", "answered");
    assert_eq!(server.tick().unwrap()["result"]["isError"], false);
    let mut request = f.call(2);
    request["params"]["arguments"] = json!({"taskSlug":"broken"});
    assert!(server.request(request, &auth).unwrap().to_string().contains("lead/publication_invalid"));
}


#[test]
fn worktree_wait_uses_main_checkout_and_rejects_ambiguous_explicit_task() {
    let mut f = Fixture::new();
    let root = PathBuf::from(&f.ctx.cwd);
    let worktree = root.join("worktree");
    let gitdir = root.join(".git/worktrees/w1");
    fs::create_dir_all(&gitdir).unwrap();
    fs::create_dir_all(&worktree).unwrap();
    fs::write(worktree.join(".git"), format!("gitdir: {}", gitdir.display())).unwrap();
    fs::write(gitdir.join("commondir"), "../..").unwrap();
    f.ctx.cwd = worktree.to_string_lossy().into_owned();
    fs::write(f.task.join("gate.json"), json!({"id":"main-gate","type":"A","status":"pending"}).to_string()).unwrap();
    let published = lead::publication::publish(&f.task, None).unwrap();
    let auth = |t: Option<&str>, c| f.authenticate(t, c);
    let mut server = Server::default();
    assert!(server.request(f.call(1), &auth).is_none());
    lead::answer_gate_checked(&f.task, "main-gate", &meowo_protocol::ipc::LeadGateAnswerDto {choice:"confirm".into(),note:"from main".into(), ..Default::default()}, published.version.as_deref()).unwrap();
    assert!(server.tick().unwrap().to_string().contains("from main"));
    let local = worktree.join(".lead/demo");
    fs::create_dir_all(&local).unwrap();
    fs::write(local.join(".owner"), &f.ctx.session_id).unwrap();
    fs::write(local.join("gate.json"), json!({"id":"main-gate","type":"A","status":"pending"}).to_string()).unwrap();
    let mut request = f.call(2);
    request["params"]["arguments"] = json!({"taskSlug":"demo"});
    assert!(server.request(request, &auth).unwrap().to_string().contains("lead/gate_ambiguous"));
    let mut request = f.call(3);
    request["params"]["arguments"] = json!({"gateId":"main-gate"});
    assert!(server.request(request, &auth).unwrap().to_string().contains("lead/gate_ambiguous"));
    fs::write(local.join(".owner"), "other-session").unwrap();
    let mut request = f.call(4);
    request["params"]["arguments"] = json!({"gateId":"main-gate"});
    assert!(server.request(request, &auth).unwrap().to_string().contains("from main"));
}

/// 做空审查 P1：未初始化任务里还没发布的 C 草稿，原生线程的等待器也看不到（与面板同一口径）。
#[test]
fn unpublished_review_draft_is_invisible_to_the_native_waiter() {
    let temp = tempfile::tempdir().unwrap();
    let task = temp.path().join(".lead/demo");
    fs::create_dir_all(&task).unwrap();
    fs::write(task.join("acceptance.json"), "[]").unwrap();
    fs::write(task.join("gate.json"), serde_json::json!({"id":"c-draft","type":"C","status":"pending","review":{"revision":"b1","checks":[]}}).to_string()).unwrap();
    assert!(gate_checked(&task).unwrap().is_none());
    fs::write(task.join("gate.json"), serde_json::json!({"id":"q-1","type":"Q","status":"pending"}).to_string()).unwrap();
    assert_eq!(gate_checked(&task).unwrap().unwrap().id, "q-1");
    lead::publication::publish(&task, None).unwrap();
    assert_eq!(gate_checked(&task).unwrap().unwrap().version.as_deref(), Some("publication-1"));
}

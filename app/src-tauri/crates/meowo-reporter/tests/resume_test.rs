use meowo_reporter::{hook_http, resume::Attempt};
use meowo_store::Store;
use serde_json::json;
use std::{
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
};

struct Session {
    _dir: tempfile::TempDir,
    db: PathBuf,
    store: Store,
    sid: i64,
    name: String,
}

impl Session {
    fn new(name: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("board.db");
        let store = Store::open(&db).unwrap();
        let project = store
            .upsert_project_by_root(dir.path().to_str().unwrap(), "test", 1)
            .unwrap();
        let (sid, _) = store.start_session(project, name, 1).unwrap();
        store.set_session_profile(sid, Some("old")).unwrap();
        store
            .set_session_launch_args(sid, r#"{"model":"old"}"#)
            .unwrap();
        Self {
            _dir: dir,
            db,
            store,
            sid,
            name: name.into(),
        }
    }

    fn plan(&self, token: &str) -> Attempt {
        let mut archive = self.store.resume_archive(self.sid, Some("work")).unwrap();
        archive.next_args = Some(r#"{"approval":"ask"}"#.into());
        Attempt::register(archive, token.into(), &mut Vec::new())
    }

    fn send(&self, token: &str, event: &str, changes: serde_json::Value) {
        let mut payload =
            json!({"session_id":self.name, "hook_event_name":event, "cwd":self.db.parent()});
        for (key, value) in changes.as_object().unwrap() {
            payload[key] = value.clone();
        }
        let body = json!({
            "db":self.db, "provider":"claude", "profile":"work",
            "payload":payload.to_string(), "resumeToken":token,
        });
        let (status, reply) = hook_http::serve(&self.db, &body.to_string(), meowo_store::now_ms());
        assert_eq!(status, 200);
        assert!(
            serde_json::from_str::<serde_json::Value>(&reply).unwrap()["error"].is_null(),
            "{reply}"
        );
    }

    fn assert_unchanged(&self) {
        assert_eq!(
            self.store.session_profile(self.sid).unwrap().as_deref(),
            Some("old")
        );
        assert_eq!(
            self.store.session_launch_args(self.sid).unwrap().as_deref(),
            Some(r#"{"model":"old"}"#)
        );
        assert!(!self.store.created_in_meowo(self.sid).unwrap());
        assert!(!self.store.launched_by_meowo(self.sid).unwrap());
    }
}

#[test]
fn only_the_latest_main_session_may_commit_a_deferred_resume() {
    let s = Session::new("delayed");
    let mut prior = s.plan("prior");
    prior.spawned();
    prior.launched(&s.store, false);
    let mut current = s.plan("current");
    current.spawned();
    current.launched(&s.store, true);
    drop(s.plan("duplicate"));
    s.send("prior", "SessionStart", json!({}));
    s.send("duplicate", "SessionStart", json!({}));
    s.send("current", "SessionStart", json!({"agent_id":"subagent"}));
    s.send("current", "SessionStart", json!({"source":"compact"}));
    s.send("current", "SessionStart", json!({"session_id":"other"}));
    s.assert_unchanged();
    s.send("current", "UserPromptSubmit", json!({"prompt":"hello"}));
    assert_eq!(
        s.store.session_profile(s.sid).unwrap().as_deref(),
        Some("work")
    );
    assert_eq!(
        s.store.session_launch_args(s.sid).unwrap().as_deref(),
        Some(r#"{"approval":"ask"}"#)
    );
    assert!(s.store.created_in_meowo(s.sid).unwrap());
    assert!(s.store.launched_by_meowo(s.sid).unwrap());
    s.store.set_session_profile(s.sid, Some("later")).unwrap();
    s.send("current", "SessionStart", json!({}));
    assert_eq!(
        s.store.session_profile(s.sid).unwrap().as_deref(),
        Some("later")
    );
}

#[test]
fn an_early_hook_alone_and_a_concurrent_edit_cannot_partially_commit() {
    let s = Session::new("concurrent");
    let mut attempt = s.plan("early");
    s.send("early", "SessionStart", json!({}));
    assert!(attempt.connected());
    s.assert_unchanged();
    s.store
        .set_session_profile(s.sid, Some("parallel"))
        .unwrap();
    attempt.launched(&s.store, true);
    assert_eq!(
        s.store.session_launch_args(s.sid).unwrap().as_deref(),
        Some(r#"{"model":"old"}"#)
    );
    assert_eq!(
        s.store.session_profile(s.sid).unwrap().as_deref(),
        Some("parallel")
    );
    s.plan("other").launched(&s.store, true);
    s.store.set_session_launch_args(s.sid, "{}").unwrap();
    s.send("other", "SessionStart", json!({}));
    assert_eq!(
        s.store.session_profile(s.sid).unwrap().as_deref(),
        Some("parallel")
    );
    assert_eq!(
        s.store.session_launch_args(s.sid).unwrap().as_deref(),
        Some("{}")
    );
    assert!(!s.store.created_in_meowo(s.sid).unwrap());
    assert!(!s.store.launched_by_meowo(s.sid).unwrap());
}

#[test]
fn closed_or_replaced_launches_cannot_commit_through_a_late_hook() {
    let s = Session::new("cancelled");
    let mut old = s.plan("stopped");
    old.spawned();
    old.launched(&s.store, false);
    meowo_reporter::resume::cancel("stopped");
    s.send("stopped", "SessionStart", json!({}));
    s.assert_unchanged();
    let mut external = s.plan("ended");
    external.spawned();
    external.launched(&s.store, true);
    s.send("ended", "SessionEnd", json!({}));
    s.send("ended", "SessionStart", json!({}));
    s.assert_unchanged();
    let mut previous = s.plan("replaced");
    previous.spawned();
    previous.launched(&s.store, false);
    let failed = s.plan("new-failure");
    failed.spawned();
    s.send("replaced", "SessionStart", json!({}));
    drop(failed);
    s.assert_unchanged();
}

#[test]
fn equal_session_numbers_in_separate_databases_are_independent() {
    let a = Session::new("shared");
    let b = Session::new("shared");
    assert_eq!(a.sid, b.sid);
    let mut left = a.plan("left");
    left.spawned();
    left.launched(&a.store, false);
    let mut right = b.plan("right");
    right.spawned();
    right.launched(&b.store, false);
    b.send("left", "SessionStart", json!({}));
    a.assert_unchanged();
    b.assert_unchanged();
    a.send("left", "SessionStart", json!({}));
    assert!(a.store.created_in_meowo(a.sid).unwrap());
    b.send("right", "SessionStart", json!({}));
    assert!(b.store.created_in_meowo(b.sid).unwrap());
}

#[test]
fn local_reporter_fallback_does_not_commit_the_resumed_profile_or_lose_a_new_session() {
    let s = Session::new("original");
    for session in ["original", "another"] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_meowo-reporter"))
            .current_dir(s.db.parent().unwrap())
            .env("MEOWO_DB", &s.db)
            .env("MEOWO_PROFILE", "work")
            .env("MEOWO_RESUME", "attempt:original")
            .env_remove("MEOWO_HOOK_PORT")
            .env_remove("MEOWO_HOOK_TOKEN")
            .env_remove("MEOWO_PTY_ENDPOINT")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let payload =
            json!({"session_id":session,"hook_event_name":"SessionStart","cwd":s.db.parent()});
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        assert!(child.wait().unwrap().success());
    }
    s.assert_unchanged();
    let new_sid = s.store.find_session_id_pub("another").unwrap().unwrap();
    assert_eq!(
        s.store.session_profile(new_sid).unwrap().as_deref(),
        Some("work")
    );
}

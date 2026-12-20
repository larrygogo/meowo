use super::{store::test_support::*, telemetry::TRANSCRIPT};
use crate::transcript::{
    probe_subagent_threads, read_subagent_chat, read_subagent_threads, TranscriptEvent,
    TranscriptSpec,
};
use rusqlite::Connection;
use serde_json::json;
use std::path::Path;

/// 原生 CLI 真实执行 task → read，模型由本机模拟，禁用外部服务和账号。
/// cargo test -p meowo-agent --lib probe_opencode_task -- --ignored --nocapture
#[test]
#[ignore = "需要 Python 3 与 OpenCode CLI，可用 MEOWO_TEST_OPENCODE 指定可执行文件"]
fn probe_opencode_task() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let tmp = std::env::temp_dir().join(format!("meowo-opencode-task-{nonce}"));
    let output = std::process::Command::new(if cfg!(windows) { "python" } else { "python3" })
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/probe_opencode_task.py"
        ))
        .arg(&tmp)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let info: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(info["running"]["child"], info["completed"]["child"]);
    for phase in ["running", "completed"] {
        let snapshot = &info[phase];
        assert_eq!(snapshot["state"], phase);
        assert_eq!(snapshot["bound"], true);
        let db = tmp.join(phase).join("data/opencode/opencode.db");
        let conn = Connection::open(&db).unwrap();
        let path = super::store::export_from(
            &db,
            &conn,
            snapshot["parent"].as_str().unwrap(),
            &tmp.join("cache"),
        )
        .unwrap();
        let call = snapshot["call"].as_str().unwrap();
        let ids = [snapshot["child"].as_str().unwrap().to_string()];
        let parent = crate::read_chat_delta(&TRANSCRIPT, &path, 0, None);
        assert!(parent.items.iter().any(
            |item| matches!(item,crate::ChatItem::ToolUse{id,subagent:Some(_),..} if id == call)
        ));
        let runs = read_subagent_chat(&TRANSCRIPT, &path, call);
        assert_eq!(runs.len(), 1);
        assert!(runs[0]
            .items
            .iter()
            .any(|item| matches!(item,crate::ChatItem::ToolUse{name,..} if name == "read")));
        let probe = probe_subagent_threads(&TRANSCRIPT, Some(&path), &ids).unwrap();
        assert_eq!(probe.status, phase);
        if phase == "running" {
            assert_eq!(probe.activity.unwrap().name, "read");
        } else {
            assert!(probe.finished_at.is_some());
            assert!(runs[0].items.iter().any(|item| matches!(item, crate::ChatItem::AssistantText{text,..} if text.contains("CHILD_DONE"))));
        }
        eprintln!(
            "OpenCode {}: {phase}, child read verified, metadata {:?}",
            info["version"], snapshot["fields"]
        );
    }
    std::fs::remove_dir_all(tmp).unwrap();
}

fn task(status: &str) -> serde_json::Value {
    json!({"type":"tool","tool":"task","callID":"call_1","state":{
        "status":status, "input":{"description":"检查构建","subagent_type":"explore"},
        "metadata":{"sessionId":"ses_child"}, "time":{"start":1000, "end":3000}
    }})
}

#[test]
fn parity_opencode_terminal_recognizes_only_task_and_keeps_its_outcome() {
    let parse =
        |part| TRANSCRIPT.parse_transcript_line(&json!({"kind":"part","part":part}).to_string());
    let events = parse(task("completed"));
    assert!(
        matches!(&events[0], TranscriptEvent::ToolCall {subagent: Some(info), ..}
        if info.description == "检查构建" && info.agent_type.as_deref() == Some("explore"))
    );
    assert!(
        matches!(&events[1], TranscriptEvent::ToolResult {subagent: Some(result), ..} if result.completed == 1)
    );
    let mut error = task("error");
    assert!(
        matches!(&parse(error.clone())[1], TranscriptEvent::ToolResult {subagent: Some(result), ..} if result.failed == 1)
    );
    error["state"]["error"] = json!("Tool execution aborted");
    assert!(
        matches!(&parse(error.clone())[1], TranscriptEvent::ToolResult {subagent: Some(result), ..} if result.interrupted)
    );
    error["tool"] = json!("bash");
    assert!(matches!(
        &parse(error)[0],
        TranscriptEvent::ToolCall { subagent: None, .. }
    ));
}

fn seed(profile: &Path, marker: &str) {
    let dir = profile.join("data/opencode");
    std::fs::create_dir_all(&dir).unwrap();
    let conn = Connection::open(dir.join("opencode.db")).unwrap();
    init_db(&conn);
    conn.execute_batch(
        "ALTER TABLE session ADD COLUMN parent_id TEXT;
         INSERT INTO session VALUES ('ses_child',NULL,'ses_1'),('ses_other',NULL,'ses_2');",
    )
    .unwrap();
    msg(
        &conn,
        "msg_1",
        json!({"role":"assistant","time":{"created":1}}),
    );
    part(&conn, "prt_1", "msg_1", task("running"));
    msg(
        &conn,
        "msg_2",
        json!({"role":"assistant","time":{"created":1200}}),
    );
    part(
        &conn,
        "prt_2",
        "msg_2",
        json!({"type":"text","text":marker,"time":{"end":2000}}),
    );
    part(
        &conn,
        "prt_3",
        "msg_2",
        json!({"type":"tool","tool":"bash","callID":"run","state":{"status":"running","input":{"command":"cargo test"}}}),
    );
    conn.execute_batch(
        "UPDATE message SET session_id='ses_child' WHERE id='msg_2';
         UPDATE part SET session_id='ses_child' WHERE message_id='msg_2';",
    )
    .unwrap();
}

#[test]
fn parity_opencode_open_task_once_then_append_result_without_repeating_call() {
    let conn = memory_db();
    msg(
        &conn,
        "msg",
        json!({"role":"assistant","time":{"created":1}}),
    );
    part(&conn, "prt_1", "msg", task("running"));
    let mut second = task("running");
    second["callID"] = json!("call_2");
    second["state"]["metadata"] = json!({"sessionID":"ses_2"});
    part(&conn, "prt_2", "msg", second.clone());
    let tmp = std::env::temp_dir().join(format!("meowo_oc_starts_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let read = || {
        std::fs::read_to_string(export(&conn, &tmp))
            .unwrap()
            .lines()
            .flat_map(|line| TRANSCRIPT.parse_transcript_line(line))
            .collect::<Vec<_>>()
    };
    assert!(matches!(
        &read()[..],
        [
            TranscriptEvent::ToolCall {
                subagent: Some(_),
                ..
            },
            TranscriptEvent::ToolCall {
                subagent: Some(_),
                ..
            }
        ]
    ));
    assert_eq!(read().len(), 2);
    part(&conn, "prt_1", "msg", task("completed"));
    assert_eq!(read().len(), 3);
    second["state"]["status"] = json!("error");
    part(&conn, "prt_2", "msg", second);
    assert!(matches!(&read()[..], [
        TranscriptEvent::ToolCall {..}, TranscriptEvent::ToolCall {..},
        TranscriptEvent::ToolResult {tool_call_id: Some(a),..},
        TranscriptEvent::ToolResult {tool_call_id: Some(b),..}
    ] if a == "call_1" && b == "call_2"));
    assert_eq!(read().len(), 4);
    std::fs::remove_dir_all(&tmp).unwrap();
}

#[test]
fn parity_opencode_parent_binds_children_to_one_account_and_reports_live_tool() {
    let _guard = crate::env_guard();
    let tmp = std::env::temp_dir().join(format!("meowo_oc_children_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let saved = std::env::var_os("MEOWO_DB");
    std::env::set_var("MEOWO_DB", tmp.join("board.db"));
    let agent = crate::by_id("opencode").unwrap();
    let accounts = ["first", "second"].map(|marker| {
        let root = tmp.join(marker);
        seed(&root, marker);
        let inst = agent.installation_for_profile(&root).unwrap();
        let main = TRANSCRIPT
            .resolve_transcript_for_installation(&inst, None, "ses_1")
            .unwrap();
        (marker, root, main)
    });
    match saved {
        Some(old) => std::env::set_var("MEOWO_DB", old),
        None => std::env::remove_var("MEOWO_DB"),
    }
    let ids = ["ses_child".to_string()];
    for (marker, root, main) in accounts {
        let runs = read_subagent_threads(&TRANSCRIPT, Some(&main), &ids);
        assert_eq!(runs.len(), 1);
        assert!(
            matches!(&runs[0].items[0],crate::ChatItem::AssistantText {text,..} if text == marker)
        );
        assert_eq!(read_subagent_chat(&TRANSCRIPT, &main, "call_1").len(), 1);
        // 旧日志只有 oc:tool:<part.id>，即使原生库仍有另一个 callID 也应定位到同一次委派。
        assert_eq!(read_subagent_chat(&TRANSCRIPT, &main, "prt_1").len(), 1);
        assert!(read_subagent_chat(&TRANSCRIPT, &main, "missing").is_empty());
        assert!(read_subagent_threads(
            &TRANSCRIPT,
            Some(&main),
            &["ses_other".into(), "ses_1".into()]
        )
        .is_empty());
        let probe = probe_subagent_threads(&TRANSCRIPT, Some(&main), &ids).unwrap();
        assert_eq!(probe.status, "running");
        assert_eq!(probe.activity.unwrap().name, "bash");
        let conn = Connection::open(root.join("data/opencode/opencode.db")).unwrap();
        part(&conn, "prt_1", "msg_1", task("completed"));
        let probe = probe_subagent_threads(&TRANSCRIPT, Some(&main), &ids).unwrap();
        assert_eq!(probe.status, "completed");
        assert_eq!(
            probe.finished_at.as_deref(),
            Some("1970-01-01T00:00:03.000Z")
        );
        assert!(probe.activity.is_none());
        let mut retry = task("error");
        retry["callID"] = json!("call_2");
        part(&conn, "prt_2b", "msg_1", retry);
        assert_eq!(
            read_subagent_chat(&TRANSCRIPT, &main, "call_1")[0]
                .status
                .as_deref(),
            Some("completed")
        );
        assert!(probe_subagent_threads(&TRANSCRIPT, Some(&main), &ids).is_none());
        use crate::transcript::{probe_subagent_delegation, read_subagent_delegation};
        for (call, state) in [
            ("call_1", "completed"),
            ("prt_1", "completed"),
            ("call_2", "failed"),
        ] {
            let runs = read_subagent_delegation(&TRANSCRIPT, Some(&main), &ids, Some(call));
            assert_eq!(runs[0].status.as_deref(), Some(state));
            assert_eq!(
                probe_subagent_delegation(&TRANSCRIPT, Some(&main), &ids, Some(call))
                    .unwrap()
                    .status,
                state
            );
        }
        assert!(read_subagent_delegation(
            &TRANSCRIPT,
            Some(&main),
            &["ses_other".into()],
            Some("call_1")
        )
        .is_empty());
        conn.execute("DELETE FROM part WHERE id='prt_2b'", [])
            .unwrap();
        // 复用同一线程的第二次委派另有正文。第一次的详情和活动不能跟着后一次变化。
        let mut again = task("running");
        again["callID"] = json!("call_2");
        again["state"]["time"] = json!({"start": 5000});
        part(&conn, "prt_2b", "msg_1", again.clone());
        assert!(
            probe_subagent_delegation(&TRANSCRIPT, Some(&main), &ids, Some("call_2"))
                .unwrap()
                .activity
                .is_none()
        );
        conn.execute_batch(r#"
            INSERT INTO message (id,session_id,data) VALUES ('msg_4','ses_child','{"role":"assistant","time":{"created":6000,"completed":7000}}');
            INSERT INTO part (id,message_id,session_id,data) VALUES ('prt_followup','msg_4','ses_child','{"type":"text","text":"second only","time":{"start":6000,"end":7000}}');
        "#).unwrap();
        again["state"]["status"] = json!("completed");
        again["state"]["time"]["end"] = json!(8000);
        part(&conn, "prt_2b", "msg_1", again);
        for (call, expected) in [
            ("call_1", marker),
            ("prt_1", marker),
            ("call_2", "second only"),
        ] {
            let runs = read_subagent_delegation(&TRANSCRIPT, Some(&main), &ids, Some(call));
            let texts: Vec<_> = runs[0]
                .items
                .iter()
                .filter_map(|item| match item {
                    crate::ChatItem::AssistantText { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(texts, [expected]);
        }
        // 撤回只隐藏父会话的第二次调用，子会话仍留着它的历史，不能取消第一次的截止时间。
        conn.execute_batch(r#"
            INSERT INTO message (id,session_id,data) VALUES ('msg_3','ses_1','{"role":"assistant","time":{"created":4900}}');
            UPDATE part SET message_id='msg_3' WHERE id='prt_2b';
            UPDATE session SET revert='{"messageID":"msg_3"}' WHERE id='ses_1';
        "#).unwrap();
        let first_only = || {
            let runs = read_subagent_delegation(&TRANSCRIPT, Some(&main), &ids, Some("call_1"));
            assert!(runs[0].items.iter().all(|item| !matches!(item, crate::ChatItem::AssistantText { text, .. } if text == "second only")));
            assert!(runs[0].items.iter().any(
                |item| matches!(item, crate::ChatItem::AssistantText { text, .. } if text == marker)
            ));
        };
        first_only();
        assert!(read_subagent_chat(&TRANSCRIPT, &main, "call_2").is_empty());
        conn.execute_batch("UPDATE session SET revert=NULL WHERE id='ses_1'")
            .unwrap();
        first_only();
        conn.execute_batch("DELETE FROM part WHERE id='prt_2b'")
            .unwrap();
        first_only();
        let mut resumed = task("error");
        resumed["callID"] = json!("");
        resumed["state"]["metadata"] = json!({"sessionID":"ses_child"});
        part(&conn, "prt_1", "msg_1", resumed.clone());
        assert_eq!(
            read_subagent_chat(&TRANSCRIPT, &main, "prt_1")[0]
                .status
                .as_deref(),
            Some("failed")
        );
        resumed["state"]["metadata"] = json!({"sessionID":"ses_other"});
        part(&conn, "prt_1", "msg_1", resumed.clone());
        assert!(read_subagent_chat(&TRANSCRIPT, &main, "prt_1").is_empty());
        resumed["state"]["metadata"] = json!({"sessionID":"ses_child"});
        resumed["tool"] = json!("read");
        part(&conn, "prt_1", "msg_1", resumed);
        assert!(read_subagent_chat(&TRANSCRIPT, &main, "prt_1").is_empty());
    }
    std::fs::remove_dir_all(tmp).unwrap();
}

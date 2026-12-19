//! 事件形状取自隔离的 Codex 0.179.0 app-server。命令待审批时先发 source=agent，processId 为空。
use super::*;
use serde_json::json;

fn started() -> CodexJournal {
    let mut j = CodexJournal::default();
    j.on("turn/started", &json!({"turn":{"id":"t1"}}), 1);
    let params = json!({"turnId":"t1","item":{"type":"commandExecution","id":"c","source":"agent",
        "command":"demo","status":"inProgress","processId":null}});
    let row = j.on("item/started", &params, 2);
    assert!(matches!(row[0].body, JournalBody::ToolCall { state: JournalToolState::Running, background: false, .. }));
    j
}

fn interaction() -> Value {
    json!({"turnId":"t1","itemId":"c","processId":"42","stdin":""})
}

fn exit() -> Value {
    json!({"turnId":"t1","item":{"type":"commandExecution","id":"c","command":"demo",
        "source":"unifiedExecStartup","status":"completed","processId":"42","exitCode":0}})
}

fn finished() -> Value {
    json!({"turn":{"id":"t1","status":"completed"}})
}

fn assert_background(rows: &[Out], expected: JournalToolState) {
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].id, "codex:t1:c");
    assert_eq!(rows[0].turn_id.as_deref(), Some("t1"));
    assert!(matches!(rows[0].body, JournalBody::ToolCall { state, background, .. }
        if state == expected && background == (state == JournalToolState::Running)));
}

#[test]
fn terminal_interaction_then_late_exit_targets_the_original_command() {
    let mut j = started();
    let delta = json!({"turnId":"t1","itemId":"c","delta":"one"});
    j.on("item/commandExecution/outputDelta", &delta, 3);
    let interaction = interaction();
    let out = j.on("item/commandExecution/terminalInteraction", &interaction, 4);
    assert_background(&out, JournalToolState::Running);
    assert!(j.on("item/commandExecution/terminalInteraction", &interaction, 5).is_empty());
    let closed = j.on("turn/completed", &finished(), 6);
    assert!(closed.iter().all(|o| o.id != "codex:t1:c"));
    j.on("turn/started", &json!({"turn":{"id":"t2"}}), 7);
    let out = j.on("item/commandExecution/outputDelta", &delta, 8);
    assert_background(&out, JournalToolState::Running);
    let mut done = exit();
    done["item"]["exitCode"] = json!(6);
    let out = j.on("item/completed", &done, 9);
    assert_background(&out, JournalToolState::Failed);
    assert!(matches!(&out[0].body, JournalBody::ToolCall { title, output: Some(t), exit_code: Some(6), .. }
        if title == "demo" && t == "oneone"));
    assert!(j.on("item/completed", &done, 10).is_empty());
    assert!(j.on("item/commandExecution/outputDelta", &delta, 11).is_empty());
}

#[test]
fn process_exit_settles_background_even_when_the_turn_has_ended() {
    let mut j = started();
    j.on("item/commandExecution/terminalInteraction", &interaction(), 3);
    j.on("turn/completed", &finished(), 4);
    assert_background(&j.on_stopped(5), JournalToolState::Interrupted);
    assert!(j.on_stopped(6).is_empty());
    assert!(j.on("item/completed", &exit(), 7).is_empty());
}

#[test]
fn foreground_process_id_and_slow_output_are_insufficient() {
    let mut j = started();
    let delta = json!({"turnId":"t1","itemId":"c","delta":"Process running with session ID 42"});
    let out = j.on("item/commandExecution/outputDelta", &delta, 90_000);
    assert!(matches!(out[0].body, JournalBody::ToolCall { background: false, .. }));
    let out = j.on("item/completed", &exit(), 90_001);
    assert!(matches!(out[0].body, JournalBody::ToolCall { background: false, state: JournalToolState::Completed, .. }));
    assert!(j.on("item/commandExecution/terminalInteraction", &interaction(), 90_002).is_empty());
    j.on("turn/completed", &finished(), 90_003);
    assert!(j.on_stopped(90_004).is_empty());
}

#[test]
fn post_turn_snapshot_requires_a_matching_item_even_on_interrupt() {
    for status in ["completed", "interrupted", "failed"] {
        let mut j = started();
        let end = j.on("turn/completed", &json!({"turn":{"id":"t1","status":status}}), 3);
        assert!(end.iter().all(|o| o.id != "codex:t1:c"));
        assert!(j.needs_terminal_list("t1"));
        assert!(!j.needs_terminal_list("t2"));
        let terminals = HashMap::from([("c".to_string(), "42".to_string())]);
        assert_background(&j.reconcile_terminals("t1", &terminals), JournalToolState::Running);
        assert!(!j.needs_terminal_list("t1"));
        let mut wrong = exit();
        wrong["item"]["processId"] = json!("99");
        assert!(j.on("item/completed", &wrong, 4).is_empty());
        let mut done = exit();
        done["item"]["aggregatedOutput"] = json!("result");
        let out = j.on("item/completed", &done, 5);
        assert_background(&out, JournalToolState::Completed);
        assert!(matches!(&out[0].body, JournalBody::ToolCall {output: Some(t), ..} if t == "result"));
        assert!(j.on_stopped(6).is_empty());
    }
}

#[test]
fn unsupported_or_unrelated_snapshot_cannot_create_a_background_process() {
    let mut j = started();
    let mut foreign = interaction();
    foreign["turnId"] = json!("other");
    assert!(j.on("item/commandExecution/terminalInteraction", &foreign, 3).is_empty());
    assert!(j.on("item/commandExecution/terminalInteraction", &json!({"turnId":"t1","itemId":"c"}), 4).is_empty());
    j.on("turn/completed", &finished(), 5);
    let terminals = HashMap::from([("other".to_string(), "42".to_string())]);
    let out = j.reconcile_terminals("t1", &terminals);
    assert!(matches!(
        out[0].body,
        JournalBody::ToolCall { background: false, state: JournalToolState::Interrupted, .. }
    ));
    assert!(!j.needs_terminal_list("t1"));
    assert!(j.on_stopped(6).is_empty());
}

#[test]
fn late_snapshot_cannot_reopen_a_finished_command() {
    let mut j = started();
    j.on("turn/completed", &finished(), 3);
    let out = j.on("item/completed", &exit(), 4);
    assert_background(&out, JournalToolState::Completed);
    assert!(j.reconcile_terminals("t1", &HashMap::from([("c".into(), "42".into())])).is_empty());
}

#[test]
fn exit_after_an_empty_snapshot_replaces_the_provisional_status_once() {
    let mut j = started();
    j.on("turn/completed", &finished(), 3);
    let lost = j.reconcile_terminals("t1", &HashMap::new());
    assert!(matches!(
        lost[0].body,
        JournalBody::ToolCall { background: false, state: JournalToolState::Interrupted, .. }
    ));
    j.on("turn/started", &json!({"turn":{"id":"t2"}}), 4);
    let mut params = exit();
    params["turnId"] = json!("t2");
    params["item"]["status"] = json!("inProgress");
    params["item"]["processId"] = json!("52");
    j.on("item/started", &params, 5);
    assert_background(&j.on("item/completed", &exit(), 6), JournalToolState::Completed);
    assert!(j.on("item/completed", &exit(), 7).is_empty());
    let out = j.on_stopped(8);
    assert_eq!(out[0].id, "codex:t2:c");
    assert!(matches!(
        out[0].body,
        JournalBody::ToolCall { state: JournalToolState::Interrupted, background: false, .. }
    ));
}

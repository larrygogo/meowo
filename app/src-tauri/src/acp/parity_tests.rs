//! 模拟协议输入经公共时间线落到日志，再对照旧日志的读时修正，避免面板只对新会话有效。
use super::{kap::journal::KimiJournal, opencode::journal::OpencodeJournal};
use meowo_protocol::ipc::ToolKind;
use meowo_protocol::journal::{JournalBody, JournalToolState};
use serde_json::json;

#[test]
fn kap_background_agent_finishes_on_task_not_launch_receipt() {
    let mut j = KimiJournal::new();
    j.on_frame(&json!({"type":"turn.started","turn":{"turn_id":"t1"}}), 1);
    j.on_frame(&json!({"type":"item.started","item":{"type":"tool_call","item_id":"a","name":"Agent","status":"running"}}),2);
    j.on_frame(&json!({"type":"item.updated","item_id":"a","set":{"agent_refs":[{"agent_id":"agent-0","role":"child","task_id":"job"}]}}),3);
    let mut task = json!({"type":"task","agent_id":"main","kind":"subagent","status":"running","detached":true,"task_id":"job","parent_tool_call_id":"a","child_agent_id":"agent-0"});
    let rows = j.on_frame(&task, 4).0;
    assert!(
        matches!(&rows[0].body, JournalBody::ToolCall{state:JournalToolState::Running,background:true,subagent:Some(loc),..} if loc.threads==["agent-0"])
    );
    assert!(j.on_frame(&json!({"type":"item.ended","item":{"item_id":"a","type":"tool_call","name":"Agent","outcome":"completed","task_id":"job"}}),5).0.is_empty());
    task["status"] = json!("ended");
    task["outcome"] = json!("failed");
    let end = j.on_frame(&task, 6).0;
    assert!(
        matches!(&end[0].body,JournalBody::ToolCall{state:JournalToolState::Failed,background:false,subagent:Some(loc),..} if loc.threads==["agent-0"])
    );
}

#[test]
fn kap_detached_shell_outlives_launch_and_stays_in_original_turn() {
    use meowo_protocol::journal::JournalTurnState;
    for (outcome, expected) in [
        ("completed", JournalToolState::Completed),
        ("failed", JournalToolState::Failed),
        ("cancelled", JournalToolState::Interrupted),
        ("close", JournalToolState::Interrupted),
    ] {
        let mut j = KimiJournal::new();
        j.on_frame(&json!({"type":"turn.started","turn":{"turn_id":"t1"}}), 1);
        let (fg,_) = j.on_frame(&json!({"type":"item.started","item":{"type":"tool_call","item_id":"cmd","name":"Bash","input":{"command":"pwd","run_in_background":true},"status":"running"}}),2);
        assert!(matches!(
            fg[0].body,
            JournalBody::ToolCall {
                background: false,
                ..
            }
        ));
        let mut task = json!({"type":"task","agent_id":"main","kind":"shell","status":"running","detached":false,"task_id":"b","parent_tool_call_id":"cmd"});
        assert!(j.on_frame(&task, 3).0.is_empty());
        task["detached"] = json!(true);
        task["agent_id"] = json!("child");
        assert!(j.on_frame(&task, 3).0.is_empty());
        task["agent_id"] = json!("main");
        let (bg, _) = j.on_frame(&task, 4);
        assert!(matches!(
            bg[0].body,
            JournalBody::ToolCall {
                state: JournalToolState::Running,
                background: true,
                ..
            }
        ));
        let (launch,_) = j.on_frame(&json!({"type":"item.ended","item":{"type":"tool_call","item_id":"cmd","name":"Bash","task_id":"b","status":"ended","outcome":"completed"}}),5);
        assert!(launch.iter().all(|row| matches!(
            row.body,
            JournalBody::ToolCall {
                state: JournalToolState::Running,
                background: true,
                ..
            }
        )));
        let (rows, _) = j.on_frame(
            &json!({"type":"turn.ended","turn":{"turn_id":"t1","outcome":"completed"}}),
            6,
        );
        assert!(rows.iter().all(|r| r.id != bg[0].id));
        j.on_frame(&json!({"type":"turn.started","turn":{"turn_id":"t2"}}), 7);
        task["status"] = json!("ended");
        task["outcome"] = json!(outcome);
        task["task_id"] = json!("other");
        assert!(j.on_frame(&task, 8).0.is_empty());
        task["task_id"] = json!("b");
        let end = if outcome == "close" {
            j.on_closed(9, JournalTurnState::Interrupted)
        } else {
            j.on_frame(&task, 9).0
        };
        let item = end.iter().find(|r| r.id == bg[0].id).unwrap();
        assert_eq!(item.turn_id.as_deref(), Some("t1"));
        assert!(
            matches!(item.body,JournalBody::ToolCall{state,background:false,..} if state==expected)
        );
        assert!(j.on_frame(&task, 10).0.is_empty());
    }
}

#[test]
fn kap_delegation_has_call_id_before_threads_and_preserves_branches() {
    for name in ["Agent", "AgentSwarm"] {
        let mut j = KimiJournal::new();
        j.on_frame(&json!({"type":"turn.started","turn":{"turn_id":"t1"}}), 1);
        let (rows, _) = j.on_frame(&json!({"type":"item.started","item":{
            "type":"tool_call","item_id":"k1","name":name,"status":"running","input":{"description":"检查"}
        }}), 2);
        assert!(matches!(&rows[0].body, JournalBody::ToolCall {
            tool_kind:ToolKind::Agent, subagent:Some(loc), state:JournalToolState::Running, ..
        } if loc.call_id.as_deref() == Some("k1") && loc.threads.is_empty()));
        let (rows, _) = j.on_frame(
            &json!({"type":"item.ended","item":{
                "type":"tool_call","item_id":"k1","name":name,"status":"ended","outcome":"failed",
                "agent_refs":[{"agent_id":"a"},{"agent_id":""},{"agent_id":"b"},{"agent_id":"a"}]
            }}),
            3,
        );
        assert!(matches!(&rows[0].body, JournalBody::ToolCall {
            tool_kind:ToolKind::Agent, subagent:Some(loc), state:JournalToolState::Failed, ..
        } if loc.call_id.as_deref()==Some("k1") && loc.threads == ["a","b"]));
    }
}

#[test]
fn opencode_task_tracks_call_and_uses_metadata_only_for_delegations() {
    for (tool, key) in [
        ("task", "sessionId"),
        ("task", "sessionID"),
        ("shell", "sessionId"),
    ] {
        let mut j = OpencodeJournal::new();
        j.on_event(
            &json!({"type":"session.status","properties":{"status":{"type":"busy"}}}),
            1,
        );
        let event = |state: serde_json::Value| {
            json!({"type":"message.part.updated","properties":{"part":{
                "id":"part","messageID":"m","type":"tool","callID":"call","tool":tool,"state":state
            }}})
        };
        let (start, _, _) = j.on_event(
            &event(json!({"status":"running","input":{"description":"检查依赖"}})),
            2,
        );
        let (end, _, _) = j.on_event(
            &event(json!({"status":"completed","metadata":{(key):"child"}})),
            3,
        );
        if tool == "task" {
            assert!(
                matches!(&start.last().unwrap().body, JournalBody::ToolCall {
                tool_kind:ToolKind::Agent, subagent:Some(loc), title, ..
            } if loc.call_id.as_deref()==Some("call") && title.contains("检查依赖"))
            );
            assert!(matches!(&end[0].body, JournalBody::ToolCall {
                tool_kind:ToolKind::Agent, subagent:Some(loc), state:JournalToolState::Completed, ..
            } if loc.call_id.as_deref()==Some("call") && loc.threads==["child"]));
        } else {
            assert!(matches!(
                &end[0].body,
                JournalBody::ToolCall {
                    tool_kind: ToolKind::Run,
                    subagent: None,
                    ..
                }
            ));
        }
    }
}

#[test]
fn historical_delegations_match_their_source_and_tool() {
    for (id, name, expected) in [
        ("kap:tool:k1", "Agent", true),
        ("kap:tool:k1", "AgentSwarm", true),
        ("oc:tool:p1", "task", true),
        ("kap:tool:k1", "task", false),
        ("oc:tool:p1", "agent", false),
        ("other:tool:k1", "Agent", false),
        ("oc:tool:p1", "mcp__external__task", false),
        ("kap:tool:", "Agent", false),
    ] {
        let mut b: JournalBody = serde_json::from_value(json!({
            "kind":"tool_call","name":name,"title":"test","toolKind":"other","state":"completed"
        }))
        .unwrap();
        super::fill_legacy_subagent(id, &mut b);
        assert_eq!(
            matches!(
                b,
                JournalBody::ToolCall {
                    tool_kind: ToolKind::Agent,
                    ..
                }
            ),
            expected,
            "{id}/{name}"
        );
        if expected && id.starts_with("kap:") {
            assert!(
                matches!(&b,JournalBody::ToolCall{subagent:Some(loc),..} if loc.call_id.as_deref()==Some("k1"))
            );
        }
    }
}

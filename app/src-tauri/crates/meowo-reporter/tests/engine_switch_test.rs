//! 对话里换引擎后，旧引擎的进程可能还有没送完的上报。

use meowo_reporter::{dispatch::dispatch, hook::HookEvent};
use meowo_store::{bindings::Binding, Store};

#[test]
fn late_events_of_the_previous_engine_do_not_create_a_card() {
    let dir = std::env::temp_dir().join(format!("meowo-engine-switch-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let store = Store::open_in_memory().unwrap();
    let event = |name: &str, native: &str| -> HookEvent {
        serde_json::from_value(serde_json::json!({
            "hook_event_name": name, "session_id": native, "cwd": dir.to_string_lossy(), "prompt": "late", "tool_name": "Bash",
        }))
        .unwrap()
    };
    dispatch(&store, &event("SessionStart", "old-native"), 100, "codex").unwrap();
    let sid = store.find_session_id_pub("old-native").unwrap().unwrap();
    let next = Binding { native_id: "new-native".into(), provider: "claude".into(), profile: None, launch_args: None, seen: 0 };
    store.switch_binding(sid, "old-native", &next, 0, 200).unwrap();
    let before = store.session_header(sid).unwrap();

    for (i, name) in ["PostToolUse", "Stop", "UserPromptSubmit", "SessionStart", "SessionEnd"].into_iter().enumerate() {
        dispatch(&store, &event(name, "old-native"), 300 + i as i64, "codex").unwrap();
        assert_eq!(store.find_session_id_pub("old-native").unwrap(), None, "{name} 建出了新卡片");
    }
    let after = store.session_header(sid).unwrap();
    assert_eq!((after.status, after.provider), (before.status, before.provider));
    dispatch(&store, &event("UserPromptSubmit", "new-native"), 400, "claude").unwrap();
    assert_eq!(store.session_header(sid).unwrap().status, "running", "新引擎的上报照常生效");
    let _ = std::fs::remove_dir_all(&dir);
}

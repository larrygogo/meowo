//! 对话里换引擎后，第一句话前面带着前文。CLI 把整段话原样报回来。

use meowo_reporter::hook::HookEvent;

/// 标题、最近一句、Lead 的答复判断都读 prompt_text，只能看到用户写的那句。
#[test]
fn prompt_text_drops_the_carried_conversation() {
    let sent = format!("{}继续改", meowo_protocol::earlier::wrap("[user] 之前的话"));
    for prompt in [serde_json::json!(sent), serde_json::json!([{"type": "text", "text": sent}])] {
        let ev: HookEvent = serde_json::from_value(
            serde_json::json!({"hook_event_name": "UserPromptSubmit", "session_id": "s", "prompt": prompt}),
        )
        .unwrap();
        assert_eq!(ev.prompt_text().as_deref(), Some("继续改"));
    }
}

//! 对话子任务的状态探测与重启恢复。日志提供条目版本，插件负责把原生回执关联到委派。

use super::session_transcript_path;
use meowo_protocol::ipc::SubagentProbeDto;
use std::path::Path;
use std::sync::Mutex;

/// 只缓存主日志中没有结局的查询。主日志没变时，子线程仍可能已独立结束。
#[derive(PartialEq, Eq)]
struct DelegationScan {
    path: std::path::PathBuf,
    modified: std::time::SystemTime,
    len: u64,
    entries: Vec<(String, i64)>,
}

/// 首开、收到完成通知或侧车探测到终态后，在后台补回重启期间缺失的结局。
pub(crate) fn reconcile_delegations(app: &tauri::AppHandle, session_id: i64) {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    static SCANNED: OnceLock<Mutex<HashMap<i64, DelegationScan>>> = OnceLock::new();
    let pending = crate::journal::pending_delegations(session_id);
    if pending.is_empty() {
        return;
    }
    let Ok(store) = crate::open_store(&crate::db_path()) else { return };
    let Ok(header) = store.session_header(session_id) else { return };
    let Some(spec) = meowo_agent::by_id(&header.provider)
        .and_then(|agent| agent.telemetry())
        .and_then(|telemetry| telemetry.transcript())
    else {
        return;
    };
    let Some(path) = session_transcript_path(spec, &header) else { return };
    let scan = std::fs::metadata(&path).ok().and_then(|m| Some(DelegationScan {
        path: path.clone(), modified: m.modified().ok()?, len: m.len(),
        entries: pending.iter().map(|p| (p.item_id.clone(), p.seq)).collect(),
    }));
    let scanned = SCANNED.get_or_init(Default::default);
    let cached = scan.is_some() && scanned.lock().ok().is_some_and(|m| m.get(&session_id) == scan.as_ref());
    let bytes = if cached { None } else { std::fs::read(&path).ok() };
    let text = bytes.as_deref().map(String::from_utf8_lossy);
    let ends = recover_delegations(spec, &path, text.as_deref().unwrap_or_default(), &pending);
    if !ends.is_empty() {
        crate::journal::settle_delegations(app, session_id, &ends);
    } else if let (Some(scan), Some(_), Ok(mut m)) = (scan, bytes, scanned.lock()) {
        m.insert(session_id, scan);
    }
}

fn recover_delegations(
    spec: &dyn meowo_agent::TranscriptSpec,
    path: &Path,
    text: &str,
    pending: &[crate::journal::PendingDelegation],
) -> crate::journal::RecoveredDelegations {
    use meowo_protocol::journal::JournalToolState;
    use meowo_agent::transcript::ThreadEnd;
    let threads = spec.subagents().and_then(|plugin| plugin.thread_ends(text));
    let calls = pending.iter().filter(|p| threads.is_none() || p.locator.threads.is_empty())
        .filter_map(|p| p.locator.call_id.clone()).collect::<std::collections::HashSet<_>>();
    let mut receipts = if calls.is_empty() { Default::default() } else { delegation_ends(spec, text, &calls) };
    let mut ends = crate::journal::RecoveredDelegations::new();
    for item in pending {
        let loc = &item.locator;
        let end = if let Some(known) = threads.as_ref().filter(|_| !loc.threads.is_empty()) {
            // 主日志有独立的线程终态时不能退回名称关联，尤其是同名并行和中断后重开。
            let Some(state) = loc.threads.iter().try_fold(JournalToolState::Completed, |state, id| {
                Some(match known.get(id)? {
                    ThreadEnd::Completed => state,
                    ThreadEnd::Interrupted => JournalToolState::Interrupted,
                })
            }) else { continue };
            crate::journal::DelegationEnd { state, text: String::new() }
        } else if let Some(receipt) = loc.call_id.as_ref().and_then(|call| receipts.remove(call)) {
            receipt
        } else {
            let probe = probe_delegation(spec, Some(path), loc);
            let state = match probe.as_ref().map(|p| p.status.as_str()) {
                Some("completed") => JournalToolState::Completed,
                Some("failed") => JournalToolState::Failed,
                _ => continue,
            };
            crate::journal::DelegationEnd { state, text: String::new() }
        };
        // 已收成中断的条目仍可接收续跑结局，但不重复写相同的中断回执。
        if item.running || end.state != JournalToolState::Interrupted {
            ends.insert(item.item_id.clone(), (item.seq, end));
        }
    }
    ends
}

pub(super) fn probe_delegation(
    spec: &dyn meowo_agent::TranscriptSpec, path: Option<&Path>, locator: &meowo_protocol::journal::SubagentLocator,
) -> Option<SubagentProbeDto> {
    if locator.threads.is_empty() {
        meowo_agent::transcript::probe_subagent_state(spec, path?, locator.call_id.as_deref()?)
    } else {
        meowo_agent::transcript::probe_subagent_delegation(spec, path, &locator.threads, locator.call_id.as_deref())
    }
}

/// 会话文件里这些委派的最后一个结局。
///
/// 被打断的子任务常被主 agent 用 SendMessage 续上（2026-12-09 实拍 4 个全是）：「被打断」的通知只带子代理 id，
/// 续跑段的结局通知挂在 SendMessage 那次调用下。所以先从派出回执里认出每个委派的子代理 id（插件给的
/// `task_id`），再把按调用 id 或子代理 id 挂上的结局都归给原委派，按出现顺序取最后一个。终端会话的界面
/// 按同一个 `task_id` 归属（见 claude 插件 task_notification_result）。
fn delegation_ends(
    spec: &dyn meowo_agent::transcript::TranscriptSpec,
    text: &str,
    calls: &std::collections::HashSet<String>,
) -> std::collections::HashMap<String, crate::journal::DelegationEnd> {
    use meowo_agent::transcript::TranscriptEvent;
    use meowo_protocol::journal::JournalToolState;
    let results = |keys: &dyn Fn(&str) -> bool| -> Vec<(String, String, meowo_protocol::ipc::SubagentOutcome)> {
        text.lines()
            .filter(|line| keys(line))
            .flat_map(|line| spec.parse_transcript_line(line))
            .filter_map(|event| match event {
                TranscriptEvent::ToolResult { tool_call_id: Some(call), text, subagent: Some(outcome), .. } => Some((call, text, outcome)),
                _ => None,
            })
            .collect()
    };
    // 子代理 id → 原委派的调用 id。
    let mut owner: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for (call, _, outcome) in results(&|line| calls.iter().any(|c| line.contains(c.as_str()))) {
        if let Some(task) = outcome.task_id.filter(|_| calls.contains(&call)) {
            owner.insert(task, call);
        }
    }
    let mut ends = std::collections::HashMap::new();
    let mentioned = |line: &str| calls.iter().chain(owner.keys()).any(|k| line.contains(k.as_str()));
    for (call, text, outcome) in results(&mentioned) {
        if outcome.running > 0 {
            continue;
        }
        let delegation = if calls.contains(&call) {
            call
        } else if let Some(c) = outcome.task_id.as_ref().and_then(|t| owner.get(t)) {
            c.clone()
        } else {
            continue;
        };
        let state = if outcome.failed > 0 {
            JournalToolState::Failed
        } else if outcome.interrupted {
            JournalToolState::Interrupted
        } else {
            JournalToolState::Completed
        };
        ends.insert(delegation, crate::journal::DelegationEnd { state, text });
    }
    ends
}

#[cfg(test)]
mod tests {
    fn delegation_row(item_id: &str, ids: &[&str]) -> crate::journal::PendingDelegation {
        crate::journal::PendingDelegation {
            item_id: item_id.into(), seq: 17, running: true,
            locator: meowo_protocol::journal::SubagentLocator {
                call_id: None, threads: ids.iter().map(|id| id.to_string()).collect(),
            },
        }
    }

    #[test]
    fn parity_recover_codex_background_interrupt_waits_for_all_threads() {
        use meowo_protocol::journal::JournalToolState;
        let spec = meowo_agent::by_id("codex").unwrap().telemetry().unwrap().transcript().unwrap();
        let pending = [delegation_row("one", &["b"]), delegation_row("both", &["a", "b"])];
        let activity = |thread: &str, kind: &str| serde_json::json!({
            "type":"event_msg","payload":{"type":"item_completed","item":{
                "type":"SubAgentActivity","kind":kind,"agent_path":"/root/check","agent_thread_id":thread
            }}
        }).to_string();
        let recover = |lines: &[String]| super::recover_delegations(
            spec, std::path::Path::new("unused"), &lines.join("\n"), &pending,
        );
        let mut lines = vec![activity("b", "interrupted")];
        let partial = recover(&lines);
        assert_eq!(partial["one"].1.state, JournalToolState::Interrupted);
        assert!(!partial.contains_key("both"));
        lines.push(activity("a", "completed"));
        assert_eq!(recover(&lines)["both"].1.state, JournalToolState::Interrupted);
        lines.push(activity("b", "started"));
        assert!(recover(&lines).is_empty());
        lines.push(activity("b", "completed"));
        assert_eq!(recover(&lines)["both"].1.state, JournalToolState::Completed);
    }

    #[test]
    fn parity_recover_codex_thread_only_and_partial_group() {
        let spec = meowo_agent::by_id("codex").unwrap().telemetry().unwrap().transcript().unwrap();
        let mut pending = [
            delegation_row("first", &["a"]), delegation_row("other", &["b"]), delegation_row("both", &["a", "b"]),
        ];
        for item in &mut pending { item.running = false; }
        let activity = |thread: &str, kind: &str| serde_json::json!({
            "type":"event_msg","payload":{"type":"item_completed","item":{
                "type":"SubAgentActivity","kind":kind,"agent_path":"/root/check","agent_thread_id":thread
            }}
        }).to_string();
        let text = [activity("a","completed"), activity("b","interrupted")].join("\n");
        let ends = super::recover_delegations(spec, std::path::Path::new("unused"), &text, &pending);
        assert_eq!(ends.len(), 1);
        assert_eq!(ends["first"].0, 17);
        assert_eq!(ends["first"].1.state, meowo_protocol::journal::JournalToolState::Completed);
    }

    #[test]
    fn parity_recover_kimi_when_only_child_files_change() {
        use meowo_protocol::journal::JournalToolState;
        let spec = meowo_agent::by_id("kimi").unwrap().telemetry().unwrap().transcript().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let write = |id: &str, content: &str| {
            let child = dir.path().join(id);
            std::fs::create_dir_all(&child).unwrap();
            let path = child.join("wire.jsonl");
            std::fs::write(&path, content).unwrap();
            path
        };
        let main = write("main", "");
        let done = r#"{"event":{"type":"step.end","finishReason":"end_turn"}}"#;
        let pending = [delegation_row("group", &["agent-1","agent-2"])];
        let recover = || super::recover_delegations(spec, &main, "", &pending);
        write("agent-1", done);
        assert!(recover().is_empty(), "缺少分支时不能报完成");
        write("agent-2", r#"{"event":{"type":"step.end","finishReason":"tool_use"}}"#);
        assert!(recover().is_empty());
        write("agent-2", done);
        assert_eq!(recover()["group"].1.state, JournalToolState::Completed);
        write("agent-2", r#"{"event":{"type":"step.end","finishReason":"error"}}"#);
        assert_eq!(recover()["group"].1.state, JournalToolState::Failed);
    }

    /// 2026-12-09 实拍形状：后台派出 → 进程退出后补发 stopped（只带子代理 id）→ SendMessage 续上 →
    /// 续跑段完成（tool-use-id 指向 SendMessage 那次调用）。结局要归回原委派。
    #[test]
    fn delegation_end_follows_the_resumed_agent() {
        use meowo_protocol::journal::JournalToolState;
        let spec = meowo_agent::by_id("claude").and_then(|a| a.telemetry()).and_then(|t| t.transcript()).unwrap();
        let notify = |uuid: &str, tool: Option<&str>, status: &str, summary: &str| {
            let tool = tool.map(|t| format!("<tool-use-id>{t}</tool-use-id>\n")).unwrap_or_default();
            let content = format!("<task-notification>\n<task-id>a0ag</task-id>\n{tool}<status>{status}</status>\n<summary>{summary}</summary>\n</task-notification>");
            serde_json::json!({"type":"user","uuid":uuid,"isSidechain":false,"origin":{"kind":"task-notification"},
                "message":{"role":"user","content":content}}).to_string()
        };
        let launch = r#"{"type":"user","uuid":"l1","isSidechain":false,"message":{"role":"user","content":[{"tool_use_id":"toolu_orig","type":"tool_result","content":[{"type":"text","text":"Async agent launched successfully. (This tool result is internal metadata — never quote or paste any part of it, including the agentId below, into a user-facing reply.)\nagentId: a0ag (internal ID - do not mention to user.)"}]}]}}"#;
        let calls: std::collections::HashSet<String> = ["toolu_orig".to_string()].into();

        let stopped = [launch.to_string(), notify("n1", None, "stopped", "didn't finish")].join("\n");
        let mut pending = delegation_row("claude", &[]);
        pending.locator.call_id = Some("toolu_orig".into());
        let recovered = super::recover_delegations(spec, std::path::Path::new("unused"), &stopped, &[pending]);
        assert_eq!(recovered["claude"].1.state, JournalToolState::Interrupted);

        let resumed = [
            launch.to_string(),
            notify("n1", None, "stopped", "didn't finish"),
            notify("n2", Some("toolu_send"), "completed", "Agent \"拆分地图\" finished"),
        ]
        .join("\n");
        let ends = super::delegation_ends(spec, &resumed, &calls);
        let end = ends.get("toolu_orig").expect("续跑段的结局归回原委派");
        assert_eq!(end.state, JournalToolState::Completed);
        assert_eq!(end.text, "Agent \"拆分地图\" finished");

        // 别的子代理的通知不归过来。
        let other = [launch.to_string(), notify("n3", Some("toolu_x"), "completed", "x").replace("a0ag", "zz99")].join("\n");
        assert!(super::delegation_ends(spec, &other, &calls).is_empty());
    }
}

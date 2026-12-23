//! app-server 读线程同时负责分发 RPC 应答。回合结束后若仍有未决命令，在另一个线程核对一次。

use super::{get, write_journal, CodexSession};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

pub(super) fn journal_notification(session: &Arc<CodexSession>, sid: i64, method: &str, params: &Value) {
    let Ok(mut journal) = session.journal.lock() else { return };
    // 写入和清单回调共用临界区，防止真实退出已落库后又被清单的运行态覆盖。
    write_journal(&session.app, sid, journal.on(method, params, crate::now_ms()));
    if method != "turn/completed" {
        return;
    }
    let Some(turn) = params["turn"]["id"].as_str().filter(|id| journal.needs_terminal_list(id)) else {
        return;
    };
    drop(journal);
    let worker = session.clone();
    let owner = turn.to_string();
    let spawned = std::thread::Builder::new().name("codex-terminals".into()).spawn(move || {
        let terminals = list(&worker.thread_id, |params| {
            worker.peer.request("thread/backgroundTerminals/list", params, Some(Duration::from_secs(5))).ok()
        });
        reconcile(&worker, sid, &owner, &terminals);
    });
    if spawned.is_err() {
        reconcile(session, sid, turn, &HashMap::new());
    }
}

fn reconcile(session: &Arc<CodexSession>, sid: i64, turn: &str, terminals: &HashMap<String, String>) {
    // 重开复用会话行，旧进程的应答不能写到新进程。
    if !get(sid).is_some_and(|current| Arc::ptr_eq(&current, session)) {
        return;
    }
    if let Ok(mut journal) = session.journal.lock() {
        write_journal(&session.app, sid, journal.reconcile_terminals(turn, terminals));
    }
}

fn list(thread: &str, mut request: impl FnMut(Value) -> Option<Value>) -> HashMap<String, String> {
    let mut terminals = HashMap::new();
    let mut cursor = None;
    // 只取进程标识，命令和目录仍以原条目为准；异常分页不得占住工作线程。
    for _ in 0..16 {
        let Some(page) = request(json!({"threadId":thread,"cursor":cursor,"limit":100})) else { break };
        let Some(data) = page["data"].as_array() else { break };
        for item in data {
            if let (Some(id), Some(pid)) = (item["itemId"].as_str(), item["processId"].as_str()) {
                if !id.is_empty() && !pid.is_empty() {
                    terminals.insert(id.to_string(), pid.to_string());
                }
            }
        }
        let Some(next) = page["nextCursor"].as_str().filter(|c| !c.is_empty() && Some(*c) != cursor.as_deref()) else {
            break;
        };
        cursor = Some(next.to_string());
    }
    terminals
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn terminal_pages_are_scoped_to_the_thread_and_skip_incomplete_records() {
        let mut calls = 0;
        let result = list("thread", |params| {
            assert_eq!(params["threadId"], "thread");
            calls += 1;
            if calls == 1 {
                assert!(params["cursor"].is_null());
                Some(
                    json!({"data":[{"itemId":"x","processId":"42"}, {"itemId":"bad","processId":null}],"nextCursor":"second"}),
                )
            } else {
                assert_eq!(params["cursor"], "second");
                Some(json!({"data":[{"itemId":"y","processId":"43"}, {"processId":"99"}],"nextCursor":null}))
            }
        });
        assert_eq!(calls, 2);
        assert_eq!(result, std::collections::HashMap::from([("x".into(), "42".into()), ("y".into(), "43".into())]));
        assert!(list("thread", |_| None).is_empty());
    }
}

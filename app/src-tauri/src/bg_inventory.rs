//! 主回合 Stop 时 CLI 报的「在途后台工作」清单，用来给 transcript 记的后台任务对账。
//!
//! 为什么要它：会话主回合停了、后台子代理或后台命令还在跑时，状态判定靠 transcript 里的启动回执
//! 记账，靠结局信号（task-notification、TaskOutput 回执、TaskStop 回执）出账。结局信号哪种形态
//! 没认出来（TaskOutput 吸收完成通知就出过一次），这件任务就永远算在跑，会话挂死在「运行中」。
//! Claude Code 的 Stop hook 自带它自己任务表里的在途清单，每个主回合结束都重报一次，任务一结束就
//! 不在里面（解析在各家插件的 `TelemetryCap::stop_background_inventory`）。
//!
//! 只记在内存里：hook 由 App 内的 hook 服务处理（hook_server.rs），App 不在时状态也没人看；App 重启
//! 后清单为空，退回只看 transcript，与改动前一致。

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

/// 一次主回合 Stop 报的清单。
struct Inventory {
    /// 收到 Stop 的时刻（Unix 毫秒）。
    at_ms: i64,
    in_flight: HashSet<String>,
}

/// 会话数上限：清单只在会话还连着时有用，旧会话的条目按时间淘汰，不让表无限长。
const MAX_SESSIONS: usize = 256;

fn table() -> &'static Mutex<HashMap<String, Inventory>> {
    static TABLE: OnceLock<Mutex<HashMap<String, Inventory>>> = OnceLock::new();
    TABLE.get_or_init(Default::default)
}

/// hook 服务收到一条请求时调用（请求体是 reporter 的 HookRequest：provider + 原始负载）。
/// 由该家插件判断是不是主回合 Stop、有没有清单；不报清单的家什么也不记。
pub(crate) fn record_hook_request(body: &str, now_ms: i64) {
    let Ok(req) = serde_json::from_str::<serde_json::Value>(body) else {
        return;
    };
    let Some(telemetry) = req
        .get("provider")
        .and_then(|x| x.as_str())
        .and_then(meowo_agent::by_id)
        .and_then(|plugin| plugin.telemetry())
    else {
        return;
    };
    let Some(payload) = req
        .get("payload")
        .and_then(|x| x.as_str())
        .and_then(|p| serde_json::from_str::<serde_json::Value>(p).ok())
    else {
        return;
    };
    if let Some((session_id, in_flight)) = telemetry.stop_background_inventory(&payload) {
        record(session_id, in_flight, now_ms);
    }
}

fn record(session_id: String, in_flight: HashSet<String>, at_ms: i64) {
    let Ok(mut table) = table().lock() else {
        return;
    };
    if table.len() >= MAX_SESSIONS && !table.contains_key(&session_id) {
        if let Some(oldest) = table.iter().min_by_key(|(_, inv)| inv.at_ms).map(|(k, _)| k.clone()) {
            table.remove(&oldest);
        }
    }
    table.insert(session_id, Inventory { at_ms, in_flight });
}

/// 用最近一次 Stop 的清单给 transcript 的后台计数对账（规则见 TranscriptInfo::settle_by_inventory）。
/// 没收到过清单的会话原样返回。
pub(crate) fn settle(info: &mut meowo_agent::TranscriptInfo, cc_session_id: &str) {
    if info.background_tasks.is_empty() {
        return;
    }
    let Ok(table) = table().lock() else {
        return;
    };
    if let Some(inv) = table.get(cc_session_id) {
        info.settle_by_inventory(&inv.in_flight, inv.at_ms);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stop_body(provider: &str, sid: &str, tasks: serde_json::Value) -> String {
        let payload = serde_json::json!({"hook_event_name": "Stop", "session_id": sid, "background_tasks": tasks});
        serde_json::json!({"provider": provider, "payload": payload.to_string(), "db": ""}).to_string()
    }

    #[test]
    fn settle_uses_latest_stop_of_that_session() {
        use meowo_agent::transcript::BackgroundTask;
        let sid = "bg-inventory-test-session";
        let fresh = || meowo_agent::TranscriptInfo {
            busy_subagents: 1,
            busy_shells: 1,
            background_tasks: vec![
                BackgroundTask { id: "a1".into(), shell: false, since_ms: Some(10) },
                BackgroundTask { id: "b1".into(), shell: true, since_ms: Some(10) },
            ],
            ..Default::default()
        };
        // 还没收到清单：原样。
        let mut info = fresh();
        settle(&mut info, sid);
        assert_eq!((info.busy_subagents, info.busy_shells), (1, 1));

        // 不报清单的家（codex 的 Stop 没有这个字段语义）不记。
        record_hook_request(&stop_body("codex", sid, serde_json::json!([])), 100);
        let mut info = fresh();
        settle(&mut info, sid);
        assert_eq!((info.busy_subagents, info.busy_shells), (1, 1));

        // 后台命令已不在清单里（比如结局信号没认出来）：出账，子代理留着。
        record_hook_request(
            &stop_body("claude", sid, serde_json::json!([{"id": "a1", "type": "local_agent", "status": "running"}])),
            100,
        );
        let mut info = fresh();
        settle(&mut info, sid);
        assert_eq!((info.busy_subagents, info.busy_shells), (1, 0));
        assert!(info.background_busy());

        // 下一次 Stop 什么都不在跑：全部出账，会话回到闲着。
        record_hook_request(&stop_body("claude", sid, serde_json::json!([])), 200);
        let mut info = fresh();
        settle(&mut info, sid);
        assert!(!info.background_busy());
    }
}

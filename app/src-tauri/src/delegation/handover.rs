//! 子会话绑定和交接行分属不同数据库。交接行先落在原回合，只有查到本次请求
//! 的子会话和原生线程后才报成功。仅预留未绑定时，即使宿主返回错误也保留未知。
use super::*;
use meowo_protocol::journal::{JournalBody, JournalItem};

const UNCONFIRMED: &str = "delegationUnconfirmed";

fn lookup(db: &Store, sid: i64, request: &str, rejected: bool) -> &'static str {
    match db.delegate_request(sid, request) {
        Ok(Some(d)) if d.child_id.is_some() && d.child_native_id.is_some() => {
            if d.generation > 1 {
                "reassigned"
            } else {
                "delegated"
            }
        }
        Ok(Some(d)) if d.state == DelegationState::Failed => "delegationFailed",
        Ok(None) if rejected => "delegationFailed",
        _ => UNCONFIRMED,
    }
}

pub(crate) fn outcome(sid: i64, request: &str, rejected: bool) -> &'static str {
    store().map_or(UNCONFIRMED, |db| lookup(&db, sid, request, rejected))
}

pub(crate) fn recover(sid: i64, items: &mut [JournalItem]) {
    // 只在跨库写入之间退出的少数交接行需要查库。普通历史和正常派发没有额外查询。
    for item in items {
        let JournalBody::Status { presentation, .. } = &mut item.body else {
            continue;
        };
        if presentation != UNCONFIRMED {
            continue;
        }
        let Some(turn) = item.turn_id.as_deref().filter(|id| !id.is_empty()) else {
            continue;
        };
        let Some(request) = item.id.strip_prefix("delegation:") else {
            continue;
        };
        if !request.starts_with(&format!("tool-{turn}-")) {
            continue;
        }
        *presentation = outcome(sid, request, false).into();
    }
}

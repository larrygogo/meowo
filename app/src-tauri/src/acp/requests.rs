//! 对话会话的审批、提问写进对话日志。三种宿主（Claude、Codex、ACP）挂卡都经这里：先写一条「等待」，
//! 卡片照旧经审批表等人作答（桌面、手机同一个出口），答过或撤回后先写结局，再把决定交回宿主回给 Agent。
//! 顺序取自 Orca 的请求处理（先写日志、再回 Agent，MIT）：日志里有记录，Agent 才拿到决定。
//!
//! 卡片显示由日志条目驱动：等待中的条目在时间线上是可作答的卡，答过的留作记录，重开会话不会再弹出；
//! 进程已退出、回合被中断时撤回的显示「已撤回」。Meowo 强退时来不及写结局的，下次启动收成撤回
//! （[`crate::journal::settle_after_crash`]）。

use std::time::Duration;

use meowo_protocol::broker::{ApprovalDecision, ApprovalRequest};
use meowo_protocol::journal::{JournalBody, JournalRequestKind, JournalRequestState};

/// 请求问的是什么（宿主按自己的协议认出来，日志里只记结论）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Subject {
    /// 普通的工具审批或提问。
    Tool,
    /// 批准计划：计划正文。
    Plan(String),
}

pub(crate) fn item_id(request_id: &str) -> String {
    format!("request:{request_id}")
}

/// 提问走审批表的同一个出口，工具名固定为 AskUserQuestion（三种宿主都这样转）。
fn kind_of(request: &ApprovalRequest) -> JournalRequestKind {
    if request.tool_name == "AskUserQuestion" {
        JournalRequestKind::Question
    } else {
        JournalRequestKind::Approval
    }
}

pub(crate) fn body(request: &ApprovalRequest, subject: &Subject, state: JournalRequestState, answer: Option<String>) -> JournalBody {
    let (subject, plan) = match subject {
        Subject::Tool => (None, None),
        Subject::Plan(text) => (Some("plan".to_string()), Some(text.clone())),
    };
    JournalBody::Request {
        request_id: request.request_id.clone(),
        request_kind: kind_of(request),
        tool_name: request.tool_name.clone(),
        title: request.description.clone().filter(|d| !d.trim().is_empty()).unwrap_or_else(|| request.tool_name.clone()),
        input: request.input.clone(),
        subject,
        plan,
        state,
        answer,
    }
}

/// 决定 → 日志里的结局。`Pass` 是撤回（中断、进程退出、超时都这样回）。
pub(crate) fn outcome(decision: &ApprovalDecision) -> (JournalRequestState, Option<String>) {
    match decision {
        ApprovalDecision::Allow => (JournalRequestState::Resolved, Some("allow".into())),
        ApprovalDecision::AllowWithPermissions(_) => (JournalRequestState::Resolved, Some("allow_always".into())),
        ApprovalDecision::Deny | ApprovalDecision::DenyWith(_) => (JournalRequestState::Resolved, Some("deny".into())),
        ApprovalDecision::Answer(map) => (JournalRequestState::Resolved, serde_json::to_string(map).ok()),
        ApprovalDecision::Pass => (JournalRequestState::Cancelled, None),
    }
}

/// 挂一张卡等人作答，前后各写一条日志。返回的决定由宿主回给 Agent。
pub(crate) fn hold(
    app: &tauri::AppHandle,
    broker: &crate::pty::PtyBroker,
    request: &ApprovalRequest,
    subject: Subject,
    timeout: Duration,
) -> ApprovalDecision {
    let id = item_id(&request.request_id);
    // 记进它发生的那个回合；结局沿用同一条（库里更新不带回合时保留原回合）。
    let turn = crate::journal::open_turn(request.session_id);
    crate::journal::put_now(app, request.session_id, id.clone(), turn.as_deref(), body(request, &subject, JournalRequestState::Pending, None));
    let decision = broker.hold_external_approval(request, timeout);
    let (state, answer) = outcome(&decision);
    crate::journal::put_now(app, request.session_id, id, None, body(request, &subject, state, answer));
    decision
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(tool: &str) -> ApprovalRequest {
        ApprovalRequest {
            session_id: 7,
            request_id: "r1".into(),
            provider: "claude".into(),
            tool_name: tool.into(),
            description: Some("删除临时文件".into()),
            input: r#"{"command":"rm a.txt"}"#.into(),
            permission_suggestions: vec![],
            pre_tool_use: false,
        }
    }

    #[test]
    fn decisions_map_to_resolutions() {
        assert_eq!(outcome(&ApprovalDecision::Allow), (JournalRequestState::Resolved, Some("allow".into())));
        assert_eq!(outcome(&ApprovalDecision::AllowWithPermissions(vec![])).1.as_deref(), Some("allow_always"));
        assert_eq!(outcome(&ApprovalDecision::DenyWith("不行".into())).1.as_deref(), Some("deny"));
        assert_eq!(outcome(&ApprovalDecision::Pass), (JournalRequestState::Cancelled, None));
        let mut answers = serde_json::Map::new();
        answers.insert("用哪个？".into(), "A".into());
        assert_eq!(outcome(&ApprovalDecision::Answer(answers)).1.as_deref(), Some(r#"{"用哪个？":"A"}"#));
    }

    #[test]
    fn body_carries_the_card_facts() {
        match body(&request("Bash"), &Subject::Tool, JournalRequestState::Pending, None) {
            JournalBody::Request { request_id, request_kind, title, input, subject, .. } => {
                assert_eq!(request_id, "r1");
                assert_eq!(request_kind, JournalRequestKind::Approval);
                assert_eq!(title, "删除临时文件");
                assert!(input.contains("rm a.txt"));
                assert_eq!(subject, None);
            }
            other => panic!("{other:?}"),
        }
        let plan = body(&request("ExitPlanMode"), &Subject::Plan("1. 改文件".into()), JournalRequestState::Pending, None);
        assert!(matches!(plan, JournalBody::Request { subject: Some(ref s), plan: Some(ref p), .. } if s == "plan" && p == "1. 改文件"));
        assert!(matches!(body(&request("AskUserQuestion"), &Subject::Tool, JournalRequestState::Pending, None), JournalBody::Request { request_kind: JournalRequestKind::Question, .. }));
    }
}

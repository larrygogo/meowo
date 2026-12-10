//! KAP 交互请求（审批、计划审阅、提问表单）与 Meowo 审批卡片的纯双向映射。
//!
//! 不碰网络或线程，方便纯单测校验所有审批决定与单选/多选/自定义答案的编码。

use meowo_protocol::broker::{ApprovalDecision, ApprovalRequest};
use serde_json::{json, Map, Value};

use crate::acp::requests::Subject;
use crate::acp::runtime::QUESTION_PREFIX;

pub(crate) fn build_approval_card(sid: i64, iid: &str, request: &Value) -> (ApprovalRequest, Subject) {
    let tool_name = request["tool_name"].as_str().filter(|s| !s.is_empty()).unwrap_or("tool").to_string();
    let action = request["action"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let display = &request["tool_input_display"];
    let input = match display {
        Value::Null => "{}".to_string(),
        Value::String(s) => json!({"detail": s}).to_string(),
        other => other.to_string(),
    };
    let subject = if tool_name.eq_ignore_ascii_case("exitplanmode") || tool_name.to_ascii_lowercase().contains("plan") {
        let plan_text = display
            .as_str()
            .or_else(|| display["plan"].as_str())
            .or_else(|| display["content"].as_str())
            .or(action.as_deref())
            .unwrap_or("")
            .to_string();
        if plan_text.is_empty() { Subject::Tool } else { Subject::Plan(plan_text) }
    } else {
        Subject::Tool
    };
    let card = ApprovalRequest {
        session_id: sid,
        request_id: format!("{}{sid}-{iid}-{}", crate::acp::REQUEST_PREFIX, crate::now_ms()),
        provider: "kimi".into(),
        tool_name,
        description: action,
        input,
        permission_suggestions: Vec::new(),
        pre_tool_use: false,
    };
    (card, subject)
}

pub(crate) fn approval_reply(decision: &ApprovalDecision) -> Value {
    match decision {
        ApprovalDecision::Allow | ApprovalDecision::Answer(_) => {
            json!({"kind": "approval", "decision": "approved"})
        }
        ApprovalDecision::AllowWithPermissions(_) => {
            json!({"kind": "approval", "decision": "approved", "scope": "session"})
        }
        ApprovalDecision::Deny => {
            json!({"kind": "approval", "decision": "rejected"})
        }
        ApprovalDecision::DenyWith(feedback) => {
            json!({"kind": "approval", "decision": "rejected", "feedback": feedback})
        }
        ApprovalDecision::Pass => {
            json!({"kind": "approval", "decision": "cancelled"})
        }
    }
}

pub(crate) struct QuestionMeta {
    pub(crate) key: String,
    pub(crate) id: String,
    pub(crate) multi_select: bool,
    pub(crate) options: Vec<(String, String)>,
}

pub(crate) fn build_question_card(sid: i64, iid: &str, request: &Value) -> Option<(ApprovalRequest, Vec<QuestionMeta>)> {
    let mut metas = Vec::new();
    let mut questions = Vec::new();
    for q in request["questions"].as_array()? {
        let Some(id) = q["id"].as_str().filter(|s| !s.is_empty()) else { continue };
        let header = q["header"].as_str().unwrap_or_default();
        let Some(text) = q["question"].as_str().filter(|s| !s.trim().is_empty()) else { continue };
        let mut key = text.to_string();
        let mut n = 2;
        while metas.iter().any(|m: &QuestionMeta| m.key == key) {
            key = format!("{text}（{n}）");
            n += 1;
        }
        let multi = q["multi_select"].as_bool().unwrap_or(false);
        let mut opt_pairs = Vec::new();
        let mut opt_cards = Vec::new();
        for o in q["options"].as_array().into_iter().flatten() {
            let (Some(oid), Some(label)) = (o["id"].as_str(), o["label"].as_str()) else { continue };
            opt_pairs.push((oid.to_string(), label.to_string()));
            opt_cards.push(json!({"label": label, "description": o["description"].as_str().unwrap_or_default()}));
        }
        questions.push(json!({
            "question": key,
            "header": header,
            "options": opt_cards,
            "multiSelect": multi,
        }));
        metas.push(QuestionMeta { key, id: id.to_string(), multi_select: multi, options: opt_pairs });
    }
    if questions.is_empty() {
        return None;
    }
    let card = ApprovalRequest {
        session_id: sid,
        request_id: format!("{QUESTION_PREFIX}{sid}-{iid}-{}", crate::now_ms()),
        provider: "kimi".into(),
        tool_name: "AskUserQuestion".into(),
        description: None,
        input: serde_json::to_string_pretty(&json!({"questions": questions})).unwrap_or_else(|_| "{}".into()),
        permission_suggestions: Vec::new(),
        pre_tool_use: true,
    };
    Some((card, metas))
}

pub(crate) fn question_reply(decision: &ApprovalDecision, metas: &[QuestionMeta]) -> Value {
    let ApprovalDecision::Answer(given) = decision else {
        return json!({"kind": "question", "dismissed": true});
    };
    let mut answers = Map::new();
    for m in metas {
        let Some(raw) = given.get(&m.key).and_then(Value::as_str).map(str::trim) else {
            answers.insert(m.id.clone(), json!({"kind": "skipped"}));
            continue;
        };
        if raw.is_empty() {
            answers.insert(m.id.clone(), json!({"kind": "skipped"}));
            continue;
        }
        if m.multi_select {
            let mut matched_ids = Vec::new();
            let mut extras = Vec::new();
            for part in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                if let Some((oid, _)) = m.options.iter().find(|(_, label)| label == part) {
                    matched_ids.push(oid.clone());
                } else {
                    extras.push(part.to_string());
                }
            }
            let entry = match (matched_ids.is_empty(), extras.is_empty()) {
                (false, true) => json!({"kind": "multi", "option_ids": matched_ids}),
                (false, false) => json!({"kind": "multi_with_other", "option_ids": matched_ids, "other_text": extras.join(", ")}),
                (true, false) => json!({"kind": "other", "text": extras.join(", ")}),
                (true, true) => json!({"kind": "skipped"}),
            };
            answers.insert(m.id.clone(), entry);
        } else if let Some((oid, _)) = m.options.iter().find(|(_, label)| label == raw) {
            answers.insert(m.id.clone(), json!({"kind": "single", "option_id": oid}));
        } else {
            answers.insert(m.id.clone(), json!({"kind": "other", "text": raw}));
        }
    }
    json!({"kind": "question", "answers": answers})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_reply_maps_all_decisions() {
        assert_eq!(approval_reply(&ApprovalDecision::Allow), json!({"kind": "approval", "decision": "approved"}));
        assert_eq!(
            approval_reply(&ApprovalDecision::AllowWithPermissions(vec![])),
            json!({"kind": "approval", "decision": "approved", "scope": "session"})
        );
        assert_eq!(approval_reply(&ApprovalDecision::Deny), json!({"kind": "approval", "decision": "rejected"}));
        assert_eq!(
            approval_reply(&ApprovalDecision::DenyWith("换个写法".into())),
            json!({"kind": "approval", "decision": "rejected", "feedback": "换个写法"})
        );
        assert_eq!(approval_reply(&ApprovalDecision::Pass), json!({"kind": "approval", "decision": "cancelled"}));
    }

    #[test]
    fn question_reply_maps_single_multi_other_and_dismissed() {
        let req = json!({
            "questions": [
                {"id": "q_0", "question": "选哪个？", "multi_select": false, "options": [{"id": "o1", "label": "甲"}, {"id": "o2", "label": "乙"}]},
                {"id": "q_1", "question": "多选？", "multi_select": true, "options": [{"id": "m1", "label": "A"}, {"id": "m2", "label": "B"}]},
                {"id": "q_2", "question": "自定义？", "multi_select": false, "options": [{"id": "c1", "label": "默认"}, {"id": "c2", "label": "跳过"}]}
            ]
        });
        let (_card, metas) = build_question_card(1, "i1", &req).unwrap();
        let mut ans = Map::new();
        ans.insert("选哪个？".into(), json!("乙"));
        ans.insert("多选？".into(), json!("A, 自定义补充"));
        ans.insert("自定义？".into(), json!("自己写的"));
        let reply = question_reply(&ApprovalDecision::Answer(ans), &metas);
        assert_eq!(reply["answers"]["q_0"], json!({"kind": "single", "option_id": "o2"}));
        assert_eq!(reply["answers"]["q_1"], json!({"kind": "multi_with_other", "option_ids": ["m1"], "other_text": "自定义补充"}));
        assert_eq!(reply["answers"]["q_2"], json!({"kind": "other", "text": "自己写的"}));
        assert_eq!(question_reply(&ApprovalDecision::Pass, &metas), json!({"kind": "question", "dismissed": true}));
    }
}

//! OpenCode 原生 HTTP 权限请求（`permission.asked`）与提问请求（`question.asked`）的卡片双向映射。
//!
//! 过去 OpenCode 走 ACP 时因 ACP 无法承载提问而被迫设置 `OPENCODE_ENABLE_QUESTION_TOOL=false`；
//! 切到原生 HTTP 后，提问和权限都能完整走 Meowo 统一卡片。

use meowo_protocol::broker::{ApprovalDecision, ApprovalRequest};
use serde_json::{json, Value};

use crate::acp::requests::Subject;
use crate::acp::runtime::QUESTION_PREFIX;

pub(crate) fn build_permission_card(sid: i64, props: &Value) -> Option<(String, ApprovalRequest, Subject)> {
    let req_id = props["id"].as_str().filter(|s| !s.is_empty())?.to_string();
    let perm = props["permission"].as_str().unwrap_or("tool").to_string();
    let patterns: Vec<&str> = props["patterns"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let desc = if patterns.is_empty() {
        Some(perm.clone())
    } else {
        Some(format!("{perm}: {}", patterns.join(", ")))
    };
    let input = json!({
        "permission": perm,
        "patterns": patterns,
        "metadata": props["metadata"],
    })
    .to_string();
    let card = ApprovalRequest {
        session_id: sid,
        request_id: format!("{}{sid}-{req_id}-{}", crate::acp::REQUEST_PREFIX, crate::now_ms()),
        provider: "opencode".into(),
        tool_name: perm,
        description: desc,
        input,
        permission_suggestions: Vec::new(),
        pre_tool_use: false,
    };
    Some((req_id, card, Subject::Tool))
}

pub(crate) fn permission_reply(decision: &ApprovalDecision) -> Value {
    match decision {
        ApprovalDecision::Allow | ApprovalDecision::Answer(_) => json!({"reply": "once"}),
        ApprovalDecision::AllowWithPermissions(_) => json!({"reply": "always"}),
        ApprovalDecision::Deny => json!({"reply": "reject"}),
        ApprovalDecision::DenyWith(msg) => json!({"reply": "reject", "message": msg}),
        ApprovalDecision::Pass => json!({"reply": "reject"}),
    }
}

pub(crate) struct QuestionKey {
    pub(crate) key: String,
    pub(crate) multiple: bool,
}

pub(crate) fn build_question_card(sid: i64, props: &Value) -> Option<(String, ApprovalRequest, Vec<QuestionKey>)> {
    let req_id = props["id"].as_str().filter(|s| !s.is_empty())?.to_string();
    let mut keys = Vec::new();
    let mut questions = Vec::new();
    for q in props["questions"].as_array()? {
        let Some(text) = q["question"].as_str().filter(|s| !s.trim().is_empty()) else { continue };
        let header = q["header"].as_str().unwrap_or_default();
        let mut key = text.to_string();
        let mut n = 2;
        while keys.iter().any(|k: &QuestionKey| k.key == key) {
            key = format!("{text}（{n}）");
            n += 1;
        }
        let multiple = q["multiple"].as_bool().unwrap_or(false);
        let options: Vec<Value> = q["options"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|o| {
                let label = o["label"].as_str()?;
                Some(json!({"label": label, "description": o["description"].as_str().unwrap_or_default()}))
            })
            .collect();
        questions.push(json!({
            "question": key,
            "header": header,
            "options": options,
            "multiSelect": multiple,
        }));
        keys.push(QuestionKey { key, multiple });
    }
    if questions.is_empty() {
        return None;
    }
    let card = ApprovalRequest {
        session_id: sid,
        request_id: format!("{QUESTION_PREFIX}{sid}-{req_id}-{}", crate::now_ms()),
        provider: "opencode".into(),
        tool_name: "AskUserQuestion".into(),
        description: None,
        input: serde_json::to_string_pretty(&json!({"questions": questions})).unwrap_or_else(|_| "{}".into()),
        permission_suggestions: Vec::new(),
        pre_tool_use: true,
    };
    Some((req_id, card, keys))
}

/// 返回 `Some(answers_payload)` 表示答复 `/question/{id}/reply`，`None` 表示调用 `/question/{id}/reject`。
pub(crate) fn question_reply(decision: &ApprovalDecision, keys: &[QuestionKey]) -> Option<Value> {
    let ApprovalDecision::Answer(given) = decision else {
        return None;
    };
    let answers: Vec<Vec<String>> = keys
        .iter()
        .map(|k| {
            let Some(raw) = given.get(&k.key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
                return Vec::new();
            };
            if k.multiple {
                raw.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect()
            } else {
                vec![raw.to_string()]
            }
        })
        .collect();
    Some(json!({"answers": answers}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_and_question_replies_match_opencode_schema() {
        assert_eq!(permission_reply(&ApprovalDecision::Allow), json!({"reply": "once"}));
        assert_eq!(permission_reply(&ApprovalDecision::AllowWithPermissions(vec![])), json!({"reply": "always"}));
        assert_eq!(permission_reply(&ApprovalDecision::DenyWith("别删".into())), json!({"reply": "reject", "message": "别删"}));

        let props = json!({
            "id": "que_1",
            "questions": [
                {"question": "用哪种格式？", "header": "格式", "multiple": false, "options": [{"label": "JSON"}, {"label": "TOML"}]},
                {"question": "检查项？", "header": "检查", "multiple": true, "options": [{"label": "类型"}, {"label": "单测"}]}
            ]
        });
        let (_id, _card, keys) = build_question_card(1, &props).unwrap();
        let mut ans = serde_json::Map::new();
        ans.insert("用哪种格式？".into(), json!("TOML"));
        ans.insert("检查项？".into(), json!("类型, 单测"));
        assert_eq!(
            question_reply(&ApprovalDecision::Answer(ans), &keys),
            Some(json!({"answers": [["TOML"], ["类型", "单测"]]}))
        );
        assert_eq!(question_reply(&ApprovalDecision::Pass, &keys), None);
    }
}

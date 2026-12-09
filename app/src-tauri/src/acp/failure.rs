//! 对话界面的失败提示：各宿主遇到回合出错、未登录、服务商拒绝时调 [`report`]，
//! 对话页在输入框上方显示（`ChatHistoryDto.acp_failure`），下一句发出时 [`clear`]。
//! 把错误做成对话里可见的一行，不让失败无声。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use meowo_protocol::ipc::ChatFailureDto;

/// 失败的种类，决定前端给什么出口。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// 未登录或凭据失效：给「去登录」。
    Auth,
    /// 服务商拒绝（额度、密钥、模型不可用）。
    Provider,
    Other,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Auth => "auth",
            Kind::Provider => "provider",
            Kind::Other => "other",
        }
    }
}

fn table() -> &'static Mutex<HashMap<i64, ChatFailureDto>> {
    static T: OnceLock<Mutex<HashMap<i64, ChatFailureDto>>> = OnceLock::new();
    T.get_or_init(Default::default)
}

static SEQ: AtomicU32 = AtomicU32::new(1);

/// 记下一条失败。`detail` 是 CLI 或服务商原话（stderr 末尾等），过长截掉前面，留最后 2000 字。
pub(crate) fn report(session_id: i64, kind: Kind, message: impl Into<String>, detail: Option<String>) {
    // CLI 原话里可能带着 API Key 一类的密钥（「invalid api key sk-…」）：显示前换掉。
    let detail = detail
        .map(|d| crate::redact::redact(d.trim()))
        .filter(|d| !d.is_empty())
        .map(|d| {
            let chars: Vec<char> = d.chars().collect();
            if chars.len() > 2000 {
                chars[chars.len() - 2000..].iter().collect()
            } else {
                d
            }
        });
    let dto = ChatFailureDto {
        seq: SEQ.fetch_add(1, Ordering::Relaxed),
        kind: kind.as_str().to_string(),
        message: crate::redact::redact(&message.into()),
        detail,
    };
    eprintln!("[acp] 会话 {session_id} 失败（{}）：{}", dto.kind, dto.message);
    if let Ok(mut t) = table().lock() {
        t.insert(session_id, dto);
    }
}

/// 新的一句发出时清掉旧失败。
pub(crate) fn clear(session_id: i64) {
    if let Ok(mut t) = table().lock() {
        t.remove(&session_id);
    }
}

pub(crate) fn current(session_id: i64) -> Option<ChatFailureDto> {
    table().lock().ok().and_then(|t| t.get(&session_id).cloned())
}

/// 按 CLI 或服务商的错误原文归类：401、unauthorized、未登录、auth required 归未登录；
/// 额度、限流、密钥无效、模型不可用归服务商。
pub(crate) fn classify(text: &str) -> Kind {
    let t = text.to_ascii_lowercase();
    let auth = ["unauthorized", "401", "not logged in", "login required", "auth required", "authentication required", "please log in", "please login", "未登录", "请先登录"];
    if auth.iter().any(|k| t.contains(k)) {
        return Kind::Auth;
    }
    let provider = ["invalid api key", "invalid_api_key", "api key", "quota", "rate limit", "rate_limit", "429", "insufficient", "billing", "model not found", "overloaded", "529", "额度", "限流"];
    if provider.iter().any(|k| t.contains(k)) {
        return Kind::Provider;
    }
    Kind::Other
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_are_kept_per_session_until_cleared() {
        report(-41, Kind::Auth, "没登录", Some("x".repeat(3000)));
        let got = current(-41).unwrap();
        assert_eq!(got.kind, "auth");
        assert_eq!(got.detail.unwrap().chars().count(), 2000);
        report(-41, Kind::Other, "又错了", None);
        assert!(current(-41).unwrap().seq > got.seq);
        clear(-41);
        assert!(current(-41).is_none());
    }

    #[test]
    fn errors_are_classified_like_orca() {
        assert_eq!(classify("Error: 401 Unauthorized"), Kind::Auth);
        assert_eq!(classify("Please log in with `codex login`"), Kind::Auth);
        assert_eq!(classify("invalid API key"), Kind::Provider);
        assert_eq!(classify("Rate limit exceeded"), Kind::Provider);
        assert_eq!(classify("handshake timed out"), Kind::Other);
    }
}

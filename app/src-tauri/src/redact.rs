//! 已知密钥的脱敏：用户给 Agent 配的环境变量值、中转密钥、会话的 Meowo MCP token。
//!
//! 这些值会进 Agent 进程，Agent 或 CLI 出错时可能原样打进 stderr（「invalid api key sk-…」），再经诊断日志落盘、
//! 经失败提示显示在对话页上，用户截图或发日志求助时就带出去了。Meowo 读到、签发这些值时登记一份，写日志和
//! 显示失败原因前把它们换成 [`MASK`]。只在内存里，不落盘。

use std::collections::BTreeSet;
use std::sync::{OnceLock, RwLock};

pub(crate) const MASK: &str = "[redacted]";

/// 短于这个长度的值不登记：太短的值（`1`、`true`）替换起来会误伤正常文字，也不像密钥。
const MIN_LEN: usize = 8;

fn known() -> &'static RwLock<BTreeSet<String>> {
    static KNOWN: OnceLock<RwLock<BTreeSet<String>>> = OnceLock::new();
    KNOWN.get_or_init(Default::default)
}

/// 登记一个密钥值。
pub(crate) fn remember(value: &str) {
    let value = value.trim();
    if value.chars().count() < MIN_LEN {
        return;
    }
    if known().read().is_ok_and(|k| k.contains(value)) {
        return;
    }
    if let Ok(mut k) = known().write() {
        k.insert(value.to_string());
    }
}

/// 签发对话会话的 Meowo MCP token，并登记脱敏。三家对话宿主都经这里签发。
pub(crate) fn issue_chat_token(broker: &crate::pty::PtyBroker, owner: i64) -> Option<(String, String)> {
    let issued = broker.issue_chat_token(owner);
    if let Some((_, token)) = &issued {
        remember(token);
    }
    issued
}

/// 把文本里出现的已登记密钥换成 [`MASK`]。
pub(crate) fn redact(text: &str) -> String {
    let Ok(k) = known().read() else { return text.to_string() };
    redact_with(text, k.iter().map(String::as_str))
}

fn redact_with<'a>(text: &str, secrets: impl Iterator<Item = &'a str>) -> String {
    // 长的先换：一个密钥是另一个的前缀时，先换短的会留下长密钥的尾巴。
    let mut secrets: Vec<&str> = secrets.filter(|s| !s.is_empty()).collect();
    secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
    let mut out = text.to_string();
    for secret in secrets {
        if out.contains(secret) {
            out = out.replace(secret, MASK);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_known_values_longest_first() {
        let out = redact_with(
            "401: invalid key sk-test-123456 (prefix sk-test-123456789)",
            ["sk-test-123456", "sk-test-123456789"].into_iter(),
        );
        assert_eq!(out, "401: invalid key [redacted] (prefix [redacted])");
    }

    #[test]
    fn short_values_are_not_remembered() {
        remember("abc");
        remember("  sk-remember-me-42  ");
        assert_eq!(redact("abc sk-remember-me-42"), "abc [redacted]");
    }
}

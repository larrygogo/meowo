//! 代理 URL 的两个小工具：交给 ureq 前还原百分号编码的凭据、日志里脱敏。
//! 从宿主 proxy.rs 拆出（纯函数，不碰宿主 settings），宿主 proxy.rs 原样再导出。

use std::borrow::Cow;

pub fn redact_credentials(url: &str) -> Cow<'_, str> {
    let (prefix, rest) = match url.split_once("://") {
        Some((scheme, rest)) => (format!("{scheme}://"), rest),
        None => (String::new(), url),
    };
    // rsplit：密码里含 `@` 时也只认最后一个分隔符（与 ureq_compatible_url 同一口径）。
    let Some((_, hostport)) = rest.rsplit_once('@') else {
        return Cow::Borrowed(url);
    };
    Cow::Owned(format!("{prefix}***@{hostport}"))
}

/// ureq 2.x 自己用字符串切分代理地址，不会按 URL 规则解码 userinfo。其它消费者（reqwest、
/// 模型 CLI）需要标准的百分号编码，因此只在交给 ureq 的最后一刻把用户名和密码还原。
pub fn ureq_compatible_url(url: &str) -> Cow<'_, str> {
    let (prefix, rest) = match url.split_once("://") {
        Some((scheme, rest)) => (format!("{scheme}://"), rest),
        None => (String::new(), url),
    };
    let Some((credentials, hostport)) = rest.rsplit_once('@') else {
        return Cow::Borrowed(url);
    };
    let Some((user, pass)) = credentials.split_once(':') else {
        return Cow::Borrowed(url);
    };
    if !credentials.contains('%') {
        return Cow::Borrowed(url);
    }
    let user = percent_encoding::percent_decode_str(user).decode_utf8_lossy();
    let pass = percent_encoding::percent_decode_str(pass).decode_utf8_lossy();
    Cow::Owned(format!("{prefix}{user}:{pass}@{hostport}"))
}

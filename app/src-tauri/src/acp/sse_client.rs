//! 本机 HTTP SSE（Server-Sent Events，`text/event-stream`）客户端，专供 `opencode serve` 等本地服务。
//!
//! 只使用已有的 `ureq` + `BufReader`，不引入新的异步 HTTP/SSE crate；支持多行 `data:` 拼接、
//! 忽略注释行与心跳空事件，并在流断开或主动退出时返回 `None`。

use std::io::{BufRead, BufReader};
use std::time::Duration;

/// 已建立的 SSE 文本流读取器。
pub(crate) struct SseReader {
    reader: BufReader<Box<dyn std::io::Read + Send + Sync>>,
}

impl SseReader {
    /// 发起 GET 请求并等待 `200 OK`，随后保持长连接逐条读出 SSE 事件的 `data` 正文。
    pub(crate) fn connect(url: &str, auth_header: Option<&str>, connect_timeout: Duration) -> Result<Self, String> {
        // 只连 127.0.0.1：显式不走代理，避免系统 HTTP(S)_PROXY 截走本机事件流。
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(connect_timeout)
            .try_proxy_from_env(false)
            // SSE 是长连接推送，不设整请求读超时。
            .build();
        let mut req = agent.get(url).set("Accept", "text/event-stream");
        if let Some(auth) = auth_header {
            req = req.set("Authorization", auth);
        }
        let resp = req.call().map_err(|e| format!("连接 SSE 事件流失败：{e}"))?;
        let reader = BufReader::new(resp.into_reader());
        Ok(Self { reader })
    }

    /// 阻塞读出下一条非空 `data` 负载；流结束或出错返回 `None`。
    pub(crate) fn next_data(&mut self) -> Option<String> {
        let mut data_lines: Vec<String> = Vec::new();
        let mut line = String::new();
        loop {
            line.clear();
            match self.reader.read_line(&mut line) {
                Ok(0) => {
                    if !data_lines.is_empty() {
                        return Some(data_lines.join("\n"));
                    }
                    return None;
                }
                Ok(_) => {
                    let trimmed = line.trim_end_matches(['\r', '\n']);
                    if trimmed.is_empty() {
                        if !data_lines.is_empty() {
                            return Some(data_lines.join("\n"));
                        }
                        continue;
                    }
                    if trimmed.starts_with(':') {
                        continue;
                    }
                    if let Some(rest) = trimmed.strip_prefix("data:") {
                        let payload = rest.strip_prefix(' ').unwrap_or(rest);
                        data_lines.push(payload.to_string());
                    }
                }
                Err(_) => return None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn parses_multiline_data_and_skips_comments() {
        let raw = ": keepalive\n\nevent: message\ndata: {\"a\":1}\n\ndata: line1\ndata: line2\n\n";
        let mut reader = SseReader {
            reader: BufReader::new(Box::new(Cursor::new(raw.as_bytes().to_vec()))),
        };
        assert_eq!(reader.next_data().as_deref(), Some("{\"a\":1}"));
        assert_eq!(reader.next_data().as_deref(), Some("line1\nline2"));
        assert_eq!(reader.next_data(), None);
    }
}

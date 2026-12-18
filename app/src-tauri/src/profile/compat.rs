//! 第三方 Anthropic 中转的本机兼容层。只监听回环地址，目标按随机 token 绑定，不能变成开放代理。
//!
//! 实测 Claude Code 2.1.341 的 `thinking.display=updates` 会被部分中转拒绝；首次先原样发，
//! 只有上游明确点名这个字段时才改为 `summarized` 重试一次，官方与支持它的中转不多发请求。

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{OnceLock, RwLock};

#[derive(Clone)]
struct Target {
    agent: String,
    id: String,
    base_url: String,
    summarize: bool,
}

fn targets() -> &'static RwLock<HashMap<String, Target>> {
    static TARGETS: OnceLock<RwLock<HashMap<String, Target>>> = OnceLock::new();
    TARGETS.get_or_init(|| RwLock::new(HashMap::new()))
}

fn write_lock() -> std::sync::RwLockWriteGuard<'static, HashMap<String, Target>> {
    targets().write().unwrap_or_else(|e| e.into_inner())
}

fn read_lock() -> std::sync::RwLockReadGuard<'static, HashMap<String, Target>> {
    targets().read().unwrap_or_else(|e| e.into_inner())
}

fn is_official(base_url: &str) -> bool {
    url::Url::parse(base_url)
        .ok()
        .is_some_and(|u| u.scheme() == "https" && u.host_str() == Some("api.anthropic.com"))
}

/// API 账号注入本机地址；官方 API 返回 None，保持原直连与完整能力。
pub(crate) fn endpoint(agent: &str, id: &str, base_url: &str) -> Result<Option<String>, String> {
    if is_official(base_url) {
        return Ok(None);
    }
    let token = {
        let existing = read_lock().iter().find_map(|(token, target)| {
            (target.agent == agent && target.id == id).then(|| (token.clone(), target.base_url.clone()))
        });
        match existing {
            Some((token, saved)) if saved == base_url.trim_end_matches('/') => token,
            _ => {
                let token = crate::remote::generate_token()?;
                write_lock().insert(
                    token.clone(),
                    Target {
                        agent: agent.to_string(),
                        id: id.to_string(),
                        base_url: base_url.trim_end_matches('/').to_string(),
                        summarize: false,
                    },
                );
                token
            }
        }
    };
    let port = ensure_server()?;
    Ok(Some(format!("http://127.0.0.1:{port}/{token}")))
}

/// 删除或替换账号时关闭对应入口，旧 token 不再能继续调用。
pub(crate) fn forget(agent: &str, id: &str) {
    write_lock().retain(|_, target| target.agent != agent || target.id != id);
}

fn ensure_server() -> Result<u16, String> {
    static PORT: OnceLock<Result<u16, String>> = OnceLock::new();
    PORT.get_or_init(|| {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        std::thread::Builder::new()
            .name("profile-api-compat".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    match stream {
                        Ok(stream) => {
                            let _ = std::thread::Builder::new().spawn(move || {
                                if let Err(error) = handle(stream) {
                                    eprintln!("Meowo profile API 兼容连接失败：{error}");
                                }
                            });
                        }
                        Err(error) => eprintln!("Meowo profile API 兼容监听失败：{error}"),
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(port)
    })
    .clone()
}

struct LocalRequest {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

struct Upstream {
    status: u16,
    reason: String,
    headers: Vec<(String, String)>,
    body: UpstreamBody,
}

enum UpstreamBody {
    Stream(Box<dyn Read>),
    Buffered(Vec<u8>),
}

impl UpstreamBody {
    fn take(&mut self) -> Self {
        std::mem::replace(self, UpstreamBody::Buffered(Vec::new()))
    }
}

fn handle(stream: std::net::TcpStream) -> Result<(), String> {
    let (request, token) = match stream.try_clone().map_err(|e| (500, e.to_string())).and_then(read_request) {
        Ok(value) => value,
        Err((status, text)) => return write_simple(stream, status, &text),
    };
    let Some(target) = read_lock().get(&token).cloned() else {
        return write_simple(stream, 404, "兼容入口不存在");
    };
    match forward(&target, &request) {
        Ok(response) => write_upstream(stream, response),
        Err(error) => write_simple(stream, 502, &format!("连接中转失败：{error}")),
    }
}

fn read_request(stream: std::net::TcpStream) -> Result<(LocalRequest, String), (u16, String)> {
    stream.set_nodelay(true).map_err(|e| (500, e.to_string()))?;
    let mut reader = BufReader::new(stream);
    let mut head = String::new();
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).map_err(|e| (400, e.to_string()))?;
        if n == 0 {
            return Err((400, "请求头不完整".into()));
        }
        if head.len() + line.len() > 64 * 1024 {
            return Err((431, "请求头过大".into()));
        }
        let end = line == "\r\n" || line == "\n";
        head.push_str(&line);
        if end {
            break;
        }
    }
    let mut lines = head.lines();
    let first = lines.next().ok_or((400, "缺少请求行".to_string()))?;
    let mut parts = first.split_whitespace();
    let method = parts.next().ok_or((400, "缺少方法".to_string()))?.to_string();
    let path = parts.next().ok_or((400, "缺少路径".to_string()))?.to_string();
    let token = path.split('/').nth(1).unwrap_or_default().to_string();
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_string(), value.trim().to_string()))
        .collect();
    if headers.iter().any(|(name, value)| name.eq_ignore_ascii_case("transfer-encoding") && !value.eq_ignore_ascii_case("identity")) {
        return Err((501, "暂不支持分块请求体".into()));
    }
    let length = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .unwrap_or(0);
    if length > 256 * 1024 * 1024 {
        return Err((413, "请求体过大".into()));
    }
    if headers.iter().any(|(name, value)| name.eq_ignore_ascii_case("expect") && value == "100-continue") {
        reader.get_mut().write_all(b"HTTP/1.1 100 Continue\r\n\r\n").map_err(|e| (500, e.to_string()))?;
    }
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).map_err(|e| (400, e.to_string()))?;
    Ok((LocalRequest { method, path, headers, body }, token))
}

fn forward(target: &Target, request: &LocalRequest) -> Result<Upstream, String> {
    let original = send(target, request, target.summarize)?;
    if !(400..500).contains(&original.status) || target.summarize || !has_updates(request) {
        if original.status == 404 {
            let mut original = original;
            let buffered = match original.body.take() {
                UpstreamBody::Stream(reader) => {
                    let mut out = Vec::new();
                    reader.take(1024 * 1024).read_to_end(&mut out).map_err(|e| e.to_string())?;
                    out
                }
                UpstreamBody::Buffered(body) => body,
            };
            return adapt_not_found(original, buffered);
        }
        return Ok(original);
    }
    let mut original = original;
    let status = original.status;
    let body = original.body.take();
    let buffered = match body {
        UpstreamBody::Stream(reader) => {
            let mut out = Vec::new();
            reader.take(1024 * 1024).read_to_end(&mut out).map_err(|e| e.to_string())?;
            out
        }
        UpstreamBody::Buffered(body) => body,
    };
    if !is_display_incompatible(status, &buffered) {
        if status == 404 {
            return adapt_not_found(original, buffered);
        }
        return Ok(Upstream { body: UpstreamBody::Buffered(buffered), ..original });
    }

    let token = request.path.split('/').nth(1).unwrap_or_default();
    if let Some(target) = write_lock().get_mut(token) {
        target.summarize = true;
    }
    send(target, request, true)
}

fn has_updates(request: &LocalRequest) -> bool {
    request.path.split('?').next().is_some_and(|path| path.ends_with("/messages"))
        && serde_json::from_slice::<serde_json::Value>(&request.body)
            .ok()
            .is_some_and(|body| body["thinking"]["display"] == "updates")
}

fn is_display_incompatible(status: u16, body: &[u8]) -> bool {
    if !(400..500).contains(&status) {
        return false;
    }
    let text = String::from_utf8_lossy(body).to_ascii_lowercase();
    text.contains("thinking") && text.contains("display") && text.contains("summarized")
}

fn adapt_not_found(mut original: Upstream, buffered: Vec<u8>) -> Result<Upstream, String> {
    // Claude Code 会把任何 404 都简化成「模型不存在」，把上游真正的参数/权限错误吃掉。
    // 转成 400 并把原状态写进正文，用户才能看到中转实际拒绝的原因。
    let text = String::from_utf8_lossy(&buffered).to_string();
    let mut value: serde_json::Value = serde_json::from_slice(&buffered).unwrap_or_else(|_| {
        serde_json::json!({"type":"error","error":{"type":"invalid_request_error","message":text}})
    });
    let message = if value.is_object() {
        value
            .pointer("/error/message")
            .and_then(|v| v.as_str())
            .or_else(|| value["message"].as_str())
            .unwrap_or(&text)
            .to_string()
    } else {
        text.clone()
    };
    let message = format!("上游 HTTP 404：{message}");
    if value.is_object() {
        if value.pointer("/error/message").is_some() {
            value["error"]["message"] = message.into();
        } else {
            value["message"] = message.into();
        }
    } else {
        value = serde_json::json!({"type":"error","error":{"type":"invalid_request_error","message":message}});
    }
    original.status = 400;
    original.reason = "Bad Request".into();
    original.body = UpstreamBody::Buffered(serde_json::to_vec(&value).map_err(|e| e.to_string())?);
    Ok(original)
}

fn send(target: &Target, request: &LocalRequest, summarize: bool) -> Result<Upstream, String> {
    let prefix = format!("/{}", request.path.split('/').nth(1).unwrap_or_default());
    let suffix = request.path.strip_prefix(&prefix).unwrap_or(&request.path);
    let url = format!("{}{}", target.base_url, suffix);
    let body = if summarize && has_updates(request) { rewritten_body(request)? } else { request.body.clone() };
    let agent = crate::ports::agent_for(crate::settings::load_settings().proxy.resolve(Some(&target.agent)).as_deref());
    let mut outgoing = agent.request(&request.method, &url);
    for (name, value) in &request.headers {
        if !matches!(
            name.to_ascii_lowercase().as_str(),
            "host" | "content-length" | "connection" | "expect" | "proxy-authorization" | "proxy-connection"
        ) {
            outgoing = outgoing.set(name, value);
        }
    }
    let response = match outgoing.send_bytes(&body) {
        Ok(response) => response,
        Err(ureq::Error::Status(_, response)) => response,
        Err(error) => return Err(error.to_string()),
    };
    let status = response.status();
    let reason = response.status_text().to_string();
    let headers = response
        .headers_names()
        .into_iter()
        .filter_map(|name| response.header(&name).map(|value| (name.clone(), value.to_string())))
        .collect();
    Ok(Upstream { status, reason, headers, body: UpstreamBody::Stream(response.into_reader()) })
}

fn rewritten_body(request: &LocalRequest) -> Result<Vec<u8>, String> {
    let mut body: serde_json::Value = serde_json::from_slice(&request.body).map_err(|e| e.to_string())?;
    if body["thinking"]["display"] == "updates" {
        body["thinking"]["display"] = serde_json::Value::String("summarized".into());
    }
    serde_json::to_vec(&body).map_err(|e| e.to_string())
}

fn write_simple(mut stream: std::net::TcpStream, status: u16, text: &str) -> Result<(), String> {
    let body = serde_json::json!({"error":{"type":"invalid_request_error","message":text}}).to_string();
    write!(
        stream,
        "HTTP/1.1 {status} ERROR\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
    .map_err(|e| e.to_string())
}

fn write_upstream(mut stream: std::net::TcpStream, response: Upstream) -> Result<(), String> {
    write!(stream, "HTTP/1.1 {} {}\r\n", response.status, response.reason).map_err(|e| e.to_string())?;
    for (name, value) in response.headers {
        if !matches!(
            name.to_ascii_lowercase().as_str(),
            "content-length" | "content-encoding" | "connection" | "keep-alive" | "transfer-encoding"
        ) {
            write!(stream, "{name}: {value}\r\n").map_err(|e| e.to_string())?;
        }
    }
    write!(stream, "transfer-encoding: chunked\r\nconnection: close\r\n\r\n").map_err(|e| e.to_string())?;
    let mut reader: Box<dyn Read> = match response.body {
        UpstreamBody::Stream(reader) => reader,
        UpstreamBody::Buffered(body) => Box::new(std::io::Cursor::new(body)),
    };
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        write!(stream, "{n:x}\r\n").map_err(|e| e.to_string())?;
        stream.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        stream.write_all(b"\r\n").map_err(|e| e.to_string())?;
    }
    stream.write_all(b"0\r\n\r\n").map_err(|e| e.to_string())
}

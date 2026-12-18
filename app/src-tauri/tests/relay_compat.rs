use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use meowo_app_lib::profile::test_api as api;
use serde_json::{json, Value};

fn tmp_dir(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("meowo-relay-compat-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).expect("建临时目录");
    p
}

fn get<'a>(env: &'a [(String, String)], key: &str) -> Option<&'a str> {
    env.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

fn read_request(stream: &mut std::net::TcpStream) -> (String, Value) {
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    let header_end = loop {
        let n = stream.read(&mut buf).unwrap();
        assert!(n > 0, "客户端提前断开");
        raw.extend_from_slice(&buf[..n]);
        if let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
    };
    let head = String::from_utf8(raw[..header_end].to_vec()).unwrap();
    let len = head
        .lines()
        .find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:")?.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = raw[header_end + 4..].to_vec();
    while body.len() < len {
        let n = stream.read(&mut buf).unwrap();
        assert!(n > 0, "请求体提前结束");
        body.extend_from_slice(&buf[..n]);
    }
    let first = head.lines().next().unwrap_or_default().to_string();
    let json = serde_json::from_slice(&body[..len]).unwrap_or_else(|_| json!({}));
    (first, json)
}

fn fake_upstream(seen: Arc<Mutex<Vec<(String, Value)>>>) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let (first, body) = read_request(&mut stream);
            seen.lock().unwrap().push((first.clone(), body.clone()));
            let (status, content_type, text) = if first.starts_with("HEAD /v1/api/hello") {
                (200, "application/json", "{}".to_string())
            } else if first.starts_with("GET /v1/other") {
                (404, "application/json", json!({"error":"literal-other-error"}).to_string())
            } else if first.starts_with("GET /v1/array") {
                (404, "application/json", json!(["literal-array-error"]).to_string())
            } else if first.starts_with("GET /v1/string") {
                (404, "application/json", json!("literal-string-error").to_string())
            } else if first.starts_with("GET /v1/models") {
                (200, "application/json", json!({"object":"list","data":[{"id":"claude-opus-5-5"},{"id":"claude-sonnet-5-5"}]}).to_string())
            } else if body["thinking"]["display"] == "updates" {
                (400, "application/json", json!({"type":"error","error":{"type":"invalid_request_error","message":"thinking.adaptive.display: Input should be 'summarized', 'omitted'"}}).to_string())
            } else {
                (200, "text/event-stream", concat!(
                    "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_ok\",\"type\":\"message\",\"role\":\"assistant\",\"content\":[],\"model\":\"claude-opus-5-5\",\"usage\":{\"input_tokens\":1,\"output_tokens\":1}}}\n\n",
                    "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
                    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"OK\"}}\n\n",
                    "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
                    "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\",\"stop_sequence\":null},\"usage\":{\"output_tokens\":1}}\n\n",
                    "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
                ).to_string())
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status} TEST\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
                text.len()
            );
        }
    });
    format!("http://{addr}/v1")
}

#[test]
fn api_profile_compat_downgrades_only_unsupported_thinking_display() {
    let claude_dir = tmp_dir("claude");
    let meowo_dir = tmp_dir("meowo");
    std::env::set_var("CLAUDE_CONFIG_DIR", &claude_dir);
    std::env::set_var("MEOWO_DB", meowo_dir.join("board.db"));
    std::fs::write(meowo_dir.join("settings.json"), "{}").unwrap();

    let seen = Arc::new(Mutex::new(Vec::new()));
    let base = fake_upstream(seen.clone());
    let id = api::create("claude", "兼容中转", &base, "claude-opus-5-5", "bearer", "sk-test").unwrap();
    let env = api::launch_env("claude", Some(&id));
    let endpoint = get(&env, "ANTHROPIC_BASE_URL").expect("API 地址");
    assert!(endpoint.starts_with("http://127.0.0.1:"), "自定义中转应经本机兼容层，实际为 {endpoint}");
    assert_ne!(endpoint, base, "不能把上游地址原样注入，必须经兼容层改写");
    assert_eq!(get(&env, "ANTHROPIC_AUTH_TOKEN"), Some("sk-test"));
    assert!(get(&env, "NO_PROXY").is_some_and(|value| value.contains("127.0.0.1") && value.contains("localhost") && value.contains("::1")));

    let response = ureq::post(&format!("{endpoint}/messages?beta=true"))
        .set("content-type", "application/json")
        .send_json(json!({"model":"claude-opus-5-5","max_tokens":128000,"thinking":{"type":"adaptive","display":"updates"},"messages":[]}));
    assert!(response.is_ok(), "兼容请求应成功：{response:?}");
    {
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2, "首次原样一次、降级重试一次");
        assert_eq!(seen[0].1["thinking"]["display"], "updates");
        assert_eq!(seen[1].1["thinking"]["display"], "summarized");
    }

    ureq::post(&format!("{endpoint}/messages?beta=true"))
        .set("content-type", "application/json")
        .send_json(json!({"model":"claude-opus-5-5","thinking":{"type":"adaptive","display":"updates"},"messages":[]}))
        .unwrap();
    {
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 3, "已知不兼容后不再多发一次探测");
        assert_eq!(seen[2].1["thinking"]["display"], "summarized");
    }

    let other = ureq::get(&format!("{endpoint}/other")).call();
    match other.unwrap_err() {
        ureq::Error::Status(code, response) => {
            assert_eq!(code, 400);
            let body = response.into_string().unwrap();
            assert!(body.contains("literal-other-error"));
            assert!(body.contains("上游 HTTP 404"));
        }
        error => panic!("其他错误应原样返回：{error}"),
    }
    assert_eq!(seen.lock().unwrap().len(), 4, "其他错误不重试");
    for (path, expected) in [("array", "literal-array-error"), ("string", "literal-string-error")] {
        let error = ureq::get(&format!("{endpoint}/{path}")).call().unwrap_err();
        match error {
            ureq::Error::Status(code, response) => {
                assert_eq!(code, 400);
                let body = response.into_string().unwrap();
                assert!(body.contains(expected));
                assert!(body.contains("上游 HTTP 404"));
            }
            error => panic!("{path} 错误应保留：{error}"),
        }
    }
    assert_eq!(seen.lock().unwrap().len(), 6, "非对象 JSON 也不重试");

    let models = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(api::list_models("claude", Some(&id), &base, "bearer", None))
        .expect("模型列表应能读取");
    assert_eq!(models, ["claude-opus-5-5", "claude-sonnet-5-5"]);

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let error_base = format!("http://{}/v1", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = read_request(&mut stream);
        let body = r#"{"type":"error","error":{"type":"invalid_request_error","message":"models endpoint is disabled by this relay"}}"#;
        let _ = write!(stream, "HTTP/1.1 404 TEST\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
    });
    let error = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(api::list_models("claude", Some(&id), &error_base, "bearer", Some("sk-test".into())))
        .unwrap_err();
    assert!(error.contains("models endpoint is disabled by this relay"), "应带上游错误正文，实际为 {error}");

    let official = api::create("claude", "官方", "https://api.anthropic.com", "", "bearer", "sk-official").unwrap();
    let official_env = api::launch_env("claude", Some(&official));
    assert_eq!(get(&official_env, "ANTHROPIC_BASE_URL"), Some("https://api.anthropic.com"), "官方地址不经过兼容层");

    let _ = std::fs::remove_dir_all(&claude_dir);
    let _ = std::fs::remove_dir_all(&meowo_dir);
}

fn fake_not_found_with(body: &'static str) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let _ = read_request(&mut stream);
            let _ = write!(stream, "HTTP/1.1 404 TEST\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
        }
    });
    format!("http://{addr}/v1")
}

fn fake_not_found() -> String {
    fake_not_found_with(r#"{"type":"error","error":{"type":"invalid_request_error","message":"literal-upstream-error"}}"#)
}

#[test]
#[ignore = "本机真实 Claude Code 探针：只跑 --ignored"]
fn real_claude_code_uses_compat_endpoint() {
    let claude_dir = tmp_dir("real-claude");
    let meowo_dir = tmp_dir("meowo");
    std::env::set_var("CLAUDE_CONFIG_DIR", &claude_dir);
    std::env::set_var("MEOWO_DB", meowo_dir.join("board.db"));
    std::fs::write(meowo_dir.join("settings.json"), "{}").unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let base = fake_upstream(seen.clone());
    let id = api::create("claude", "真实 CLI", &base, "claude-opus-5-5", "bearer", "sk-test").unwrap();
    let env = api::launch_env("claude", Some(&id));
    let output = std::process::Command::new("claude")
        .args([
            "-p",
            "只回复 OK",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
        ])
        .envs(env)
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
        .env_remove("MEOWO_PTY_LAUNCH")
        .current_dir(&claude_dir)
        .output()
        .expect("启动本机 claude");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "stdout={stdout}\nstderr={stderr}");
    assert!(format!("{stdout}{stderr}").contains("OK"), "stdout={stdout}\nstderr={stderr}");
    let seen = seen.lock().unwrap();
    assert!(seen.iter().any(|(_, body)| body["thinking"]["display"] == "summarized"));

    let _ = std::fs::remove_dir_all(&claude_dir);
    let _ = std::fs::remove_dir_all(&meowo_dir);
}


#[test]
#[ignore = "本机真实 Claude Code 探针：只跑 --ignored"]
fn real_claude_code_shows_upstream_error_text() {
    let claude_dir = tmp_dir("real-error");
    let meowo_dir = tmp_dir("meowo");
    std::env::set_var("CLAUDE_CONFIG_DIR", &claude_dir);
    std::env::set_var("MEOWO_DB", meowo_dir.join("board.db"));
    std::fs::write(meowo_dir.join("settings.json"), "{}").unwrap();
    let id = api::create("claude", "真实错误", &fake_not_found(), "claude-opus-5-5", "bearer", "sk-test").unwrap();
    let env = api::launch_env("claude", Some(&id));
    let output = std::process::Command::new("claude")
        .args(["-p", "只回复 OK", "--output-format", "stream-json", "--verbose", "--include-partial-messages"])
        .envs(env)
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
        .env_remove("MEOWO_PTY_LAUNCH")
        .current_dir(&claude_dir)
        .output()
        .expect("启动本机 claude");
    let text = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert!(text.contains("literal-upstream-error"), "真实 CLI 没展示上游正文：{text}");
    assert!(text.contains("上游 HTTP 404"), "没有保留原状态：{text}");

    let _ = std::fs::remove_dir_all(&claude_dir);
    let _ = std::fs::remove_dir_all(&meowo_dir);
}


#[test]
#[ignore = "本机真实 Claude Code 探针：只跑 --ignored"]
fn real_claude_code_handles_json_array_error() {
    let claude_dir = tmp_dir("real-array");
    let meowo_dir = tmp_dir("meowo");
    std::env::set_var("CLAUDE_CONFIG_DIR", &claude_dir);
    std::env::set_var("MEOWO_DB", meowo_dir.join("board.db"));
    std::fs::write(meowo_dir.join("settings.json"), "{}").unwrap();
    let id = api::create("claude", "数组错误", &fake_not_found_with(r#"["literal-upstream-error"]"#), "claude-opus-5-5", "bearer", "sk-test").unwrap();
    let env = api::launch_env("claude", Some(&id));
    let output = std::process::Command::new("claude")
        .args(["-p", "只回复 OK", "--output-format", "stream-json", "--verbose", "--include-partial-messages"])
        .envs(env)
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
        .env_remove("MEOWO_PTY_LAUNCH")
        .current_dir(&claude_dir)
        .output()
        .expect("启动本机 claude");
    let text = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert!(text.contains("literal-upstream-error"), "数组错误没有包装展示：{text}");
    assert!(text.contains("上游 HTTP 404"), "没有保留原状态：{text}");

    let _ = std::fs::remove_dir_all(&claude_dir);
    let _ = std::fs::remove_dir_all(&meowo_dir);
}

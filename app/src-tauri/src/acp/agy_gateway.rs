use serde_json::Value;

use axum::{
    body::Body,
    extract::DefaultBodyLimit,
    http::{HeaderMap, Response, StatusCode},
    routing::post,
    Router,
};
use std::{io, process::Command};

use meowo_agent::plugins::antigravity::{split_variant, LEVELS};

/// 网关把每档列成一个模型。只有同一型号确有多个档且没有独立的基础型号时才折叠。
pub(super) fn group_variants(options: &mut meowo_protocol::ipc::ChatOptionsDto) {
    let old = std::mem::take(&mut options.models);
    let ids: std::collections::HashSet<_> = old.iter().map(|m| m.id.as_str()).collect();
    let current = options.model.clone();
    for row in &old {
        let Some((base, _)) = split_variant(&row.id).filter(|(base, _)| !ids.contains(base)) else {
            options.models.push(row.clone());
            continue;
        };
        if options.models.iter().any(|m| m.id == base) {
            continue;
        }
        let efforts: Vec<String> = LEVELS.iter()
            .filter(|level| ids.contains(format!("{base}-{level}").as_str()))
            .map(|level| level.to_string()).collect();
        if efforts.len() < 2 {
            options.models.push(row.clone());
            continue;
        }
        let mut model = row.clone();
        model.id = base.to_owned();
        model.label = base.to_owned();
        model.efforts = efforts;
        model.default_effort = split_variant(&row.id).map(|(_, level)| level.to_owned());
        if let Some((_, level)) = current.as_deref().and_then(split_variant).filter(|(id, _)| *id == base) {
            options.model = Some(base.to_owned());
            options.effort = Some(level.to_owned());
        }
        options.models.push(model);
    }
}

/// 旧存档或 `agy models` 目录保留了完整型号，展示时还原为菜单的两项选择。
/// 网关模式档位挂在模型项 `m.efforts` 上，官方 `configOptions` 模式挂在顶层 `options.efforts` 上。
pub(super) fn legacy_variant<'a>(options: &meowo_protocol::ipc::ChatOptionsDto, id: &'a str) -> Option<(&'a str, &'a str)> {
    let (base, level) = split_variant(id)?;
    if options.models.iter().any(|m| m.id == id) {
        return None;
    }
    options.models.iter().any(|m| {
        let levels = if m.efforts.is_empty() { &options.efforts } else { &m.efforts };
        m.id == base && levels.iter().any(|e| e == level)
    }).then_some((base, level))
}

/// ACP 只接受 availableModels 列出的完整型号。模型菜单单独切换时优先延用当前档。
pub(super) fn selected_variant(state: &Value, picks: &std::collections::HashMap<String, String>) -> Option<String> {
    let id = picks.get("model")?;
    let options = super::options::acp_options(&[], state, true)?;
    let (base, legacy_level) = legacy_variant(&options, id)
        .map_or((id.as_str(), None), |(b, l)| (b, Some(l)));
    let entry = options.models.iter().find(|m| m.id == base && !m.efforts.is_empty())?;
    let wanted = picks.get("effort").map(String::as_str).or(legacy_level).or(options.effort.as_deref());
    let level = wanted.filter(|s| entry.efforts.iter().any(|e| e == s)).or(entry.default_effort.as_deref())?;
    Some(format!("{base}-{level}"))
}

fn restore_model(body: &mut Value, catalog: &str) {
    let (Some(model), Some(effort)) = (body["model"].as_str(), body["reasoning_effort"].as_str())
    else {
        return;
    };
    if !LEVELS.contains(&effort) {
        return;
    }
    let variant = format!("{model}-{effort}");
    if split_variant(&variant).is_some() && catalog.split(',').any(|id| id == variant) {
        body["model"] = Value::String(variant);
    }
}

pub(crate) struct Gateway(tauri::async_runtime::JoinHandle<()>);

impl Drop for Gateway {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn gateway_endpoint(env: &[(String, String)], enabled: bool) -> io::Result<Option<(Gateway, String, String)>> {
    let get = |key: &str| {
        env.iter()
            .rev()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
            .unwrap_or_default()
    };
    let catalog = get("AGY_LLM_GATEWAY_MODELS");
    let base = get("AGY_LLM_GATEWAY_URL");
    if !enabled
        || get("AGY_LLM_GATEWAY_WIRE_PROTOCOL") != "openai"
        || base.is_empty()
        || !catalog.split(',').any(|id| split_variant(id).is_some())
    {
        return Ok(None);
    }
    let catalog = catalog.to_owned();
    let upstream = format!("{}/v1/chat/completions", base.trim_end_matches('/'));
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(io::Error::other)?;
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    let token = getrandom::u64().map_err(|err| io::Error::other(err.to_string()))?;
    let local_url = format!("http://{}/{token:x}", listener.local_addr()?);
    let mut no_proxy = env
        .iter()
        .rev()
        .find(|(name, _)| name.eq_ignore_ascii_case("no_proxy"))
        .map(|(_, value)| value.clone())
        .or_else(|| std::env::var("NO_PROXY").ok().or_else(|| std::env::var("no_proxy").ok()))
        .unwrap_or_default();
    for host in ["127.0.0.1", "localhost", "::1"] {
        if !no_proxy.split(',').any(|item| item.trim() == host) {
            if !no_proxy.is_empty() {
                no_proxy.push(',');
            }
            no_proxy.push_str(host);
        }
    }
    let route = post(
        move |headers: HeaderMap, axum::Json(mut body): axum::Json<Value>| async move {
            restore_model(&mut body, &catalog);
            let auth = headers
                .get("authorization")
                .ok_or(StatusCode::UNAUTHORIZED)?;
            let reply = client
                .post(upstream)
                .header("authorization", auth)
                .header("content-type", "application/json")
                .body(body.to_string())
                .send()
                .await
                .map_err(|_| StatusCode::BAD_GATEWAY)?;
            let mut response = Response::builder().status(reply.status());
            for name in ["content-type", "retry-after", "x-request-id"] {
                if let Some(value) = reply.headers().get(name) {
                    response = response.header(name, value);
                }
            }
            response
                .body(Body::from_stream(reply.bytes_stream()))
                .map_err(|_| StatusCode::BAD_GATEWAY)
        },
    );
    let router = Router::new()
        .route(&format!("/{token:x}/v1/chat/completions"), route)
        .layer(DefaultBodyLimit::max(128 * 1024 * 1024));
    let handle = tauri::async_runtime::spawn(async move {
        if let Ok(socket) = tokio::net::TcpListener::from_std(listener) {
            let _ = axum::serve(socket, router).await;
        }
    });
    Ok(Some((Gateway(handle), local_url, no_proxy)))
}

pub(super) fn attach(
    dialect: &super::acp_dialect::Dialect,
    env: &[(String, String)],
    cmd: &mut Command,
) -> io::Result<Option<Gateway>> {
    let Some((gateway, local_url, no_proxy)) = gateway_endpoint(env, dialect.gateway_models)? else {
        return Ok(None);
    };
    cmd.env("AGY_LLM_GATEWAY_URL", local_url);
    cmd.env("NO_PROXY", &no_proxy);
    cmd.env("no_proxy", &no_proxy);
    Ok(Some(gateway))
}

/// 托管终端启动时挂载本机网关代理：与对话模式共用同一份模型档位还原逻辑。
/// 实拍（2026-12-15）：`agy` 1.5.31 在 OpenAI 网关模式下会把 `gemini-4-neon-xhigh` 拆成
/// `model: "gemini-4-neon"` + `reasoning_effort: "xhigh"`，未经过本机代理时中转站直接返回
/// `Model unavailable`，终端模式无法发消息。
pub(crate) fn attach_pty(
    provider: &str,
    env: &[(String, String)],
    cmd: &mut portable_pty::CommandBuilder,
) -> io::Result<Option<Gateway>> {
    let enabled = meowo_agent::resolve(Some(provider))
        .and_then(|agent| agent.acp())
        .is_some_and(|spec| super::acp_dialect::of(spec.dialect).gateway_models);
    let Some((gateway, local_url, no_proxy)) = gateway_endpoint(env, enabled)? else {
        return Ok(None);
    };
    cmd.env("AGY_LLM_GATEWAY_URL", local_url);
    cmd.env("NO_PROXY", &no_proxy);
    cmd.env("no_proxy", &no_proxy);
    Ok(Some(gateway))
}

#[test]
#[ignore]
fn local_agy_probe() {
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    socket.set_nonblocking(true).unwrap();
    let env = vec![
        (
            "AGY_LLM_GATEWAY_URL".into(),
            format!("http://{}", socket.local_addr().unwrap()),
        ),
        ("AGY_LLM_GATEWAY_API_KEY".into(), "local-test".into()),
        (
            "AGY_LLM_GATEWAY_MODELS".into(),
            "gemini-4-neon,gemini-4-neon-high".into(),
        ),
        ("AGY_LLM_GATEWAY_WIRE_PROTOCOL".into(), "openai".into()),
    ];
    let (sender, receiver) = std::sync::mpsc::channel();
    let router = Router::new().route(
        "/v1/chat/completions",
        post(move |axum::Json(body): axum::Json<Value>| async move {
            sender.send(body).unwrap();
            StatusCode::NOT_FOUND
        }),
    );
    let server = tauri::async_runtime::spawn(async move {
        axum::serve(tokio::net::TcpListener::from_std(socket).unwrap(), router)
            .await
            .unwrap()
    });
    let mut cmd = Command::new("agy");
    for (key, value) in &env {
        cmd.env(key, value);
    }
    let _gateway = attach(
        super::acp_dialect::of(meowo_agent::acp::AcpDialect::Antigravity),
        &env,
        &mut cmd,
    )
    .unwrap()
    .unwrap();
    let output = cmd
        .current_dir(std::env::temp_dir())
        .args(["-p", "test", "--model", "gemini-4-neon-high"])
        .output()
        .unwrap();
    server.abort();
    let body = receiver
        .try_recv()
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&output.stderr)));
    assert_eq!(body["model"], "gemini-4-neon-high");
}

#[test]
fn restores_only_listed_effort_variants() {
    let mut body =
        serde_json::json!({"model":"gemini-4-neon","reasoning_effort":"high","stream":true});
    restore_model(&mut body, "gemini-4-neon-low");
    assert_eq!(body["model"], "gemini-4-neon");
    restore_model(&mut body, "gemini-4-neon,gemini-4-neon-high");
    assert_eq!(body["model"], "gemini-4-neon-high");
    assert_eq!(body["stream"], true);
}

#[test]
fn attach_pty_rewrites_gateway_url_and_restores_xhigh_effort_variant() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    socket.set_nonblocking(true).unwrap();
    let env = vec![
        (
            "AGY_LLM_GATEWAY_URL".into(),
            format!("http://{}", socket.local_addr().unwrap()),
        ),
        ("AGY_LLM_GATEWAY_API_KEY".into(), "local-test".into()),
        (
            "AGY_LLM_GATEWAY_MODELS".into(),
            "gemini-4-neon-high,gemini-4-neon-xhigh".into(),
        ),
        ("AGY_LLM_GATEWAY_WIRE_PROTOCOL".into(), "openai".into()),
    ];
    let (sender, receiver) = std::sync::mpsc::channel();
    let router = Router::new().route(
        "/v1/chat/completions",
        post(move |axum::Json(body): axum::Json<Value>| async move {
            sender.send(body).unwrap();
            (
                StatusCode::OK,
                axum::Json(serde_json::json!({"id": "ok"})),
            )
        }),
    );
    let server = tauri::async_runtime::spawn(async move {
        axum::serve(tokio::net::TcpListener::from_std(socket).unwrap(), router)
            .await
            .unwrap()
    });
    let mut cmd = portable_pty::CommandBuilder::new("agy");
    for (key, value) in &env {
        cmd.env(key, value);
    }
    let gateway = attach_pty("antigravity", &env, &mut cmd)
        .unwrap()
        .expect("antigravity 终端模式应挂载本机网关代理");
    let local_url = cmd
        .get_env("AGY_LLM_GATEWAY_URL")
        .and_then(|v| v.to_str())
        .expect("应重写 AGY_LLM_GATEWAY_URL")
        .to_string();
    assert!(local_url.starts_with("http://127.0.0.1:"), "实际地址: {local_url}");
    let no_proxy = cmd
        .get_env("NO_PROXY")
        .and_then(|v| v.to_str())
        .expect("应写入 NO_PROXY 绕过系统代理");
    assert!(no_proxy.contains("127.0.0.1"));

    let status = rt.block_on(async {
        reqwest::Client::new()
            .post(format!("{local_url}/v1/chat/completions"))
            .header("authorization", "Bearer local-test")
            .header("content-type", "application/json")
            .body(
                serde_json::json!({
                    "model": "gemini-4-neon",
                    "reasoning_effort": "xhigh",
                    "messages": [{"role": "user", "content": "hi"}]
                })
                .to_string(),
            )
            .send()
            .await
            .unwrap()
            .status()
    });
    assert_eq!(status, StatusCode::OK);
    let forwarded = receiver.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
    assert_eq!(forwarded["model"], "gemini-4-neon-xhigh");

    drop(gateway);
    server.abort();

    let mut other = portable_pty::CommandBuilder::new("claude");
    assert!(attach_pty("claude", &env, &mut other).unwrap().is_none());
}

use serde_json::Value;

use axum::{
    body::Body,
    extract::DefaultBodyLimit,
    http::{HeaderMap, Response, StatusCode},
    routing::post,
    Router,
};
use std::{io, process::Command};

fn restore_model(body: &mut Value, catalog: &str) {
    let (Some(model), Some(effort)) = (body["model"].as_str(), body["reasoning_effort"].as_str())
    else {
        return;
    };
    if !model.starts_with("gemini-") || !matches!(effort, "low" | "medium" | "high" | "xhigh") {
        return;
    }
    let variant = format!("{model}-{effort}");
    if catalog.split(',').any(|id| id == variant) {
        body["model"] = Value::String(variant);
    }
}

pub(super) struct Gateway(tauri::async_runtime::JoinHandle<()>);

impl Drop for Gateway {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub(super) fn attach(
    dialect: &super::acp_dialect::Dialect,
    env: &[(String, String)],
    cmd: &mut Command,
) -> io::Result<Option<Gateway>> {
    let get = |key: &str| {
        env.iter()
            .rev()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
            .unwrap_or_default()
    };
    let catalog = get("AGY_LLM_GATEWAY_MODELS");
    let base = get("AGY_LLM_GATEWAY_URL");
    if !dialect.gateway_models
        || get("AGY_LLM_GATEWAY_WIRE_PROTOCOL") != "openai"
        || base.is_empty()
        || !catalog.split(',').any(|id| {
            id.starts_with("gemini-")
                && ["-high", "-medium", "-low", "-xhigh"]
                    .iter()
                    .any(|suffix| id.ends_with(suffix))
        })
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
    cmd.env(
        "AGY_LLM_GATEWAY_URL",
        format!("http://{}/{token:x}", listener.local_addr()?),
    );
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
    Ok(Some(Gateway(tauri::async_runtime::spawn(async move {
        if let Ok(socket) = tokio::net::TcpListener::from_std(listener) {
            let _ = axum::serve(socket, router).await;
        }
    }))))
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

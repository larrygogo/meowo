//! 直连只负责传输。每次请求重新核对当前配对密钥，再走手机桥原有的权限检查。
use super::*;
use sha2::{Digest, Sha256};
use tauri::Emitter;

pub(crate) mod mapping;
pub(crate) mod relay;

#[derive(Clone, PartialEq, serde::Serialize)]
pub(crate) struct DirectConfig {
    origin: String,
    pub(super) key: String,
}

fn worker_origin(origin: &str) -> Option<()> {
    let domain = origin
        .strip_prefix("https://")?
        .strip_suffix(".workers.dev")?;
    let (worker, account) = domain.split_once('.')?;
    for label in [worker, account] {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return None;
        }
    }
    Some(())
}

pub(super) fn config(enabled: bool, origin: &str, token: &str) -> Option<DirectConfig> {
    if !enabled || token.len() < MIN_TOKEN_LEN {
        return None;
    }
    if origin != "https://p2p.meowo.io" {
        worker_origin(origin)?;
    }
    // 手机网页由用户指定的 Worker 提供，给它独立凭据，换域名或重置令牌即失效。
    let digest = Sha256::digest(format!("meowo/direct/v1/{origin}/{token}"));
    Some(DirectConfig {
        origin: origin.into(),
        key: format!("{digest:x}"),
    })
}

pub(super) fn update(app: &tauri::AppHandle, settings: &crate::settings::Settings) {
    let next = config(
        settings.remote_access_enabled,
        &settings.remote_direct_origin,
        &settings.remote_access_token,
    );
    let runtime = app.state::<RemoteRuntime>();
    let mut inner = runtime.inner.lock().unwrap_or_else(|e| e.into_inner());
    if inner.direct != next {
        inner.direct = next;
        inner.mappings.clear();
        drop(inner);
        let _ = app.emit("direct-changed", ());
    }
}

#[tauri::command]
pub(crate) async fn direct_config(app: tauri::AppHandle) -> Option<DirectConfig> {
    app.state::<RemoteRuntime>()
        .inner
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .direct
        .clone()
}

#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum Request {
    Rpc { command: String, body: String },
    File { path: String },
    Download { path: String },
    View { path: String, theme: String },
}

async fn respond(app: tauri::AppHandle, key: String, request: Request) -> Response {
    let Some(current) = direct_config(app.clone())
        .await
        .filter(|c| token_matches(&c.key, &key))
    else {
        return err_status(StatusCode::UNAUTHORIZED, "remote/unauthorized");
    };
    let ctx = Ctx {
        app,
        token: current.key.into(),
        file_token: key.clone().into(),
    };
    match request {
        Request::Rpc { command, body } => {
            if body.len() > MAX_BODY_BYTES {
                return err_status(StatusCode::PAYLOAD_TOO_LARGE, "remote/bad_payload");
            }
            // 直连没有可供手机访问的 HTTP 预览端口，也用不到 HTTP 文件凭据。
            if command == "preview_open" {
                return err_status(StatusCode::FORBIDDEN, "preview/direct");
            }
            if command == "file_access_token" {
                return err_status(StatusCode::NOT_FOUND, "remote/unknown_command");
            }
            let mut headers = HeaderMap::new();
            headers.insert(
                "x-meowo-token",
                HeaderValue::from_str(&key).expect("hex digest"),
            );
            rpc_handler(State(ctx), Path(command), headers, body.into()).await
        }
        Request::File { path } => {
            file_handler(State(ctx), Query(FileQuery { path, token: key })).await
        }
        Request::Download { path } => {
            download_handler(State(ctx), Query(FileQuery { path, token: key })).await
        }
        Request::View { path, theme } => {
            let Some(id) = crate::chat_views::id_from_path(&path) else {
                return err_status(StatusCode::NOT_FOUND, "view/missing");
            };
            let k = crate::chat_views::page_key(&key, id);
            let state = ViewState {
                token: ctx.token,
                file_token: ctx.file_token,
                root: crate::chat_views::views_root(),
            };
            view_handler(
                State(state),
                Path(path),
                Query(ViewQuery {
                    token: String::new(),
                    k,
                    theme,
                }),
            )
            .await
        }
    }
}

// 让 WebView2 直接接收二进制，避免附件被序列化成几百万个 JSON 数字。
// 首行保留下载文件名、视图卡沙箱和防嗅探等响应头。
#[tauri::command]
pub(crate) async fn direct_request(
    app: tauri::AppHandle,
    key: String,
    request: Request,
) -> Result<tauri::ipc::Response, String> {
    let (parts, body) = respond(app, key, request).await.into_parts();
    let headers: Vec<_> = parts
        .headers
        .iter()
        .filter_map(|(k, v)| Some((k.as_str(), v.to_str().ok()?)))
        .collect();
    let mut bytes =
        serde_json::to_vec(&serde_json::json!({"status":parts.status.as_u16(), "headers":headers}))
            .map_err(|_| "remote/bad_payload")?;
    bytes.push(b'\n');
    let data = axum::body::to_bytes(body, MAX_BODY_BYTES)
        .await
        .map_err(|_| "remote/too_large")?;
    bytes.extend_from_slice(&data);
    Ok(tauri::ipc::Response::new(bytes))
}

// 直连 v2 的二进制上传入口：避免图片在手机→桌面→Rust 链路上做 Base64 和双重 JSON 序列化。
#[tauri::command]
pub(crate) async fn direct_upload(
    app: tauri::AppHandle,
    request: tauri::ipc::Request<'_>,
) -> Result<tauri::ipc::Response, String> {
    let key = request
        .headers()
        .get("x-meowo-key")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let raw_name = request
        .headers()
        .get("x-meowo-filename")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("pasted.png");
    let file_name = percent_encoding::percent_decode_str(raw_name)
        .decode_utf8_lossy()
        .into_owned();
    let authorized = direct_config(app)
        .await
        .is_some_and(|c| token_matches(&c.key, &key));
    let (status, body) = if !authorized {
        (StatusCode::UNAUTHORIZED, serde_json::to_vec("remote/unauthorized").unwrap_or_default())
    } else {
        let data = match request.body() {
            tauri::ipc::InvokeBody::Raw(bytes) => Some(bytes.clone()),
            tauri::ipc::InvokeBody::Json(_) => None,
        };
        match data {
            Some(bytes) => match tauri::async_runtime::spawn_blocking(move || {
                crate::chat::save_pasted_bytes_blocking(file_name, bytes)
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r)
            {
                Ok(path) => (StatusCode::OK, serde_json::to_vec(&path).unwrap_or_default()),
                Err(err) => (
                    StatusCode::BAD_REQUEST,
                    serde_json::to_vec(&err).unwrap_or_default(),
                ),
            },
            None => (
                StatusCode::BAD_REQUEST,
                serde_json::to_vec("remote/bad_payload").unwrap_or_default(),
            ),
        }
    };
    let mut bytes = serde_json::to_vec(&serde_json::json!({
        "status": status.as_u16(),
        "headers": [["content-type", "application/json"]],
    }))
    .map_err(|_| "remote/bad_payload")?;
    bytes.push(b'\n');
    bytes.extend_from_slice(&body);
    Ok(tauri::ipc::Response::new(bytes))
}

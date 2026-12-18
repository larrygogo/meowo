//! KAP（Kimi Agent Protocol 1.0.0）纯协议客户端（HTTP REST + 文件上传）。
//!
//! 职责边界：只处理 KAP 本机环回 HTTP 通信、JSON 信封解包、错误码映射、工作区/会话请求体拼装
//! 与 multipart 文件上传；不碰 Tauri AppHandle、SQLite 或 PtyBroker，便于独立单测与复用。

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use serde_json::{json, Map, Value};

use crate::acp::failure::{self, Kind};
use crate::acp::runtime::norm_path;

/// 常规 REST 调用超时。
const HTTP_TIMEOUT: Duration = Duration::from_secs(60);
/// 优雅关停超时：超时直接走进程树清理，不拖慢退出。
const SHUTDOWN_TIMEOUT: Duration = Duration::from_millis(1500);

/// KAP 业务错误码。
pub(crate) const CODE_SESSION_NOT_FOUND: i64 = 40401;
pub(crate) const CODE_SESSION_OCCUPIED: i64 = 40931;
pub(crate) const CODE_TURN_NOT_CONTINUABLE: i64 = 40940;

/// KAP 本地服务连接信息（取自 `kimi web --port 0 --json` 首行 stdout）。
#[derive(Debug, Clone)]
pub(crate) struct KapEndpoint {
    pub(crate) origin: String,
    pub(crate) ws_url: String,
    pub(crate) token: String,
}

pub(crate) fn parse_ready_line(line: &str) -> Result<KapEndpoint, String> {
    let v: Value = serde_json::from_str(line.trim()).map_err(|e| format!("Kimi 服务就绪输出格式异常：{e}"))?;
    let origin = v["origin"].as_str().filter(|s| !s.is_empty()).ok_or("Kimi 服务缺少 origin")?;
    let ws_url = v["ws_url"].as_str().filter(|s| !s.is_empty()).ok_or("Kimi 服务缺少 ws_url")?;
    let token = v["token"].as_str().filter(|s| !s.is_empty()).ok_or("Kimi 服务缺少 token")?;
    Ok(KapEndpoint { origin: origin.into(), ws_url: ws_url.into(), token: token.into() })
}

#[derive(Debug)]
pub(crate) struct KapError {
    pub(crate) code: Option<i64>,
    pub(crate) http_status: Option<u16>,
    pub(crate) message: String,
}

impl KapError {
    pub(crate) fn plain(msg: impl Into<String>) -> Self {
        Self { code: None, http_status: None, message: msg.into() }
    }

    pub(crate) fn kind(&self) -> Kind {
        if matches!(self.http_status, Some(401 | 403)) {
            return Kind::Auth;
        }
        failure::classify(&self.message)
    }

    pub(crate) fn user_message(&self) -> String {
        if self.code == Some(CODE_SESSION_OCCUPIED) {
            return "这条 Kimi 会话正被另一个窗口（如 Kimi Desktop 或终端）占用，请先关闭那边再试".into();
        }
        if self.code == Some(CODE_TURN_NOT_CONTINUABLE) {
            return "当前回合无法继续执行".into();
        }
        self.message.clone()
    }
}

impl std::fmt::Display for KapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.user_message())
    }
}

/// 同步 HTTP 客户端：专连本机 `127.0.0.1`，不读系统代理。
#[derive(Clone)]
pub(crate) struct KapHttp {
    agent: ureq::Agent,
    origin: String,
    token: String,
    pub(super) env_model: Option<meowo_agent::RelayModel>,
}

impl KapHttp {
    pub(super) fn new(ep: &KapEndpoint, env: &[(String, String)]) -> Self {
        // 只连 127.0.0.1：显式不走代理，避免系统 HTTP(S)_PROXY 截走本机控制流量。
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(5))
            .timeout(HTTP_TIMEOUT)
            .try_proxy_from_env(false)
            .build();
        Self { agent, origin: ep.origin.clone(), token: ep.token.clone(), env_model: env_model(env) }
    }

    pub(crate) fn get(&self, path: &str) -> Result<Value, KapError> {
        let url = format!("{}{path}", self.origin);
        let req = self.agent.get(&url).set("Authorization", &format!("Bearer {}", self.token));
        self.finish(req.call())
    }

    pub(crate) fn post(&self, path: &str, body: &Value) -> Result<Value, KapError> {
        let url = format!("{}{path}", self.origin);
        let req = self
            .agent
            .post(&url)
            .set("Authorization", &format!("Bearer {}", self.token))
            .set("Content-Type", "application/json");
        self.finish(req.send_json(body.clone()))
    }

    pub(crate) fn patch(&self, path: &str, body: &Value) -> Result<Value, KapError> {
        let url = format!("{}{path}", self.origin);
        let req = self
            .agent
            .request("PATCH", &url)
            .set("Authorization", &format!("Bearer {}", self.token))
            .set("Content-Type", "application/json");
        self.finish(req.send_json(body.clone()))
    }

    /// `POST /api/v1/files`（`multipart/form-data`，字段名 `file`），返回上传后的 `file_id`。
    pub(crate) fn upload_file(&self, file_path: &Path, mime: &str) -> Result<String, KapError> {
        let bytes = std::fs::read(file_path).map_err(|e| KapError::plain(format!("读取附件失败：{e}")))?;
        let filename = file_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("attachment")
            .replace(['"', '\r', '\n'], "_");
        let boundary = format!("----meowo-kap-{}", crate::now_ms());
        let mut body = Vec::with_capacity(bytes.len() + 256);
        body.extend_from_slice(
            format!(
                "--{boundary}\r\n\
                 Content-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\n\
                 Content-Type: {mime}\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(&bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

        let url = format!("{}/api/v1/files", self.origin);
        let req = self
            .agent
            .post(&url)
            .set("Authorization", &format!("Bearer {}", self.token))
            .set("Content-Type", &format!("multipart/form-data; boundary={boundary}"));
        let data = self.finish(req.send_bytes(&body))?;
        data["id"]
            .as_str()
            .or_else(|| data["file_id"].as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .ok_or_else(|| KapError::plain("上传附件成功但未返回 file_id"))
    }

    pub(crate) fn shutdown_best_effort(&self) {
        let short = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_millis(500))
            .timeout(SHUTDOWN_TIMEOUT)
            .try_proxy_from_env(false)
            .build();
        let url = format!("{}/api/v1/shutdown", self.origin);
        let _ = short
            .post(&url)
            .set("Authorization", &format!("Bearer {}", self.token))
            .call();
    }

    fn finish(&self, res: Result<ureq::Response, ureq::Error>) -> Result<Value, KapError> {
        match res {
            Ok(resp) => {
                let status = resp.status();
                let body: Value = resp
                    .into_json()
                    .map_err(|e| KapError { code: None, http_status: Some(status), message: format!("解析 KAP 响应失败：{e}") })?;
                unwrap_envelope(body, status)
            }
            Err(ureq::Error::Status(status, resp)) => {
                if let Ok(body) = resp.into_json::<Value>() {
                    return unwrap_envelope(body, status);
                }
                Err(KapError { code: None, http_status: Some(status), message: format!("KAP 请求失败（HTTP {status}）") })
            }
            Err(ureq::Error::Transport(e)) => Err(KapError::plain(format!("无法连接 Kimi 本地服务：{e}"))),
        }
    }
}

pub(crate) fn unwrap_envelope(body: Value, status: u16) -> Result<Value, KapError> {
    let code = body["code"].as_i64();
    if code == Some(0) {
        return Ok(body["data"].clone());
    }
    let msg = body["msg"].as_str().unwrap_or("Kimi 请求失败").trim();
    let detail = body["details"]
        .as_array()
        .and_then(|arr| arr.first())
        .and_then(|d| d["message"].as_str())
        .filter(|m| !m.is_empty());
    let message = match detail {
        Some(d) if !msg.contains(d) => format!("{msg}（{d}）"),
        _ => msg.to_string(),
    };
    Err(KapError { code, http_status: Some(status), message })
}

// Kimi 2.10.1 的环境变量模型在 /models 里只有内部别名。映射跟着进程走，避免切账号影响原会话。
pub(super) const ENV_ALIAS: &str = "__kimi_env_model__";

fn env_model(env: &[(String, String)]) -> Option<meowo_agent::RelayModel> {
    let get = |key: &str| env.iter().rev().find(|(k, _)| k == key).map(|(_, value)| value.trim());
    let name = get("KIMI_MODEL_NAME").filter(|name| !name.is_empty())?;
    let cached = get(crate::profile::PROFILE_ENV)
        .and_then(|id| crate::profile::api_of(meowo_agent::id::KIMI.as_str(), id))
        .filter(|api| api.model == name)
        .and_then(|api| api.models.into_iter().find(|m| m.id == name));
    Some(cached.unwrap_or_else(|| meowo_agent::RelayModel::new(name, name)))
}

pub(super) fn kap_model_id<'a>(model: &'a str, env_model: Option<&meowo_agent::RelayModel>) -> &'a str {
    if env_model.is_some_and(|m| m.id == model) { ENV_ALIAS } else { model }
}

pub(super) fn restore_env_model(response: &mut Value, model: &meowo_agent::RelayModel) {
    let Some(items) = response.get_mut("items").and_then(Value::as_array_mut) else { return };
    let Some(row) = items.iter_mut().find(|row| row["model"] == ENV_ALIAS) else { return };
    row["model"] = json!(model.id);
    row["display_name"] = json!(model.label);
    if model.efforts_disabled {
        row["support_efforts"] = json!([]);
        row["default_effort"] = Value::Null;
    } else if !model.efforts.is_empty() {
        row["support_efforts"] = json!(model.efforts);
        row["default_effort"] = json!(model.default_effort);
        if model.always_thinking {
            row["capabilities"] = json!(["always_thinking"]);
        }
    }
}

/// 启动选择 → KAP `agent_config` 对象。空时返回 None。
pub(super) fn selections_to_agent_config(
    selections: &HashMap<String, String>,
    env_model: Option<&meowo_agent::RelayModel>,
) -> Option<Value> {
    let mut cfg = Map::new();
    if let Some(perm) = selections.get("permission").filter(|p| matches!(p.as_str(), "manual" | "yolo" | "auto")) {
        cfg.insert("permission_mode".into(), json!(perm));
    }
    if let Some(work) = selections.get("work") {
        if work == "plan" {
            cfg.insert("plan_mode".into(), json!(true));
        } else if work == "default" {
            cfg.insert("plan_mode".into(), json!(false));
        }
    }
    if let Some(model) = selections.get("model").filter(|m| !m.trim().is_empty()) {
        cfg.insert("model".into(), json!(kap_model_id(model, env_model)));
    }
    if let Some(effort) = selections.get("effort").filter(|e| !e.trim().is_empty()) {
        cfg.insert("thinking".into(), json!(effort));
    }
    (!cfg.is_empty()).then_some(Value::Object(cfg))
}

/// 创建会话请求体。若为虚拟工作区（存在附加目录），先在 KAP 上创建/补齐对应 workspace 的 `additional_dirs`。
pub(crate) fn build_create_session_body(http: &KapHttp, cwd: &str, selections: &HashMap<String, String>) -> Value {
    let mut body = Map::new();
    let extra_dirs: Vec<String> = crate::workspace::grant_dirs(Some(cwd))
        .into_iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    if !extra_dirs.is_empty() {
        if let Some(wid) = ensure_workspace_with_dirs(http, cwd, &extra_dirs) {
            body.insert("workspace_id".into(), json!(wid));
        } else {
            body.insert("workspace_root".into(), json!(cwd));
        }
    } else {
        body.insert("workspace_root".into(), json!(cwd));
    }
    if let Some(cfg) = selections_to_agent_config(selections, http.env_model.as_ref()) {
        body.insert("agent_config".into(), cfg);
    }
    Value::Object(body)
}

fn ensure_workspace_with_dirs(http: &KapHttp, cwd: &str, extra_dirs: &[String]) -> Option<String> {
    let want = norm_path(cwd);
    if let Ok(list) = http.get("/api/v1/workspaces") {
        if let Some(items) = list["items"].as_array() {
            if let Some(found) = items.iter().find(|w| w["root"].as_str().is_some_and(|r| norm_path(r) == want)) {
                if let Some(id) = found["id"].as_str() {
                    let _ = http.patch(&format!("/api/v1/workspaces/{id}"), &json!({"additional_dirs": extra_dirs}));
                    return Some(id.to_string());
                }
            }
        }
    }
    let created = http
        .post("/api/v1/workspaces", &json!({"root": cwd, "additional_dirs": extra_dirs}))
        .ok()?;
    created["id"].as_str().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relay_review_kimi_maps_only_the_env_default() {
        let mut picks = HashMap::from([("model".into(), "my-test".into()), ("effort".into(), "low".into())]);
        let mut model = env_model(&[("KIMI_MODEL_NAME".into(), "my-test".into())]).unwrap();
        model.efforts = vec!["low".into(), "high".into()];
        let mut response = json!({"items":[{"model":ENV_ALIAS},{"model":"other"}]});
        restore_env_model(&mut response, &model);
        let opts = crate::acp::options::kap_models(&response, None, None).unwrap();
        assert_eq!(opts.models[0].id, "my-test");
        assert_eq!(opts.models[0].efforts, ["off", "low", "high"]);
        assert_eq!(selections_to_agent_config(&picks, None).unwrap()["model"], "my-test");
        let config = selections_to_agent_config(&picks, Some(&model)).unwrap();
        assert_eq!(config["model"], "__kimi_env_model__");
        assert_eq!(config["thinking"], "low");
        picks.insert("model".into(), "other".into());
        assert_eq!(selections_to_agent_config(&picks, Some(&model)).unwrap()["model"], "other");
    }

    #[test]
    fn envelope_maps_occupied_and_not_continuable_errors() {
        let err = unwrap_envelope(json!({"code": CODE_SESSION_OCCUPIED, "msg": "session locked"}), 409).unwrap_err();
        assert_eq!(err.code, Some(CODE_SESSION_OCCUPIED));
        assert!(err.user_message().contains("另一个窗口"));

        let err2 = unwrap_envelope(json!({"code": CODE_TURN_NOT_CONTINUABLE, "msg": "cannot continue"}), 409).unwrap_err();
        assert_eq!(err2.code, Some(CODE_TURN_NOT_CONTINUABLE));
        assert!(err2.user_message().contains("无法继续"));
    }

    #[test]
    fn selections_map_to_kap_agent_config() {
        let map = HashMap::from([
            ("permission".into(), "yolo".into()),
            ("work".into(), "plan".into()),
            ("model".into(), "kimi-code/k3".into()),
            ("effort".into(), "high".into()),
        ]);
        let cfg = selections_to_agent_config(&map, None).unwrap();
        assert_eq!(cfg["permission_mode"], "yolo");
        assert_eq!(cfg["plan_mode"], true);
        assert_eq!(cfg["model"], "kimi-code/k3");
        assert_eq!(cfg["thinking"], "high");
    }
}

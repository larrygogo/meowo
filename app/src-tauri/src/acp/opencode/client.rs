//! OpenCode 原生 HTTP Server（`opencode serve`）纯协议客户端。
//!
//! 只负责本机环回 Basic Auth REST 调用、模型/命令目录解析、多模态 `parts` 拼装（含图片 base64
//! `file` part），不碰 Tauri / SQLite / PtyBroker。

use std::path::Path;
use std::time::Duration;

use base64::Engine;
use meowo_protocol::ipc::{ChatCommandDto, ChatModelDto, ChatOptionsDto};
use serde_json::{json, Value};

use crate::acp::adapter::{image_mime, PromptInput};

const HTTP_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub(crate) struct OpencodeHttp {
    agent: ureq::Agent,
    pub(crate) origin: String,
    pub(crate) auth_header: String,
}

impl OpencodeHttp {
    pub(crate) fn new(origin: String, password: &str) -> Self {
        let creds = base64::engine::general_purpose::STANDARD.encode(format!("opencode:{password}"));
        // 只连 127.0.0.1：显式不走代理，避免系统 HTTP(S)_PROXY 截走本机控制流量。
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(5))
            .timeout(HTTP_TIMEOUT)
            .try_proxy_from_env(false)
            .build();
        Self { agent, origin, auth_header: format!("Basic {creds}") }
    }

    pub(crate) fn get(&self, path: &str) -> Result<Value, String> {
        let url = format!("{}{path}", self.origin);
        let resp = self
            .agent
            .get(&url)
            .set("Authorization", &self.auth_header)
            .call()
            .map_err(|e| format_ureq_err("GET", path, e))?;
        parse_optional_json(resp)
    }

    pub(crate) fn post(&self, path: &str, body: Option<&Value>) -> Result<Value, String> {
        let url = format!("{}{path}", self.origin);
        let req = self.agent.post(&url).set("Authorization", &self.auth_header);
        let res = match body {
            Some(v) => req.set("Content-Type", "application/json").send_json(v.clone()),
            None => req.call(),
        };
        let resp = res.map_err(|e| format_ureq_err("POST", path, e))?;
        parse_optional_json(resp)
    }

    pub(crate) fn dispose_best_effort(&self) {
        let short = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_millis(400))
            .timeout(Duration::from_millis(1200))
            .try_proxy_from_env(false)
            .build();
        let url = format!("{}/instance/dispose", self.origin);
        let _ = short.post(&url).set("Authorization", &self.auth_header).call();
    }
}

fn parse_optional_json(resp: ureq::Response) -> Result<Value, String> {
    if resp.status() == 204 {
        return Ok(Value::Null);
    }
    let text = resp.into_string().unwrap_or_default();
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&text).map_err(|e| format!("解析 OpenCode 响应失败：{e}"))
}

fn format_ureq_err(method: &str, path: &str, err: ureq::Error) -> String {
    match err {
        ureq::Error::Status(code, resp) => {
            let body = resp.into_string().unwrap_or_default();
            let msg = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| {
                    v["data"]["message"]
                        .as_str()
                        .or_else(|| v["error"].as_str())
                        .or_else(|| v["message"].as_str())
                        .map(str::to_string)
                })
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| format!("HTTP {code}"));
            format!("{method} {path} 失败：{msg}")
        }
        ureq::Error::Transport(e) => format!("连接 OpenCode 本地服务失败：{e}"),
    }
}

/// 将 `"provider/model"` 拆成 OpenCode `prompt_async` 需要的 `{providerID, modelID}`。
pub(crate) fn split_model_id(raw: &str) -> Option<Value> {
    let (provider, model) = raw.trim().split_once('/')?;
    if provider.is_empty() || model.is_empty() {
        return None;
    }
    Some(json!({"providerID": provider, "modelID": model}))
}

/// 从 `GET /config/providers` 的 `default` 映射（`{providerID: modelID}`）里解析默认模型 `"provider/model"`。
pub(crate) fn default_model_from_providers(resp: &Value) -> Option<String> {
    let defaults = resp["default"].as_object()?;
    if let Some(providers) = resp["providers"].as_array() {
        for prov in providers {
            let Some(pid) = prov["id"].as_str().filter(|s| !s.is_empty()) else { continue };
            if let Some(mid) = defaults.get(pid).and_then(Value::as_str).filter(|s| !s.is_empty()) {
                return Some(format!("{pid}/{mid}"));
            }
        }
    }
    defaults.iter().find_map(|(pid, mid)| {
        let mid = mid.as_str().filter(|s| !s.is_empty())?;
        (!pid.is_empty()).then(|| format!("{pid}/{mid}"))
    })
}

/// 解析 `GET /config/providers` → Meowo 模型与思考档目录。
pub(crate) fn parse_models(resp: &Value, current_model: Option<&str>, current_effort: Option<&str>) -> Option<ChatOptionsDto> {
    let providers = resp["providers"].as_array()?;
    let mut models = Vec::new();
    for prov in providers {
        let Some(pid) = prov["id"].as_str().filter(|s| !s.is_empty()) else { continue };
        let Some(map) = prov["models"].as_object() else { continue };
        for (mid, info) in map {
            let id = format!("{pid}/{mid}");
            let label = info["name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|n| format!("{n} ({pid})"))
                .unwrap_or_else(|| id.clone());
            let efforts: Vec<String> = info["variants"]
                .as_object()
                .map(|v| v.keys().take(16).cloned().collect())
                .unwrap_or_default();
            models.push(ChatModelDto { id, label, efforts, default_effort: None });
            if models.len() >= 200 {
                break;
            }
        }
        if models.len() >= 200 {
            break;
        }
    }
    models.sort_by(|a, b| a.id.cmp(&b.id));
    (!models.is_empty()).then(|| ChatOptionsDto {
        models,
        model: current_model.map(str::to_string),
        effort: current_effort.map(str::to_string),
        ..Default::default()
    })
}

/// 解析 `GET /command` + `GET /skill` → 对话页命令目录。
pub(crate) fn parse_commands(commands_resp: &Value, skills_resp: &Value) -> Vec<ChatCommandDto> {
    let mut out = vec![
        ChatCommandDto { name: "clear".into(), kind: "command".into(), token: "/".into(), description: None, argument_hint: None },
        ChatCommandDto { name: "compact".into(), kind: "command".into(), token: "/".into(), description: None, argument_hint: None },
        ChatCommandDto { name: "undo".into(), kind: "command".into(), token: "/".into(), description: None, argument_hint: None },
    ];
    let mut push = |name: &str, kind: &str, desc: Option<&str>| {
        let name = name.trim().trim_start_matches('/');
        if name.is_empty() || out.iter().any(|c| c.name == name) || out.len() >= 512 {
            return;
        }
        out.push(ChatCommandDto {
            name: name.to_string(),
            kind: kind.to_string(),
            token: "/".into(),
            description: desc.map(|d| d.chars().take(200).collect()),
            argument_hint: None,
        });
    };
    for c in commands_resp.as_array().into_iter().flatten() {
        if let Some(name) = c["name"].as_str() {
            push(name, "command", c["description"].as_str());
        }
    }
    for s in skills_resp.as_array().into_iter().flatten() {
        if let Some(name) = s["name"].as_str() {
            push(name, "skill", s["description"].as_str());
        }
    }
    out
}

/// 将 `PromptInput` 组装成 OpenCode `prompt_async` 的 `parts[]`：
/// 图片附件按 `data:<mime>;base64,...` 构造原生 `file` part，其余文件拼进文本。
pub(crate) fn build_parts(input: &PromptInput) -> Vec<Value> {
    let mut parts = Vec::new();
    let mut extra_paths = Vec::new();
    for path_str in &input.attachments {
        let path = Path::new(path_str);
        if let Some(mime) = image_mime(path) {
            if let Ok(bytes) = std::fs::read(path) {
                let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
                let filename = path.file_name().and_then(|n| n.to_str()).unwrap_or("image");
                parts.push(json!({
                    "type": "file",
                    "mime": mime,
                    "filename": filename,
                    "url": format!("data:{mime};base64,{encoded}"),
                }));
                continue;
            }
        }
        extra_paths.push(path_str.as_str());
    }
    let mut text = input.text.trim().to_string();
    if !extra_paths.is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&extra_paths.join("\n"));
    }
    if !text.is_empty() {
        parts.insert(0, json!({"type": "text", "text": text}));
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_provider_and_model() {
        assert_eq!(split_model_id("anthropic/claude-sonnet-4"), Some(json!({"providerID": "anthropic", "modelID": "claude-sonnet-4"})));
        assert_eq!(split_model_id("bare"), None);
    }

    #[test]
    fn parses_providers_into_chat_options() {
        let raw = json!({
            "providers": [{
                "id": "anthropic",
                "models": {
                    "claude-sonnet-4": {"name": "Claude Sonnet 4", "variants": {"high": {}, "low": {}}}
                }
            }]
        });
        let opts = parse_models(&raw, Some("anthropic/claude-sonnet-4"), None).unwrap();
        assert_eq!(opts.models.len(), 1);
        assert_eq!(opts.models[0].id, "anthropic/claude-sonnet-4");
        assert!(opts.models[0].efforts.contains(&"high".to_string()));
    }

    #[test]
    fn extracts_default_model_from_providers_response() {
        let raw = json!({
            "providers": [
                {"id": "openai", "models": {"gpt-5": {}}},
                {"id": "anthropic", "models": {"claude-sonnet-4": {}}}
            ],
            "default": {
                "anthropic": "claude-sonnet-4",
                "openai": "gpt-5"
            }
        });
        assert_eq!(default_model_from_providers(&raw).as_deref(), Some("openai/gpt-5"));
        assert_eq!(default_model_from_providers(&json!({"default": {"anthropic": "claude-sonnet-4"}})).as_deref(), Some("anthropic/claude-sonnet-4"));
        assert_eq!(default_model_from_providers(&json!({})), None);
    }
}

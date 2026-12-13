//! 对话界面会话里 Agent 报的可选项（模型、思考档）与「下一条消息前写给 Agent」的对账。
//!
//! 用户在对话里选模型、思考档、计划时只存进会话的启动选择（存档）；每条新消息发出前，宿主把存档里
//! 与 Agent 当前值不同的项按各自协议写过去：
//! - Claude：control `set_model`、`apply_flag_settings{effortLevel}`（选项清单来自握手回复的 `models`）；
//! - Codex：`turn/start` 每回合带 `model`、`effort`（见 codex.rs）；
//! - ACP：`session/set_config_option`，按配置项的 category 找：`model`、`thought_level`、`mode`。
//!
//! 清单按会话存一份，进程结束时清掉。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use meowo_protocol::ipc::{ChatModelDto, ChatOptionsDto};
use serde_json::Value;

const MAX_MODELS: usize = 200;
const MAX_LEVELS: usize = 16;
const MAX_TEXT: usize = 120;

fn table() -> &'static Mutex<HashMap<i64, ChatOptionsDto>> {
    static T: OnceLock<Mutex<HashMap<i64, ChatOptionsDto>>> = OnceLock::new();
    T.get_or_init(Default::default)
}

pub(crate) fn get(sid: i64) -> Option<ChatOptionsDto> {
    table().lock().ok()?.get(&sid).cloned()
}

pub(crate) fn set(sid: i64, options: ChatOptionsDto) {
    if let Ok(mut t) = table().lock() {
        t.insert(sid, options);
    }
}

pub(crate) fn forget(sid: i64) {
    if let Ok(mut t) = table().lock() {
        t.remove(&sid);
    }
}

fn clip(text: &str) -> String {
    text.chars().take(MAX_TEXT).collect()
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|list| list.iter().filter_map(Value::as_str).take(MAX_LEVELS).map(clip).collect())
        .unwrap_or_default()
}

/// Claude 握手回复里的 `models`：`value` 是 `--model`/`set_model` 认的值，`displayName` 展示，
/// `supportedEffortLevels` 是这个模型的思考档（`supportsEffort` 为假时没有）。
pub(crate) fn claude_models(initialize: &Value) -> Option<ChatOptionsDto> {
    let list = initialize["models"].as_array()?;
    let models: Vec<ChatModelDto> = list
        .iter()
        .filter_map(|m| {
            let id = m["value"].as_str()?;
            let label = m["displayName"].as_str().unwrap_or(id);
            let efforts = if m["supportsEffort"].as_bool() == Some(false) {
                Vec::new()
            } else {
                strings(&m["supportedEffortLevels"])
            };
            Some(ChatModelDto { id: clip(id), label: clip(label), efforts })
        })
        .take(MAX_MODELS)
        .collect();
    (!models.is_empty()).then(|| ChatOptionsDto { models, ..Default::default() })
}

/// API 账号的会话：模型清单换成中转站列的（见 `session_settings::relay_catalog`）。中转站不报
/// 思考档，沿用 Claude 默认模型（清单第一项）报的那份——档位是 Claude Code 自己的设置，跟着请求走。
pub(crate) fn relay_models(claude: &[ChatModelDto], relay: &[meowo_agent::ModelCatalogEntry]) -> Vec<ChatModelDto> {
    let efforts = claude.first().map(|m| m.efforts.clone()).unwrap_or_default();
    relay
        .iter()
        .take(MAX_MODELS)
        .map(|entry| ChatModelDto { id: clip(&entry.id), label: clip(&entry.label), efforts: efforts.clone() })
        .collect()
}

/// Codex app-server 的 `model/list`（可能分几页）：不列 hidden 的，每个模型带自己支持的思考档。
/// 当前值取 thread 打开时报的模型和思考档。
pub(crate) fn codex_models(pages: &[Value], model: Option<&str>, effort: Option<&str>, relay: Option<Vec<String>>) -> Option<ChatOptionsDto> {
    let models: Vec<ChatModelDto> = pages
        .iter()
        .filter_map(|page| page["data"].as_array())
        .flatten()
        .filter(|m| m["hidden"].as_bool() != Some(true))
        .filter_map(|m| {
            let id = m["model"].as_str().or_else(|| m["id"].as_str())?;
            let label = m["displayName"].as_str().unwrap_or(id);
            let efforts = m["supportedReasoningEfforts"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(|e| e["reasoningEffort"].as_str().map(clip))
                        .take(MAX_LEVELS)
                        .collect()
                })
                .unwrap_or_default();
            Some(ChatModelDto { id: clip(id), label: clip(label), efforts })
        })
        .take(MAX_MODELS)
        .collect();
    let models = merge_relay(models, relay);
    (!models.is_empty()).then(|| ChatOptionsDto {
        models,
        model: model.map(clip),
        effort: effort.map(clip),
        ..Default::default()
    })
}

pub(crate) fn merge_relay(models: Vec<ChatModelDto>, relay: Option<Vec<String>>) -> Vec<ChatModelDto> {
    if let Some(ids) = relay {
        let mut levels: HashMap<_, _> = models.into_iter().map(|entry| (entry.id, entry.efforts)).collect();
        ids.into_iter().take(MAX_MODELS).map(|id| ChatModelDto {
            efforts: levels.remove(&id).unwrap_or_default(),
            label: clip(&id),
            id: clip(&id),
        }).collect()
    } else {
        models
    }
}

/// ACP 配置项里 category 为 `category` 的 select。思考档有多个时取选项最多的那个。
pub(crate) fn config_option<'a>(config: &'a [Value], category: &str) -> Option<&'a Value> {
    let mut found = config.iter().filter(|o| o["category"] == category || (category == "model" && o["id"] == "model"));
    if category == "thought_level" {
        return found.max_by_key(|o| select_choices(o).len());
    }
    found.next()
}

/// select 型配置项的取值与展示名（选项可以分组：`{group, options:[…]}`）。
pub(crate) fn select_choices(option: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut push = |o: &Value| {
        if let Some(value) = o["value"].as_str() {
            let name = o["name"].as_str().unwrap_or(value);
            out.push((clip(value), clip(name)));
        }
    };
    for item in option["options"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
        match item["options"].as_array() {
            Some(group) => group.iter().for_each(&mut push),
            None => push(item),
        }
    }
    out
}

/// ACP 的模型与思考档：模型取 category 为 model 的配置项，没有就取 `models.availableModels`；
/// 思考档取 category 为 thought_level 的配置项。都没报时返回 None。
pub(crate) fn acp_options(config: &[Value], models_state: &Value) -> Option<ChatOptionsDto> {
    let mut out = ChatOptionsDto::default();
    if let Some(option) = config_option(config, "model") {
        out.models = select_choices(option)
            .into_iter()
            .take(MAX_MODELS)
            .map(|(id, label)| ChatModelDto { id, label, efforts: Vec::new() })
            .collect();
        out.model = option["currentValue"].as_str().map(clip);
    } else if let Some(list) = models_state["availableModels"].as_array() {
        out.models = list
            .iter()
            .filter_map(|m| {
                let id = m["modelId"].as_str()?;
                Some(ChatModelDto { id: clip(id), label: clip(m["name"].as_str().unwrap_or(id)), efforts: Vec::new() })
            })
            .take(MAX_MODELS)
            .collect();
        out.model = models_state["currentModelId"].as_str().map(clip);
    }
    if let Some(option) = config_option(config, "thought_level") {
        out.efforts = select_choices(option).into_iter().take(MAX_LEVELS).map(|(id, _)| id).collect();
        out.effort = option["currentValue"].as_str().map(clip);
    }
    (!out.models.is_empty() || !out.efforts.is_empty()).then_some(out)
}

/// 配置项清单里换掉一项（`config_option_update` 或 `set_config_option` 回包带回的新值）。
/// 回包带的是完整清单时整份替换。
pub(crate) fn merge_config(config: &mut Vec<Value>, incoming: &[Value]) {
    for option in incoming {
        match config.iter_mut().find(|o| o["id"] == option["id"]) {
            Some(slot) => *slot = option.clone(),
            None => config.push(option.clone()),
        }
    }
}

/// KAP `GET /api/v1/models` 的回复：`{items: [{model, display_name?, capabilities?, support_efforts?}]}`。
/// 非 `always_thinking` 且带 `support_efforts` 的模型在前面补 `"off"` 档，与 Kimi TUI / 模型目录一致。
pub(crate) fn kap_models(response: &Value, model: Option<&str>, effort: Option<&str>) -> Option<ChatOptionsDto> {
    let list = response["items"].as_array()?;
    let models: Vec<ChatModelDto> = list
        .iter()
        .filter_map(|m| {
            let id = m["model"].as_str().filter(|s| !s.is_empty())?;
            let label = m["display_name"].as_str().filter(|s| !s.is_empty()).unwrap_or(id);
            let mut efforts = strings(&m["support_efforts"]);
            let always_thinking = m["capabilities"]
                .as_array()
                .is_some_and(|caps| caps.iter().any(|c| c.as_str() == Some("always_thinking")));
            if !efforts.is_empty() && !always_thinking && !efforts.iter().any(|e| e == "off") {
                efforts.insert(0, "off".into());
            }
            Some(ChatModelDto { id: clip(id), label: clip(label), efforts })
        })
        .take(MAX_MODELS)
        .collect();
    (!models.is_empty()).then(|| ChatOptionsDto {
        models,
        model: model.map(clip),
        effort: effort.map(clip),
        ..Default::default()
    })
}

/// 对话会话推给前端的可选项：Agent 报的清单，当前值以存档里用户选的为准（还没写过去也照选的显示）。
pub(crate) fn with_selections(mut options: ChatOptionsDto, selections: &HashMap<String, String>) -> ChatOptionsDto {
    if let Some(model) = selections.get("model") {
        options.model = Some(model.clone());
    }
    if let Some(effort) = selections.get("effort") {
        options.effort = Some(effort.clone());
    }
    options
}

#[cfg(test)]
mod tests {
    use super::*;

    /// API 账号：模型换成中转站列的，思考档沿用 Claude 默认模型那份。
    #[test]
    fn relay_models_replace_claude_list_and_keep_default_efforts() {
        let claude = vec![
            ChatModelDto { id: "default".into(), label: "Default".into(), efforts: vec!["low".into(), "high".into()] },
            ChatModelDto { id: "haiku".into(), label: "Haiku".into(), efforts: vec![] },
        ];
        let mut entry = meowo_agent::ModelCatalogEntry::new("glm-5", "glm-5");
        entry.relay = true;
        let out = relay_models(&claude, &[entry]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].id, "glm-5");
        assert_eq!(out[0].efforts, vec!["low".to_string(), "high".to_string()]);
    }
    use serde_json::json;

    #[test]
    fn relay_ids_replace_codex_catalog() {
        let pages = [json!({"data":[{"model":"native"},{"model":"shared","displayName":"Shared","supportedReasoningEfforts":[{"reasoningEffort":"high"}]}]})];
        let options = codex_models(&pages, Some("shared"), None, Some(vec!["custom".into(), "shared".into()])).unwrap();
        assert_eq!(options.models.iter().map(|model| model.label.as_str()).collect::<Vec<_>>(), ["custom", "shared"]);
        assert_eq!(options.models[1].efforts, ["high"]);
    }

    #[test]
    fn codex_models_skip_hidden_and_keep_thread_values() {
        // 形状取自 codex 0.167.2 的 model/list（两页，第二页带一个 hidden 模型）。
        let pages = [
            json!({"data": [{"id": "gpt-6.1-sol", "model": "gpt-6.1-sol", "displayName": "GPT-6.1-Sol", "hidden": false,
                "supportedReasoningEfforts": [{"reasoningEffort": "low"}, {"reasoningEffort": "ultra"}]}], "nextCursor": "p2"}),
            json!({"data": [{"id": "gpt-reserve", "model": "gpt-reserve", "hidden": true}], "nextCursor": null}),
        ];
        let options = codex_models(&pages, Some("gpt-6.1-sol"), Some("low"), None).unwrap();
        assert_eq!(options.models.len(), 1);
        assert_eq!(options.models[0].label, "GPT-6.1-Sol");
        assert_eq!(options.models[0].efforts, ["low", "ultra"]);
        assert_eq!(options.model.as_deref(), Some("gpt-6.1-sol"));
        assert_eq!(options.effort.as_deref(), Some("low"));
    }

    #[test]
    fn claude_models_carry_their_effort_levels() {
        let init = json!({"models": [
            {"value": "default", "displayName": "Default (recommended)", "supportsEffort": true, "supportedEffortLevels": ["low", "high"]},
            {"value": "haiku", "displayName": "Haiku", "supportsEffort": false, "supportedEffortLevels": ["low"]},
        ]});
        let options = claude_models(&init).unwrap();
        assert_eq!(options.models[0].efforts, ["low", "high"]);
        assert!(options.models[1].efforts.is_empty());
        assert!(claude_models(&json!({})).is_none());
    }

    #[test]
    fn acp_options_read_config_categories() {
        // Kimi 2.8.1 session/new 实测（agents/probes/acp-kimi.txt）。
        let config = vec![
            json!({"id": "model", "category": "model", "type": "select", "currentValue": "kimi-code/k3",
                "options": [{"value": "kimi-code/k3", "name": "K3"}, {"value": "kimi-code/k3.1-pro"}]}),
            json!({"id": "thinking", "category": "thought_level", "type": "select", "currentValue": "high",
                "options": [{"value": "off"}, {"value": "on"}, {"value": "high"}]}),
            json!({"id": "mode", "category": "mode", "type": "select", "currentValue": "default", "options": [{"value": "default"}]}),
        ];
        let options = acp_options(&config, &Value::Null).unwrap();
        assert_eq!(options.models.iter().map(|m| m.label.as_str()).collect::<Vec<_>>(), ["K3", "kimi-code/k3.1-pro"]);
        assert_eq!(options.model.as_deref(), Some("kimi-code/k3"));
        assert_eq!(options.efforts, ["off", "on", "high"]);
        assert_eq!(options.effort.as_deref(), Some("high"));
    }

    #[test]
    fn acp_options_fall_back_to_models_state() {
        let state = json!({"availableModels": [{"modelId": "g", "name": "Gemini"}], "currentModelId": "g"});
        let options = acp_options(&[], &state).unwrap();
        assert_eq!(options.models[0].label, "Gemini");
        assert!(acp_options(&[], &Value::Null).is_none());
    }

    #[test]
    fn merged_config_replaces_by_id() {
        let mut config = vec![json!({"id": "mode", "currentValue": "default"})];
        merge_config(&mut config, &[json!({"id": "mode", "currentValue": "plan"}), json!({"id": "model"})]);
        assert_eq!(config.len(), 2);
        assert_eq!(config[0]["currentValue"], "plan");
    }
}

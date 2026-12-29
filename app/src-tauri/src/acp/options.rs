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

fn chat_models(entries: Vec<meowo_agent::ModelCatalogEntry>) -> Vec<ChatModelDto> {
    entries.into_iter().take(MAX_MODELS).map(|entry| ChatModelDto {
        // id 会原样写回协议，截断可能让两个不同模型变成同一个。
        id: entry.id,
        label: clip(&entry.label),
        efforts: entry.efforts,
        default_effort: entry.default_effort,
    }).collect()
}

/// Claude 的 value 是可选别名，resolvedModel 是同一条目在中转常见的完整版本号。
pub(crate) fn claude_models(
    initialize: &Value,
    relay: Option<Vec<meowo_agent::RelayModel>>,
    current: Option<String>,
) -> Option<ChatOptionsDto> {
    let mut native = Vec::new();
    let mut resolved = Vec::new();
    let mut default_version = None;
    for row in initialize["models"].as_array().into_iter().flatten() {
        let Some(id) = row["value"].as_str().filter(|s| !s.is_empty()) else { continue };
        if row["disabled"] == true {
            continue;
        }
        let mut entry = meowo_agent::ModelCatalogEntry::new(id, row["displayName"].as_str().unwrap_or(id));
        if row["supportsEffort"] != false {
            entry.efforts = strings(&row["supportedEffortLevels"]);
        }
        if let Some(version) = row["resolvedModel"].as_str().filter(|s| !s.is_empty() && *s != id) {
            let mut alias = entry.clone();
            alias.id = version.to_owned();
            if id == "default" {
                alias.label = version.to_owned();
                default_version = Some(alias);
            } else {
                resolved.push(alias);
            }
        }
        native.push(entry);
    }
    let (entries, model) = if let Some(mut models) = relay {
        // Claude Code 2.1.352 的 default 和 opus 可能指向同一个版本。优先采用具体型号的名称和档位。
        let model = current.or_else(|| default_version.as_ref().map(|m| m.id.clone()));
        if let Some(id) = model.as_deref().filter(|id| models.iter().any(|m| m.id == *id)) {
            crate::relay::catalog::prefer(&mut models, id);
        }
        native.extend(resolved);
        native.extend(default_version);
        (crate::relay::catalog::entries(meowo_agent::id::CLAUDE.as_str(), models, &native), model)
    } else {
        let model = current.or_else(|| native.first().map(|m| m.id.clone()));
        (native, model)
    };
    let models = chat_models(entries);
    (!models.is_empty()).then_some(ChatOptionsDto { models, model, ..Default::default() })
}

/// Codex app-server 的 model/list 按页返回。中转对同一型号没有补充说明时沿用 CLI 的档位。
pub(crate) fn codex_models(
    pages: &[Value],
    model: Option<&str>,
    effort: Option<&str>,
    relay: Option<Vec<meowo_agent::RelayModel>>,
) -> Option<ChatOptionsDto> {
    let native: Vec<_> = pages.iter()
        .filter_map(|page| page["data"].as_array()).flatten()
        .filter(|m| m["hidden"] != true)
        .filter_map(|m| {
            let id = m["model"].as_str().or_else(|| m["id"].as_str())?;
            let mut entry = meowo_agent::ModelCatalogEntry::new(id, m["displayName"].as_str().unwrap_or(id));
            entry.efforts = m["supportedReasoningEfforts"].as_array().into_iter().flatten()
                .filter_map(|e| e["reasoningEffort"].as_str().map(clip)).take(MAX_LEVELS).collect();
            entry.default_effort = m["defaultReasoningEffort"].as_str().map(clip);
            Some(entry)
        }).collect();
    let entries = if let Some(mut relay) = relay {
        if let Some(current) = model.filter(|id| relay.iter().any(|item| item.id == *id)) {
            crate::relay::catalog::prefer(&mut relay, current);
        }
        crate::relay::catalog::entries(meowo_agent::id::CODEX.as_str(), relay, &native)
    } else {
        native
    };
    let models = chat_models(entries);
    // 缓存只记 thread 的原始档位。若提前补上旧模型的默认值，切模型后菜单会把它当成用户选择。
    let options = ChatOptionsDto {
        models,
        model: model.map(str::to_owned),
        effort: effort.map(clip),
        ..Default::default()
    };
    (!options.models.is_empty()).then_some(options)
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
pub(crate) fn acp_options(config: &[Value], models_state: &Value, gateway: bool) -> Option<ChatOptionsDto> {
    let mut out = ChatOptionsDto::default();
    if let Some(option) = config_option(config, "model") {
        out.models = select_choices(option)
            .into_iter()
            .take(MAX_MODELS)
            .map(|(id, label)| ChatModelDto { id, label, efforts: Vec::new(), default_effort: None })
            .collect();
        out.model = option["currentValue"].as_str().map(clip);
    } else if let Some(list) = models_state["availableModels"].as_array() {
        out.models = list
            .iter()
            .filter_map(|m| {
                let id = m["modelId"].as_str()?;
                Some(ChatModelDto { id: clip(id), label: clip(m["name"].as_str().unwrap_or(id)), efforts: Vec::new(), default_effort: None })
            })
            .take(MAX_MODELS)
            .collect();
        out.model = models_state["currentModelId"].as_str().map(clip);
        if gateway {
            super::agy_gateway::group_variants(&mut out);
        }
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
            Some(ChatModelDto { id: clip(id), label: clip(label), efforts, default_effort: m["default_effort"].as_str().map(clip) })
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

/// 展示与发请求共用同一套校验。切换后旧档位不再可用时，回到新模型声明的默认档。
fn supported_effort<'a>(options: &'a ChatOptionsDto, model: Option<&str>, effort: Option<&'a str>) -> Option<&'a str> {
    let Some(entry) = options.models.iter().find(|entry| Some(entry.id.as_str()) == model) else {
        return effort;
    };
    let levels = if entry.efforts.is_empty() { &options.efforts } else { &entry.efforts };
    [effort, entry.default_effort.as_deref()].into_iter().flatten()
        .find(|value| levels.iter().any(|s| s == value))
}

pub(super) fn turn_effort(sid: i64, model: Option<&str>, effort: Option<&str>) -> Option<String> {
    let Some(options) = get(sid) else { return effort.map(str::to_owned) };
    supported_effort(&options, model.or(options.model.as_deref()), effort).map(str::to_owned)
}

/// 对话会话推给前端的可选项：Agent 报的清单，当前值以存档里用户选的为准（还没写过去也照选的显示）。
pub(crate) fn with_selections(mut options: ChatOptionsDto, selections: &HashMap<String, String>) -> ChatOptionsDto {
    let mut fallback_effort = None;
    if let Some(model) = selections.get("model") {
        if let Some((base, level)) = super::agy_gateway::legacy_variant(&options, model) {
            options.model = Some(base.to_owned());
            fallback_effort = Some(level.to_owned());
        } else {
            options.model = Some(model.clone());
        }
    }
    let effort = selections
        .get("effort")
        .or(fallback_effort.as_ref())
        .or(options.effort.as_ref())
        .map(String::as_str);
    options.effort = supported_effort(&options, options.model.as_deref(), effort).map(str::to_owned);
    options
}

#[cfg(test)]
mod tests {
    use super::*;

    use serde_json::json;

    #[test]
    fn relay_review_codex_switch_uses_same_default_for_menu_and_turn() {
        let mut a = meowo_agent::RelayModel::new("a", "A");
        a.efforts = vec!["medium".into(), "high".into()];
        a.default_effort = Some("medium".into());
        let mut b = meowo_agent::RelayModel::new("b", "B");
        b.efforts = a.efforts.clone();
        b.default_effort = Some("high".into());
        let options = codex_models(&[], Some("a"), None, Some(vec![a, b])).unwrap();
        let mut picks = HashMap::from([("model".into(), "b".into())]);
        let turn = supported_effort(&options, Some("b"), None);
        assert_eq!(turn, Some("high"));
        assert_eq!(with_selections(options.clone(), &picks).effort.as_deref(), turn);
        picks.insert("effort".into(), "medium".into());
        assert_eq!(with_selections(options, &picks).effort.as_deref(), Some("medium"));
    }

    #[test]
    fn relay_review_claude_follows_resolved_default_and_prefers_named_alias() {
        let init = json!({"models":[
            {"value":"default","resolvedModel":"claude-opus-5-5","displayName":"Default"},
            {"value":"opus","resolvedModel":"claude-opus-5-5","displayName":"Opus","supportedEffortLevels":["low","high"]}
        ]});
        let relay = vec![
            meowo_agent::RelayModel::new("aaa", "AAA"),
            meowo_agent::RelayModel::new("claude-opus-5-5", "claude-opus-5-5"),
        ];
        let opts = claude_models(&init, Some(relay.clone()), None).unwrap();
        assert_eq!(opts.model.as_deref(), Some("claude-opus-5-5"));
        let opus = opts.models.iter().find(|m| m.id == "claude-opus-5-5").unwrap();
        assert_eq!(opus.label, "Opus");
        assert_eq!(opus.efforts, ["low", "high"]);
        let other = claude_models(&json!({}), Some(relay), None).unwrap();
        assert!(other.model.is_none());
        let large = (0..=MAX_MODELS).map(|i| meowo_agent::RelayModel::new(format!("model-{i}"), "M")).collect();
        let active = format!("model-{MAX_MODELS}");
        let opts = claude_models(&init, Some(large), Some(active.clone())).unwrap();
        assert!(opts.models.iter().any(|m| m.id == active));
    }

    #[test]
    fn relay_review_new_session_keeps_opencode_account_id() {
        let raw = "openai/gpt-5.5";
        let row = meowo_agent::RelayModel::new(raw, "GPT-5.5");
        let entries = crate::relay::catalog::entries("opencode", vec![row], &[]);
        assert_eq!(entries[0].id, raw);
        assert_eq!(entries[0].label, "GPT-5.5");
        let plugin = meowo_agent::by_id("opencode").unwrap();
        assert_eq!(plugin.profile_model_id(&entries[0].id), "meowo-relay/openai/gpt-5.5");
    }

    #[test]
    fn relay_matches_claude_alias_and_version_without_guessing_unknown_models() {
        let init = json!({"models":[
            {"value":"default","supportedEffortLevels":["high"]},
            {"value":"opus","resolvedModel":"claude-opus-4-8","displayName":"Opus 4.8",
              "supportedEffortLevels":["low","max"]}
        ]});
        let mut custom = meowo_agent::RelayModel::new("custom", "Custom");
        custom.efforts = vec!["low".into(), "high".into()];
        let relay = vec![
            meowo_agent::RelayModel::new("glm-5", "glm-5"),
            meowo_agent::RelayModel::new("claude-opus-4-8", "claude-opus-4-8"),
            custom,
        ];
        let out = claude_models(&init, Some(relay), None).unwrap();
        assert!(out.models[0].efforts.is_empty());
        assert_eq!(out.models[1].label, "Opus 4.8");
        assert_eq!(out.models[1].efforts, ["low", "max"]);
        assert_eq!(out.models[2].efforts, ["low", "high"]);
    }

    #[test]
    fn relay_ids_replace_codex_catalog() {
        let pages = [json!({"data":[{"model":"native"},{"model":"shared","displayName":"Shared","supportedReasoningEfforts":[{"reasoningEffort":"high"}]}]})];
        let options = codex_models(&pages, Some("shared"), None, Some(vec![
            meowo_agent::RelayModel::new("custom", "custom"),
            meowo_agent::RelayModel::new("shared", "shared"),
        ])).unwrap();
        assert_eq!(options.models.iter().map(|model| model.label.as_str()).collect::<Vec<_>>(), ["Shared", "custom"]);
        assert_eq!(options.models[0].efforts, ["high"]);
    }

    #[test]
    fn relay_prefers_default_metadata_and_matches_provider_qualified_ids() {
        let pages = [json!({"data":[{"model":"gpt-example","displayName":"GPT Example",
            "supportedReasoningEfforts":[{"reasoningEffort":"high"}]}]})];
        let mut selected = meowo_agent::RelayModel::new("custom", "Custom");
        selected.efforts = vec!["low".into(), "medium".into()];
        selected.default_effort = Some("medium".into());
        let relay = vec![
            meowo_agent::RelayModel::new("openai/gpt-example", "openai/gpt-example"),
            selected,
        ];
        let options = codex_models(&pages, Some("custom"), Some("high"), Some(relay)).unwrap();
        let options = with_selections(options, &HashMap::new());
        assert_eq!(options.models[0].label, "Custom");
        assert_eq!(options.models[0].efforts, ["low", "medium"]);
        assert_eq!(options.effort.as_deref(), Some("medium"));
        assert_eq!(options.models[1].id, "openai/gpt-example");
        assert_eq!(options.models[1].label, "GPT Example");
        assert_eq!(options.models[1].efforts, ["high"]);
    }

    #[test]
    fn relay_switch_drops_stale_effort() {
        let options = claude_models(&json!({"models":[{"value":"haiku","supportsEffort":false}]}), None, None).unwrap();
        let selections = HashMap::from([("model".into(), "haiku".into()), ("effort".into(), "high".into())]);
        assert_eq!(with_selections(options, &selections).effort, None);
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
        let options = claude_models(&init, None, None).unwrap();
        assert_eq!(options.models[0].efforts, ["low", "high"]);
        assert!(options.models[1].efforts.is_empty());
        assert!(claude_models(&json!({}), None, None).is_none());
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
        let options = acp_options(&config, &Value::Null, false).unwrap();
        assert_eq!(options.models.iter().map(|m| m.label.as_str()).collect::<Vec<_>>(), ["K3", "kimi-code/k3.1-pro"]);
        assert_eq!(options.model.as_deref(), Some("kimi-code/k3"));
        assert_eq!(options.efforts, ["off", "on", "high"]);
        assert_eq!(options.effort.as_deref(), Some("high"));
    }

    #[test]
    fn acp_config_options_split_antigravity_variant_selection() {
        // agy 1.6.5 configOptions 的思考档挂在顶层 options.efforts，每个模型自己的 efforts 为空；
        // 新建页存的完整型号（gemini-helium-xhigh）展示时应拆回「Gemini Helium · xhigh」，不出现双档。
        let config = vec![
            json!({"id": "model", "category": "model", "type": "select", "currentValue": "gemini-4-neon",
                "options": [{"value": "gemini-4-neon", "name": "Gemini Neon"}, {"value": "gemini-helium", "name": "Gemini Helium"}]}),
            json!({"id": "thought_level", "category": "thought_level", "type": "select", "currentValue": "high",
                "options": [{"value": "low"}, {"value": "medium"}, {"value": "high"}, {"value": "xhigh"}]}),
        ];
        let base = acp_options(&config, &Value::Null, false).unwrap();
        let picks = HashMap::from([("model".into(), "gemini-helium-xhigh".into())]);
        let shown = with_selections(base.clone(), &picks);
        assert_eq!(shown.model.as_deref(), Some("gemini-helium"));
        assert_eq!(shown.effort.as_deref(), Some("xhigh"));
        let overridden = HashMap::from([("model".into(), "gemini-helium-xhigh".into()), ("effort".into(), "low".into())]);
        let shown_override = with_selections(base, &overridden);
        assert_eq!(shown_override.model.as_deref(), Some("gemini-helium"));
        assert_eq!(shown_override.effort.as_deref(), Some("low"));
    }

    #[test]
    fn relay_gateway_falls_back_when_previous_model_only_level_is_unavailable() {
        let state = json!({"currentModelId":"gemini-4-neon-xhigh","availableModels":[
            {"modelId":"gemini-4-neon-xhigh"},{"modelId":"gemini-4-neon-low"},
            {"modelId":"gemini-4-carbon-high"},{"modelId":"gemini-4-carbon-low"}
        ]});
        let picks = HashMap::from([("model".into(),"gemini-4-carbon".into()),("effort".into(),"xhigh".into())]);
        let out = with_selections(acp_options(&[], &state, true).unwrap(), &picks);
        let id = super::super::agy_gateway::selected_variant(&state, &picks);
        assert_eq!(id, Some(format!("gemini-4-carbon-{}", out.effort.unwrap())));
    }

    #[test]
    fn relay_gateway_groups_only_offered_effort_variants() {
        let state = json!({"currentModelId":"gemini-4-neon-high","availableModels":[
            {"modelId":"gemini-4-neon-high"}, {"modelId":"gemini-4-neon-low"},
            {"modelId":"gemini-only-high"}, {"modelId":"custom-low"}
        ]});
        let options = acp_options(&[], &state, true).unwrap();
        assert_eq!(options.model.as_deref(), Some("gemini-4-neon"));
        assert_eq!(options.effort.as_deref(), Some("high"));
        assert_eq!(options.models[0].efforts, ["low","high"]);
        assert_eq!(options.models.len(), 3);
    }

    #[test]
    fn acp_options_fall_back_to_models_state() {
        let state = json!({"availableModels": [{"modelId": "g", "name": "Gemini"}], "currentModelId": "g"});
        let options = acp_options(&[], &state, false).unwrap();
        assert_eq!(options.models[0].label, "Gemini");
        assert!(acp_options(&[], &Value::Null, false).is_none());
    }

    #[test]
    fn merged_config_replaces_by_id() {
        let mut config = vec![json!({"id": "mode", "currentValue": "default"})];
        merge_config(&mut config, &[json!({"id": "mode", "currentValue": "plan"}), json!({"id": "model"})]);
        assert_eq!(config.len(), 2);
        assert_eq!(config[0]["currentValue"], "plan");
    }
}

//! 账号缓存与实时 /models 共用解析规则。只有 id 决定路由，展示名和档位仅描述这个 id。
use meowo_agent::{ModelCatalogEntry, RelayModel};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::collections::BTreeMap;

const MODEL_LIMIT: usize = 500;
const EFFORT_LIMIT: usize = 16;

// 老版本直接把 models 读成字符串数组。写对象会导致整个 API 账号在回退版本后消失。
pub(super) fn serialize<S: Serializer>(
    models: &[RelayModel],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    #[derive(Serialize)]
    struct Stored<'a> {
        #[serde(skip_serializing_if = "Vec::is_empty")]
        models: Vec<&'a str>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        model_catalog: Vec<&'a RelayModel>,
    }
    Stored {
        models: models.iter().map(|m| m.id.as_str()).collect(),
        model_catalog: models
            .iter()
            .filter(|m| {
                m.id != m.label
                    || m.efforts_disabled
                    || !m.efforts.is_empty()
                    || m.default_effort.is_some()
                    || m.always_thinking
            })
            .collect(),
    }
    .serialize(serializer)
}

pub(super) fn deserialize<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<RelayModel>, D::Error> {
    #[derive(Deserialize)]
    struct Stored {
        #[serde(default)]
        models: Vec<Value>,
        #[serde(default)]
        model_catalog: Vec<Value>,
    }
    let saved = Stored::deserialize(deserializer)?;
    let mut details = indexed(&saved.model_catalog);
    Ok(saved
        .models
        .iter()
        .filter_map(parse_model)
        .map(|m| details.remove(&m.id).unwrap_or(m))
        .collect())
}

fn text(value: &Value) -> Option<&str> {
    value
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
}

fn model_id(value: &str) -> &str {
    value.strip_prefix("models/").unwrap_or(value)
}

fn field<'a>(row: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|key| text(&row[key]))
}

fn level(raw: &str) -> Option<&str> {
    let raw = raw.trim();
    (!raw.is_empty()
        && raw.len() <= 64
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')))
    .then_some(raw)
}

fn parse_model(row: &Value) -> Option<RelayModel> {
    let id = model_id(text(row).or_else(|| field(row, &["id", "model", "slug", "value", "name"]))?);
    let label = field(row, &["label", "display_name", "displayName", "name"]).unwrap_or(id);
    let mut model = RelayModel::new(id, label);
    model.always_thinking = row["always_thinking"] == true
        || row["capabilities"]
            .as_array()
            .is_some_and(|caps| caps.iter().any(|c| c == "always_thinking"));
    let levels = [
        "efforts",
        "support_efforts",
        "supported_effort_levels",
        "supportedEffortLevels",
        "supported_reasoning_levels",
        "supported_reasoning_efforts",
        "supportedReasoningEfforts",
        "variants",
    ]
    .iter()
    .map(|key| &row[key])
    .find(|v| v.is_array() || v.is_object());
    model.efforts_disabled = row["efforts_disabled"] == true
        || row["supportsEffort"] == false
        || row["supports_effort"] == false
        || matches!(levels, Some(Value::Array(v)) if v.is_empty());
    if model.efforts_disabled {
        return Some(model);
    }
    if let Some(levels) = levels {
        let values: Box<dyn Iterator<Item = &str> + '_> = match levels {
            Value::Array(values) => Box::new(
                values
                    .iter()
                    .filter(|v| v["disabled"] != true)
                    .filter_map(|v| {
                        text(v).or_else(|| {
                            field(
                                v,
                                &[
                                    "effort",
                                    "reasoningEffort",
                                    "reasoning_effort",
                                    "value",
                                    "id",
                                ],
                            )
                        })
                    }),
            ),
            Value::Object(values) => Box::new(
                values
                    .iter()
                    .filter(|(_, v)| v["disabled"] != true && **v != false)
                    .map(|(name, _)| name.as_str()),
            ),
            _ => unreachable!(),
        };
        for effort in values.filter_map(level) {
            if !model.efforts.iter().any(|s| s == effort) {
                model.efforts.push(effort.to_owned());
                if model.efforts.len() == EFFORT_LIMIT {
                    break;
                }
            }
        }
    }
    model.default_effort = field(
        row,
        &[
            "default_effort",
            "defaultEffort",
            "default_reasoning_effort",
            "defaultReasoningEffort",
            "default_reasoning_level",
        ],
    )
    .and_then(level)
    .filter(|default| model.efforts.is_empty() || model.efforts.iter().any(|e| e == default))
    .map(str::to_owned);
    Some(model)
}

fn indexed(rows: &[Value]) -> BTreeMap<String, RelayModel> {
    let mut models = BTreeMap::new();
    for model in rows.iter().filter_map(parse_model) {
        let slot = models
            .entry(model.id.clone())
            .or_insert_with(|| RelayModel::new(&model.id, &model.id));
        if slot.label == slot.id {
            slot.label = model.label;
        }
        if slot.efforts.is_empty() && !slot.efforts_disabled {
            slot.efforts = model.efforts;
            slot.efforts_disabled = model.efforts_disabled;
        }
        slot.always_thinking |= model.always_thinking;
        slot.default_effort = slot.default_effort.take().or(model.default_effort);
        if models.len() == MODEL_LIMIT {
            break;
        }
    }
    models
}

pub(super) fn parse_model_catalog(body: &str) -> Result<Vec<RelayModel>, String> {
    let value: Value =
        serde_json::from_str(body).map_err(|_| "中转返回的模型列表不是有效 JSON".to_string())?;
    let list = value
        .as_array()
        .or_else(|| {
            ["data", "models", "items"]
                .iter()
                .find_map(|key| value[key].as_array())
        })
        .ok_or_else(|| "中转返回的模型列表格式不受支持".to_string())?;
    let models = indexed(list);
    if models.is_empty() {
        return Err("中转没有返回可用模型".into());
    }
    Ok(models.into_values().collect())
}

/// 启动和切模型都要认账号里手填的默认值。前移已有行才能保留中转声明的能力。
pub(crate) fn prefer(models: &mut Vec<RelayModel>, default: &str) {
    let default = default.trim();
    if default.is_empty() {
        return;
    }
    if let Some(index) = models.iter().position(|m| m.id == default) {
        models[..=index].rotate_right(1);
    } else {
        models.insert(0, RelayModel::new(default, default));
    }
}

/// 中转临时不可用时沿用同一账号上次成功的清单，避免退回无法在该站使用的官方列表。
pub(crate) fn for_profile(
    agent: &str,
    profile: &str,
    api: &super::ProfileApi,
) -> Option<Result<Vec<RelayModel>, String>> {
    let result = super::profile_relay_models(agent, profile, api)?;
    let mut models = match result {
        Ok(models) => models,
        Err(error) if api.models.is_empty() && api.model.trim().is_empty() => {
            return Some(Err(error))
        }
        Err(_) => api.models.clone(),
    };
    prefer(&mut models, &api.model);
    Some(Ok(models))
}

/// 只把已知供应商前缀用于查找能力。中转的完整 id 要原样交给对应插件。
pub(crate) fn entries(
    agent: &str,
    models: Vec<RelayModel>,
    official: &[ModelCatalogEntry],
) -> Vec<ModelCatalogEntry> {
    let plugin = meowo_agent::by_id(agent);
    let cap = plugin.and_then(|plugin| plugin.relay());
    let prefix = cap.and_then(|cap| cap.native_model_prefix());
    let lookup = |id: &str| official.iter().find(|entry| entry.id == id);
    models
        .into_iter()
        .map(|mut model| {
            if let Some(cap) = cap {
                cap.profile_efforts(&mut model);
            }
            let native = lookup(&model.id).or_else(|| {
                prefix
                    .and_then(|p| model.id.strip_prefix(p))
                    .and_then(lookup)
            });
            let label = if model.label.is_empty() || model.label == model.id {
                native
                    .map(|m| m.label.clone())
                    .unwrap_or_else(|| model.id.clone())
            } else {
                model.label
            };
            let mut entry = ModelCatalogEntry::new(model.id, label);
            entry.relay = true;
            if model.efforts_disabled {
                return entry;
            }
            entry.efforts = if model.efforts.is_empty() {
                native.map(|m| m.efforts.clone()).unwrap_or_default()
            } else {
                model.efforts
            };
            entry.default_effort = model
                .default_effort
                .or_else(|| native.and_then(|m| m.default_effort.clone()))
                .filter(|level| entry.efforts.contains(level));
            entry
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::parse_model_catalog;

    #[test]
    fn parses_native_gemini_model_names_without_resource_prefix() {
        let models = parse_model_catalog(
            r#"{"models":[{"name":"models/gemini-4-neon-xhigh","displayName":"Gemini 4 Neon (XHigh)"}]}"#,
        )
        .unwrap();
        assert_eq!(models[0].id, "gemini-4-neon-xhigh");
        assert_eq!(models[0].label, "Gemini 4 Neon (XHigh)");
    }
}

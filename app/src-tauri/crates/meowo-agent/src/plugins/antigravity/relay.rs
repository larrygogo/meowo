//! API 账号：走 agy 的模型网关（`AGY_LLM_GATEWAY_*`）。
//!
//! 为什么不用 `GEMINI_API_KEY` + `GOOGLE_GEMINI_BASE_URL`：那条路要在 settings.json 里设
//! `modelProvider: "gemini"`，`--settings` 只有交互和 `-p` 认，`agy acp` 不认（1.5.28 实测报
//! `flags provided but not defined`）；ACP 下只给环境变量会回 `Authentication required`。
//! 网关变量在终端和 ACP 两边都生效，未登录 Google 的目录里也能跑（1.5.28 隔离目录 + 假服务实测：
//! `genai` 发 `/v1beta/models/<m>:streamGenerateContent`，`openai` 发 `/v1/chat/completions`，
//! 都带 `Authorization: Bearer`）。
//!
//! 账号不另建数据目录：agy 没有数据目录变量，换目录只能换整个 HOME（会连带 git、ssh 的配置），
//! 所以 API 账号和默认账号共用 `~/.gemini/antigravity-cli`，只多注入这几个变量。

static RELAY_AUTH: [crate::RelayOption; 1] = [crate::RelayOption {
    value: "bearer",
    label: "Bearer Token",
}];
// OpenAI 排第一、做默认：中转站几乎都开着 `/v1/chat/completions`，Gemini 原生的
// `/v1beta/models/<m>:streamGenerateContent` 只有部分中转支持，选错了 agy 只报一句 404。
static RELAY_PROTOCOLS: [crate::RelayOption; 2] = [
    crate::RelayOption {
        value: "openai",
        label: "OpenAI Chat Completions",
    },
    crate::RelayOption {
        value: "genai",
        label: "Gemini",
    },
];
static RELAY_SUGGESTIONS: [crate::RelaySuggestionGroup; 2] = [
    crate::RelaySuggestionGroup {
        protocol: "genai",
        models: &["gemini-3.1-pro-preview", "gemini-2.5-pro", "gemini-2.5-flash"],
    },
    crate::RelaySuggestionGroup {
        protocol: "openai",
        models: &["gpt-5.4", "deepseek-chat", "qwen3-coder-plus"],
    },
];

pub(super) struct AntigravityRelay;
pub(super) static RELAY: AntigravityRelay = AntigravityRelay;

/// agy 自己会在地址后面拼版本段（`/v1beta/...`、`/v1/...`）；用户照中转站文档填了带版本段的地址，
/// 去掉它，免得拼成 `/v1/v1/chat/completions`。
fn gateway_url(base_url: &str, protocol: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    let suffix = if protocol == "openai" { "/v1" } else { "/v1beta" };
    base.strip_suffix(suffix).unwrap_or(base).to_string()
}

pub const LEVELS: [&str; 4] = ["low", "medium", "high", "xhigh"];

pub fn split_variant(id: &str) -> Option<(&str, &str)> {
    let (base, level) = id.rsplit_once('-')?;
    ((base.starts_with("gemini-") || base.starts_with("claude-")) && LEVELS.contains(&level))
        .then_some((base, level))
}

/// ACP 只会把网关环境里的每个条目当成一个可选模型。中转 `/models` 若用
/// `efforts` 字段表达档位，就要在这里展开成 `base-level`，否则会话里的基础型号
/// 虽然能显示，`session/set_model` 却找不到对应的完整 id。
fn gateway_model_list(config: crate::RelayConfig<'_>) -> Vec<String> {
    let requested = config.model.trim();
    let row = config.models.iter().find(|model| model.id.trim() == requested);
    let levels = |model: &crate::RelayModel| {
        let levels: Vec<String> = model
            .efforts
            .iter()
            .filter(|level| LEVELS.contains(&level.as_str()))
            .cloned()
            .collect();
        (model.id.starts_with("gemini-") || model.id.starts_with("claude-"))
            .then_some(levels)
            .filter(|levels| levels.len() >= 2)
            .unwrap_or_default()
    };
    let preferred = |model: &crate::RelayModel, levels: &[String]| {
        model
            .default_effort
            .as_deref()
            .filter(|level| levels.iter().any(|known| known == level))
            .map(str::to_owned)
            .or_else(|| levels.iter().find(|level| level == &"high").cloned())
            .or_else(|| levels.first().cloned())
    };
    let expanded = |model: &crate::RelayModel| {
        let levels = levels(model);
        if levels.is_empty() {
            vec![model.id.trim().to_string()]
        } else {
            levels.into_iter().map(|level| format!("{}-{level}", model.id.trim())).collect()
        }
    };
    let mut out = Vec::new();
    let mut push = |id: String| {
        if !id.is_empty() && !out.iter().any(|known| known == &id) {
            out.push(id);
        }
    };
    if let Some(model) = row {
        let levels = levels(model);
        if let Some(level) = preferred(model, &levels) {
            push(format!("{requested}-{level}"));
        } else {
            push(requested.to_string());
        }
    } else if !requested.is_empty() {
        // 兼容旧中转只返回完整变体、配置仍保存基础型号的情况。
        let high = format!("{requested}-high");
        let has_base = config.models.iter().any(|model| model.id.trim() == requested);
        let has_high = config.models.iter().any(|model| model.id.trim() == high);
        push(if requested.starts_with("gemini-") && !has_base && has_high { high } else { requested.to_string() });
    }
    for model in config.models {
        for id in expanded(model) {
            push(id);
        }
    }
    out
}

impl crate::RelayCap for AntigravityRelay {
    fn profile_variant<'a>(&self, model: &str, effort: Option<&str>, offered: &[&'a str]) -> Option<&'a str> {
        // 与 ACP 的折叠条件一致，单档和有独立基础型号的清单仍按原始 id 启动。
        if offered.contains(&model) {
            return None;
        }
        let mut variants = offered.iter().copied().filter_map(|id| {
            let (base, level) = split_variant(id)?;
            (base == model).then_some((id, level))
        });
        let (first, first_level) = variants.next()?;
        let mut selected = first;
        let mut grouped = false;
        for (id, level) in variants {
            grouped |= level != first_level;
            if effort == Some(level) {
                selected = id;
            }
        }
        grouped.then_some(selected)
    }

    fn ui(&self) -> crate::RelayUi {
        crate::RelayUi {
            protocols: &RELAY_PROTOCOLS,
            auth_modes: &RELAY_AUTH,
            default_protocol: "openai",
            default_auth: "bearer",
            suggestions: &RELAY_SUGGESTIONS,
            env_options: &[],
        }
    }
    fn launch_env(&self, config: crate::RelayConfig<'_>, key: &str) -> Vec<(String, String)> {
        let protocol = if config.protocol == "genai" { "genai" } else { "openai" };
        let mut env = vec![
            ("AGY_LLM_GATEWAY_URL".to_string(), gateway_url(config.base_url, protocol)),
            ("AGY_LLM_GATEWAY_API_KEY".to_string(), key.to_string()),
            ("AGY_LLM_GATEWAY_WIRE_PROTOCOL".to_string(), protocol.to_string()),
        ];
        // 逗号分隔的多个模型，第一个是会话默认（1.5.28 实测：session/new 的 availableModels 按此列出，
        // currentModelId 取第一个）。
        let default = config.model.trim();
        let high = format!("{default}-high");
        let model = if default.starts_with("gemini-") && !config.models.iter().any(|item| item.id == default) && config.models.iter().any(|item| item.id == high) {
            high.as_str()
        } else {
            default
        };
        let models = gateway_model_list(crate::RelayConfig { model, ..config });
        if !models.is_empty() {
            env.push(("AGY_LLM_GATEWAY_MODELS".to_string(), models.join(",")));
        }
        // 不另加 `x-goog-api-key` 头（`AGY_LLM_GATEWAY_HEADERS`）：1.5.28 实测地址带路径前缀
        // （`https://中转/gemini`）时再加这个头，`agy acp` 新建会话拿不到模型列表，第一句就报
        // 「plan model not specified」；只用网关自己的 Bearer 头则前缀、无前缀都正常。
        env
    }
    fn augment_argv(
        &self,
        _config: crate::RelayConfig<'_>,
        _has_secret: bool,
        argv: Vec<String>,
    ) -> Vec<String> {
        argv
    }
    fn api_profiles(&self) -> bool {
        true
    }
    fn model_request(&self, _config: crate::RelayConfig<'_>) -> crate::RelayModelRequest {
        // 两种协议都按 OpenAI 兼容的 `/v1/models` 列模型：常见中转站（new-api 一类）都开着它，
        // Gemini 原生的 `/v1beta/models` 要另一种鉴权头，列不出来时用户照样可以手填模型名。
        crate::RelayModelRequest {
            auth: crate::RelayModelAuth::Bearer,
            anthropic_version: false,
            base_omits_v1: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RelayCap;

    fn config<'a>(base_url: &'a str, model: &'a str, protocol: &'a str) -> crate::RelayConfig<'a> {
        crate::RelayConfig { base_url, model, protocol, auth: "bearer", env_options: &[], models: &[] }
    }

    fn get<'a>(env: &'a [(String, String)], key: &str) -> Option<&'a str> {
        env.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    #[test]
    fn stale_base_does_not_duplicate_high() {
        let models = vec![
            crate::RelayModel::new("gemini-4-neon-low", "gemini-4-neon-low"),
            crate::RelayModel::new("gemini-4-neon-high", "gemini-4-neon-high"),
        ];
        let cfg = crate::RelayConfig { models: &models, ..config("https://r", "gemini-4-neon", "openai") };
        let env = RELAY.profile_env(cfg, "k");
        assert_eq!(get(&env, "AGY_LLM_GATEWAY_MODELS"), Some("gemini-4-neon-high,gemini-4-neon-low"));
    }

    #[test]
    fn gateway_expands_effort_metadata_into_acp_variants() {
        let mut model = crate::RelayModel::new("gemini-4-neon", "Gemini 4 Neon");
        model.efforts = vec!["low".into(), "high".into()];
        model.default_effort = Some("high".into());
        let models = vec![model];
        let cfg = crate::RelayConfig { models: &models, ..config("https://r", "gemini-4-neon", "openai") };
        let env = RELAY.profile_env(cfg, "k");
        assert_eq!(get(&env, "AGY_LLM_GATEWAY_MODELS"), Some("gemini-4-neon-high,gemini-4-neon-low"));
    }

    #[test]
    fn gateway_lists_every_relay_model_with_the_chosen_one_first() {
        let models = vec![
            crate::RelayModel::new("b", "b"),
            crate::RelayModel::new("a", "a"),
            crate::RelayModel::new(" ", " "),
            crate::RelayModel::new("c", "c"),
        ];
        let cfg = crate::RelayConfig { models: &models, ..config("https://r", "a", "genai") };
        let env = RELAY.profile_env(cfg, "k");
        assert_eq!(get(&env, "AGY_LLM_GATEWAY_MODELS"), Some("a,b,c"));
    }

    #[test]
    fn gateway_env_follows_the_protocol() {
        let env = RELAY.profile_env(config("https://relay.example/v1/", "gpt-5.4", "openai"), "sk-x");
        assert_eq!(get(&env, "AGY_LLM_GATEWAY_URL"), Some("https://relay.example"), "去掉 /v1，agy 自己拼");
        assert_eq!(get(&env, "AGY_LLM_GATEWAY_WIRE_PROTOCOL"), Some("openai"));
        assert_eq!(get(&env, "AGY_LLM_GATEWAY_API_KEY"), Some("sk-x"));
        assert_eq!(get(&env, "AGY_LLM_GATEWAY_MODELS"), Some("gpt-5.4"));

        let env = RELAY.profile_env(config("https://relay.example/gemini/v1beta", "", "genai"), "sk-y");
        assert_eq!(get(&env, "AGY_LLM_GATEWAY_URL"), Some("https://relay.example/gemini"));
        assert_eq!(get(&env, "AGY_LLM_GATEWAY_WIRE_PROTOCOL"), Some("genai"));
        assert_eq!(get(&env, "AGY_LLM_GATEWAY_MODELS"), None, "没填模型就不限定");
        assert_eq!(get(&env, "AGY_LLM_GATEWAY_HEADERS"), None, "带前缀时加这个头 agy 会丢模型列表");
    }

    #[test]
    fn only_strips_the_version_segment_of_its_own_protocol() {
        assert_eq!(gateway_url("https://r.example/v1", "genai"), "https://r.example/v1");
        assert_eq!(gateway_url("https://r.example/v1beta/", "openai"), "https://r.example/v1beta");
    }
}

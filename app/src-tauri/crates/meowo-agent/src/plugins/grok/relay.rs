use super::Grok;
use crate::{RelayCap, RelayConfig, RelayModelAuth, RelayModelRequest, RelayOption, RelayUi};

impl RelayCap for Grok {
    fn ui(&self) -> RelayUi {
        RelayUi {
            protocols: &[],
            auth_modes: &[RelayOption {
                value: "bearer",
                label: "Bearer Token",
            }],
            default_protocol: "",
            default_auth: "bearer",
            suggestions: &[],
            env_options: &[],
        }
    }

    fn api_profiles(&self) -> bool {
        true
    }

    fn api_model_optional(&self) -> bool {
        true
    }

    fn launch_env(&self, config: RelayConfig<'_>, key: &str) -> Vec<(String, String)> {
        // 1.0.106 隔离目录 + 本地服务实测：只设模型地址时 ACP 建会话报 -32000。
        // xAI API 地址让 CLI 识别 xai.api_key，同时必须覆盖继承的两个模型地址，
        // 否则列模型和发消息时会把当前账号的密钥带到旧地址。
        let base = config.base_url.trim_end_matches('/');
        let base = base.strip_suffix("/models").unwrap_or(base);
        let mut env = vec![
            ("GROK_XAI_API_BASE_URL".into(), base.into()),
            ("GROK_MODELS_BASE_URL".into(), base.into()),
            ("GROK_MODELS_LIST_URL".into(), format!("{base}/models")),
            ("XAI_API_KEY".into(), key.into()),
        ];
        if !config.model.is_empty() {
            env.push(("GROK_DEFAULT_MODEL".into(), config.model.into()));
        }
        env
    }

    fn augment_argv(&self, _config: RelayConfig<'_>, _has_secret: bool, argv: Vec<String>) -> Vec<String> {
        argv
    }

    fn model_request(&self, _config: RelayConfig<'_>) -> RelayModelRequest {
        RelayModelRequest {
            auth: RelayModelAuth::Bearer,
            anthropic_version: false,
            base_omits_v1: false,
        }
    }
}

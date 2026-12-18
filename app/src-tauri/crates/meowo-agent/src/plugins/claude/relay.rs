pub(super) struct ClaudeRelay;

static RELAY_AUTH: [crate::RelayOption; 2] = [
    crate::RelayOption {
        value: "bearer",
        label: "Bearer Token",
    },
    crate::RelayOption {
        value: "api_key",
        label: "API Key (x-api-key)",
    },
];
/// 中转文档常附带的两个 Claude Code 环境变量，做成可勾选项随中转注入：
/// 关掉遥测/自动更新等外联（中转场景下它们只会增加噪音），以及去掉归因标识头。
static RELAY_ENV_OPTIONS: [crate::RelayEnvOption; 2] = [
    crate::RelayEnvOption {
        id: "disable_nonessential_traffic",
        label: "Disable non-essential traffic",
        env: ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
    },
    crate::RelayEnvOption {
        id: "no_attribution_header",
        label: "Omit attribution header",
        env: ("CLAUDE_CODE_ATTRIBUTION_HEADER", "0"),
    },
];
/// 拉不到中转站模型列表时的候选。写家族别名而不是具体型号：Claude Code 按装着的版本把别名
/// 解析成当前型号再发给中转站，写死的型号号会随 CLI 改版过时。
static RELAY_SUGGESTIONS: [crate::RelaySuggestionGroup; 1] = [crate::RelaySuggestionGroup {
    protocol: "",
    models: &["opus", "fable", "sonnet", "haiku"],
}];

impl crate::RelayCap for ClaudeRelay {
    fn ui(&self) -> crate::RelayUi {
        crate::RelayUi {
            protocols: &[],
            auth_modes: &RELAY_AUTH,
            default_protocol: "",
            default_auth: "bearer",
            suggestions: &RELAY_SUGGESTIONS,
            env_options: &RELAY_ENV_OPTIONS,
        }
    }
    fn launch_env(&self, config: crate::RelayConfig<'_>, key: &str) -> Vec<(String, String)> {
        let mut env = vec![
            (
                "ANTHROPIC_BASE_URL".into(),
                config.base_url.trim().trim_end_matches('/').into(),
            ),
            (
                (if config.auth == "api_key" {
                    "ANTHROPIC_API_KEY"
                } else {
                    "ANTHROPIC_AUTH_TOKEN"
                })
                .into(),
                key.into(),
            ),
        ];
        // 用户勾选的附加环境变量（只取本插件声明过的 id，未声明的一律忽略）。
        for option in &RELAY_ENV_OPTIONS {
            if config.env_options.iter().any(|id| id == option.id) {
                env.push((option.env.0.into(), option.env.1.into()));
            }
        }
        env
    }
    fn augment_argv(
        &self,
        config: crate::RelayConfig<'_>,
        _has_secret: bool,
        mut argv: Vec<String>,
    ) -> Vec<String> {
        argv.extend(["--model".into(), config.model.trim().into()]);
        argv
    }
    fn api_profiles(&self) -> bool {
        true
    }
    fn native_model_prefix(&self) -> Option<&'static str> {
        Some("anthropic/")
    }
    fn api_model_optional(&self) -> bool {
        true
    }
    /// 模型用 `ANTHROPIC_MODEL` 给默认值（官方文档：等同启动时的默认模型），会话里 `/model`
    /// 和 Meowo 的模型菜单照常能换；没填就交给 Claude Code 自己的默认。
    fn profile_env(&self, config: crate::RelayConfig<'_>, key: &str) -> Vec<(String, String)> {
        let mut env = self.launch_env(config, key);
        let model = config.model.trim();
        if !model.is_empty() {
            env.push(("ANTHROPIC_MODEL".into(), model.into()));
        }
        env
    }
    fn model_request(&self, config: crate::RelayConfig<'_>) -> crate::RelayModelRequest {
        crate::RelayModelRequest {
            // Claude Code 的地址约定不带 /v1（它自己拼 /v1/messages）。
            base_omits_v1: true,
            auth: if config.auth == "api_key" {
                crate::RelayModelAuth::ApiKey
            } else {
                crate::RelayModelAuth::Bearer
            },
            anthropic_version: true,
        }
    }
}

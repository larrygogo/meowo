//! API 中转能力。插件显式声明才支持；宿主只负责密钥存储、HTTP 与进程启动。

use serde::Serialize;

/// 中转 `/models` 返回的一个模型。中转端点通常兼容 OpenAI、Anthropic 或 KAP，
/// 不同协议提供的字段不完全相同，所以能力字段允许为空。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RelayModel {
    pub id: String,
    pub label: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub efforts: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
    /// 中转明确关闭思考时，即使同名的官方模型支持，也不能再补档。
    pub efforts_disabled: bool,
    pub always_thinking: bool,
}

impl RelayModel {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            efforts: Vec::new(),
            default_effort: None,
            efforts_disabled: false,
            always_thinking: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
pub struct RelayOption {
    pub value: &'static str,
    pub label: &'static str,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
pub struct RelaySuggestionGroup {
    /// 空串表示默认组；其它值对应协议 value。
    pub protocol: &'static str,
    pub models: &'static [&'static str],
}

/// 随中转注入的附加环境变量选项（如 Claude Code 的 `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC`）。
/// 插件在 [`RelayUi::env_options`] 里声明可选项，用户勾选的 id 经 [`RelayConfig::env_options`] 回传。
#[derive(Debug, Clone, Copy, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
pub struct RelayEnvOption {
    /// 稳定 id，持久化在设置里；前端 i18n 按它取文案。
    pub id: &'static str,
    /// 英文兜底文案（前端没有对应 i18n 条目时用）。
    pub label: &'static str,
    /// 勾选后注入的（变量名， 值）。
    pub env: (&'static str, &'static str),
}

#[derive(Debug, Clone, Copy, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
pub struct RelayUi {
    pub protocols: &'static [RelayOption],
    pub auth_modes: &'static [RelayOption],
    pub default_protocol: &'static str,
    pub default_auth: &'static str,
    pub suggestions: &'static [RelaySuggestionGroup],
    /// 可勾选的附加环境变量；无则空切片，前端不渲染这一区。
    pub env_options: &'static [RelayEnvOption],
}

#[derive(Debug, Clone, Copy)]
pub struct RelayConfig<'a> {
    pub base_url: &'a str,
    pub model: &'a str,
    pub protocol: &'a str,
    pub auth: &'a str,
    /// 用户勾选的附加环境变量选项 id（来自 [`RelayUi::env_options`]）。
    pub env_options: &'a [String],
    /// API 账号：中转报出来的全部模型（宿主在保存账号、启动 Meowo 时后台拉取）。
    /// 会话里能切换的模型据此列出；全局中转和拉模型列表时为空。
    pub models: &'a [RelayModel],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelayModelAuth {
    Bearer,
    ApiKey,
}

#[derive(Debug, Clone, Copy)]
pub struct RelayModelRequest {
    pub auth: RelayModelAuth,
    pub anthropic_version: bool,
    /// 用户填的地址不含版本段、CLI 自己拼 `/v1/...` 时为 true：列模型要补成 `<地址>/v1/models`。
    pub base_omits_v1: bool,
}

pub trait RelayCap: Sync {
    fn ui(&self) -> RelayUi;

    /// 仅用于查 CLI 目录中的同款模型，发送请求仍用中转原始 id。
    fn native_model_prefix(&self) -> Option<&'static str> {
        None
    }

    /// 插件可以补充 CLI 自己提供的思考开关。
    fn profile_efforts(&self, _model: &mut RelayModel) {}

    /// 部分网关把档位编码到模型 id 里。只允许还原成账号确实列出的型号。
    fn profile_variant<'a>(&self, _model: &str, _effort: Option<&str>, _offered: &[&'a str]) -> Option<&'a str> {
        None
    }

    /// 同一插件的旧变体可不支持中转（例如 legacy Kimi）。
    fn supports_variant(&self, _variant_tag: &str) -> bool {
        true
    }

    fn validate(&self, config: RelayConfig<'_>, variant_tag: &str) -> Result<(), String> {
        if !self.supports_variant(variant_tag) {
            return Err("当前安装版本不支持 API 中转".into());
        }
        let ui = self.ui();
        if !ui.protocols.is_empty()
            && !ui
                .protocols
                .iter()
                .any(|option| option.value == config.protocol)
        {
            return Err("中转接口协议不受支持".into());
        }
        if !ui
            .auth_modes
            .iter()
            .any(|option| option.value == config.auth)
        {
            return Err("中转凭据类型不受支持".into());
        }
        if config
            .env_options
            .iter()
            .any(|id| !ui.env_options.iter().any(|option| option.id == id))
        {
            return Err("中转环境变量选项不受支持".into());
        }
        Ok(())
    }

    fn launch_env(&self, config: RelayConfig<'_>, key: &str) -> Vec<(String, String)>;
    fn augment_argv(
        &self,
        config: RelayConfig<'_>,
        has_secret: bool,
        argv: Vec<String>,
    ) -> Vec<String>;
    fn model_request(&self, config: RelayConfig<'_>) -> RelayModelRequest;

    /// 能否把 API 接入做成**账号**（账号列表里的「API 账号」，与登录账号并列切换）。
    ///
    /// 声明了的插件，宿主不再给它全局的「接入方式」入口：同一份 API Key 两处可配，
    /// 且全局中转一开就盖住所有账号，用户分不清在用哪个（leader 2026-12-10 定：并入账号列表）。
    fn api_profiles(&self) -> bool {
        false
    }

    /// API 账号启动时注入的环境变量。与 [`Self::launch_env`] 的区别：模型只作默认值，不钉死
    /// （会话里仍可换模型），且不改 argv——账号的注入口只有环境变量（见宿主 `profile::env_of`）。
    fn profile_env(&self, config: RelayConfig<'_>, key: &str) -> Vec<(String, String)> {
        self.launch_env(config, key)
    }

    /// API 账号要追加的启动参数（只在账号配了密钥时调用）。只靠环境变量接入的家不用改，
    /// 原样返回；靠命令行声明 provider 的家（如 Codex 的 `-c`）在这里追加。
    fn profile_argv(&self, _config: RelayConfig<'_>, argv: Vec<String>) -> Vec<String> {
        argv
    }

    /// API 账号的模型能不能留空。能留空的家，填了也只作默认、会话里照常换模型；
    /// 不能留空的家，账号的模型就是会话的模型，新建会话窗按它钉死。
    fn api_model_optional(&self) -> bool {
        false
    }

    /// API 账号的模型列表变了（保存账号、后台刷新）时，把它写进该账号数据目录里 CLI 自己的配置。
    /// 只靠环境变量就能声明多个模型的家不用实现；环境变量只认一个模型的家（Kimi）在这里补齐。
    /// 只在有账号目录的家调用，`data_dir` 是这个账号独占的目录，不会碰到默认账号的配置。
    fn write_profile_models(&self, _config: RelayConfig<'_>, _data_dir: &std::path::Path) -> Result<(), String> {
        Ok(())
    }
}

/// 会话里可切换的模型：账号选定的模型排第一，再接中转报出来的其余模型（去重、去空）。
pub fn profile_model_list(config: RelayConfig<'_>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for model in std::iter::once(config.model).chain(config.models.iter().map(|model| model.id.as_str())) {
        let model = model.trim();
        if !model.is_empty() && !out.iter().any(|m| m == model) {
            out.push(model.to_string());
        }
    }
    out
}

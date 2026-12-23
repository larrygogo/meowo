use super::Grok;
use crate::{
    account::{Account, AccountCap, ProviderUsage, USAGE_UNSUPPORTED},
    auth::{AuthScheme, CredentialSource, LoginEntry},
    ports::Ports,
    profile::{ProfileSpec, ShareTopic},
    Installation,
};

const CREDENTIALS: &str = "auth.json";

pub(super) static AUTH: AuthScheme = AuthScheme {
    credentials: CredentialSource::File(CREDENTIALS),
    // Grok 自己刷新登录，Meowo 只读本地状态（CLI 随附 02-authentication.md）。
    refresh: None,
    default_base_url: "",
    login: Some(LoginEntry::Subcommand(&["login"])),
    logout_args: &["logout"],
};

// 1.0.106 用两个临时 GROK_HOME 和外部测试登录实测：退出其中一个，另一个仍保留登录。
// config.toml 可含外部登录命令、模型地址与密钥，不能从默认账号复制。
pub(super) static PROFILE: ProfileSpec = ProfileSpec {
    envs: &[("GROK_HOME", "")],
    data_rel: "",
    creds_rel: CREDENTIALS,
    share: &[],
    topics: &[ShareTopic::Skills],
};

impl AccountCap for Grok {
    fn account(&self, inst: &Installation, _ports: &Ports) -> Option<Account> {
        // 1.0.106 的 auth.json 按「签发方::客户端」分组。logout 后文件仍在，内容变成 {}。
        let bytes = std::fs::read(inst.credentials_path()?).ok()?;
        let entries: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&bytes).ok()?;
        let mut signed_in = entries
            .values()
            .filter(|entry| entry["key"].as_str().is_some_and(|key| !key.trim().is_empty()));
        let entry = signed_in.next()?;
        // 同时缓存多个签发方时，无法仅凭文件确定当前邮箱。仍然能确认登录，避免展示别的身份。
        let email = entry["email"]
            .as_str()
            .map(str::trim)
            .filter(|email| !email.is_empty() && signed_in.next().is_none())
            .map(str::to_owned);
        Some(Account {
            email,
            display_name: None,
            organization: None,
            plan: None,
            login_label: Some("Grok".into()),
            login_expired: false,
        })
    }

    fn usage_supported(&self, _inst: &Installation, _ports: &Ports) -> bool {
        false
    }

    fn fetch_usage(&self, _inst: &Installation, _ports: &Ports) -> Result<ProviderUsage, String> {
        Err(USAGE_UNSUPPORTED.into())
    }
}

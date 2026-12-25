//! API 中转（LLM gateway）配置与启动注入。
//!
//! 与网络代理不同，中转改变的是模型 API 的目标地址、凭据和模型。首版刻意只作用于
//! Meowo 自己拉起的新建/恢复会话：不改写 agent 自身的配置，因此关闭后无需
//! 猜测和恢复用户原值，也不会与 hooks 接线争用同一份配置文件。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;

fn default_auth() -> String {
    "bearer".into()
}

/// 单个 agent 的中转规则。密钥不在这里，见 relay-secrets.json
/// （Windows 为 DPAPI 加密信封；macOS 为登录 Keychain 条目）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct RelayRule {
    #[serde(default)]
    pub(crate) enabled: bool,
    #[serde(default)]
    pub(crate) base_url: String,
    #[serde(default)]
    pub(crate) model: String,
    /// 由插件定义的协议 value；无可选协议时为空串。
    #[serde(default)]
    pub(crate) protocol: String,
    /// 由插件定义的凭据类型 value。
    #[serde(default = "default_auth")]
    pub(crate) auth: String,
    /// 用户勾选的附加环境变量选项 id（插件 `RelayUi::env_options` 声明的子集）。
    #[serde(default)]
    pub(crate) env_options: Vec<String>,
}

impl Default for RelayRule {
    fn default() -> Self {
        Self {
            enabled: false,
            base_url: String::new(),
            model: String::new(),
            protocol: String::new(),
            auth: default_auth(),
            env_options: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct RelaySettings {
    #[serde(default)]
    pub(crate) per_agent: BTreeMap<String, RelayRule>,
}

impl RelaySettings {
    /// 落盘前清洗规则字段。网页「复制」按钮和聊天工具常把零宽/双向控制字符带进剪贴板，
    /// 中文输入法也容易敲出全角冒号——它们在输入框里肉眼不可见或难以分辨，只拦不洗的话，
    /// 用户对着一条「明明正确」的地址毫无办法。
    pub(crate) fn normalize(&mut self) {
        for rule in self.per_agent.values_mut() {
            rule.base_url = sanitize_relay_field(&rule.base_url);
            rule.model = sanitize_relay_field(&rule.model);
        }
    }

    pub(crate) fn rule(&self, id: meowo_agent::AgentId) -> Option<&RelayRule> {
        self.rule_with_secret(id, has_secret(id.as_str()))
    }

    fn rule_with_secret(
        &self,
        id: meowo_agent::AgentId,
        secret_present: bool,
    ) -> Option<&RelayRule> {
        if !secret_present {
            return None;
        }
        let rule = self.per_agent.get(id.as_str()).filter(|r| r.enabled)?;
        let plugin = meowo_agent::by_id(id.as_str())?;
        let cap = plugin.relay()?;
        // API 接入做成了账号的 agent，全局中转不再生效（启动时已迁成账号，见
        // profile::migrate_global_relay）；残留的旧规则若仍生效，会盖住用户选的账号。
        if cap.api_profiles() {
            return None;
        }
        let installation = plugin.resolve()?;
        cap.supports_variant(installation.variant_tag)
            .then_some(rule)
    }

    pub(crate) fn enabled(&self, id: meowo_agent::AgentId) -> bool {
        self.rule(id).is_some()
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        for (id, rule) in &self.per_agent {
            if !rule.enabled {
                continue;
            }
            let plugin = meowo_agent::by_id(id).ok_or_else(|| format!("未知中转 agent：{id}"))?;
            let cap = plugin
                .relay()
                .ok_or_else(|| format!("{id} 插件不支持 API 中转"))?;
            let variant = plugin
                .resolve()
                .ok_or_else(|| format!("无法解析 {id} 的安装形态"))?;
            // 前缀 agent id：payload 携带整份 per_agent，报错的可能不是当前正在编辑的那个。
            validate_http_url(&rule.base_url).map_err(|e| format!("{id} 的{e}"))?;
            if rule.model.trim().is_empty() {
                return Err(format!("{id} 的中转模型不能为空"));
            }
            cap.validate(relay_config_for(rule, cap), variant.variant_tag)?;
            if !has_secret(id) {
                return Err(format!("请先保存 {id} 的中转密钥"));
            }
        }
        Ok(())
    }
}

/// API 账号的接入配置，存在 `settings.profiles[agent][i].api` 里。密钥不在这里，按
/// [`profile_secret_key`] 存进与中转密钥同一份加密存储。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ProfileApi {
    #[serde(default)]
    pub(crate) base_url: String,
    /// 选填：默认模型。空串 = 交给 agent 自己的默认。
    #[serde(default)]
    pub(crate) model: String,
    /// 插件定义的凭据类型 value；空串按插件默认。
    #[serde(default)]
    pub(crate) auth: String,
    #[serde(default)]
    pub(crate) env_options: Vec<String>,
    /// 插件定义的接口协议 value（Kimi、OpenCode 有）；空串按插件默认。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) protocol: String,
    /// 中转报出来的全部模型：保存账号后、Meowo 启动时后台拉取（[`refresh_profile_models`]），
    /// 会话里据此能换模型。表单不填它；改账号时沿用旧值，等下一次刷新。
    #[serde(flatten, with = "catalog")]
    pub(crate) models: Vec<meowo_agent::RelayModel>,
}

pub(crate) mod catalog;
use catalog::parse_model_catalog;

impl ProfileApi {
    /// 同一主机下的不同接口路径、协议或凭据类型可以列出不同的模型。
    pub(crate) fn same_catalog_source(&self, other: &Self) -> bool {
        self.base_url.trim_end_matches('/') == other.base_url.trim_end_matches('/')
            && self.protocol == other.protocol && self.auth == other.auth
    }

    fn as_rule(&self) -> RelayRule {
        RelayRule {
            enabled: true,
            base_url: self.base_url.clone(),
            model: self.model.clone(),
            protocol: self.protocol.clone(),
            auth: self.auth.clone(),
            env_options: self.env_options.clone(),
        }
    }
}

/// API 账号密钥在加密存储里的键。带前缀，免得和以 agent id 为键的全局中转密钥撞名。
pub(crate) fn profile_secret_key(agent: &str, id: &str) -> String {
    format!("profile-api/{agent}/{id}")
}

/// 声明了账号级 API 接入的插件能力；没声明返回 None。
pub(crate) fn api_profile_cap(agent: &str) -> Option<&'static dyn meowo_agent::RelayCap> {
    // 不要求支持多个登录账号：没有账号目录的家（antigravity），API 账号与默认账号共用数据目录。
    meowo_agent::by_id(agent)?.relay().filter(|cap| cap.api_profiles())
}

/// 清洗并校验 API 账号配置（保存前调用）。校验规则与全局中转一致，只是模型可以留空。
pub(crate) fn normalize_profile_api(agent: &str, api: &mut ProfileApi) -> Result<(), String> {
    // 表单只编辑接入参数，模型白名单来自后端查询。
    api.models.clear();
    let cap = api_profile_cap(agent).ok_or_else(|| coded("relay/api-profile-unsupported", agent))?;
    api.base_url = sanitize_relay_field(&api.base_url);
    api.model = sanitize_relay_field(&api.model);
    let ui = cap.ui();
    if api.auth.is_empty() {
        api.auth = ui.default_auth.to_string();
    }
    if api.protocol.is_empty() {
        api.protocol = ui.default_protocol.to_string();
    }
    validate_http_url(&api.base_url)?;
    if api.model.is_empty() && !cap.api_model_optional() {
        return Err(coded("relay/model-required", agent));
    }
    let variant = meowo_agent::by_id(agent)
        .and_then(|plugin| plugin.resolve())
        .map(|inst| inst.variant_tag)
        .unwrap_or("stable");
    let rule = api.as_rule();
    cap.validate(relay_config_for(&rule, cap), variant)
}

/// 把 API 账号的模型列表写进该账号数据目录里 CLI 自己的配置（由插件决定写不写、怎么写）。
pub(crate) fn write_profile_models(
    cap: &'static dyn meowo_agent::RelayCap,
    api: &ProfileApi,
    data_dir: &std::path::Path,
) -> Result<(), String> {
    let rule = api.as_rule();
    let mut config = relay_config_for(&rule, cap);
    config.models = &api.models;
    cap.write_profile_models(config, data_dir)
}

/// 不带密钥的那半套接入变量（值为空的变量一并去掉）。只给没有账号目录的家用：
/// 它们的 API 账号和默认账号共用登录，密钥丢了若什么都不注入，会静默改走默认登录、
/// 记到另一份额度上；带着地址不带密钥，请求仍发往中转、被拒，用户看得见。
pub(crate) fn profile_api_env_without_key(agent: &str, api: &ProfileApi) -> Vec<(String, String)> {
    let Some(cap) = api_profile_cap(agent) else { return Vec::new() };
    let rule = api.as_rule();
    let mut config = relay_config_for(&rule, cap);
    config.models = &api.models;
    let mut env = cap.profile_env(config, "");
    env.retain(|(_, value)| !value.is_empty());
    env
}

/// API 账号启动时要注入的环境变量。没配密钥 → 空：不注入半套（只有地址没有凭据，
/// agent 会静默去走登录，用户以为在用 API）。
pub(crate) fn profile_api_env(agent: &str, id: &str, api: &ProfileApi) -> Vec<(String, String)> {
    let Some(cap) = api_profile_cap(agent) else { return Vec::new() };
    let Some(key) = named_secret(&profile_secret_key(agent, id)) else { return Vec::new() };
    let rule = api.as_rule();
    let mut config = relay_config_for(&rule, cap);
    config.models = &api.models;
    let mut env = cap.profile_env(config, &key);
    match crate::profile::compat::endpoint(agent, id, &api.base_url) {
        Ok(Some(endpoint)) => {
            for (name, value) in &mut env {
                if name == "ANTHROPIC_BASE_URL" {
                    *value = endpoint;
                    break;
                }
            }
            let mut no_proxy = env
                .iter()
                .find(|(name, _)| name == "NO_PROXY" || name == "no_proxy")
                .map(|(_, value)| value.clone())
                .unwrap_or_default();
            for host in ["127.0.0.1", "localhost", "::1"] {
                if !no_proxy.split(',').any(|item| item.trim() == host) {
                    if !no_proxy.is_empty() {
                        no_proxy.push(',');
                    }
                    no_proxy.push_str(host);
                }
            }
            env.retain(|(name, _)| name != "NO_PROXY" && name != "no_proxy");
            env.push(("NO_PROXY".into(), no_proxy.clone()));
            env.push(("no_proxy".into(), no_proxy));
        }
        Ok(None) => {}
        Err(error) => {
            eprintln!("Meowo profile[{agent}/{id}]: API 兼容层启动失败：{error}");
            return Vec::new();
        }
    }
    env
}

/// API 账号启动时要追加的参数。没配密钥 → 原样返回（与 [`profile_api_env`] 同一口径）。
pub(crate) fn profile_api_argv(agent: &str, id: &str, api: &ProfileApi, argv: Vec<String>) -> Vec<String> {
    let Some(cap) = api_profile_cap(agent) else { return argv };
    if named_secret(&profile_secret_key(agent, id)).is_none() {
        return argv;
    }
    let rule = api.as_rule();
    cap.profile_argv(relay_config_for(&rule, cap), argv)
}

fn coded(code: &str, detail: impl std::fmt::Display) -> String {
    format!("{code}: {detail}")
}

fn relay_config_for<'a>(
    rule: &'a RelayRule,
    cap: &'static dyn meowo_agent::RelayCap,
) -> meowo_agent::RelayConfig<'a> {
    let ui = cap.ui();
    meowo_agent::RelayConfig {
        base_url: &rule.base_url,
        model: &rule.model,
        protocol: if rule.protocol.is_empty() {
            ui.default_protocol
        } else {
            &rule.protocol
        },
        auth: if rule.auth.is_empty() {
            ui.default_auth
        } else {
            &rule.auth
        },
        env_options: &rule.env_options,
        models: &[],
    }
}

fn supported_relay_plugins() -> impl Iterator<Item = &'static dyn meowo_agent::AgentPlugin> {
    meowo_agent::all().iter().copied().filter(|plugin| {
        plugin.relay().is_some_and(|cap| {
            plugin
                .resolve()
                .is_some_and(|installation| cap.supports_variant(installation.variant_tag))
        })
    })
}

/// 去掉粘贴带入的不可见字符：零宽系、双向控制、BOM、软连字符。
/// 中转（地址/模型/密钥）与代理地址（proxy.rs normalize）共用。
pub(crate) fn strip_invisible(raw: &str) -> String {
    raw.chars()
        .filter(|c| {
            !matches!(
                c,
                '\u{00AD}'
                    | '\u{200B}'..='\u{200F}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2060}'..='\u{2064}'
                    | '\u{2066}'..='\u{2069}'
                    | '\u{FEFF}'
            )
        })
        .collect()
}

/// 地址/模型名的完整清洗：去不可见字符、全角 ASCII 折半角（ｈ→h、：→:）、掐头尾空白。
fn sanitize_relay_field(raw: &str) -> String {
    strip_invisible(raw)
        .chars()
        .map(|c| match c {
            '\u{3000}' => ' ',
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            _ => c,
        })
        .collect::<String>()
        .trim()
        .to_string()
}

fn validate_http_url(raw: &str) -> Result<(), String> {
    let s = raw.trim();
    if !(s.starts_with("http://") || s.starts_with("https://")) {
        return Err("中转地址必须以 http:// 或 https:// 开头".into());
    }
    let uri = url::Url::parse(s).map_err(|_| "中转地址格式无效".to_string())?;
    if uri.host_str().is_none() {
        return Err("中转地址缺少主机名".into());
    }
    // http 是明文：Bearer/x-api-key 会随 /models 请求原样出门（list_relay_models），
    // 误配非本机 http 地址等于把中转密钥交给链路上的任何人。只放行回环地址
    // （本地 relay 是合理场景），其余一律要求 https。
    if uri.scheme() == "http" && !is_loopback_host(&uri) {
        return Err(
            "http:// 明文地址仅允许本机回环（127.0.0.1、::1、localhost），远程中转请改用 https://"
                .into(),
        );
    }
    Ok(())
}

/// 回环判定走 url crate 解析出的 Host 而非字符串前缀：http://127.1、http://2130706433
/// 这类 IPv4 简写/十进制形式会被规范化为 127.0.0.1，伪装域名（127.0.0.1.evil.com）则
/// 落在 Domain 分支被正确拒绝。
fn is_loopback_host(uri: &url::Url) -> bool {
    match uri.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        None => false, // 缺主机名已在上面报错
    }
}

type SecretMap = BTreeMap<String, String>;
static RELAY_SECRETS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn secrets_path() -> std::path::PathBuf {
    crate::db_path().with_file_name("relay-secrets.json")
}

// ═══ 密钥的 OS 级加密存储 ═══
//
// 全部中转 key 以明文 JSON 落盘，等于交给任何能读到该文件的进程（备份同步盘、其它会话、
// 扫描器）。各平台改用 OS 提供的按用户加密：
// - macOS：整份映射序列化为一条登录 Keychain generic-password 条目（复用 ports.rs 的
//   `security` CLI 机制，与 Claude OAuth 凭据同法），密钥不再落盘；旧明文文件迁移成功后删除。
// - Windows：DPAPI（CryptProtectData，按当前用户加密）后以 {"v":1,"data":base64} 信封
//   仍写 relay-secrets.json；换用户/换机器解不开。
// - Linux：无现成 keyring 基建，刻意不引 libsecret 依赖，保留明文 0600 文件。

/// 加密落盘的信封格式（仅 Windows 产出/识别）：data = base64(DPAPI(serde_json(SecretMap)))。
#[cfg(target_os = "windows")]
#[derive(Serialize, Deserialize)]
struct ProtectedSecrets {
    v: u32,
    data: String,
}

#[cfg(target_os = "windows")]
mod dpapi {
    //! DPAPI 最小封装：CryptProtectData / CryptUnprotectData，按当前 Windows 用户加密。

    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    pub(super) fn protect(plain: &[u8]) -> Result<Vec<u8>, String> {
        crypt(plain, true)
    }

    pub(super) fn unprotect(cipher: &[u8]) -> Result<Vec<u8>, String> {
        crypt(cipher, false)
    }

    fn crypt(input: &[u8], protect: bool) -> Result<Vec<u8>, String> {
        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: input.len() as u32,
            pbData: input.as_ptr() as *mut u8,
        };
        let mut out_blob = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        let ok = unsafe {
            if protect {
                CryptProtectData(
                    &in_blob,
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                    // 密钥操作跑在 spawn_blocking 工作线程，绝不许弹系统 UI 阻塞它。
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut out_blob,
                )
            } else {
                CryptUnprotectData(
                    &in_blob,
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut out_blob,
                )
            }
        };
        if ok == 0 {
            let e = std::io::Error::last_os_error();
            return Err(format!("DPAPI {}失败：{e}", if protect { "加密" } else { "解密" }));
        }
        let out =
            unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) }.to_vec();
        unsafe { LocalFree(out_blob.pbData.cast()) };
        Ok(out)
    }
}

/// 解码结果。LegacyPlaintext（旧版明文 map）仅 Windows 需要区分：读到后要立即重写为加密信封。
enum DecodedSecrets {
    Current(SecretMap),
    #[cfg(target_os = "windows")]
    LegacyPlaintext(SecretMap),
}

/// 密钥映射 → 落盘文本：Windows 为 DPAPI 信封。Linux/macOS 的文件后端（Linux 主存储、
/// macOS 仅遗留文件与单测）仍是明文 JSON——macOS 的真实保护在 Keychain 层。
#[cfg(target_os = "windows")]
fn encode_secrets(secrets: &SecretMap) -> Result<String, String> {
    use base64::Engine as _;
    let plain = serde_json::to_string(secrets).map_err(|e| e.to_string())?;
    let cipher = dpapi::protect(plain.as_bytes())?;
    serde_json::to_string(&ProtectedSecrets {
        v: 1,
        data: base64::engine::general_purpose::STANDARD.encode(cipher),
    })
    .map_err(|e| e.to_string())
}

#[cfg(all(not(target_os = "windows"), any(not(target_os = "macos"), test)))]
fn encode_secrets(secrets: &SecretMap) -> Result<String, String> {
    serde_json::to_string(secrets).map_err(|e| e.to_string())
}

/// 落盘文本 → 密钥映射。Windows 先认加密信封，认不出再按旧明文 map 解析（触发迁移重写）；
/// 解不开（他机拷贝来的文件、被改过的密文）返回 None，调用方按「无密钥」处理——文件仍在，
/// 不覆盖不删除，等用户重存。
#[cfg(target_os = "windows")]
fn decode_secrets(raw: &str) -> Option<DecodedSecrets> {
    use base64::Engine as _;
    if let Ok(envelope) = serde_json::from_str::<ProtectedSecrets>(raw) {
        if envelope.v != 1 {
            return None;
        }
        let cipher = base64::engine::general_purpose::STANDARD
            .decode(envelope.data)
            .ok()?;
        let plain = dpapi::unprotect(&cipher).ok()?;
        let plain = String::from_utf8(plain).ok()?;
        return serde_json::from_str(&plain).ok().map(DecodedSecrets::Current);
    }
    serde_json::from_str::<SecretMap>(raw)
        .ok()
        .map(DecodedSecrets::LegacyPlaintext)
}

#[cfg(not(target_os = "windows"))]
fn decode_secrets(raw: &str) -> Option<DecodedSecrets> {
    serde_json::from_str::<SecretMap>(raw)
        .ok()
        .map(DecodedSecrets::Current)
}

/// macOS Keychain 条目的 service 名与「写回时的 account 兜底值」。
#[cfg(target_os = "macos")]
const KEYCHAIN_SERVICE: &str = "meowo-relay-secrets";
#[cfg(target_os = "macos")]
const KEYCHAIN_ACCOUNT_FALLBACK: &str = "relay-secrets";

#[cfg(target_os = "macos")]
fn read_secrets_keychain() -> Option<SecretMap> {
    use meowo_agent::KeychainPort as _;
    let raw = crate::ports::SystemKeychain.read_password(KEYCHAIN_SERVICE)?;
    serde_json::from_str(&raw).ok()
}

#[cfg(target_os = "macos")]
fn write_secrets_keychain(secrets: &SecretMap) -> Result<(), String> {
    use meowo_agent::KeychainPort as _;
    let keychain = crate::ports::SystemKeychain;
    // 与 Claude 凭据写回同法：读得到既有 account 按同名更新，读不到用兜底值。
    let account = keychain
        .read_account(KEYCHAIN_SERVICE)
        .unwrap_or_else(|| KEYCHAIN_ACCOUNT_FALLBACK.to_string());
    let body = serde_json::to_string(secrets).map_err(|e| e.to_string())?;
    keychain.write_password(KEYCHAIN_SERVICE, &account, &body)
}

fn read_secrets() -> SecretMap {
    let secrets = read_secrets_at(&secrets_path());
    // 读到的每个密钥登记脱敏：之后日志、失败提示里出现就换掉（见 crate::redact）。
    for value in secrets.values() {
        crate::redact::remember(value);
    }
    secrets
}

/// 真实读取入口。macOS 主存储在 Keychain、path 只用于发现遗留明文文件；
/// 其它平台（以及全部单测）就是 path 指向的文件。
#[cfg(target_os = "macos")]
fn read_secrets_at(path: &std::path::Path) -> SecretMap {
    if let Some(secrets) = read_secrets_keychain() {
        return secrets;
    }
    let legacy = read_secrets_from(path);
    if !legacy.is_empty() {
        // 迁移失败（Keychain 锁定/被拒）保留明文文件——密钥不能丢，下次读取再试；
        // 写库成功才删文件，此后明文不再残留。
        if write_secrets_keychain(&legacy).is_ok() {
            let _ = std::fs::remove_file(path);
        }
    }
    legacy
}

#[cfg(not(target_os = "macos"))]
fn read_secrets_at(path: &std::path::Path) -> SecretMap {
    read_secrets_from(path)
}

fn read_secrets_from(path: &std::path::Path) -> SecretMap {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return SecretMap::default();
    };
    match decode_secrets(&raw) {
        Some(DecodedSecrets::Current(secrets)) => secrets,
        #[cfg(target_os = "windows")]
        Some(DecodedSecrets::LegacyPlaintext(secrets)) => {
            // 旧明文文件：立即重写为加密信封。原子写失败则旧文件原样保留（密钥不丢），下次读取再试。
            let _ = write_secrets_to(path, &secrets);
            secrets
        }
        None => SecretMap::default(),
    }
}

// macOS 非测试构建不走文件写路径（密钥在 Keychain），仅 Linux/Windows 与各平台单测使用。
#[cfg(any(not(target_os = "macos"), test))]
fn write_secrets_to(path: &std::path::Path, secrets: &SecretMap) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let body = encode_secrets(secrets)?;
    meowo_agent::fsutil::write_atomic_secure(path, &body).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 令牌里的零宽字符会原样进 Authorization 头，中转端一律 401，用户毫无线索——先洗掉。
/// 空值表示删除。
fn set_secret_entry(secrets: &mut SecretMap, agent: &str, secret: &str) {
    let cleaned = strip_invisible(secret);
    let value = cleaned.trim();
    if value.is_empty() {
        secrets.remove(agent);
    } else {
        secrets.insert(agent.to_string(), value.to_string());
    }
}

/// 真实写入入口：macOS 写 Keychain，其它平台写文件。
#[cfg(target_os = "macos")]
fn update_secret(agent: &str, secret: &str) -> Result<(), String> {
    // 必须把整个读-改-写包在同一把锁内（理由见 update_secret_at）。
    let _guard = RELAY_SECRETS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = secrets_path();
    // 读经由 read_secrets_at：遗留明文文件在此一并迁移进 Keychain。
    let mut secrets = read_secrets_at(&path);
    set_secret_entry(&mut secrets, agent, secret);
    write_secrets_keychain(&secrets)?;
    // 写库成功才删遗留文件：删早了一旦写库失败密钥就丢了。
    let _ = std::fs::remove_file(&path);
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn update_secret(agent: &str, secret: &str) -> Result<(), String> {
    update_secret_at(&secrets_path(), agent, secret)
}

// macOS 非测试构建不走文件后端，仅 Linux/Windows 与各平台单测使用。
#[cfg(any(not(target_os = "macos"), test))]
fn update_secret_at(path: &std::path::Path, agent: &str, secret: &str) -> Result<(), String> {
    // 必须把整个读-改-写包在同一把锁内；仅靠原子 rename 只能防半截文件，不能防两个调用方
    // 都基于旧快照写回而互相覆盖。
    let _guard = RELAY_SECRETS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut secrets = read_secrets_from(path);
    set_secret_entry(&mut secrets, agent, secret);
    write_secrets_to(path, &secrets)
}

/// 按任意键读加密存储里的一条（每家 agent 的环境变量值用 `agent-env/<id>/<名字>` 作键，
/// 与中转密钥共用一份存储，见 `agent_launch`）。
pub(crate) fn named_secret(key: &str) -> Option<String> {
    read_secrets().get(key).filter(|s| !s.is_empty()).cloned()
}

/// 写入或删除（空值）加密存储里的一条。
pub(crate) fn set_named_secret(key: &str, value: &str) -> Result<(), String> {
    crate::redact::remember(value);
    update_secret(key, value)
}

fn has_secret(id: &str) -> bool {
    read_secrets().get(id).is_some_and(|s| !s.is_empty())
}

fn secret(id: meowo_agent::AgentId) -> Option<String> {
    read_secrets()
        .get(id.as_str())
        .filter(|s| !s.is_empty())
        .cloned()
}

// 三条密钥命令一律 async + spawn_blocking：同步命令跑在主线程，而这几条都要读写
// relay-secrets.json（set 还要解析安装形态）——文件被杀软/同步盘拖住时会冻住消息泵。
/// 返回当前安装形态支持中转的插件密钥状态。
#[tauri::command]
pub(crate) async fn get_relay_secret_status() -> Result<BTreeMap<String, bool>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let secrets = read_secrets();
        supported_relay_plugins()
            .map(|id| {
                let id = id.id().as_str();
                (
                    id.to_string(),
                    secrets.get(id).is_some_and(|s| !s.is_empty()),
                )
            })
            .collect()
    })
    .await
    .map_err(|e| e.to_string())
}

/// 用户明确要求在本机设置页查看已保存密钥；仅通过本地 Tauri IPC 返回，不进入 Settings/日志。
///
/// 安全评审（S3）结论：**保留明文返回**。设置页把它回填进可编辑输入框（失焦即整值保存），
/// 用户靠肉眼核对令牌排查 401——改成掩码不但砍掉该能力，掩码值还会在失焦时被原样存回、
/// 直接写坏密钥。外泄前提是渲染层已被攻破 + 存在出网信道；后者已由 CSP 收紧
/// （img-src 不再放行任意 https）切断。后续若要进一步收紧，应连同前端改成
/// 「不回填、留空表示不变」，单改后端做不到。
///
/// 信任边界：密钥只出本地 Tauri IPC 这一条口——remote.rs 的远端命令桥已把本命令
/// （连同 set_relay_secret）列入黑名单，局域网/远程访问面拿不到；webview 进程本身在
/// 威胁模型内视为可信（它本来就代用户编辑这些值）。密钥落盘/入库见上方
/// 「密钥的 OS 级加密存储」一节。
#[tauri::command]
pub(crate) async fn get_relay_secrets() -> Result<BTreeMap<String, String>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let secrets = read_secrets();
        supported_relay_plugins()
            .map(|plugin| plugin.id().as_str())
            .filter_map(|id| secrets.get(id).map(|value| (id.to_string(), value.clone())))
            .collect()
    })
    .await
    .map_err(|e| e.to_string())
}

/// 空串表示删除。密钥不写日志、不进入 Settings，也不通过事件广播。
#[tauri::command]
pub(crate) async fn set_relay_secret(agent: String, secret: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let plugin = meowo_agent::by_id(&agent).ok_or_else(|| "未知 agent".to_string())?;
        let cap = plugin
            .relay()
            .ok_or_else(|| "该 agent 不支持 API 中转".to_string())?;
        let installation = plugin
            .resolve()
            .ok_or_else(|| "无法解析 agent 安装形态".to_string())?;
        if !cap.supports_variant(installation.variant_tag) {
            return Err("当前安装版本不支持 API 中转".into());
        }
        update_secret(&agent, &secret)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 渲染层要求的中转地址是否与已保存地址同源（scheme+host+port 全等）。
/// 任一侧解析失败（未保存过 / 非法 URL / 非 http 系的 opaque origin）一律 false——
/// 密钥宁可不发，也不发去没核对过的地方。路径允许不同：同源即同一中转服务。
pub(crate) fn same_relay_origin(saved: &str, requested: &str) -> bool {
    url::Url::parse(saved.trim())
        .ok()
        .zip(url::Url::parse(requested.trim()).ok())
        .is_some_and(|(saved, requested)| {
            // opaque origin（如 file:）互不相等，天然被拒；显式限定 http(s) 再加一道保险。
            matches!(saved.scheme(), "http" | "https") && saved.origin() == requested.origin()
        })
}

fn models_url(base_url: &str) -> Result<String, String> {
    validate_http_url(base_url)?;
    let base = base_url.trim().trim_end_matches('/');
    if base.ends_with("/models") {
        Ok(base.to_string())
    } else {
        Ok(format!("{base}/models"))
    }
}

fn model_ids(models: Vec<meowo_agent::RelayModel>) -> Vec<String> {
    models.into_iter().map(|model| model.id).collect()
}

/// 使用已保存的中转密钥查询兼容 `/models` 端点。密钥只在后端组装请求，不返回前端。
///
/// base_url 由渲染层传入，必须与**已落盘**的该 agent 中转地址同源（scheme+host+port）：
/// 不校验的话，被攻破的渲染层可以把已存密钥打包发往任意 host（GET /models 即带
/// Authorization），等于一条现成的密钥外泄信道。合法流程不受影响——设置页的地址字段
/// 即改即存，前端发来的一定是已保存的 rule.base_url。同源不成立时直接拒绝，
/// 也不发无密钥的裸请求（那是免费的 SSRF 探测面）。
#[tauri::command]
pub(crate) async fn list_relay_models(
    agent: String,
    base_url: String,
    protocol: String,
    auth: String,
) -> Result<Vec<String>, String> {
    let id = crate::agent_id(&agent).ok_or_else(|| "未知 agent".to_string())?;
    let saved_base_url = crate::settings::load_settings()
        .relay
        .per_agent
        .get(id.as_str())
        .map(|rule| rule.base_url.clone())
        .unwrap_or_default();
    if !same_relay_origin(&saved_base_url, &base_url) {
        return Err("中转地址与已保存的中转配置不一致，请先保存中转地址".into());
    }
    let plugin = meowo_agent::by_id(&agent).ok_or_else(|| "未知 agent".to_string())?;
    let cap = plugin
        .relay()
        .ok_or_else(|| "该 agent 不支持 API 中转".to_string())?;
    let installation = plugin
        .resolve()
        .ok_or_else(|| "无法解析 agent 安装形态".to_string())?;
    let ui = cap.ui();
    let config = meowo_agent::RelayConfig {
        base_url: &base_url,
        model: "",
        protocol: if protocol.is_empty() {
            ui.default_protocol
        } else {
            &protocol
        },
        auth: if auth.is_empty() {
            ui.default_auth
        } else {
            &auth
        },
        // 拉模型列表不需要附加环境变量；它们只随会话启动注入。
        env_options: &[],
        models: &[],
    };
    cap.validate(config, installation.variant_tag)?;
    let request = cap.model_request(config);
    let url = profile_models_url(&base_url, request.base_omits_v1, config.protocol)?;
    let key = secret(id).ok_or_else(|| "请先保存中转密钥".to_string())?;
    fetch_models(id, request, url, key).await.map(model_ids)
}

/// 用 API 账号的配置查模型列表。`secret` 是表单里正在填的密钥（新建账号时还没存）；
/// 为空则用该账号已存的密钥，此时地址必须与已存地址同源（理由同 [`list_relay_models`]）。
#[tauri::command]
pub(crate) async fn list_profile_api_models(
    provider: String,
    id: Option<String>,
    base_url: String,
    auth: String,
    protocol: Option<String>,
    secret: Option<String>,
) -> Result<Vec<String>, String> {
    list_profile_api_model_catalog(provider, id, base_url, auth, protocol, secret)
        .await
        .map(model_ids)
}

pub(crate) async fn list_profile_api_model_catalog(
    provider: String,
    id: Option<String>,
    base_url: String,
    auth: String,
    protocol: Option<String>,
    secret: Option<String>,
) -> Result<Vec<meowo_agent::RelayModel>, String> {
    let agent = crate::agent_id(&provider).ok_or_else(|| "未知 agent".to_string())?;
    let cap = api_profile_cap(&provider).ok_or_else(|| coded("relay/api-profile-unsupported", &provider))?;
    let typed = secret.map(|s| strip_invisible(&s).trim().to_string()).filter(|s| !s.is_empty());
    let key = match (typed, id.as_deref()) {
        (Some(key), _) => key,
        (None, Some(id)) => {
            let saved = crate::profile::api_of(&provider, id).map(|api| api.base_url).unwrap_or_default();
            if !same_relay_origin(&saved, &base_url) {
                return Err("中转地址与已保存的中转配置不一致，请先保存中转地址".into());
            }
            named_secret(&profile_secret_key(&provider, id)).ok_or_else(|| "请先保存中转密钥".to_string())?
        }
        (None, None) => return Err("请先保存中转密钥".into()),
    };
    let rule = ProfileApi { base_url: sanitize_relay_field(&base_url), auth, protocol: protocol.unwrap_or_default(), ..Default::default() }.as_rule();
    let config = relay_config_for(&rule, cap);
    let request = cap.model_request(config);
    let url = profile_models_url(&rule.base_url, request.base_omits_v1, config.protocol)?;
    fetch_models(agent, request, url, key).await
}

/// Anthropic 系的地址不带 `/v1`（Claude Code 自己会拼 `/v1/messages`），模型列表在 `/v1/models`。
fn profile_models_url(base_url: &str, omits_v1: bool, protocol: &str) -> Result<String, String> {
    let base = base_url.trim().trim_end_matches('/');
    if !omits_v1 || base.ends_with("/models") {
        return models_url(base);
    }
    if protocol != "genai" {
        return if base.ends_with("/v1") {
            models_url(base)
        } else {
            models_url(&format!("{base}/v1"))
        };
    }
    // 尊重地址里已有的版本段。根地址沿用旧行为补 `/v1`，需要 Gemini 原生
    // `/v1beta/models` 的中转应在 profile 地址中填写 `/v1beta`，避免把某个中转的
    // 版本约定强加给所有 GenAI 中转。
    if ["/v1beta", "/v1internal", "/v1"].iter().any(|suffix| base.ends_with(suffix)) {
        return models_url(base);
    }
    models_url(&format!("{base}/v1"))
}

async fn fetch_models(
    id: meowo_agent::AgentId,
    request: meowo_agent::RelayModelRequest,
    url: String,
    key: String,
) -> Result<Vec<meowo_agent::RelayModel>, String> {
    tauri::async_runtime::spawn_blocking(move || fetch_models_blocking(id, request, &url, &key))
        .await
        .map_err(|e| format!("查询模型失败：{e}"))?
}

fn fetch_models_blocking(
    id: meowo_agent::AgentId,
    request: meowo_agent::RelayModelRequest,
    url: &str,
    key: &str,
) -> Result<Vec<meowo_agent::RelayModel>, String> {
    use meowo_agent::{Body, HttpError, HttpRequest};
    {
        let mut headers = vec![("Accept", "application/json")];
        let authorization;
        if request.auth == meowo_agent::RelayModelAuth::ApiKey {
            headers.push(("x-api-key", key));
        } else {
            authorization = format!("Bearer {key}");
            headers.push(("Authorization", authorization.as_str()));
        }
        if request.anthropic_version {
            headers.push(("anthropic-version", "2023-06-01"));
        }
        let ports = crate::ports::HostPorts::for_agent(id);
        let body = ports
            .as_ports()
            .http
            .send(&HttpRequest {
                method: "GET",
                url,
                headers: &headers,
                body: Body::Empty,
                timeout: Duration::from_secs(15),
            })
            .map_err(|e| match e {
                HttpError::Status(code, body) => {
                    let body = body.replace(key, "<redacted>");
                    let detail = body.trim().chars().take(4000).collect::<String>();
                    if detail.is_empty() {
                        format!("中转返回 HTTP {code}")
                    } else {
                        format!("中转返回 HTTP {code}：{detail}")
                    }
                }
                HttpError::Transport(message) => format!("连接中转失败：{message}"),
            })?;
        parse_model_catalog(&body)
    }
}

/// API 账号所接中转站的模型列表，会话模型菜单与启动参数白名单用（同步、可在任意线程调）。
/// 登录账号、不支持账号级 API 的 agent、没存密钥 → None（调用方照旧用 CLI 的清单）；
/// 查询失败 → `Some(Err)`。按（账号、地址、协议、凭据类型、密钥）缓存：成功 10 分钟、失败 1 分钟内不重查——
/// 新建页、对话页、启动校验都会来问，不能每次都打一遍中转站。
fn profile_relay_models(agent: &str, profile: &str, api: &ProfileApi) -> Option<Result<Vec<meowo_agent::RelayModel>, String>> {
    // 键里带密钥的摘要（只在内存里）：换了密钥立刻重拉，不等缓存过期。
    type Key = (String, String, String, String, String, u64);
    type Cache = std::collections::HashMap<Key, (std::time::Instant, Result<Vec<meowo_agent::RelayModel>, String>)>;
    static CACHE: std::sync::Mutex<Option<Cache>> = std::sync::Mutex::new(None);

    let id = crate::agent_id(agent)?;
    let cap = api_profile_cap(agent)?;
    let key = named_secret(&profile_secret_key(agent, profile))?;
    let key_digest = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut hasher);
        hasher.finish()
    };
    let cache_key = (
        agent.to_owned(), profile.to_owned(), api.base_url.clone(),
        api.auth.clone(), api.protocol.clone(), key_digest,
    );
    let now = std::time::Instant::now();
    if let Some((at, result)) = CACHE.lock().ok().and_then(|c| c.as_ref().and_then(|m| m.get(&cache_key).cloned())) {
        let ttl = Duration::from_secs(if result.is_ok() { 600 } else { 60 });
        if now.duration_since(at) < ttl {
            return Some(result);
        }
    }
    let rule = api.as_rule();
    // 这里决定的是地址是否需要补协议版本段，与是否附带 Anthropic 请求头是两件事。
    // Antigravity 的 Gemini 原生接口常用 `/v1beta/models`，但其他 GenAI 中转可能约定
    // `/v1/models`，因此由 profile 地址中的版本段决定。
    // 路径错时拿不到 `gemini-…-high` 等档位变体，
    // 后续本机网关也就无法把 `reasoning_effort` 还原回中转实际模型名。
    let config = relay_config_for(&rule, cap);
    let request = cap.model_request(config);
    let result = profile_models_url(&rule.base_url, request.base_omits_v1, config.protocol)
        .and_then(|url| fetch_models_blocking(id, request, &url, &key));
    if let Ok(mut cache) = CACHE.lock() {
        cache.get_or_insert_with(Default::default).insert(cache_key, (now, result.clone()));
    }
    Some(result)
}

/// 合并到代理环境变量之后。返回值只交给终端启动器，不持久化、不打印。
pub(crate) fn launch_env(id: meowo_agent::AgentId) -> Vec<(String, String)> {
    let settings = crate::settings::load_settings();
    let Some(rule) = settings.relay.rule(id) else {
        return vec![];
    };
    let Some(key) = secret(id) else { return vec![] };
    meowo_agent::by_id(id.as_str())
        .and_then(|plugin| plugin.relay())
        .map_or_else(Vec::new, |cap| {
            cap.launch_env(relay_config_for(rule, cap), &key)
        })
}

/// Codex 用 CLI 的临时 `-c` 覆盖声明 provider，避免改写全局 config.toml。
/// Claude/Kimi 只需环境变量，argv 原样返回。
pub(crate) fn augment_argv(id: meowo_agent::AgentId, argv: Vec<String>) -> Vec<String> {
    let settings = crate::settings::load_settings();
    let Some(rule) = settings.relay.rule(id) else {
        return argv;
    };
    meowo_agent::by_id(id.as_str())
        .and_then(|plugin| plugin.relay())
        .map_or(argv.clone(), |cap| {
            cap.augment_argv(relay_config_for(rule, cap), has_secret(id.as_str()), argv)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_profile_models_url_adds_v1_only_for_anthropic() {
        // Claude 的地址不带 /v1（Claude Code 自己拼 /v1/messages），模型列表在 /v1/models。
        assert_eq!(profile_models_url("https://api.anthropic.com", true, "").unwrap(), "https://api.anthropic.com/v1/models");
        assert_eq!(profile_models_url("https://relay.example.com/v1/", true, "").unwrap(), "https://relay.example.com/v1/models");
        assert_eq!(profile_models_url("https://relay.example.com/v1", false, "").unwrap(), "https://relay.example.com/v1/models");
        assert_eq!(profile_models_url("https://relay.example.com", true, "genai").unwrap(), "https://relay.example.com/v1/models");
        assert_eq!(profile_models_url("https://relay.example.com/v1", true, "genai").unwrap(), "https://relay.example.com/v1/models");
        assert_eq!(profile_models_url("https://relay.example.com/v1beta", true, "genai").unwrap(), "https://relay.example.com/v1beta/models");
        assert!(profile_models_url("http://remote.example.com", true, "").is_err());
    }

    #[test]
    fn antigravity_gateway_model_list_uses_base_omits_v1_flag() {
        let cap = meowo_agent::by_id("antigravity").unwrap().relay().unwrap();
        let config = meowo_agent::RelayConfig {
            base_url: "https://relay.example.com",
            model: "gemini-4-neon-high",
            protocol: "openai",
            auth: "bearer",
            env_options: &[],
            models: &[],
        };
        let request = cap.model_request(config);
        assert!(!request.anthropic_version);
        assert!(request.base_omits_v1);
        assert_eq!(
            profile_models_url(config.base_url, request.base_omits_v1, config.protocol).unwrap(),
            "https://relay.example.com/v1/models"
        );
    }

    #[test]
    fn url_requires_http_and_host() {
        assert!(validate_http_url("https://relay.example/v1").is_ok());
        assert!(validate_http_url("http://127.0.0.1:4000").is_ok());
        assert!(validate_http_url("relay.example/v1").is_err());
        assert!(validate_http_url("socks5://relay.example").is_err());
    }

    /// http 是明文，Bearer/x-api-key 会随 /models 请求原样出门：仅放行回环地址
    /// （本地 relay 场景），非回环 http 一律拒绝且报错提示改用 https。
    #[test]
    fn http_is_only_allowed_on_loopback() {
        assert!(validate_http_url("http://127.0.0.1:4000").is_ok());
        assert!(validate_http_url("http://127.1:4000").is_ok()); // url 规范化为 127.0.0.1
        assert!(validate_http_url("http://localhost:8317/v1").is_ok());
        assert!(validate_http_url("http://LOCALHOST").is_ok());
        assert!(validate_http_url("http://[::1]:4000").is_ok());
        // 伪装回环的域名不是回环；内网/公网 IP 也不是。
        assert!(validate_http_url("http://127.0.0.1.evil.example").is_err());
        assert!(validate_http_url("http://192.168.1.10:4000").is_err());
        assert!(validate_http_url("http://10.0.0.2").is_err());
        let err = validate_http_url("http://relay.example/v1").unwrap_err();
        assert!(err.contains("https"), "报错应提示改用 https：{err}");
        // https 不受限。
        assert!(validate_http_url("https://relay.example/v1").is_ok());
    }

    /// 用户反馈：地址「明明是 https:// 开头」却报前缀错误——粘贴带入的零宽字符/全角冒号
    /// 在输入框里不可见。normalize 洗掉后应能通过校验并落盘干净值。
    #[test]
    fn pasted_invisible_and_fullwidth_chars_are_sanitized() {
        assert_eq!(
            sanitize_relay_field("\u{200B}https://relay.example/v1\u{FEFF}"),
            "https://relay.example/v1"
        );
        assert_eq!(
            sanitize_relay_field("https\u{FF1A}//relay.example"),
            "https://relay.example"
        );
        assert_eq!(sanitize_relay_field("\u{202A}model-x\u{202C}"), "model-x");
        let mut settings = RelaySettings::default();
        settings.per_agent.insert(
            "claude".into(),
            RelayRule {
                enabled: false,
                base_url: "\u{200B}https://relay.example/v1".into(),
                model: "\u{2060}model-x ".into(),
                ..RelayRule::default()
            },
        );
        settings.normalize();
        let rule = &settings.per_agent["claude"];
        assert_eq!(rule.base_url, "https://relay.example/v1");
        assert_eq!(rule.model, "model-x");
        assert!(validate_http_url(&rule.base_url).is_ok());
    }

    #[test]
    fn secret_invisible_chars_are_stripped_before_save() {
        let dir =
            std::env::temp_dir().join(format!("meowo-relay-secret-strip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("relay-secrets.json");
        update_secret_at(&path, "claude", "\u{FEFF}sk-abc\u{200B} ").unwrap();
        assert_eq!(
            read_secrets_from(&path).get("claude").map(String::as_str),
            Some("sk-abc")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 旧版明文 JSON 各平台都必须仍能读出（向后兼容）。Windows 读出即迁移重写为 DPAPI
    /// 信封、明文不再落盘；macOS 的「文件 → Keychain」迁移走真实 Keychain，无法在本进程
    /// 单测，仅编译期（cfg）覆盖。
    #[test]
    fn legacy_plaintext_secrets_file_is_migrated() {
        let dir =
            std::env::temp_dir().join(format!("meowo-relay-migrate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("relay-secrets.json");
        std::fs::write(&path, r#"{"claude":"sk-legacy","kimi":"kk-1"}"#).unwrap();
        let secrets = read_secrets_from(&path);
        assert_eq!(
            secrets.get("claude").map(String::as_str),
            Some("sk-legacy")
        );
        assert_eq!(secrets.get("kimi").map(String::as_str), Some("kk-1"));
        #[cfg(target_os = "windows")]
        {
            // 迁移后文件不得再含明文，且再读仍一致（走加密信封分支）。
            let raw = std::fs::read_to_string(&path).unwrap();
            assert!(!raw.contains("sk-legacy"), "迁移后明文残留：{raw}");
            let reread = read_secrets_from(&path);
            assert_eq!(reread.get("kimi").map(String::as_str), Some("kk-1"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Windows：落盘内容不得含明文密钥，读回一致（真实 DPAPI 往返）。
    #[cfg(target_os = "windows")]
    #[test]
    fn written_secrets_file_is_dpapi_encrypted() {
        let dir = std::env::temp_dir().join(format!("meowo-relay-dpapi-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("relay-secrets.json");
        update_secret_at(&path, "claude", "sk-roundtrip-1").unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("sk-roundtrip-1"), "落盘含明文：{raw}");
        assert!(raw.contains("\"v\":1"), "应为加密信封：{raw}");
        assert_eq!(
            read_secrets_from(&path).get("claude").map(String::as_str),
            Some("sk-roundtrip-1")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Windows：DPAPI 直接往返；篡改密文应解密失败，而不是产出乱码明文。
    #[cfg(target_os = "windows")]
    #[test]
    fn dpapi_roundtrip_and_tamper_fails() {
        let cipher = dpapi::protect(b"sk-test-123").unwrap();
        assert_ne!(cipher.as_slice(), b"sk-test-123");
        assert_eq!(dpapi::unprotect(&cipher).unwrap().as_slice(), b"sk-test-123");
        let mut tampered = cipher.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0xFF;
        assert!(dpapi::unprotect(&tampered).is_err());
    }

    /// S2：密钥只随「已保存中转配置的 origin」出门。host/端口/scheme 任一不同、
    /// 未保存过地址、任一侧非法都不放行；仅路径不同（同一服务的不同前缀）放行。
    #[test]
    fn relay_secret_only_travels_to_the_saved_origin() {
        assert!(same_relay_origin(
            "https://relay.example/v1",
            "https://relay.example/v1"
        ));
        assert!(same_relay_origin(
            "https://relay.example/v1",
            "https://relay.example/other/path"
        ));
        assert!(!same_relay_origin(
            "https://relay.example/v1",
            "https://evil.example/v1"
        ));
        assert!(!same_relay_origin(
            "https://relay.example/v1",
            "http://relay.example/v1" // 降级到明文也算换了地方
        ));
        assert!(!same_relay_origin(
            "https://relay.example/v1",
            "https://relay.example:8443/v1"
        ));
        assert!(!same_relay_origin("", "https://relay.example/v1"));
        assert!(!same_relay_origin("not-a-url", "https://relay.example/v1"));
        assert!(!same_relay_origin("file:///tmp/x", "file:///tmp/x"));
    }

    #[test]
    fn relay_catalog_preserves_capabilities_and_legacy_ids() {
        let models = parse_model_catalog(r#"{"data":[" z ", " ", "a",
            {"id":"a","displayName":"Alpha","supportedReasoningEfforts":[
                {"reasoningEffort":"low"},{"reasoningEffort":"high"},{"reasoningEffort":"high"}],
                "defaultReasoningEffort":"high"},
            {"id":"b","variants":{"high":{},"low":{},"off":{"disabled":true}},"default_effort":"max"},
            {"id":"c","supportsEffort":false,"efforts":["high"]}
        ]}"#).unwrap();
        assert_eq!(models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["a", "b", "c", "z"]);
        assert_eq!(models[0].label, "Alpha");
        assert_eq!(models[0].efforts, ["low", "high"]);
        assert_eq!(models[0].default_effort.as_deref(), Some("high"));
        assert_eq!(models[1].efforts, ["high", "low"]);
        assert!(models[1].default_effort.is_none());
        assert!(models[2].efforts.is_empty());
        let mut api: ProfileApi = serde_json::from_str(r#"{"models":["old"]}"#).unwrap();
        assert_eq!(api.models[0].id, "old");
        api.models = models;
        let saved = serde_json::to_value(&api).unwrap();
        assert_eq!(saved["models"][0], "a");
        assert_eq!(serde_json::from_value::<ProfileApi>(saved).unwrap(), api);
    }

    #[test]
    fn relay_catalog_reads_kap_and_claude_shapes() {
        let models = parse_model_catalog(r#"{"items":[
            {"model":"kimi","display_name":"Kimi","support_efforts":["low","high"]},
            {"value":"opus","supportedEffortLevels":["low", "max"]}]}"#).unwrap();
        assert_eq!(models[0].efforts, ["low", "high"]);
        assert_eq!(models[1].efforts, ["low", "max"]);
    }

    #[test]
    fn models_endpoint_and_common_response_shapes() {
        assert_eq!(
            models_url("https://relay.example/v1/").unwrap(),
            "https://relay.example/v1/models"
        );
        assert_eq!(
            models_url("https://relay.example/v1/models").unwrap(),
            "https://relay.example/v1/models"
        );
        assert_eq!(
            model_ids(parse_model_catalog(r#"{"data":[{"id":"z"},{"id":"a"}]}"#).unwrap()),
            vec!["a", "z"]
        );
        assert_eq!(
            model_ids(parse_model_catalog(r#"{"models":[{"name":"model-a"},"model-b"]}"#).unwrap()),
            vec!["model-a", "model-b"]
        );
        assert!(parse_model_catalog(r#"{"data":[]}"#).is_err());
    }

    #[test]
    fn disabled_rules_do_not_require_fields() {
        let mut settings = RelaySettings::default();
        settings
            .per_agent
            .insert("claude".into(), RelayRule::default());
        assert!(settings.validate().is_ok());
    }

    #[test]
    fn enabled_rule_without_secret_is_not_effective() {
        let mut settings = RelaySettings::default();
        settings.per_agent.insert(
            "claude".into(),
            RelayRule {
                enabled: true,
                ..RelayRule::default()
            },
        );
        assert!(settings
            .rule_with_secret(meowo_agent::AgentId::new("claude"), false)
            .is_none());
    }

    #[test]
    fn empty_protocol_and_auth_use_plugin_defaults() {
        let rule = RelayRule::default();
        let kimi = meowo_agent::by_id("kimi").unwrap().relay().unwrap();
        let config = relay_config_for(&rule, kimi);
        assert_eq!(config.protocol, "kimi");
        assert_eq!(config.auth, "bearer");
    }

    #[test]
    fn claude_header_kind_and_kimi_protocol_are_explicit() {
        let mut rule = RelayRule {
            enabled: true,
            base_url: "https://relay.example/v1/".into(),
            model: "model-x".into(),
            protocol: "anthropic".into(),
            auth: "api_key".into(),
            env_options: Vec::new(),
        };
        let claude = meowo_agent::by_id("claude").unwrap().relay().unwrap();
        assert_eq!(
            claude.launch_env(relay_config_for(&rule, claude), "secret"),
            vec![
                (
                    "ANTHROPIC_BASE_URL".into(),
                    "https://relay.example/v1".into()
                ),
                ("ANTHROPIC_API_KEY".into(), "secret".into()),
            ]
        );
        rule.auth = "bearer".into();
        assert_eq!(
            claude.launch_env(relay_config_for(&rule, claude), "secret")[1].0,
            "ANTHROPIC_AUTH_TOKEN"
        );
        let kimi = meowo_agent::by_id("kimi").unwrap().relay().unwrap();
        let kimi_env = kimi.launch_env(relay_config_for(&rule, kimi), "secret");
        assert!(kimi_env.contains(&("KIMI_MODEL_PROVIDER_TYPE".into(), "anthropic".into())));
        assert!(kimi_env.contains(&("KIMI_MODEL_NAME".into(), "model-x".into())));
    }

    /// claude 的两个附加环境变量：勾选才注入，未声明的 id 被忽略；其它 agent 没有可选项，
    /// 即使规则里带了 id（用户手工改过设置文件）也什么都不会注入。
    #[test]
    fn claude_env_options_are_injected_only_when_selected() {
        let mut rule = RelayRule {
            enabled: true,
            base_url: "https://relay.example/v1".into(),
            model: "model-x".into(),
            protocol: String::new(),
            auth: "bearer".into(),
            env_options: vec![
                "disable_nonessential_traffic".into(),
                "bogus_id".into(), // 未声明：validate 会拒，launch_env 也必须忽略
            ],
        };
        let claude = meowo_agent::by_id("claude").unwrap().relay().unwrap();
        // 未声明的 id 在保存校验阶段就被拦下。
        assert!(claude
            .validate(relay_config_for(&rule, claude), "stable")
            .is_err());
        let env = claude.launch_env(relay_config_for(&rule, claude), "secret");
        assert!(env.contains(&(
            "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC".into(),
            "1".into()
        )));
        assert!(!env
            .iter()
            .any(|(k, _)| k == "CLAUDE_CODE_ATTRIBUTION_HEADER"));
        assert!(!env.iter().any(|(k, _)| k.starts_with("BOGUS")));

        rule.env_options = vec!["no_attribution_header".into()];
        assert!(claude
            .validate(relay_config_for(&rule, claude), "stable")
            .is_ok());
        let env = claude.launch_env(relay_config_for(&rule, claude), "secret");
        assert!(env.contains(&("CLAUDE_CODE_ATTRIBUTION_HEADER".into(), "0".into())));
        assert!(!env
            .iter()
            .any(|(k, _)| k == "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC"));

        let kimi = meowo_agent::by_id("kimi").unwrap().relay().unwrap();
        let kimi_env = kimi.launch_env(relay_config_for(&rule, kimi), "secret");
        assert!(!kimi_env.iter().any(|(k, _)| k.starts_with("CLAUDE_CODE_")));
    }

    #[test]
    fn codex_uses_ephemeral_responses_provider() {
        let rule = RelayRule {
            enabled: true,
            base_url: "https://relay.example/v1".into(),
            model: "gpt-relay".into(),
            protocol: String::new(),
            auth: "bearer".into(),
            env_options: Vec::new(),
        };
        let codex = meowo_agent::by_id("codex").unwrap().relay().unwrap();
        let argv = codex.augment_argv(relay_config_for(&rule, codex), true, vec!["codex".into()]);
        assert_eq!(argv[0], "codex");
        assert!(argv.iter().any(|a| a == "model_provider=\"meowo-relay\""));
        assert!(argv
            .iter()
            .any(|a| a == "model_providers.meowo-relay.wire_api=\"responses\""));
        assert!(argv.iter().any(|a| a == "model=\"gpt-relay\""));
    }

    #[test]
    fn concurrent_secret_updates_keep_every_agent_entry() {
        let dir = std::env::temp_dir().join(format!("meowo-relay-secrets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = std::sync::Arc::new(dir.join("relay-secrets.json"));
        let mut writers = Vec::new();
        for index in 0..8 {
            let path = path.clone();
            writers.push(std::thread::spawn(move || {
                update_secret_at(&path, &format!("agent-{index}"), &format!("secret-{index}"))
                    .unwrap();
            }));
        }
        for writer in writers {
            writer.join().unwrap();
        }
        let saved = read_secrets_from(&path);
        for index in 0..8 {
            assert_eq!(
                saved.get(&format!("agent-{index}")).map(String::as_str),
                Some(format!("secret-{index}").as_str())
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

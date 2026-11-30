//! OpenCode 的账号能力：**只读本地登录态，不查用量**。
//!
//! # opencode 没有「账号」，只有「一组已连接的 provider」
//!
//! 这是它与另四家的根本不同，也决定了这里能做什么、不能做什么（结论均来自 1.17.20 源码
//! `packages/opencode/src/auth/index.ts`）：
//!
//! - `auth.json` 就是一张 `{providerID: 凭据}` 的表，凭据按 `type` 三选一：
//!   `oauth` / `api` / `wellknown`。
//! - **同一个 provider 只能有一份凭据**——`set()` 是 `{...data, [id]: info}`，后写覆盖先写
//!   （官方测试直接断言了这点）。所以「两个 Anthropic 账号」在 auth 层无从表达。
//! - **没有「当前活跃账号」**。auth.json 里没有任何 active/current 字段；用哪份凭据由你选的
//!   **model** 隐式决定（选 `anthropic/claude-*` 就取 anthropic 那条）。
//!
//! 所以「登录 opencode」这句话本身就不成立，UI 上能诚实表达的只有**连了哪几家 provider**——
//! 这恰好等价于 `opencode auth list` 的输出，我们给不出比 CLI 更多的信息。切换账号之类的 UI
//! 不要做：那个概念在 provider 层不存在。
//!
//! # 登录态的判据不止 auth.json
//!
//! opencode 有两条旁路，只读文件会把这些用户**误判成「未登录」**（而他们明明能正常用）：
//!
//! - `OPENCODE_AUTH_CONTENT`：整个 auth.json 的内容可由这个环境变量提供，命中时 opencode
//!   **根本不读文件**。
//! - provider 自己的环境变量（`ANTHROPIC_API_KEY` 等）——`opencode auth list` 自己就为此单列了
//!   一段 `Environment`。这条**尚未覆盖**，见 `has_env_provider_key` 上的说明。
//!
//! 凭据路径走 [`CredentialSource::HomeFile`](crate::auth::CredentialSource)：auth.json 在 opencode
//! 的**数据**目录（`~/.local/share/opencode`），而我们的 `data_dir` 是它的**配置**目录
//! （`~/.config/opencode`，插件得落在那儿）——两者不是一回事。
//!
//! **用量只有 OpenCode Go 一家**：opencode 是个壳，额度大多归背后的 provider 管。例外是 opencode
//! 自家的 Go 订阅——auth.json 里存了 `opencode-go` 的 API key，就能查 `opencode.ai/zen/go/v1/usage`
//! （照 Orca `opencode-go-usage-api.ts`）。没有这把 key 的用户照旧「不支持用量」。

use serde_json::Value;

use crate::account::{
    classify_usage_http_error, Account, AccountCap, ProviderUsage, UsageKind, UsageLane, USAGE_EXPIRED,
    USAGE_UNSUPPORTED,
};
use crate::ports::{Body, HttpError, HttpRequest, Ports};
use crate::variant::Installation;

/// 整份 auth.json 可由它提供；命中时 opencode 根本不读文件（源码 `Auth.all()` 的第一分支）。
const AUTH_CONTENT_VAR: &str = "OPENCODE_AUTH_CONTENT";

pub static ACCOUNT: OpencodeAccount = OpencodeAccount;

pub struct OpencodeAccount;

impl AccountCap for OpencodeAccount {
    fn account(&self, inst: &Installation, _ports: &Ports) -> Option<Account> {
        // 环境变量整体覆盖文件——与 opencode 自己的取值顺序一致（它命中这条时压根不读文件）。
        //
        // 注意它是**进程级**的：多账号（profile）下每个 profile 有自己的 auth.json，而这个变量
        // 一旦设了就盖住所有 profile。这与 opencode 自身的行为一致（它也只认这一份），如实反映即可。
        let text = auth_text(inst)?;
        let label = connected_providers(&text)?;
        Some(Account {
            // auth.json 里只有 provider 凭据，没有任何身份信息（`opencode auth list` 同样只给
            // provider 名 + 类型，给不出邮箱）。
            email: None,
            display_name: None,
            organization: None,
            plan: None,
            // 「连了哪几家 provider」是这张卡片上唯一有信息量的东西。
            login_label: Some(label),
            login_expired: false,
        })
    }

    /// 只有 OpenCode Go 订阅能查（见模块说明）。失败分类照 Orca `classifyFailure`：
    /// `EntitlementError` 是没订阅，按「不支持」处理，状态条不显示这一格；`AuthError` / 401 是 key 失效。
    fn fetch_usage(&self, inst: &Installation, ports: &Ports) -> Result<ProviderUsage, String> {
        let key = go_api_key(inst).ok_or(USAGE_UNSUPPORTED)?;
        let bearer = format!("Bearer {key}");
        let request = HttpRequest {
            method: "GET",
            url: GO_USAGE_URL,
            headers: &[("Authorization", bearer.as_str()), ("Accept", "application/json")],
            body: Body::Empty,
            timeout: std::time::Duration::from_secs(15),
        };
        match ports.http.send(&request) {
            Ok(text) => parse_go_usage(&text).ok_or_else(|| "OpenCode Go 用量回执解析失败".to_string()),
            Err(HttpError::Status(status, body)) => Err(match error_type(&body).as_deref() {
                Some("EntitlementError") => USAGE_UNSUPPORTED.to_string(),
                Some("AuthError") => USAGE_EXPIRED.to_string(),
                _ if status == 401 => USAGE_EXPIRED.to_string(),
                // 裸 403 可能是边缘节点拦截，不代表 key 失效（Orca 同样不把它当 AuthError）。
                _ if status == 403 => crate::account::USAGE_SERVER.to_string(),
                _ => classify_usage_http_error(&HttpError::Status(status, body)),
            }),
            Err(e) => Err(classify_usage_http_error(&e)),
        }
    }

    fn usage_supported(&self, inst: &Installation, _ports: &Ports) -> bool {
        go_api_key(inst).is_some()
    }
}

const GO_USAGE_URL: &str = "https://opencode.ai/zen/go/v1/usage";

/// auth.json 的文本：环境变量整体覆盖文件，与 opencode 自己的取值顺序一致。
fn auth_text(inst: &Installation) -> Option<String> {
    match std::env::var(AUTH_CONTENT_VAR) {
        Ok(v) if !v.trim().is_empty() => Some(v),
        _ => std::fs::read_to_string(inst.credentials_path()?).ok(),
    }
}

/// auth.json 里 `opencode-go` 条目的 API key（`/connect` 选 OpenCode Go 后写入，`type` 为 `api`）。
fn go_api_key(inst: &Installation) -> Option<String> {
    let root: Value = serde_json::from_str(&auth_text(inst)?).ok()?;
    let entry = root.get("opencode-go")?;
    if entry.get("type").and_then(Value::as_str) != Some("api") {
        return None;
    }
    let key = entry.get("key")?.as_str()?.trim();
    (!key.is_empty()).then(|| key.to_string())
}

fn error_type(body: &str) -> Option<String> {
    let v: Value = serde_json::from_str(body).ok()?;
    Some(v.pointer("/error/type")?.as_str()?.to_string())
}

/// `{usage:{rolling,weekly,monthly}}`，每格 `{percent, resetsAt(ISO)}`。rolling 是 5 小时滚动窗。
/// 照 Orca `parseOpenCodeGoUsageApiPayload`：rolling 和 weekly 缺一个就当回执无效。
/// monthly 先不显示：Meowo 的泳道种类里没有「月」，硬塞成别的种类会标错名字。
fn parse_go_usage(text: &str) -> Option<ProviderUsage> {
    let root: Value = serde_json::from_str(text).ok()?;
    let usage = root.get("usage")?;
    let lane = |key: &str, kind: UsageKind| -> Option<UsageLane> {
        let meter = usage.get(key)?;
        let percent = meter.get("percent")?.as_f64()?;
        Some(UsageLane {
            kind,
            used_pct: Some(percent.clamp(0.0, 100.0)),
            used: None,
            limit: None,
            unit: Some("percent".into()),
            resets_at: meter.get("resetsAt").and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from),
            label: None,
        })
    };
    Some(ProviderUsage {
        lanes: vec![lane("rolling", UsageKind::FiveHour)?, lane("weekly", UsageKind::Weekly)?],
        note: None,
        plan: Some("Go".into()),
    })
}

/// opencode 的 provider id → 给人看的展示名。取自 opencode 的 provider 注册表（models.dev）里
/// 常见的几家。
///
/// **未知 id 原样返回**——这既兜住新出现的 provider，也兜住 `wellknown` 类型那种「键是一段 URL」
/// 的情形（源码 `auth.set(url, …)`）：那串 URL 正是用户在 `opencode auth list` 里看到的，照原样显示
/// 就对。
fn provider_label(id: &str) -> String {
    match id {
        "anthropic" => "Anthropic",
        "openai" => "OpenAI",
        "github-copilot" => "GitHub Copilot",
        "github-models" => "GitHub Models",
        "google" => "Google",
        "google-vertex" => "Google Vertex",
        "azure" => "Azure",
        "amazon-bedrock" => "Amazon Bedrock",
        "openrouter" => "OpenRouter",
        "deepseek" => "DeepSeek",
        "groq" => "Groq",
        "mistral" => "Mistral",
        "xai" => "xAI",
        "cerebras" => "Cerebras",
        "fireworks" => "Fireworks",
        "togetherai" => "Together AI",
        "huggingface" => "Hugging Face",
        "vercel" => "Vercel",
        "opencode" => "opencode",
        other => return other.to_string(),
    }
    .to_string()
}

/// auth.json 的文本 → 「连了哪几家 provider」的展示串（如 `Anthropic, OpenAI`）。
/// 一家都没连（`{}`、空文本、坏 JSON）→ None，即「未登录」。
///
/// 只列 provider 名、**不带登录类型**（`oauth`/`api`）：类型对绝大多数人是噪音，卡片要的是
/// 「连了谁」。连了多家就逗号拼起来——这正是 opencode 里「一个账号登了多个 provider」的样子。
fn connected_providers(text: &str) -> Option<String> {
    let root: Value = serde_json::from_str(text).ok()?;
    // `opencode auth logout` 会把它清成 `{}`——空对象是「登出了」，不是「登录了但没信息」。
    let map = root.as_object().filter(|m| !m.is_empty())?;

    let label = map
        .keys()
        .map(|id| provider_label(id))
        .collect::<Vec<_>>()
        .join(", ");
    Some(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_or_broken_auth_json_is_not_logged_in() {
        // logout 之后就是这个形状——不能当成「已登录」。
        assert_eq!(connected_providers("{}"), None);
        assert_eq!(connected_providers(""), None);
        assert_eq!(connected_providers("not json"), None);
        // 顶层不是对象 → 不认。
        assert_eq!(connected_providers("[]"), None);
    }

    /// 「多账号」在 opencode 其实是「多 provider」——同一 provider 只能有一份凭据（后写覆盖），
    /// 也没有「活跃账号」。所以卡片上诚实的表达就是把连上的几家都列出来，用友好名、不带登录类型。
    #[test]
    fn connected_providers_are_listed_by_friendly_name() {
        // 单家：id → 友好名，不带 (oauth)/(api) 后缀。
        assert_eq!(
            connected_providers(r#"{"github-copilot":{"type":"oauth"}}"#).as_deref(),
            Some("GitHub Copilot")
        );

        // 连了多家就都列出来（serde_json 的 Map 默认按键排序，故次序稳定）。
        let label =
            connected_providers(r#"{"openai":{"type":"api"},"anthropic":{"type":"oauth"}}"#)
                .unwrap();
        assert_eq!(label, "Anthropic, OpenAI");

        // 未知 provider（含 wellknown 那种 URL 键）原样展示——那正是 `auth list` 里看到的。
        assert_eq!(
            connected_providers(r#"{"https://x.dev":{"type":"wellknown"}}"#).as_deref(),
            Some("https://x.dev")
        );
        assert_eq!(
            connected_providers(r#"{"some-new-provider":{"type":"oauth"}}"#).as_deref(),
            Some("some-new-provider")
        );

        // type 缺失（schema 漂移）→ 依然算已连接，绝不因此判成「未连接」。
        assert_eq!(
            connected_providers(r#"{"anthropic":{}}"#).as_deref(),
            Some("Anthropic")
        );
    }

    /// 环境变量整体覆盖文件——与 opencode 自己的取值顺序一致。只读文件的话，这类用户
    /// （容器 / CI / 用 env 注入凭据的）会被误判成「未登录」，而他们明明能正常用。
    #[test]
    fn auth_content_env_var_overrides_the_file() {
        let _env = crate::env_guard();
        std::env::set_var(AUTH_CONTENT_VAR, r#"{"anthropic":{"type":"oauth"}}"#);
        let ports = Ports {
            http: &crate::ports::test_doubles::NoHttp,
            keychain: &crate::ports::NoKeychain,
            local_cli: &crate::ports::NoLocalCli,
        };
        // 本机 auth.json 大概率不存在，但环境变量提供了内容 → 仍算已连接。
        let inst = crate::by_id("opencode")
            .unwrap()
            .resolve()
            .expect("总能推出默认落点");
        let acc = ACCOUNT
            .account(&inst, &ports)
            .expect("环境变量提供了凭据 → 应算已登录");
        assert_eq!(acc.login_label.as_deref(), Some("Anthropic"));

        // 空串不算数（设了但没值）。
        std::env::set_var(AUTH_CONTENT_VAR, "");
        // 此时回退读文件；本机没有该文件就是 None，有则不为空——两种都合法，只要不 panic。
        let _ = ACCOUNT.account(&inst, &ports);
    }

    /// 没有 Go key 的用户：如实回 UNSUPPORTED，且不联网（NoHttp 会在任何请求上 panic）。
    #[test]
    fn usage_is_unsupported_without_go_key() {
        use crate::ports::test_doubles::NoHttp;
        let _env = crate::env_guard();
        std::env::set_var(AUTH_CONTENT_VAR, r#"{"anthropic":{"type":"oauth"}}"#);
        let ports = Ports {
            http: &NoHttp,
            keychain: &crate::ports::NoKeychain,
            local_cli: &crate::ports::NoLocalCli,
        };
        let inst = crate::by_id("opencode").unwrap().resolve().expect("总能推出默认落点");
        assert!(!ACCOUNT.usage_supported(&inst, &ports));
        assert_eq!(ACCOUNT.fetch_usage(&inst, &ports).unwrap_err(), USAGE_UNSUPPORTED);
        std::env::remove_var(AUTH_CONTENT_VAR);
    }

    /// 有 Go key：带 Bearer 查 Go 用量；没订阅回「不支持」，key 失效回「过期」。
    #[test]
    fn go_usage_is_fetched_with_the_go_key() {
        use crate::ports::{HttpPort, HttpRequest};
        use std::sync::Mutex;
        struct Http(Mutex<Vec<String>>, Result<String, (u16, String)>);
        impl HttpPort for Http {
            fn send(&self, req: &HttpRequest) -> Result<String, HttpError> {
                let auth = req.headers.iter().find(|(k, _)| *k == "Authorization").map(|(_, v)| v.to_string());
                self.0.lock().unwrap().push(format!("{} {}", req.url, auth.unwrap_or_default()));
                self.1.clone().map_err(|(code, body)| HttpError::Status(code, body))
            }
            fn download(&self, _: &str, _: &std::path::Path, _: std::time::Duration, _: &mut dyn FnMut(u64, Option<u64>)) -> Result<u64, HttpError> {
                unreachable!()
            }
        }
        let _env = crate::env_guard();
        std::env::set_var(AUTH_CONTENT_VAR, r#"{"opencode-go":{"type":"api","key":" go-key "}}"#);
        let inst = crate::by_id("opencode").unwrap().resolve().expect("总能推出默认落点");
        let body = r#"{"usage":{"rolling":{"percent":12.5,"resetsAt":"2026-11-27T00:00:00.000Z"},"weekly":{"percent":40,"resetsAt":"2026-12-01T00:00:00.000Z"},"monthly":{"percent":7}}}"#;
        let ok = Http(Mutex::new(vec![]), Ok(body.into()));
        let ports = Ports { http: &ok, keychain: &crate::ports::NoKeychain, local_cli: &crate::ports::NoLocalCli };
        assert!(ACCOUNT.usage_supported(&inst, &ports));
        let usage = ACCOUNT.fetch_usage(&inst, &ports).unwrap();
        let kinds: Vec<_> = usage.lanes.iter().map(|l| (l.kind, l.used_pct)).collect();
        assert_eq!(kinds, [(UsageKind::FiveHour, Some(12.5)), (UsageKind::Weekly, Some(40.0))]);
        assert_eq!(usage.lanes[0].resets_at.as_deref(), Some("2026-11-27T00:00:00.000Z"));
        assert_eq!(ok.0.lock().unwrap().as_slice(), [format!("{GO_USAGE_URL} Bearer go-key")]);

        let entitlement = r#"{"type":"error","error":{"type":"EntitlementError"}}"#;
        let no_sub = Http(Mutex::new(vec![]), Err((403, entitlement.into())));
        let ports = Ports { http: &no_sub, keychain: &crate::ports::NoKeychain, local_cli: &crate::ports::NoLocalCli };
        assert_eq!(ACCOUNT.fetch_usage(&inst, &ports).unwrap_err(), USAGE_UNSUPPORTED);
        let edge = Http(Mutex::new(vec![]), Err((403, "<html>denied</html>".into())));
        let ports = Ports { http: &edge, keychain: &crate::ports::NoKeychain, local_cli: &crate::ports::NoLocalCli };
        assert_ne!(ACCOUNT.fetch_usage(&inst, &ports).unwrap_err(), USAGE_EXPIRED);
        let bad_key = Http(Mutex::new(vec![]), Err((401, String::new())));
        let ports = Ports { http: &bad_key, keychain: &crate::ports::NoKeychain, local_cli: &crate::ports::NoLocalCli };
        assert_eq!(ACCOUNT.fetch_usage(&inst, &ports).unwrap_err(), USAGE_EXPIRED);
        // 只缺 weekly 的回执不认（Orca 同样要求 rolling 和 weekly 都在）。
        assert!(parse_go_usage(r#"{"usage":{"rolling":{"percent":1}}}"#).is_none());
        std::env::remove_var(AUTH_CONTENT_VAR);
    }
}

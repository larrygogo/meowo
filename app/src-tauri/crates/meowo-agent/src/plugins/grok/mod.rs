//! grok（xAI Grok CLI，命令 `grok`）插件。登录与 API 账号各用独立的 GROK_HOME。
//!
//! 终端会话照旧：不接 hook（grok 没有 Claude 形状的 hook 配置），会话行由宿主在拉起托管终端时自己建，
//! 状态靠 CLI 自报。
//!
//! - **ACP**：`grok agent --no-leader stdio`（1.0.106 `grok agent --help`）。实测（隔离 GROK_HOME，未登录）
//!   initialize 声明 `loadSession`、`sessionCapabilities.{list,resume,close}`，模型清单在
//!   `_meta.modelState`；`session/new` 未登录回 ACP 的 -32000 Authentication required，宿主据此提示未登录。
//! - **会话存储**：`~/.grok/sessions/<URL 编码的 cwd>/<UUIDv7>/updates.jsonl`，与终端同一处、同一套 id
//!   （官方文档 17-sessions.md）。未登录取不到非空样本，还没写解析：对话会话的内容走 Meowo 自己的对话日志，
//!   用 crate 级的 [`crate::journal_only`] 桩。

mod account;
mod relay;

use crate::{
    id::{self, AgentId},
    launch::{LaunchCandidate, LaunchSpec, Root},
    registry::AgentPlugin,
    variant::{DataDirSpec, Variant},
};

static LAUNCH: LaunchSpec = LaunchSpec {
    stem: crate::catalog::GROK.detect_cmd,
    candidates: &[
        // 官方安装脚本的托管位置（本机 1.0.106：`~/.grok/bin/grok.exe`，真实 ~/.grok 只读确认）。
        LaunchCandidate::Exe {
            root: Root::Home,
            sub: ".grok/bin",
        },
        LaunchCandidate::OnPath,
    ],
};

static VARIANTS: [Variant; 1] = [Variant {
    tag: "stable",
    data_dir: DataDirSpec {
        // 数据目录可由 GROK_HOME 改（隔离目录实测：sessions/、logs/、config.toml 都跟着搬）。
        env: Some("GROK_HOME"),
        env_suffix: "",
        candidates: &[".grok"],
    },
    hooks: &crate::catalog::NO_HOOKS,
    auth: Some(&account::AUTH),
    launch: &LAUNCH,
    preflight_trust: true,
}];

pub struct Grok;

/// 对话界面：`grok agent --no-leader stdio`。
/// - `--no-leader`：不连用户自己开着的 Grok 共享后台（leader），对话进程各管各的（`grok agent --help`）。
///   它是 `agent` 的参数，必须在 `stdio` 之前：`stdio` 子命令只收 `--debug`、`--leader-socket`。
/// - `GROK_DISABLE_AUTOUPDATER=1`：stdio agent 从托管安装（`$GROK_HOME/bin/grok`，正是 Meowo 拉起的那个）
///   启动时会后台自更新，关掉，免得会话中途换二进制（官方文档的环境变量表）。
/// - 最低版本不设：只实测过 1.0.106，没有更早版本缺 ACP 的依据；读不出版本时宿主本来就放行。
/// - 权限档不声明 mode：未登录拿不到 `session/new` 的 `modes`，档名没有取证。完全访问的 `--always-approve`
///   同样是 `agent` 的参数，宿主把 `full_access_args` 接在 `stdio` 之后会被拒（实测 unexpected argument），
///   所以也不声明；没有权限栏时对话按 grok 默认（每次都问）走。
/// - 方言先用通用规则。
static ACP: crate::acp::AcpLaunchSpec = crate::acp::AcpLaunchSpec {
    args: &["agent", "--no-leader", "stdio"],
    env: &[("GROK_DISABLE_AUTOUPDATER", "1")],
    min_version: "",
    modes: crate::acp::AcpModes {
        ask: None,
        accept_edits: None,
        auto: None,
        full_access: None,
    },
    full_access_args: &[],
    full_access_answers_requests: false,
    extra_client_capabilities: "",
    withheld_commands: &[],
    plan_option: None,
    dialect: crate::acp::AcpDialect::Generic,
};

impl AgentPlugin for Grok {
    fn id(&self) -> AgentId {
        id::GROK
    }
    fn variants(&self) -> &'static [Variant] {
        &VARIANTS
    }
    fn account(&self) -> Option<&'static dyn crate::account::AccountCap> {
        Some(&Grok)
    }
    fn profile(&self) -> Option<&'static crate::profile::ProfileSpec> {
        Some(&account::PROFILE)
    }
    fn relay(&self) -> Option<&'static dyn crate::RelayCap> {
        Some(&Grok)
    }
    fn acp(&self) -> Option<&'static crate::acp::AcpLaunchSpec> {
        Some(&ACP)
    }

    /// 对话界面里的提问（ACP `elicitation/create` 表单）由宿主做成提问卡（acp/session.rs），
    /// 走 broker 的提问通道作答；不声明时卡片能看不能答。终端会话不经这条路。
    fn broker_question(&self) -> Option<&'static crate::caps::BrokerQuestionCap> {
        Some(&crate::caps::BrokerQuestionCap)
    }

    /// 会话存储的解析还没写（见模块说明），对话页内容全靠对话日志。
    fn telemetry(&self) -> Option<&'static dyn crate::caps::TelemetryCap> {
        Some(&crate::journal_only::TELEMETRY)
    }
    /// 没有 hook 也没有会话文件可读，上下文占用拿不到，如实标「不支持」。
    fn provides_context(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grok_exposes_login_and_api_accounts_without_migrating_sessions() {
        let d = crate::descriptor::AgentDescriptor::of(&Grok);
        assert!(d.supports_account && d.supports_login && d.supports_logout);
        assert!(d.supports_profiles && d.supports_api_profiles && d.relay.is_some());
        assert!(Grok.cross_account_session().is_none());
    }

    #[test]
    fn grok_reads_only_the_selected_login_and_recognizes_logout() {
        use crate::ports::{test_doubles::NoHttp, NoKeychain, NoLocalCli, Ports};
        let ports = Ports {
            http: &NoHttp,
            keychain: &NoKeychain,
            local_cli: &NoLocalCli,
        };
        let cap = Grok.account().unwrap();
        let root = std::env::temp_dir().join(format!("meowo-grok-profile-{}", std::process::id()));
        let a = Grok.installation_for_profile(&root.join("a")).unwrap();
        let b = Grok.installation_for_profile(&root.join("b")).unwrap();
        assert_eq!(
            a.profile_env(),
            vec![("GROK_HOME".into(), root.join("a").to_string_lossy().into_owned())]
        );
        assert_eq!(a.credentials_path(), Some(root.join("a/auth.json")));
        std::fs::create_dir_all(&a.data_dir).unwrap();
        let path = a.credentials_path().unwrap();
        for bad in ["{", "{}", r#"{"client":{"email":"old@example.com","key":" "}}"#] {
            std::fs::write(&path, bad).unwrap();
            assert!(cap.account(&a, &ports).is_none());
        }
        std::fs::write(
            &path,
            r#"{"https://auth.x.ai::client":{"key":"test-secret","email":"me@example.com","auth_mode":"external"}}"#,
        )
        .unwrap();
        let account = cap.account(&a, &ports).unwrap();
        assert_eq!(account.email.as_deref(), Some("me@example.com"));
        assert!(!serde_json::to_string(&account).unwrap().contains("test-secret"));
        assert!(!cap.usage_supported(&a, &ports));
        assert!(cap.account(&b, &ports).is_none());
        std::fs::write(
            &path,
            r#"{"https://auth.x.ai::client":{"key":"test-secret","email":null}}"#,
        )
        .unwrap();
        assert!(cap.account(&a, &ports).is_some());
        std::fs::write(&path, "{}").unwrap();
        assert!(cap.account(&a, &ports).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn grok_api_uses_the_xai_route_for_acp_and_terminal() {
        let relay = Grok.relay().unwrap();
        let config = crate::RelayConfig {
            base_url: "https://example.test/v1/",
            model: "fixture-two",
            protocol: relay.ui().default_protocol,
            auth: relay.ui().default_auth,
            env_options: &[],
            models: &[],
        };
        relay.validate(config, "stable").unwrap();
        let env = relay.profile_env(config, "test-secret");
        assert!(env.contains(&("GROK_XAI_API_BASE_URL".into(), "https://example.test/v1".into())));
        assert!(env.contains(&("XAI_API_KEY".into(), "test-secret".into())));
        assert!(env.contains(&("GROK_DEFAULT_MODEL".into(), "fixture-two".into())));
        assert!(env.contains(&("GROK_MODELS_BASE_URL".into(), "https://example.test/v1".into())));
        assert!(env.contains(&("GROK_MODELS_LIST_URL".into(), "https://example.test/v1/models".into())));
        let without_model = crate::RelayConfig {
            base_url: "https://example.test/v1/models",
            model: "",
            ..config
        };
        let automatic = relay.profile_env(without_model, "test-secret");
        assert!(relay.api_model_optional());
        assert!(!automatic.iter().any(|(key, _)| key == "GROK_DEFAULT_MODEL"));
        assert!(automatic.contains(&("GROK_MODELS_LIST_URL".into(), without_model.base_url.into())));
        assert_eq!(relay.model_request(config).auth, crate::RelayModelAuth::Bearer);
        assert_eq!(relay.profile_argv(config, vec!["grok".into()]), ["grok"]);
    }

    #[test]
    fn acp_flags_sit_before_the_stdio_subcommand() {
        let spec = Grok.acp().unwrap();
        let stdio = spec.args.iter().position(|a| *a == "stdio").unwrap();
        assert_eq!(
            stdio,
            spec.args.len() - 1,
            "stdio 子命令只收 --debug/--leader-socket，agent 的参数要放在它前面"
        );
        assert!(spec.args.contains(&"--no-leader"));
        assert!(spec.full_access_args.is_empty());
        assert!(spec.env.contains(&("GROK_DISABLE_AUTOUPDATER", "1")));
    }

    #[test]
    fn terminal_sessions_stay_hookless_without_resume() {
        assert!(!Grok.reports_via_hooks());
        assert!(Grok.resume_args().is_empty());
        assert!(!crate::family::is_member("grok"));
    }
}

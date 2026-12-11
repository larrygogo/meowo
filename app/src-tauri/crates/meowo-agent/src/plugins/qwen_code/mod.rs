//! qwen-code（Qwen Code，命令 `qwen`，npm 包 `@qwen-code/qwen-code`）插件。从基础档升上来接对话界面（ACP）。
//!
//! 终端会话照旧：hook 仍是 Claude 兼容家族的那份声明（[`crate::family::QWEN_CODE`]，`~/.qwen/settings.json`
//! 里的 hooks 表），家族的「状态上报」开关和卸载时摘 hook 照样认它（[`crate::family::is_member`] 按 hook
//! 形状认，不论档位）。新增的：
//!
//! - **ACP**：`qwen --acp`（0.29.1）。隔离 QWEN_HOME + 本地假模型服务实测：initialize → session/new →
//!   set_config_option（model / reasoning_effort / mode）→ session/prompt（读文件、写文件各弹一次
//!   `session/request_permission`）→ 结束进程 → 新进程 session/resume → 再发一句，全部走通（任务目录
//!   agents/impl-1.md）。
//! - **会话记录**：`~/.qwen/projects/<sanitized cwd>/chats/<id>.jsonl`，终端与 ACP 同一处、同一套 uuid，
//!   见 [`telemetry`]。

mod telemetry;

use crate::{
    id::{self, AgentId},
    launch::{LaunchCandidate, LaunchSpec},
    registry::AgentPlugin,
    variant::{DataDirSpec, Variant},
};

/// Windows 上 PATH 里是 npm 生成的 qwen.cmd（[`crate::launch::resolve_on_path`] 回它的完整路径），对话进程
/// 由宿主直接 `Command::new(qwen.cmd)` 拉起，实为 cmd.exe → node。只杀 cmd.exe 时 node 不会自己退
/// （0.29.1 实测 28 秒仍在、stdout 不 EOF），所以通用 ACP 宿主结束会话时连子孙一起杀（acp/session.rs）；
/// Meowo 被强制结束时还有 Job 对象兜底（chat_orphans）。
static LAUNCH: LaunchSpec = LaunchSpec {
    stem: crate::catalog::QWEN_CODE.detect_cmd,
    candidates: &[LaunchCandidate::OnPath],
};

static VARIANTS: [Variant; 1] = [Variant {
    tag: "stable",
    data_dir: DATA_DIR,
    hooks: &crate::family::QWEN_CODE.hooks,
    // 0.29.1 的 `qwen auth` 已标 removed，认证在 settings 里配；本任务不接账号。
    auth: None,
    launch: &LAUNCH,
    preflight_trust: true,
}];

const DATA_DIR: DataDirSpec = crate::family::QWEN_CODE.data_dir;

pub struct QwenCode;

/// 对话界面：`qwen --acp`。
/// - 自动更新：更新检查只在交互界面渲染后跑（0.29.1 源码 `startPostRenderPrefetches`，只有 TUI 入口调），
///   ACP 进程本来不查；另设 `QWEN_CODE_SKIP_UPDATE_CHECK_ONCE=true`（同一处判据的环境变量）兜底。
///   settings 里的 `general.enableAutoUpdate` 是用户自己的文件，不替他改。
/// - 最低版本不设：只实测过 0.29.1，没有更早版本缺 ACP 的依据；读不出版本时宿主本来就放行。
/// - mode（隔离目录实测 `session/new` 的 `modes`）：plan / default / auto-edit / auto / yolo，各档描述
///   「default：Require approval for file edits or shell commands」等。权限栏（[`QwenCode::launch_options`]）
///   选了档时，宿主开会话后按这张表 `session/set_mode`；没选（跟 CLI 自己的设置）时不动。
/// - 方言先用通用规则。
static ACP: crate::acp::AcpLaunchSpec = crate::acp::AcpLaunchSpec {
    args: &["--acp"],
    env: &[("QWEN_CODE_SKIP_UPDATE_CHECK_ONCE", "true")],
    min_version: "",
    modes: crate::acp::AcpModes {
        ask: Some("default"),
        accept_edits: Some("auto-edit"),
        auto: Some("auto"),
        full_access: Some("yolo"),
    },
    full_access_args: &[],
    full_access_answers_requests: false,
    extra_client_capabilities: "",
    withheld_commands: &[],
    plan_option: None,
    dialect: crate::acp::AcpDialect::Generic,
};

impl AgentPlugin for QwenCode {
    fn id(&self) -> AgentId {
        id::QWEN_CODE
    }
    fn variants(&self) -> &'static [Variant] {
        &VARIANTS
    }
    fn acp(&self) -> Option<&'static crate::acp::AcpLaunchSpec> {
        Some(&ACP)
    }

    /// 对话界面里的提问（`ask_user_question` 走权限请求、ACP `elicitation/create` 表单）由宿主做成提问卡
    /// （acp/session.rs），走 broker 的提问通道作答；不声明时卡片能看不能答。终端会话不经这条路。
    fn broker_question(&self) -> Option<&'static crate::caps::BrokerQuestionCap> {
        Some(&crate::caps::BrokerQuestionCap)
    }

    fn telemetry(&self) -> Option<&'static dyn crate::caps::TelemetryCap> {
        Some(&telemetry::TELEMETRY)
    }

    /// 权限栏（`qwen --help` 0.29.1：`--approval-mode` 收 plan / default / auto-edit / auto / yolo）。
    /// 没配 approvalMode 时 0.29.1 默认就是 auto（隔离 HOME 下 TUI 首屏「已启用自动模式」、会话记录
    /// `approvalMode:"auto"`），所以 auto 档不传参数、照 CLI 配置走；其余档显式传。plan 不列：
    /// 它是只规划，不是权限档，以后要做单独一栏。
    fn launch_options(&self) -> &'static [crate::LaunchOption] {
        use crate::{Ask, LaunchChoice, LaunchOption, ModeSwitch, ModeTraits};
        static OPTIONS: [LaunchOption; 1] = [LaunchOption {
            id: "approval",
            default: "auto",
            choices: &[
                LaunchChoice {
                    id: "default",
                    label: "default",
                    args: &["--approval-mode", "default"],
                    risk: false,
                    // 「Require approval for file edits or shell commands」
                    traits: Some(ModeTraits::new(Ask::Always, Ask::Always, false)),
                    desc: Some("qwen-code.approval.default"),
                    server: None,
                },
                LaunchChoice {
                    id: "auto-edit",
                    label: "auto-edit",
                    args: &["--approval-mode", "auto-edit"],
                    risk: false,
                    // 「Automatically approve file edits」：命令仍问。
                    traits: Some(ModeTraits::new(Ask::Never, Ask::Always, false)),
                    desc: Some("qwen-code.approval.autoEdit"),
                    server: None,
                },
                LaunchChoice {
                    id: "auto",
                    label: "auto",
                    args: &[],
                    risk: false,
                    // 「LLM classifier auto-approves safe actions, blocks risky ones」
                    traits: Some(ModeTraits::new(Ask::Risky, Ask::Risky, false)),
                    desc: Some("qwen-code.approval.auto"),
                    server: None,
                },
                LaunchChoice {
                    id: "yolo",
                    label: "yolo",
                    args: &["--approval-mode", "yolo"],
                    risk: true,
                    // 「Automatically approve all tools」
                    traits: Some(ModeTraits::new(Ask::Never, Ask::Never, false)),
                    desc: Some("qwen-code.approval.yolo"),
                    server: None,
                },
            ],
            // 对话会话里由宿主 set_mode 当场切；终端会话空闲时带 `--resume <id> --approval-mode <档>` 重启接回。
            switch: ModeSwitch::Restart,
            resume_upgrade_only: false,
            in_session_only: false,
        }];
        &OPTIONS
    }

    /// 权限档参数由 Meowo 独占（对话会话剥掉用户填的同类参数，终端会话以用户为准）。
    fn owned_flags(&self) -> &'static crate::owned_flags::OwnedFlags {
        use crate::owned_flags::{Arity, Flag, OwnedFlags};
        static OWNED: OwnedFlags = OwnedFlags {
            permission: &[
                Flag { names: &["--approval-mode"], arity: Arity::One },
                Flag { names: &["--yolo", "-y"], arity: Arity::Switch },
            ],
            chat: &[],
            permission_config_keys: &[],
            config_flags: &[],
        };
        &OWNED
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stays_a_claude_family_member_after_promotion() {
        assert!(QwenCode.reports_via_hooks());
        assert!(crate::family::is_member("qwen-code"));
        assert_eq!(QwenCode.variants()[0].data_dir.env, Some("QWEN_HOME"));
    }

    #[test]
    fn acp_spec_matches_the_probe() {
        let spec = QwenCode.acp().unwrap();
        assert_eq!(spec.args, ["--acp"]);
        assert_eq!(
            spec.modes.mode_for(crate::acp::AcpTier::Ask),
            Some("default")
        );
        assert_eq!(
            spec.modes.mode_for(crate::acp::AcpTier::FullAccess),
            Some("yolo")
        );
        assert_eq!(QwenCode.resume_args(), ["--resume"]);
        assert_eq!(QwenCode.fresh_session_args(), ["--session-id"]);
    }

    /// 全局「请求批准」要落到 qwen 的 default 档并在对话里 set_mode（做空 redteam-2 P1：
    /// 没有权限栏时档位为空，会话停在 qwen 默认的 auto）。没选档仍不动 CLI 设置。
    #[test]
    fn approval_choices_map_to_acp_tiers_and_modes() {
        use crate::acp::{acp_permission_tier, AcpTier};
        let opts = QwenCode.launch_options();
        let spec = QwenCode.acp().unwrap();
        let pick = |c: &str| std::collections::HashMap::from([("approval".to_string(), c.to_string())]);
        for (choice, tier, mode) in [
            ("default", AcpTier::Ask, "default"),
            ("auto-edit", AcpTier::AcceptEdits, "auto-edit"),
            ("auto", AcpTier::Auto, "auto"),
            ("yolo", AcpTier::FullAccess, "yolo"),
        ] {
            let got = acp_permission_tier(opts, &pick(choice));
            assert_eq!(got, Some(tier), "{choice}");
            assert_eq!(spec.modes.mode_for(tier), Some(mode), "{choice}");
        }
        assert_eq!(acp_permission_tier(opts, &Default::default()), None);
        assert_eq!(
            crate::resolve_launch_args(opts, &pick("default")),
            ["--approval-mode", "default"]
        );
    }
}

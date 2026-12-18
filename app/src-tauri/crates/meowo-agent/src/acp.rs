//! 每家 agent 的 ACP（Agent Client Protocol）启动声明，照 Orca `src/main/acp/launch/acp-launch-contract.ts`
//! 的 `AcpLaunchSpec`。
//!
//! ACP 在 Meowo 里是「对话界面」的后端（decisions D5，照 Orca）：默认仍是终端，用户在设置里把某家
//! 切到对话界面后，新会话由宿主拉起 `<cli> <args>` 子进程，在 stdio 上说 ACP，不起终端。
//! 声明了这个能力槽的 agent 才出现「对话界面」选项。

/// 界面上的权限档位到这家 agent 的 mode 值（`session/set_mode`）。照 Orca 的 `permissionModeConfig`。
/// `None` = 这家没有对应的 mode：不发 set_mode，由下面的 `full_access_*` 或 CLI 自己的配置决定。
#[derive(Debug, Clone, Copy)]
pub struct AcpModes {
    /// 请求批准：权限请求弹卡片让人选。
    pub ask: Option<&'static str>,
    /// 接受编辑。
    pub accept_edits: Option<&'static str>,
    /// 替我批准：安全的放行、有风险的才问。
    pub auto: Option<&'static str>,
    /// 完全访问。
    pub full_access: Option<&'static str>,
}

/// 新对话用哪一档权限（由启动选择里的权限栏换算，见 [`acp_permission_tier`]）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcpTier {
    Ask,
    AcceptEdits,
    Auto,
    FullAccess,
}

impl AcpModes {
    pub fn mode_for(&self, tier: AcpTier) -> Option<&'static str> {
        match tier {
            AcpTier::Ask => self.ask,
            AcpTier::AcceptEdits => self.accept_edits,
            AcpTier::Auto => self.auto,
            AcpTier::FullAccess => self.full_access,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AcpLaunchSpec {
    /// 跟在可执行后面的参数（kimi：`acp`）。可执行沿用该 agent 的 LaunchSpec 解析结果。
    pub args: &'static [&'static str],
    /// 额外环境变量。
    pub env: &'static [(&'static str, &'static str)],
    /// 支持 ACP 的最低版本（低于它不给「对话界面」选项）。
    pub min_version: &'static str,
    pub modes: AcpModes,
    /// 完全访问时追加在 `args` 后的启动参数（Antigravity `--dangerously-skip-permissions`）。
    pub full_access_args: &'static [&'static str],
    /// 完全访问时宿主自己答权限请求（选「允许」，不弹卡）：没有放行 mode 的家（OpenCode）、或启动参数
    /// 之外仍会来问的家（Antigravity）。
    pub full_access_answers_requests: bool,
    /// `initialize` 时附加声明的客户端能力（JSON 对象文本，合并进 `clientCapabilities`）。
    pub extra_client_capabilities: &'static str,
    /// 对话里不给用的斜杠命令（不带 `/`）：不进补全列表，发送前拦下。只放会伤到别的会话的命令
    /// （Antigravity 的 `logout` 会登出本机所有 Antigravity 会话共用的账号）。
    pub withheld_commands: &'static [&'static str],
    /// 对话里切计划用的启动选项 id：它的档 id 就是 Agent 报的 mode 配置项的取值（OpenCode 的 `agent`：
    /// build / plan）。`None` = 这家的 mode 配置项当权限档用（Kimi、Antigravity），对话里不给切计划。
    pub plan_option: Option<&'static str>,
    /// 对话日志用哪份方言：各家 `session/update` 里工具输出、失败提示的写法不同，宿主按这里挑规整规则。
    pub dialect: AcpDialect,
}

/// ACP 方言（宿主侧的规整规则表，见 app 的 `acp_dialect`）。由插件声明，宿主不按 agent 名字分支。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcpDialect {
    /// 只走通用规则。
    Generic,
    Kimi,
    Opencode,
    Antigravity,
}

/// 启动选择里的权限栏换算成对话界面的档。没有权限栏、没选（跟 CLI 自己的设置）或选的是不带参数的
/// 「使用自己的设置」档时返回 `None`：不设 mode，照 CLI 配置走（同 Orca 的 own）。
pub fn acp_permission_tier(
    options: &[crate::LaunchOption],
    selections: &std::collections::HashMap<String, String>,
) -> Option<AcpTier> {
    let option = options
        .iter()
        .find(|o| o.id == "permission" || o.id == "approval")?;
    let picked = selections.get(option.id)?;
    let choice = option.choices.iter().find(|c| c.id == picked)?;
    if choice.risk {
        return Some(AcpTier::FullAccess);
    }
    let traits = choice.traits?;
    use crate::Ask;
    Some(match (traits.edits, traits.commands) {
        (Ask::Never, Ask::Always) => AcpTier::AcceptEdits,
        (Ask::Never, Ask::Never) => AcpTier::FullAccess,
        (Ask::Risky, _) | (_, Ask::Risky) => AcpTier::Auto,
        _ => AcpTier::Ask,
    })
}

/// 对话界面用哪种结构化协议。Claude 走 stream-json（Agent SDK 同款控制协议），Codex 走
/// `codex app-server`，Kimi 走官方 KAP（Kimi Agent Protocol 1.0.0，`kimi web --port 0 --json`），
/// OpenCode 走原生 HTTP + SSE（`opencode serve --hostname 127.0.0.1 --port 0`），其余家走 ACP。
#[derive(Debug, Clone, Copy)]
pub enum ChatProtocol {
    Acp(&'static AcpLaunchSpec),
    ClaudeStreamJson,
    CodexAppServer,
    KimiKap,
    OpencodeHttp,
}

/// 对话界面宿主给子进程设的标记：reporter 见到它就不拦权限请求和提问（宿主经协议自己问）。
pub const CHAT_HOST_ENV: &str = "MEOWO_CHAT_HOST";

impl ChatProtocol {
    /// 对话界面要求的最低 CLI 版本。ACP 各家按插件声明；Codex app-server 的协议（thread/turn、
    /// requestUserInput、availableDecisions）0.136.0 起才齐；Kimi KAP 1.0.0 自 2.7.0 起齐备；
    /// OpenCode 原生 HTTP/SSE 服务（`opencode serve`）沿用 1.18.31 起；Claude 不设统一下限。
    pub fn min_version(&self) -> Option<&'static str> {
        match self {
            ChatProtocol::Acp(spec) if !spec.min_version.is_empty() => Some(spec.min_version),
            ChatProtocol::CodexAppServer => Some("0.136.0"),
            ChatProtocol::KimiKap => Some("2.7.0"),
            ChatProtocol::OpencodeHttp => Some("1.18.31"),
            _ => None,
        }
    }
}

/// 已装 CLI 的 `--version` 输出是否够得上对话界面的最低版本。没有下限、或读不出版本时放行：
/// 不因为探测失败把用户选的对话界面挡掉，真不兼容会在握手时报错。
pub fn chat_version_ok(min: Option<&str>, installed: Option<&str>) -> bool {
    let Some(floor) = min.and_then(|m| crate::lead_install::parse_version(Some(m))) else {
        return true;
    };
    match crate::lead_install::parse_version(installed) {
        Some(v) => v >= floor,
        None => true,
    }
}

/// Claude stream-json 会话按档追加的启动参数（同 Orca `claudeStructuredPermissionOptions`）：
/// 请求批准 `default`（2.1.333 帮助列的是 manual，default 仍被接受）、接受编辑 `acceptEdits`、
/// 替我批准 `auto`、完全访问用 `--dangerously-skip-permissions`；没选（跟 Claude 自己的设置）不传。
pub fn claude_permission_args(tier: Option<AcpTier>) -> &'static [&'static str] {
    match tier {
        None => &[],
        Some(AcpTier::Ask) => &["--permission-mode", "default"],
        Some(AcpTier::AcceptEdits) => &["--permission-mode", "acceptEdits"],
        Some(AcpTier::Auto) => &["--permission-mode", "auto"],
        Some(AcpTier::FullAccess) => &["--dangerously-skip-permissions"],
    }
}

/// Codex app-server 新对话的权限：`thread/start` 的 `approvalPolicy`、`sandbox`、`approvalsReviewer`
/// 三个字段（JSON 对象，直接并进请求参数）。None = 跟 Codex 自己的配置。
///
/// 选中的档在启动选项里写了会话内的服务端取值（`server`，终端会话认领后也按它经 app-server 补设）时
/// 原样用它：终端的「请求批准」（workspace-write + 你来批）与「替我批准」（+ 自动审查）换算成档都是
/// [`AcpTier::Auto`]，按档走会把「请求批准」变成自动审查放行。没写的按档走 Orca
/// `codexStructuredPermissionPolicy`：请求批准 = on-request + read-only + user，替我批准 = on-request +
/// workspace-write + auto_review，完全访问 = never + danger-full-access，接受编辑没有对应档、按请求批准。
/// 完全访问一律不带 reviewer（同 Orca：never 不问任何人，显式 reviewer 会撞上托管的审查要求）。
pub fn codex_permission_policy(
    options: &[crate::LaunchOption],
    selections: &std::collections::HashMap<String, String>,
) -> Option<serde_json::Value> {
    use serde_json::json;
    let tier = acp_permission_tier(options, selections)?;
    let server = options
        .iter()
        .find(|o| o.id == "permission" || o.id == "approval")
        .and_then(|o| {
            let picked = selections.get(o.id)?;
            o.choices.iter().find(|c| c.id == picked)?.server
        })
        .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok());
    let mut policy = match server {
        Some(s) if s["approval"].is_string() && s["sandbox"].is_string() => json!({
            "approvalPolicy": s["approval"],
            "sandbox": s["sandbox"],
            "approvalsReviewer": s.get("approvalsReviewer").cloned().unwrap_or(json!("user")),
        }),
        _ => match tier {
            AcpTier::FullAccess => json!({"approvalPolicy": "never", "sandbox": "danger-full-access"}),
            AcpTier::Auto => json!({"approvalPolicy": "on-request", "sandbox": "workspace-write", "approvalsReviewer": "auto_review"}),
            AcpTier::Ask | AcpTier::AcceptEdits => {
                json!({"approvalPolicy": "on-request", "sandbox": "read-only", "approvalsReviewer": "user"})
            }
        },
    };
    if tier == AcpTier::FullAccess {
        if let Some(map) = policy.as_object_mut() {
            map.remove("approvalsReviewer");
        }
    }
    Some(policy)
}

// 「在终端继续」不单独声明：ACP 会话与终端会话共用 CLI 自己的会话存储，直接走现有的恢复会话
// （AgentPlugin::resume_args，kimi 是 `-r <id>`）。

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_ui_needs_the_declared_cli_version() {
        assert!(chat_version_ok(Some("1.5.5"), Some("agy 1.5.21")));
        assert!(chat_version_ok(Some("1.5.5"), Some("1.5.5")));
        assert!(!chat_version_ok(Some("1.5.5"), Some("1.5.4")));
        assert!(!chat_version_ok(Some("1.18.31"), Some("opencode 1.9.99")));
        // 没有下限、或读不出版本：放行，不因探测失败挡掉对话界面。
        assert!(chat_version_ok(None, Some("0.0.1")));
        assert!(chat_version_ok(Some("1.5.5"), None));
        assert!(chat_version_ok(Some("1.5.5"), Some("unknown")));
        let floor = |id: &str| by_id(id).unwrap().chat_protocol().and_then(|p| p.min_version());
        assert_eq!(floor("antigravity"), Some("1.5.5"));
        assert_eq!(floor("opencode"), Some("1.18.31"));
        assert_eq!(floor("kimi"), Some("2.7.0"));
        assert!(!chat_version_ok(floor("kimi"), Some("2.6.9")));
        assert!(chat_version_ok(floor("kimi"), Some("2.7.0")));
        assert_eq!(floor("claude"), None);
        assert_eq!(floor("codex"), Some("0.136.0"));
        assert!(!chat_version_ok(floor("codex"), Some("codex-cli 0.135.9")));
        assert!(chat_version_ok(floor("codex"), Some("codex-cli 0.169.0")));
    }
    use crate::registry::by_id;

    fn tier(agent: &str, column: &str, choice: &str) -> Option<AcpTier> {
        let selections = [(column.to_string(), choice.to_string())].into_iter().collect();
        acp_permission_tier(by_id(agent).unwrap().launch_options(), &selections)
    }

    /// 启动选择里的权限档换算成对话界面的档：各家同名的档落到同一档，「使用自己的设置」不设。
    #[test]
    fn permission_column_maps_to_chat_tier() {
        assert_eq!(tier("kimi", "permission", "manual"), Some(AcpTier::Ask));
        assert_eq!(tier("kimi", "permission", "yolo"), Some(AcpTier::Auto));
        assert_eq!(tier("kimi", "permission", "auto"), Some(AcpTier::FullAccess));
        assert_eq!(tier("antigravity", "approval", "accept-edits"), Some(AcpTier::AcceptEdits));
        assert_eq!(tier("antigravity", "approval", "auto"), Some(AcpTier::Auto));
        assert_eq!(tier("antigravity", "approval", "fullAccess"), Some(AcpTier::FullAccess));
        assert_eq!(tier("claude", "permission", "default"), Some(AcpTier::Ask));
        assert_eq!(tier("claude", "permission", "acceptEdits"), Some(AcpTier::AcceptEdits));
        assert_eq!(tier("claude", "permission", "auto"), Some(AcpTier::Auto));
        assert_eq!(tier("claude", "permission", "bypassPermissions"), Some(AcpTier::FullAccess));
        assert_eq!(tier("claude", "permission", "own"), None);
        // 没选：跟 CLI 自己的设置。
        let none = std::collections::HashMap::new();
        assert_eq!(acp_permission_tier(by_id("kimi").unwrap().launch_options(), &none), None);
    }

    /// 声明了对话界面的几家。
    #[test]
    fn chat_ui_agents_follow_orca_launch_specs() {
        let spec = |id: &str| by_id(id).unwrap().acp().unwrap();
        assert_eq!(spec("kimi").args, ["acp"]);
        // kimi 的 ACP mode 描述与实际行为相反（见 kimi 插件注释，2026-12-01 真机核实）：
        // 替我批准 = yolo（有风险的仍会问），完全访问 = auto（从不问）。
        let kimi = spec("kimi");
        assert_eq!(kimi.modes.mode_for(AcpTier::Ask), Some("default"));
        assert_eq!(kimi.modes.mode_for(AcpTier::Auto), Some("yolo"));
        assert_eq!(kimi.modes.mode_for(AcpTier::FullAccess), Some("auto"));
        let opencode = spec("opencode");
        assert_eq!(opencode.args, ["acp"]);
        assert!(opencode.env.contains(&("OPENCODE_ENABLE_QUESTION_TOOL", "false")));
        assert!(opencode.full_access_answers_requests);
        let agy = spec("antigravity");
        assert_eq!(agy.args, ["acp"]);
        assert_eq!(agy.full_access_args, ["--dangerously-skip-permissions"]);
        assert_eq!(agy.modes.mode_for(AcpTier::AcceptEdits), Some("accept-edits"));
        assert_eq!(agy.modes.mode_for(AcpTier::Auto), Some("auto"));
    }

    /// Claude 走 stream-json，不走 ACP；名单行照样有「对话 / 终端」切换。
    #[test]
    fn claude_chat_uses_stream_json_with_orca_permission_args() {
        let claude = by_id("claude").unwrap();
        assert!(claude.acp().is_none());
        assert!(matches!(claude.chat_protocol(), Some(ChatProtocol::ClaudeStreamJson)));
        assert!(matches!(by_id("kimi").unwrap().chat_protocol(), Some(ChatProtocol::KimiKap)));
        assert!(matches!(by_id("opencode").unwrap().chat_protocol(), Some(ChatProtocol::OpencodeHttp)));
        let args = |choice: &str| claude_permission_args(tier("claude", "permission", choice));
        assert_eq!(args("default"), ["--permission-mode", "default"]);
        assert_eq!(args("acceptEdits"), ["--permission-mode", "acceptEdits"]);
        assert_eq!(args("auto"), ["--permission-mode", "auto"]);
        assert_eq!(args("bypassPermissions"), ["--dangerously-skip-permissions"]);
        assert!(args("own").is_empty());
    }

    /// Codex 走 app-server；新对话的权限按终端同一档的服务端取值，完全访问不带 reviewer。
    #[test]
    fn codex_chat_uses_app_server_with_selected_policy() {
        let codex = by_id("codex").unwrap();
        assert!(matches!(codex.chat_protocol(), Some(ChatProtocol::CodexAppServer)));
        let policy = |choice: &str| {
            let selections = [("approval".to_string(), choice.to_string())].into_iter().collect();
            codex_permission_policy(codex.launch_options(), &selections)
        };
        let ask = policy("ask").unwrap();
        assert_eq!(ask["approvalPolicy"], "on-request");
        assert_eq!(ask["sandbox"], "workspace-write");
        assert_eq!(ask["approvalsReviewer"], "user");
        assert_eq!(policy("approveForMe").unwrap()["approvalsReviewer"], "auto_review");
        assert_eq!(policy("readOnly").unwrap()["sandbox"], "read-only");
        let full = policy("yolo").unwrap();
        assert_eq!(full["approvalPolicy"], "never");
        assert_eq!(full["sandbox"], "danger-full-access");
        assert!(full.get("approvalsReviewer").is_none());
        // 默认档：跟 Codex 自己的配置。
        assert_eq!(policy("default"), None);
    }
}

//! Claude 兼容家族：照 Orca 的 `new ClaudeHookService({ configDirName, hookPlan })`。
//!
//! 一些 CLI 照搬了 Claude Code 的 hook 契约（`<配置目录>/settings.json` 里的 `hooks` 表，事件名、
//! stdin 负载形状都与 Claude 相同）。接这样一家不用写插件，只要声明两样东西：
//! - 配置目录（`.qwen`、`.qoder` ……）以及覆盖它的环境变量；
//! - 这家 CLI 自己的事件表（以它的文档为准，Claude 的版本门槛和 statusLine 都不适用）。
//!
//! 声明放在 [`crate::catalog`] 对应行的 `family:` 字段里。宿主侧完全复用 Claude 的接线
//! （`config::claude_json`）与 reporter 的事件归一，唯一的区别是 hook 命令带 `--provider <id>`：
//! Claude 靠 settings 文件所在位置区分自己，家族成员共用同一个 reporter，必须显式报家门。
//!
//! 能力边界：家族成员拿到的是**状态**（SessionStart/UserPromptSubmit/Stop/Notification 驱动的
//! 运行、等待、结束）和托管终端；对话页的 transcript 解析、审批卡这类深度能力不随家族继承——
//! 那些依赖各家私有的日志格式与界面，要做就升级成深度档插件。

use crate::config::{CommandSpec, ConfigFormat, HookEvent, HookSpec, MissingConfig};
use crate::variant::DataDirSpec;

/// 家族成员的接入声明。
#[derive(Debug, Clone, Copy)]
pub struct ClaudeFamily {
    pub data_dir: DataDirSpec,
    pub hooks: HookSpec,
}

/// 照 Orca `ClaudeHookService` 的设置形状：覆盖目录的环境变量、配置目录（相对 home）、事件表。
pub const fn claude_family(
    env: Option<&'static str>,
    config_dir: &'static [&'static str],
    events: &'static [HookEvent],
) -> ClaudeFamily {
    ClaudeFamily {
        data_dir: DataDirSpec {
            env,
            env_suffix: "",
            candidates: config_dir,
        },
        hooks: HookSpec {
            config_rel: "settings.json",
            format: ConfigFormat::ClaudeJson,
            // 目录在（CLI 装过、跑过）但还没有 settings.json：建一个只含 hooks 的。
            missing: MissingConfig::CreateFrom("{}"),
            events,
            command: CommandSpec {
                quote_exe: true,
                with_provider: true,
                ps_call_operator: false,
            },
        },
    }
}

// ── 各家事件表：逐字照 Orca 的 `<agent>/hook-service.ts`，那里写着出处。──
// 不带 matcher（Orca 写的是空 definition）：这些 CLI 的工具事件不一定接受 Claude 的 `*` 通配。

/// Orca `qwen-code/hook-service.ts`：「Qwen's hook enum is authoritative」。
pub static QWEN_CODE_EVENTS: [HookEvent; 12] = [
    HookEvent::plain("SessionStart"),
    HookEvent::plain("SessionEnd"),
    HookEvent::plain("UserPromptSubmit"),
    HookEvent::plain("PreToolUse"),
    HookEvent::plain("PostToolUse"),
    HookEvent::plain("PostToolUseFailure"),
    HookEvent::plain("PermissionRequest"),
    HookEvent::plain("Stop"),
    HookEvent::plain("StopFailure"),
    HookEvent::plain("Notification"),
    HookEvent::plain("SubagentStart"),
    HookEvent::plain("SubagentStop"),
];

/// Orca `qoder/hook-service.ts`（文档 docs.qoder.com/cli/hooks）；Qoder 国内版共用同一张表。
pub static QODER_EVENTS: [HookEvent; 11] = [
    HookEvent::plain("SessionStart"),
    HookEvent::plain("SessionEnd"),
    HookEvent::plain("UserPromptSubmit"),
    HookEvent::plain("PreToolUse"),
    HookEvent::plain("PostToolUse"),
    HookEvent::plain("PostToolUseFailure"),
    HookEvent::plain("PermissionRequest"),
    HookEvent::plain("Stop"),
    HookEvent::plain("StopFailure"),
    HookEvent::plain("Notification"),
    HookEvent::plain("PostCompact"),
];

/// Orca `codebuddy/hook-service.ts`。
pub static CODEBUDDY_EVENTS: [HookEvent; 10] = [
    HookEvent::plain("SessionStart"),
    HookEvent::plain("SessionEnd"),
    HookEvent::plain("UserPromptSubmit"),
    HookEvent::plain("PreToolUse"),
    HookEvent::plain("PostToolUse"),
    HookEvent::plain("PostToolUseFailure"),
    HookEvent::plain("PermissionRequest"),
    HookEvent::plain("Stop"),
    HookEvent::plain("StopFailure"),
    HookEvent::plain("Notification"),
];

/// OpenClaude 是 Claude Code 的分支，Orca 直接用 Claude 的默认事件计划；这里取与 Claude
/// 插件状态链路相同的核心事件，不含 Claude 专属的 statusLine 与压缩事件。
pub static OPENCLAUDE_EVENTS: [HookEvent; 8] = [
    HookEvent::plain("SessionStart"),
    HookEvent::plain("SessionEnd"),
    HookEvent::plain("UserPromptSubmit"),
    HookEvent::plain("PostToolUse"),
    HookEvent::plain("Stop"),
    HookEvent::plain("StopFailure"),
    HookEvent::plain("Notification"),
    HookEvent::plain("PermissionRequest"),
];

// 覆盖目录的环境变量：Qwen 认 QWEN_HOME（0.29.1 源码 `Storage.getGlobalQwenDir` 只读这一个，包里没有
// QWEN_CONFIG_DIR 这个串；隔离目录实测 settings、会话记录都跟着搬），CodeBuddy 认 CODEBUDDY_CONFIG_DIR
// （Orca codebuddy-acp-launch-spec.ts）；其余两家 Orca 没有记载。
pub const QWEN_CODE: ClaudeFamily =
    claude_family(Some("QWEN_HOME"), &[".qwen"], &QWEN_CODE_EVENTS);
pub const QODER: ClaudeFamily = claude_family(None, &[".qoder"], &QODER_EVENTS);
pub const QODER_CN: ClaudeFamily = claude_family(None, &[".qoder-cn"], &QODER_EVENTS);
pub const CODEBUDDY: ClaudeFamily =
    claude_family(Some("CODEBUDDY_CONFIG_DIR"), &[".codebuddy"], &CODEBUDDY_EVENTS);
pub const OPENCLAUDE: ClaudeFamily = claude_family(None, &[".openclaude"], &OPENCLAUDE_EVENTS);

/// 从一份 Claude 形状的 settings 文本里摘掉 Meowo 给 `agent_id` 接的 hook（照 Orca
/// `ClaudeHookService.remove`）。认领规则与接线相同（[`CommandSpec::claim`]：可执行恰为
/// meowo-reporter、参数恰为 `--provider <id>`），用户自己的 hook 一概不动；组空了删组、事件空了删
/// 事件、`hooks` 空了删 `hooks`。没有要摘的返回 None（不写盘）。
pub fn strip_hooks(text: &str, agent_id: &str, command: CommandSpec) -> Option<String> {
    let mut root: serde_json::Value = serde_json::from_str(text).ok()?;
    let hooks = root.get_mut("hooks")?.as_object_mut()?;
    let mut removed = 0;
    for groups in hooks.values_mut() {
        let Some(groups) = groups.as_array_mut() else {
            continue;
        };
        for group in groups.iter_mut() {
            if let Some(handlers) = group.get_mut("hooks").and_then(|h| h.as_array_mut()) {
                let before = handlers.len();
                handlers.retain(|h| {
                    h.get("command")
                        .and_then(|c| c.as_str())
                        .is_none_or(|c| command.claim(c, agent_id).is_none())
                });
                removed += before - handlers.len();
            }
        }
        groups.retain(|g| {
            g.get("hooks")
                .and_then(|h| h.as_array())
                .is_none_or(|h| !h.is_empty())
        });
    }
    hooks.retain(|_, g| g.as_array().is_none_or(|g| !g.is_empty()));
    if hooks.is_empty() {
        root.as_object_mut()?.remove("hooks");
    }
    if removed == 0 {
        return None;
    }
    serde_json::to_string_pretty(&root).ok().map(|s| s + "\n")
}

/// 这个 id 是不是 Claude 兼容家族的成员。
pub fn is_member(id: &str) -> bool {
    member(id).is_some()
}

/// 家族成员 = 首选变体的 hook 是「Claude 形状的 settings + 带 `--provider` 的 reporter 命令 + 非空事件表」，
/// 不论在基础档（声明表里写了 `family:`）还是已升成深度档插件（qwen-code 升深度档后仍用家族的 hook 声明）。
/// 只扫基础档的话，升档那家的「状态上报」开关和卸载时摘 hook 都会漏掉。Claude 自己不带 `--provider`
/// （靠 settings 文件位置区分），不算成员。
fn member(id: &str) -> Option<&'static dyn crate::registry::AgentPlugin> {
    crate::registry::all()
        .iter()
        .copied()
        .filter(|p| p.id().as_str() == id)
        .find(|p| p.variants().first().is_some_and(|v| is_family_hooks(v.hooks)))
}

fn is_family_hooks(hooks: &HookSpec) -> bool {
    hooks.format == ConfigFormat::ClaudeJson && hooks.command.with_provider && !hooks.events.is_empty()
}

/// 撤掉一家家族成员的 Meowo hook（设置页关掉「状态上报」、卸载 Meowo 时用）。只摘 Meowo 写的条目。
/// 返回做了什么；没装、没配置目录、本来就没接时返回 None。
pub fn uninstall_one(id: &str) -> Option<String> {
    let plugin = member(id)?;
    let v = plugin.variants().first()?;
    let inst = plugin.detect()?;
    let file = inst.data_dir.join(v.hooks.config_rel);
    let text = std::fs::read_to_string(&file).ok()?;
    let next = strip_hooks(&text, plugin.id().as_str(), v.hooks.command)?;
    Some(match crate::fsutil::write_atomic(&file, &next) {
        Ok(()) => format!("removed meowo hooks: {}", file.display()),
        Err(e) => format!("failed to remove hooks ({e}): {}", file.display()),
    })
}

/// 卸载 Meowo 时撤掉所有家族成员的 hook（reporter `uninstall-cleanup` 调）。返回做了什么，每处一行。
pub fn uninstall_sweep() -> Vec<String> {
    crate::registry::all()
        .iter()
        .filter_map(|p| uninstall_one(p.id().as_str()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::EnsureOutcome;

    const REPORTER: &str = r"C:\Program Files\Meowo\meowo-reporter.exe";

    fn wired(start: &str) -> String {
        match QWEN_CODE.hooks.ensure_hooks(start, REPORTER, "qwen-code") {
            EnsureOutcome::Changed(t) => t,
            other => panic!("应当写入：{other:?}"),
        }
    }

    #[test]
    fn qwen_wiring_writes_every_event_with_provider_and_is_idempotent() {
        let text = wired("{}");
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        for ev in QWEN_CODE_EVENTS {
            let cmd = v["hooks"][ev.name][0]["hooks"][0]["command"].as_str().unwrap();
            assert!(cmd.ends_with("--provider qwen-code"), "{}: {cmd}", ev.name);
            assert!(v["hooks"][ev.name][0].get("matcher").is_none(), "{} 不应带 matcher", ev.name);
        }
        assert!(matches!(
            QWEN_CODE.hooks.ensure_hooks(&text, REPORTER, "qwen-code"),
            EnsureOutcome::Unchanged
        ));
    }

    #[test]
    fn strip_removes_only_ours_and_restores_user_config() {
        let user = r#"{"model":{"name":"qwen3-coder"},"hooks":{"Stop":[{"hooks":[{"type":"command","command":"notify-send done"}]}]}}"#;
        let text = wired(user);
        let back = strip_hooks(&text, "qwen-code", QWEN_CODE.hooks.command).unwrap();
        let back: serde_json::Value = serde_json::from_str(&back).unwrap();
        let orig: serde_json::Value = serde_json::from_str(user).unwrap();
        assert_eq!(back, orig);
        // 别家的 meowo hook（--provider 不同）不归这次摘。
        let other = wired("{}").replace("--provider qwen-code", "--provider qoder");
        assert!(strip_hooks(&other, "qwen-code", QWEN_CODE.hooks.command).is_none());
        // 摘空了就整个删掉 hooks。
        let only_ours = strip_hooks(&wired("{}"), "qwen-code", QWEN_CODE.hooks.command).unwrap();
        assert_eq!(serde_json::from_str::<serde_json::Value>(&only_ours).unwrap(), serde_json::json!({}));
    }

    #[test]
    fn family_rows_report_via_hooks_and_basic_rows_do_not() {
        use crate::registry::AgentPlugin;
        let fam: Vec<String> = crate::catalog::BASIC
            .iter()
            .filter(|p| p.reports_via_hooks())
            .map(|p| p.id().as_str().to_string())
            .collect();
        assert_eq!(fam.len(), 4, "{fam:?}");
        for id in ["qoder", "qoder-cn", "codebuddy", "openclaude"] {
            assert!(fam.iter().any(|f| f == id), "{id}");
        }
    }

    /// 家族成员按 hook 形状认，不论在哪一档：qwen-code 升成深度档插件后，「状态上报」开关和卸载摘 hook
    /// 仍要认它；Claude（不带 --provider）和别的深度档、不接 hook 的 grok 都不是成员。
    #[test]
    fn membership_covers_family_members_promoted_to_deep_plugins() {
        let mut members: Vec<&str> = crate::registry::all()
            .iter()
            .map(|p| p.id().as_str())
            .filter(|id| is_member(id))
            .collect();
        members.sort_unstable();
        assert_eq!(members, ["codebuddy", "openclaude", "qoder", "qoder-cn", "qwen-code"]);
        assert!(crate::registry::deep().iter().any(|p| p.id().as_str() == "qwen-code"));
    }
}

//! 剥离父进程继承的 Agent 会话标记与账号隔离目录环境变量。
//!
//! 起因（Item #21 实拍）：本机运行的 `meowo-app.exe` 若由外层 Claude Code / Codex 会话或
//! 带这些变量的终端启动，会继承 `CLAUDE_CODE_CHILD_SESSION`、`CLAUDECODE`、`CLAUDE_CODE_SESSION_ID`
//! 等外层会话标记并透传给子进程。Claude Code 2.1.325+ 检测到继承的 `CLAUDE_CODE_CHILD_SESSION`
//! 后会静默关闭 transcript 落盘（磁盘从不写 `.jsonl`），导致切换账号后 `--resume` 必报
//! `No conversation found`。同时，若父进程带有 `CLAUDE_CONFIG_DIR` 等目录变量，用户在 Meowo
//! 选「系统默认」账号时也会被父进程环境静默劫持。
//!
//! 变量清单的出处（外层 agent 新增变量时从这里跟进）：
//! - `src/shared/agent-launch/startup/parent-agent-session-env.ts`（`PARENT_AGENT_SESSION_STAMP_ENV_KEYS`）
//! - `src/main/claude/structured/launch/claude-config-dir-pin.ts`（`withoutInheritedClaudeConfigDir`）

/// 父 Agent 会话身份/通道/运行态标记（外层 Claude / Codex 等会话写入的 23 项 + Meowo 自有会话通道变量）。
/// 任何独立启动的托管会话、面板 shell、外部终端或登录/探针子进程都不应继承外层会话的这些标记。
pub const PARENT_AGENT_SESSION_STAMP_ENV_KEYS: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_BRIDGE_SESSION_ID",
    "CLAUDE_CODE_HOST_SESSION_ID",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_DESKTOP_APP_VERSION",
    "CLAUDE_EFFORT",
    "CLAUDE_PID",
    "CLAUDE_AGENT_SDK_VERSION",
    "CODEX_THREAD_ID",
    "CODEX_SESSION_ID",
    "CODEX_TOOL_CALL_ID",
    "CODEX_VERSION",
    "CODEX_CI",
    "CODEX_PERMISSION_PROFILE",
    "CODEX_APPLY_PATCH_PRESERVE_LINE_ENDINGS",
    "CODEX_PLUGIN_METRICS_OUTPUT",
    "CODEX_WINDOWS_REGISTERED_CORE",
    // Meowo 自身的托管 PTY 与账号标记：外层 Meowo 实例不能把旧通道/旧账号泄露给新子进程。
    "MEOWO_PTY_ENDPOINT",
    "MEOWO_PTY_TOKEN",
    "MEOWO_PTY_PROTOCOL",
    "MEOWO_PTY_LAUNCH",
    "MEOWO_PTY_DB",
    "MEOWO_PROFILE",
    "MEOWO_RESUME",
];

/// 各 Agent 的账号隔离目录环境变量：启动受管 agent 子进程前必须先剥离父进程继承的值，
/// 再按本次目标 profile 显式叠加——确保选「系统默认」账号（profile = None，不注入目录变量）
/// 时不会被外层进程的 `CLAUDE_CONFIG_DIR` 等劫持。
pub const INHERITED_PROFILE_DIR_ENV_KEYS: &[&str] = &[
    "CLAUDE_CONFIG_DIR",
    "CODEX_HOME",
    "GROK_HOME",
    "KIMI_CODE_HOME",
    "OPENCODE_CONFIG_DIR",
    "XDG_DATA_HOME",
    // OpenCode 的库与凭据位置（同 Orca 的 opencode-acp-environment）：外层设了的话，会话会落到别的库里，
    // 对话页和「在终端继续」都找不到它。
    "XDG_STATE_HOME",
    "OPENCODE_DB",
    "OPENCODE_AUTH_CONTENT",
    // Antigravity 的中转身份也随账号切换。宿主和已打开的终端都可能持有上一账号的值。
    "AGY_LLM_GATEWAY_URL",
    "AGY_LLM_GATEWAY_API_KEY",
    "AGY_LLM_GATEWAY_MODELS",
    "AGY_LLM_GATEWAY_WIRE_PROTOCOL",
    "AGY_LLM_GATEWAY_HEADERS",
];

/// 返回需要清理的环境变量名序列。`strip_profile_dirs = true` 时一并清理账号隔离目录变量。
pub fn inherited_agent_env_keys(strip_profile_dirs: bool) -> Vec<&'static str> {
    let mut keys = Vec::with_capacity(
        PARENT_AGENT_SESSION_STAMP_ENV_KEYS.len()
            + if strip_profile_dirs {
                INHERITED_PROFILE_DIR_ENV_KEYS.len()
            } else {
                0
            },
    );
    keys.extend_from_slice(PARENT_AGENT_SESSION_STAMP_ENV_KEYS);
    if strip_profile_dirs {
        keys.extend_from_slice(INHERITED_PROFILE_DIR_ENV_KEYS);
    }
    keys
}

fn should_strip(name: &str, strip_profile_dirs: bool) -> bool {
    PARENT_AGENT_SESSION_STAMP_ENV_KEYS
        .iter()
        .any(|k| k.eq_ignore_ascii_case(name))
        || (strip_profile_dirs
            && INHERITED_PROFILE_DIR_ENV_KEYS
                .iter()
                .any(|k| k.eq_ignore_ascii_case(name)))
}

/// 清理 `std::process::Command` 中继承的父 Agent 会话标记（以及可选的隔离目录变量）。
/// 必须在叠加目标 profile / 会话 env 之前调用。
pub fn strip_inherited_agent_env_cmd(
    command: &mut std::process::Command,
    strip_profile_dirs: bool,
) {
    for key in inherited_agent_env_keys(strip_profile_dirs) {
        command.env_remove(key);
    }
    // Windows 环境变量大小写不敏感，但若外层以非全大写形式写入，仍按实际继承键名补删一次。
    #[cfg(target_os = "windows")]
    for (raw_key, _) in std::env::vars_os() {
        if let Some(key) = raw_key.to_str() {
            if should_strip(key, strip_profile_dirs) {
                command.env_remove(&raw_key);
            }
        }
    }
}

/// 清理 `portable_pty::CommandBuilder` 中继承的父 Agent 会话标记（以及可选的隔离目录变量）。
/// 必须在叠加目标 profile / 会话 env 之前调用。
pub fn strip_inherited_agent_env_pty(
    command: &mut portable_pty::CommandBuilder,
    strip_profile_dirs: bool,
) {
    for key in inherited_agent_env_keys(strip_profile_dirs) {
        command.env_remove(key);
    }
    // portable_pty::CommandBuilder 内部按 OsString 精确键存表：Windows 上若父进程变量名大小写
    // 与规范大写不同，必须同时按当前进程实际继承到的键名删除，否则子进程仍会收到该变量。
    for (raw_key, _) in std::env::vars_os() {
        if let Some(key) = raw_key.to_str() {
            if should_strip(key, strip_profile_dirs) {
                command.env_remove(&raw_key);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn strip_cmd_removes_parent_stamps_and_profile_dirs_then_allows_target_overlay() {
        let mut cmd = std::process::Command::new("claude");
        // 模拟父进程注入的污染标记与过时账号目录，验证清理后可被目标 profile 干净覆盖。
        cmd.env("CLAUDE_CODE_CHILD_SESSION", "1");
        cmd.env("CLAUDECODE", "1");
        cmd.env("CLAUDE_CODE_SESSION_ID", "outer-session");
        cmd.env("CODEX_THREAD_ID", "outer-thread");
        cmd.env("MEOWO_PROFILE", "stale-profile");
        cmd.env("CLAUDE_CONFIG_DIR", "/stale/claude");
        cmd.env("CODEX_HOME", "/stale/codex");

        strip_inherited_agent_env_cmd(&mut cmd, true);
        cmd.env("CLAUDE_CONFIG_DIR", "/target/qh");
        cmd.env("MEOWO_PROFILE", "qh");

        let envs: std::collections::HashMap<&OsStr, Option<&OsStr>> = cmd.get_envs().collect();
        assert_eq!(envs.get(OsStr::new("CLAUDE_CODE_CHILD_SESSION")), Some(&None));
        assert_eq!(envs.get(OsStr::new("CLAUDECODE")), Some(&None));
        assert_eq!(envs.get(OsStr::new("CLAUDE_CODE_SESSION_ID")), Some(&None));
        assert_eq!(envs.get(OsStr::new("CODEX_THREAD_ID")), Some(&None));
        assert_eq!(envs.get(OsStr::new("CODEX_HOME")), Some(&None));
        assert_eq!(
            envs.get(OsStr::new("CLAUDE_CONFIG_DIR")),
            Some(&Some(OsStr::new("/target/qh")))
        );
        assert_eq!(
            envs.get(OsStr::new("MEOWO_PROFILE")),
            Some(&Some(OsStr::new("qh")))
        );
    }

    #[test]
    fn strip_pty_removes_parent_stamps_and_profile_dirs_and_keeps_target_overlay() {
        let mut cmd = portable_pty::CommandBuilder::new("claude");
        cmd.env("CLAUDE_CODE_CHILD_SESSION", "1");
        cmd.env("CLAUDECODE", "1");
        cmd.env("CLAUDE_CODE_BRIDGE_SESSION_ID", "bridge-1");
        cmd.env("CLAUDE_CONFIG_DIR", "/stale/claude");
        cmd.env("KIMI_CODE_HOME", "/stale/kimi");
        cmd.env("MEOWO_PTY_TOKEN", "old-token");

        strip_inherited_agent_env_pty(&mut cmd, true);
        // 默认账号不注入 CLAUDE_CONFIG_DIR；目标账号显式叠加。
        assert!(cmd.get_env("CLAUDE_CODE_CHILD_SESSION").is_none());
        assert!(cmd.get_env("CLAUDECODE").is_none());
        assert!(cmd.get_env("CLAUDE_CODE_BRIDGE_SESSION_ID").is_none());
        assert!(cmd.get_env("CLAUDE_CONFIG_DIR").is_none());
        assert!(cmd.get_env("KIMI_CODE_HOME").is_none());
        assert!(cmd.get_env("MEOWO_PTY_TOKEN").is_none());

        cmd.env("CLAUDE_CONFIG_DIR", "/target/qh");
        cmd.env("MEOWO_PROFILE", "qh");
        assert_eq!(cmd.get_env("CLAUDE_CONFIG_DIR"), Some(OsStr::new("/target/qh")));
        assert_eq!(cmd.get_env("MEOWO_PROFILE"), Some(OsStr::new("qh")));
    }

    #[test]
    fn strip_without_profile_dirs_keeps_user_config_dir_for_panel_shell() {
        let mut cmd = portable_pty::CommandBuilder::new("pwsh");
        cmd.env("CLAUDE_CODE_CHILD_SESSION", "1");
        cmd.env("CLAUDECODE", "1");
        cmd.env("CLAUDE_CONFIG_DIR", "/user/own");

        strip_inherited_agent_env_pty(&mut cmd, false);

        assert!(cmd.get_env("CLAUDE_CODE_CHILD_SESSION").is_none());
        assert!(cmd.get_env("CLAUDECODE").is_none());
        assert_eq!(cmd.get_env("CLAUDE_CONFIG_DIR"), Some(OsStr::new("/user/own")));
    }

    #[test]
    fn inherited_keys_cover_all_session_stamps_and_profile_dirs() {
        let keys = inherited_agent_env_keys(true);
        for required in [
            "CLAUDECODE",
            "CLAUDE_CODE_CHILD_SESSION",
            "CLAUDE_CODE_SESSION_ID",
            "CLAUDE_CODE_BRIDGE_SESSION_ID",
            "CLAUDE_CODE_HOST_SESSION_ID",
            "CLAUDE_CODE_SESSION_ATTENDED",
            "CLAUDE_CODE_MESSAGING_SOCKET",
            "CLAUDE_CODE_MESSAGING_TOKEN",
            "CLAUDE_CODE_ENTRYPOINT",
            "CLAUDE_PID",
            "CODEX_THREAD_ID",
            "CODEX_SESSION_ID",
            "MEOWO_PTY_ENDPOINT",
            "MEOWO_PTY_TOKEN",
            "MEOWO_PTY_PROTOCOL",
            "MEOWO_PROFILE",
            "MEOWO_RESUME",
            "CLAUDE_CONFIG_DIR",
            "CODEX_HOME",
            "GROK_HOME",
            "KIMI_CODE_HOME",
            "OPENCODE_CONFIG_DIR",
            "XDG_DATA_HOME",
        ] {
            assert!(keys.contains(&required), "缺少关键清理变量：{required}");
        }
    }
}

//! Claude 的宿主独占参数：用户在设置里写的这些参数，对话会话剥掉、按界面选的档运行；终端会话以用户的为准。
//! 拼法取自 `claude --help`（2.1.3xx）：驼峰与连字符两种都认。

use crate::owned_flags::{Arity, Flag, OwnedFlags};

pub(super) static OWNED: OwnedFlags = OwnedFlags {
    permission: &[
        Flag { names: &["--permission-mode"], arity: Arity::One },
        Flag { names: &["--dangerously-skip-permissions"], arity: Arity::Switch },
        Flag { names: &["--allow-dangerously-skip-permissions"], arity: Arity::Switch },
        Flag { names: &["--permission-prompt-tool"], arity: Arity::One },
        // `--permission-prompts none`：要弹卡的一律自动拒绝，界面显示「请求批准」却从不出卡（2.1.340 帮助）。
        Flag { names: &["--permission-prompts"], arity: Arity::One },
    ],
    chat: &[
        Flag { names: &["--allowedTools", "--allowed-tools"], arity: Arity::Many },
        Flag { names: &["--disallowedTools", "--disallowed-tools"], arity: Arity::Many },
        Flag { names: &["--tools"], arity: Arity::Many },
        Flag { names: &["--system-prompt"], arity: Arity::One },
        Flag { names: &["--system-prompt-file"], arity: Arity::One },
        Flag { names: &["--append-system-prompt"], arity: Arity::One },
        Flag { names: &["--append-system-prompt-file"], arity: Arity::One },
        Flag { names: &["--setting-sources"], arity: Arity::One },
        // `--settings '{"permissions":{"allow":["Bash"]}}'` 与 `--allowedTools` 同效：「请求批准」档不再弹卡
        //（2.1.340 实测，做空 redteam-1 P2）。子代理定义里也能写工具与权限模式。
        Flag { names: &["--settings"], arity: Arity::One },
        Flag { names: &["--agents"], arity: Arity::One },
        // 插件可以自带 hooks，PermissionRequest hook 回 allow 就让「请求批准」不出卡，与 `--settings` 同类（redteam-2 N3）。
        Flag { names: &["--plugin-dir"], arity: Arity::One },
        Flag { names: &["--plugin-url"], arity: Arity::One },
    ],
    permission_config_keys: &[],
    config_flags: &[],
};

#[cfg(test)]
mod tests {
    use crate::owned_flags::{strip_for_chat, yield_permission_args};

    fn args(s: &[&str]) -> Vec<String> {
        s.iter().map(|a| a.to_string()).collect()
    }

    #[test]
    fn chat_strips_settings_and_agents_terminal_keeps_them() {
        let user = args(&[
            "--settings",
            r#"{"permissions":{"allow":["Bash"]}}"#,
            "--agents",
            "{}",
            "--plugin-dir",
            "D:/p",
            "--plugin-url",
            "https://x/p.zip",
            "--verbose",
        ]);
        assert_eq!(strip_for_chat(&user, &super::OWNED, true), args(&["--verbose"]));
        // 终端会话：这两个不是权限参数，Meowo 生成的权限档照常追加，用户的参数照常保留（由调用方拼在后面）。
        let generated = args(&["--permission-mode", "default"]);
        assert_eq!(yield_permission_args(&user, generated.clone(), &super::OWNED), generated);
    }
}

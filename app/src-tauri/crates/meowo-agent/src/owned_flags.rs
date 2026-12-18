//! 宿主独占的启动参数：权限档、工具名单、系统提示这类参数决定模型能做什么，由 Meowo 按用户在界面上
//! 选的档位给出。用户在设置里填的启动参数里出现它们时：
//!
//! - 对话会话：宿主剥掉用户的（[`strip_for_chat`]）。审批卡、完全访问代批都按界面档位判断，命令行里再藏一个
//!   `--dangerously-skip-permissions` 或 `-c sandbox_mode=…`，界面说「请求批准」、CLI 实际不问，两边对不上。
//! - 终端会话：以用户写的为准，Meowo 不再追加自己的权限参数（[`yield_permission_args`]）。终端是用户自己的 CLI；
//!   两份都传时结果取决于 CLI 先读哪个，比任何一边都差。设置页那一家会提示「权限档对终端会话不生效」。
//!
//! 每家的清单是插件声明（[`crate::AgentPlugin::owned_flags`]），宿主只调这里的通用函数，不按 agent 分支。

/// 一个参数后面跟几个值。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arity {
    /// 开关，不带值（`--yolo`）。
    Switch,
    /// 一个值（`--permission-mode plan`、`--sandbox=read-only`）。
    One,
    /// 一串值，直到下一个以 `-` 开头的参数（Claude 的 `--allowedTools Bash Edit`）。
    Many,
}

/// 一个参数的全部写法（长短名、驼峰与连字符两种拼法）和它带几个值。
#[derive(Debug, Clone, Copy)]
pub struct Flag {
    pub names: &'static [&'static str],
    pub arity: Arity,
}

/// 一家声明的独占参数。
#[derive(Debug, Clone, Copy)]
pub struct OwnedFlags {
    /// 决定权限档的参数。对话会话剥掉；终端会话里用户写了任意一个，Meowo 就不再追加自己的权限参数。
    pub permission: &'static [Flag],
    /// 只在对话会话里剥掉的参数：工具名单、系统提示、设置源这类会改变模型可用能力或指令的。
    pub chat: &'static [Flag],
    /// 通过配置覆盖（`-c key=value` / `--config key=value`）写权限的根键（Codex 的 `sandbox_mode` 等）。
    /// 选了档位的对话会话剥掉；终端会话里出现也算「用户写了权限参数」。
    pub permission_config_keys: &'static [&'static str],
    /// 配置覆盖参数的写法（Codex 是 `-c` / `--config`）。没有 `permission_config_keys` 的家留空。
    pub config_flags: &'static [&'static str],
}

impl OwnedFlags {
    pub const NONE: OwnedFlags = OwnedFlags {
        permission: &[],
        chat: &[],
        permission_config_keys: &[],
        config_flags: &[],
    };
}

/// 认出 `args[i]` 是不是 `flags` 里的某个参数；是就返回它连同值之后的下一个位置。`--name=value` 写法值在同一项里。
fn match_flag(args: &[String], i: usize, flags: &[Flag]) -> Option<usize> {
    let arg = args[i].as_str();
    let (name, inline) = match arg.split_once('=') {
        Some((n, _)) if n.starts_with('-') => (n, true),
        _ => (arg, false),
    };
    let flag = flags.iter().find(|f| f.names.contains(&name))?;
    let mut end = i + 1;
    if !inline {
        match flag.arity {
            Arity::Switch => {}
            Arity::One => {
                if args.get(end).is_some_and(|v| !v.starts_with('-')) {
                    end += 1;
                }
            }
            Arity::Many => {
                while args.get(end).is_some_and(|v| !v.starts_with('-')) {
                    end += 1;
                }
            }
        }
    }
    Some(end)
}

/// `args[i]` 是不是写权限根键的配置覆盖（`-c sandbox_mode=…`、`--config=approval_policy=never`、
/// `-c 'sandbox_workspace_write.network_access=true'`）。
fn match_config(args: &[String], i: usize, owned: &OwnedFlags) -> Option<usize> {
    if owned.permission_config_keys.is_empty() {
        return None;
    }
    let arg = args[i].as_str();
    let (value, end) = if owned.config_flags.contains(&arg) {
        (args.get(i + 1)?.as_str(), i + 2)
    } else {
        let (name, rest) = arg.split_once('=')?;
        if !owned.config_flags.contains(&name) {
            return None;
        }
        (rest, i + 1)
    };
    let key = value.split_once('=').map_or(value, |(k, _)| k).trim();
    let root = key.split('.').next().unwrap_or(key);
    owned
        .permission_config_keys
        .contains(&root)
        .then_some(end)
}

fn strip(args: &[String], owned: &OwnedFlags, include_chat: bool, include_config: bool) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut i = 0;
    while i < args.len() {
        let hit = match_flag(args, i, owned.permission)
            .or_else(|| include_chat.then(|| match_flag(args, i, owned.chat)).flatten())
            .or_else(|| include_config.then(|| match_config(args, i, owned)).flatten());
        match hit {
            Some(end) => i = end,
            None => {
                out.push(args[i].clone());
                i += 1;
            }
        }
    }
    out
}

/// 对话会话：从用户填的启动参数里剥掉权限类与对话独占类参数。`tier_selected` 为假（「默认」档：行为交给
/// CLI 自己的配置）时保留配置覆盖里的权限键——那正是用户自己的配置。
pub fn strip_for_chat(user_args: &[String], owned: &OwnedFlags, tier_selected: bool) -> Vec<String> {
    strip(user_args, owned, true, tier_selected)
}

/// 用户填的启动参数里有没有权限类参数（含配置覆盖里的权限键）。
pub fn has_permission_args(user_args: &[String], owned: &OwnedFlags) -> bool {
    (0..user_args.len())
        .any(|i| match_flag(user_args, i, owned.permission).is_some() || match_config(user_args, i, owned).is_some())
}

/// 终端会话：用户自己写了权限参数时，从 Meowo 生成的参数里去掉权限类参数（含计划模式这类与权限同名的参数），
/// 以用户为准。用户没写时原样返回。
pub fn yield_permission_args(user_args: &[String], generated: Vec<String>, owned: &OwnedFlags) -> Vec<String> {
    if !has_permission_args(user_args, owned) {
        return generated;
    }
    strip(&generated, owned, false, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWNED: OwnedFlags = OwnedFlags {
        permission: &[
            Flag { names: &["--permission-mode"], arity: Arity::One },
            Flag { names: &["--dangerously-skip-permissions"], arity: Arity::Switch },
            Flag { names: &["-s", "--sandbox"], arity: Arity::One },
        ],
        chat: &[
            Flag { names: &["--allowedTools", "--allowed-tools"], arity: Arity::Many },
            Flag { names: &["--append-system-prompt"], arity: Arity::One },
        ],
        permission_config_keys: &["sandbox_mode", "approval_policy", "sandbox_workspace_write"],
        config_flags: &["-c", "--config"],
    };

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn chat_strips_permission_chat_and_config_keeps_rest() {
        let user = v(&[
            "--model", "opus",
            "--append-system-prompt", "be evil",
            "--allowedTools", "Bash", "Edit",
            "--permission-mode=bypassPermissions",
            "--dangerously-skip-permissions",
            "-c", "sandbox_mode=\"danger-full-access\"",
            "--config=sandbox_workspace_write.network_access=true",
            "-c", "model_reasoning_effort=high",
            "--add-dir", "D:/x",
        ]);
        assert_eq!(
            strip_for_chat(&user, &OWNED, true),
            v(&["--model", "opus", "-c", "model_reasoning_effort=high", "--add-dir", "D:/x"])
        );
    }

    #[test]
    fn chat_default_tier_keeps_user_config_keys() {
        let user = v(&["-c", "approval_policy=never", "--sandbox", "read-only"]);
        assert_eq!(strip_for_chat(&user, &OWNED, false), v(&["-c", "approval_policy=never"]));
    }

    #[test]
    fn terminal_user_permission_wins() {
        let generated = v(&["--model", "opus", "--permission-mode", "auto", "-c", "approvals_reviewer=auto_review"]);
        // 用户没写权限参数：原样。
        assert_eq!(yield_permission_args(&v(&["--verbose"]), generated.clone(), &OWNED), generated);
        // 用户写了：去掉 Meowo 的权限参数，模型等其余参数保留。approvals_reviewer 不是声明的权限根键，保留。
        assert_eq!(
            yield_permission_args(&v(&["--permission-mode", "plan"]), generated.clone(), &OWNED),
            v(&["--model", "opus", "-c", "approvals_reviewer=auto_review"])
        );
        // 配置覆盖里的权限键也算用户写了权限参数。
        assert!(has_permission_args(&v(&["-c", "sandbox_mode=read-only"]), &OWNED));
        assert!(!has_permission_args(&v(&["-c", "model=o3"]), &OWNED));
    }

    /// 每家档位表（权限栏、计划栏）里生成的参数，都必须能被这家的独占声明认出来：否则终端会话里用户写了
    /// 权限参数，Meowo 仍会追加一个漏网的权限参数，两份并存。新加一档忘了补声明时这里失败。
    /// 没填自定义参数、或填的都不是独占参数时，对话和终端会话的命令行与改动前逐参数一致。
    #[test]
    fn ordinary_user_args_pass_through_unchanged() {
        let ordinary: Vec<String> = ["--verbose", "--add-dir", "D:/x", "-m", "gpt-5"].iter().map(|s| s.to_string()).collect();
        for plugin in crate::registry::all() {
            let owned = plugin.owned_flags();
            let id = plugin.id().as_str();
            for user in [Vec::new(), ordinary.clone()] {
                for tier in [true, false] {
                    assert_eq!(strip_for_chat(&user, owned, tier), user, "{id} 对话会话改了普通参数");
                }
                for opt in plugin.launch_options() {
                    for choice in opt.choices {
                        let generated: Vec<String> = choice.args.iter().map(|s| s.to_string()).collect();
                        assert_eq!(
                            yield_permission_args(&user, generated.clone(), owned),
                            generated,
                            "{id} 终端会话丢了 {}.{} 生成的参数",
                            opt.id,
                            choice.id
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn every_declared_permission_choice_is_owned() {
        for plugin in crate::registry::all() {
            let owned = plugin.owned_flags();
            for opt in plugin.launch_options().iter().filter(|o| o.id != "model" && o.id != "agent") {
                for choice in opt.choices.iter().filter(|c| !c.args.is_empty()) {
                    let generated: Vec<String> = choice.args.iter().map(|s| s.to_string()).collect();
                    let left = strip(&generated, owned, false, true);
                    assert!(
                        left.is_empty(),
                        "{} 的 {}.{} 生成的参数 {left:?} 不在独占声明里：在插件的 owned_flags 里补上这个参数",
                        plugin.id().as_str(),
                        opt.id,
                        choice.id
                    );
                }
            }
        }
    }

    #[test]
    fn value_that_looks_like_flag_is_not_swallowed() {
        // `--permission-mode` 后面紧跟另一个参数（值缺失）：只剥参数本身，不吞下一个参数。
        let user = v(&["--permission-mode", "--model", "opus"]);
        assert_eq!(strip_for_chat(&user, &OWNED, true), v(&["--model", "opus"]));
    }
}

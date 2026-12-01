//! 设置 › Agent 每家的「自定义命令、启动参数、环境变量」。
//!
//! - 命令：只换程序，所有入口都生效（登录、版本探测、安装后检测、会话）。实际替换在
//!   `meowo_agent::command_override`，这里只负责把设置灌进去。
//! - 启动参数、环境变量：只用于交互会话（新建、接回、交接、带参重启）。登录、探测这类子命令
//!   调用不带——多一个 flag 就可能把它们弄坏（decisions D2）。
//! - 环境变量的值常是 API Key：只把名字放进 settings.json，值走与中转密钥同一套 OS 加密存储
//!   （Windows DPAPI / macOS 钥匙串），绝不随 Settings 下发给设置页或手机页。

use std::collections::BTreeMap;

/// 一家 agent 的启动配置（settings.json 里 `agent_launch.<id>`）。全空 = 现在的行为。
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct AgentLaunchConfig {
    /// 程序路径或名字。空 = 用 Meowo 自己找到的程序。
    #[serde(default)]
    pub(crate) command: String,
    /// 启动参数原文，按 shell 规则切分（见 [`split_args`]）。
    #[serde(default)]
    pub(crate) args: String,
    /// 设了值的环境变量名（值在加密存储里）。
    #[serde(default)]
    pub(crate) env_names: Vec<String>,
}

impl AgentLaunchConfig {
    fn is_empty(&self) -> bool {
        self.command.trim().is_empty() && self.args.trim().is_empty() && self.env_names.is_empty()
    }
}

/// 把设置里的自定义命令灌进 agent 层。设置每次读盘/落盘都调一次，手改 settings.json 也能跟上。
pub(crate) fn apply(settings: &crate::settings::Settings) {
    let map: BTreeMap<String, String> = settings
        .agent_launch
        .iter()
        .filter(|(_, c)| !c.command.trim().is_empty())
        .map(|(id, c)| (id.clone(), c.command.trim().to_string()))
        .collect();
    meowo_agent::command_override::set_all(map);
}

// ═══ 启动参数 ═══

/// 按 shell 规则切分启动参数：空白分隔，单引号原样，双引号里只有 `\"` 转义。
///
/// 引号外的反斜杠**只在**后面跟空白或引号时才算转义，其余原样保留——Windows 用户会填
/// `--config C:\Users\me\x.toml`，按 POSIX 规则吞掉反斜杠就把路径弄坏了。
/// 引号没闭合报错（保存时拦下，不让一条坏参数进启动命令）。
pub(crate) fn split_args(raw: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut has_token = false;
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                has_token = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(ch) => cur.push(ch),
                        None => return Err("agent_launch/unclosed_quote".into()),
                    }
                }
            }
            '"' => {
                has_token = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        // 只有 `\"` 算转义；`\\` 原样保留，UNC 路径 `"\\nas\proj dir"` 才不坏（redteam-1 P5）。
                        Some('\\') if chars.peek() == Some(&'"') => {
                            cur.push(chars.next().unwrap_or('"'));
                        }
                        Some(ch) => cur.push(ch),
                        None => return Err("agent_launch/unclosed_quote".into()),
                    }
                }
            }
            '\\' if chars
                .peek()
                .is_some_and(|n| n.is_whitespace() || *n == '"' || *n == '\'') =>
            {
                has_token = true;
                cur.push(chars.next().unwrap_or('\\'));
            }
            c if c.is_whitespace() => {
                if has_token {
                    out.push(std::mem::take(&mut cur));
                    has_token = false;
                }
            }
            c => {
                has_token = true;
                cur.push(c);
            }
        }
    }
    if has_token {
        out.push(cur);
    }
    Ok(out)
}

/// 这家在设置里填的启动参数（切分后）。没填或切不开 → 空。
pub(crate) fn extra_args(id: meowo_agent::AgentId) -> Vec<String> {
    let settings = crate::settings::load_settings();
    settings
        .agent_launch
        .get(id.as_str())
        .and_then(|c| split_args(&c.args).ok())
        .unwrap_or_default()
}

/// 交互会话的启动前缀 = 程序 + 用户填的启动参数。Meowo 自己的参数（模型、权限、中转、resume
/// 子命令）和提示词都接在它后面。
pub(crate) fn session_argv(agent: &dyn meowo_agent::AgentPlugin) -> Vec<String> {
    session_argv_with(agent, extra_args(agent.id()))
}

fn session_argv_with(agent: &dyn meowo_agent::AgentPlugin, extra: Vec<String>) -> Vec<String> {
    let mut argv = agent.launch_argv();
    argv.extend(extra);
    argv
}

/// 接回会话的 argv = 会话前缀 + resume 子命令 + 会话 id。该 agent 没声明 resume → None。
pub(crate) fn resume_argv(agent: &dyn meowo_agent::AgentPlugin, session_id: &str) -> Option<Vec<String>> {
    resume_argv_with(agent, extra_args(agent.id()), session_id)
}

fn resume_argv_with(
    agent: &dyn meowo_agent::AgentPlugin,
    extra: Vec<String>,
    session_id: &str,
) -> Option<Vec<String>> {
    let sub = agent.resume_args();
    if sub.is_empty() {
        return None;
    }
    let mut argv = session_argv_with(agent, extra);
    argv.extend(sub.iter().map(|s| s.to_string()));
    argv.push(session_id.to_string());
    Some(argv)
}

/// 起进程用的 argv：程序是**路径里带空白**的 `.cmd`/`.bat` 时改成 `cmd.exe /d /c call <脚本> <参数…>`，
/// 其余原样。
///
/// Why：Windows 直接起批处理时实际执行的是 `cmd /c <整条命令行>`；命令行以引号开头、且引号
/// 不止一对时，cmd 会去掉第一个和最后一个引号，于是带空格目录里的脚本路径在空格处被截断
/// （「'C:\…\dir' is not recognized」）。只要任一参数要加引号就会触发，`--foo "a b"`、
/// 用户名带空格时 Meowo 自己的 `--mcp-config` 路径都算（审查 redteam-1 P1）。前面垫一个
/// `call`，cmd 看到的命令行不再以引号开头，引号原样保留。`/d` 不跑 AutoRun。
///
/// 只对带空白的路径这么做：`call` 会把引号里的 `^` 加倍、把单独的 `/?` 当成自己的帮助
/// （redteam-2 N1）。路径不带空白时直接起本来就没问题（npm 装的 gemini/opencode/qwen shim
/// 大多如此），保持改前行为；带空白的路径改前根本起不来，这两个残留是净改善里的已知限制。
/// 非 Windows 原样返回。
pub(crate) fn batch_safe_argv(argv: &[String]) -> std::borrow::Cow<'_, [String]> {
    let is_batch = cfg!(windows)
        && argv.first().is_some_and(|head| {
            let lower = head.to_ascii_lowercase();
            (lower.ends_with(".cmd") || lower.ends_with(".bat")) && head.chars().any(char::is_whitespace)
        });
    if !is_batch {
        return std::borrow::Cow::Borrowed(argv);
    }
    let comspec = std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".to_string());
    let mut out = vec![comspec, "/d".into(), "/c".into(), "call".into()];
    out.extend(argv.iter().cloned());
    std::borrow::Cow::Owned(out)
}

/// 设了自定义命令却找不到程序：起会话前报错，不悄悄换回默认程序（验收 #5）。
pub(crate) fn check_command(agent: &dyn meowo_agent::AgentPlugin) -> Result<(), String> {
    match meowo_agent::command_override::missing(agent.id().as_str()) {
        Some(raw) => Err(format!("agent_launch/command_missing: {raw}")),
        None => Ok(()),
    }
}

// ═══ 环境变量 ═══

fn secret_key(id: &str, name: &str) -> String {
    format!("agent-env/{id}/{name}")
}

/// 变量名只收 `[A-Za-z_][A-Za-z0-9_]*`：别的字符在 Windows/POSIX 上行为不一，还可能被当成命令行的一部分。
fn valid_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Meowo 自己必须设的变量：`MEOWO_*`（会话认领、hook 上报靠它们）和这家多账号隔离用的目录变量
/// （改了就会串到别的账号的数据里）。用户填了就拒绝。
pub(crate) fn reserved_env(id: &str, name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    if upper.starts_with("MEOWO_") {
        return true;
    }
    meowo_agent::by_id(id)
        .and_then(|p| p.profile())
        .is_some_and(|spec| spec.envs.iter().any(|(k, _)| k.eq_ignore_ascii_case(name)))
}

/// 会话要带的用户环境变量（名字＋值）。保留变量即使被手改进 settings.json 也过滤掉；
/// 调用方把它放在 Meowo 自己的变量**前面**，同名时后者覆盖（双保险）。
pub(crate) fn user_env(id: meowo_agent::AgentId) -> Vec<(String, String)> {
    let settings = crate::settings::load_settings();
    let Some(cfg) = settings.agent_launch.get(id.as_str()) else {
        return Vec::new();
    };
    cfg.env_names
        .iter()
        .filter(|name| valid_env_name(name) && !reserved_env(id.as_str(), name))
        .filter_map(|name| {
            crate::relay::named_secret(&secret_key(id.as_str(), name)).map(|v| (name.clone(), v))
        })
        .collect()
}

// ═══ 设置页命令 ═══

/// 设置页展开行要显示的、settings.json 里没有的东西。
#[derive(Debug, Clone, serde::Serialize)]
pub(crate) struct AgentLaunchInfo {
    /// 不填命令时 Meowo 用的程序（输入框占位）。设了自定义命令时给裸名。
    default_command: String,
    /// 填了命令但找不到这个程序 → 用户填的原文。
    command_missing: Option<String>,
}

fn info_of(id: &str) -> Result<AgentLaunchInfo, String> {
    let agent = meowo_agent::by_id(id).ok_or("未知 agent")?;
    let overridden = meowo_agent::command_override::get(id).is_some();
    let default_command = if overridden {
        agent.launch_stem().to_string()
    } else {
        agent.launch_argv().join(" ")
    };
    Ok(AgentLaunchInfo {
        default_command,
        command_missing: meowo_agent::command_override::missing(id),
    })
}

#[tauri::command]
pub(crate) async fn agent_launch_info(agent_id: String) -> Result<AgentLaunchInfo, String> {
    tauri::async_runtime::spawn_blocking(move || info_of(&agent_id))
        .await
        .map_err(|e| e.to_string())?
}

fn edit(settings: &mut crate::settings::Settings, id: &str, f: impl FnOnce(&mut AgentLaunchConfig)) {
    let entry = settings.agent_launch.entry(id.to_string()).or_default();
    f(entry);
    if entry.is_empty() {
        settings.agent_launch.remove(id);
    }
}

/// 保存自定义命令（空串 = 恢复默认）。找不到程序也照存：展开行会就地报错，用户可能稍后才装好。
#[tauri::command]
pub(crate) async fn set_agent_command(
    app: tauri::AppHandle,
    agent_id: String,
    command: String,
) -> Result<AgentLaunchInfo, String> {
    meowo_agent::by_id(&agent_id).ok_or("未知 agent")?;
    let id = agent_id.clone();
    crate::settings::patch_settings(app, move |s| {
        edit(s, &id, |c| c.command = meowo_agent::command_override::clean(&command));
    })
    .await?;
    tauri::async_runtime::spawn_blocking(move || info_of(&agent_id))
        .await
        .map_err(|e| e.to_string())?
}

/// 保存启动参数。切不开（引号没闭合）直接拒绝，不落盘。
#[tauri::command]
pub(crate) async fn set_agent_launch_args(
    app: tauri::AppHandle,
    agent_id: String,
    args: String,
) -> Result<(), String> {
    meowo_agent::by_id(&agent_id).ok_or("未知 agent")?;
    split_args(&args)?;
    crate::settings::patch_settings(app, move |s| {
        edit(s, &agent_id, |c| c.args = args.trim().to_string());
    })
    .await
}

/// 设置或删除一个环境变量。`value = None` 删除；`Some` 写入（值进加密存储，名字进设置）。
#[tauri::command]
pub(crate) async fn set_agent_env(
    app: tauri::AppHandle,
    agent_id: String,
    name: String,
    value: Option<String>,
) -> Result<(), String> {
    meowo_agent::by_id(&agent_id).ok_or("未知 agent")?;
    let name = name.trim().to_string();
    if !valid_env_name(&name) {
        return Err("agent_launch/env_name_invalid".into());
    }
    if reserved_env(&agent_id, &name) {
        return Err(format!("agent_launch/env_reserved: {name}"));
    }
    let key = secret_key(&agent_id, &name);
    // 全空白的值存进去会被当成删除（加密存储会去首尾空白），界面却以为加上了：直接拒绝（redteam-1 P6）。
    if value.as_deref().is_some_and(|v| v.trim().is_empty()) {
        return Err("agent_launch/env_value_empty".into());
    }
    let removing = value.is_none();
    let secret = value.unwrap_or_default();
    // 先写值再写名字：名字先落盘、值写失败，会留下一个「已保存」却没有值的变量。
    tauri::async_runtime::spawn_blocking(move || crate::relay::set_named_secret(&key, &secret))
        .await
        .map_err(|e| e.to_string())??;
    crate::settings::patch_settings(app, move |s| {
        edit(s, &agent_id, |c| {
            c.env_names.retain(|n| n != &name);
            if !removing {
                c.env_names.push(name);
                c.env_names.sort();
            }
        });
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(s: &str) -> Vec<String> {
        split_args(s).unwrap()
    }

    #[test]
    fn splits_like_a_shell() {
        assert_eq!(split(r#"--foo "a b""#), vec!["--foo", "a b"]);
        assert_eq!(split("  --x   1  "), vec!["--x", "1"]);
        assert_eq!(split("'it''s'"), vec!["its"]);
        assert_eq!(split(r#""say \"hi\"""#), vec![r#"say "hi""#]);
        assert_eq!(split(r#"a\ b"#), vec!["a b"]);
        assert_eq!(split(r#""""#), vec![""]);
        // 设置页写回参数的格式（quoteArg）：单引号包住，结尾反斜杠安全，单引号写成 '"'"'。
        assert_eq!(split(r#"--add-dir 'C:\proj\' --verbose"#), vec!["--add-dir", r"C:\proj\", "--verbose"]);
        assert_eq!(split(r#"'it'"'"'s C:\' --x"#), vec![r"it's C:\", "--x"]);
        assert!(split("").is_empty());
    }

    #[test]
    fn windows_paths_keep_their_backslashes() {
        assert_eq!(
            split(r"--config C:\Users\me\x.toml"),
            vec!["--config", r"C:\Users\me\x.toml"]
        );
        assert_eq!(split(r#""C:\Program Files\x""#), vec![r"C:\Program Files\x"]);
        assert_eq!(split(r#"--add-dir "\\nas\proj dir""#), vec!["--add-dir", r"\\nas\proj dir"]);
        assert_eq!(split(r"\\nas\share"), vec![r"\\nas\share"]);
    }

    #[test]
    fn unclosed_quote_is_rejected() {
        assert!(split_args(r#"--foo "a b"#).is_err());
        assert!(split_args("'x").is_err());
    }

    #[test]
    fn env_names_are_checked() {
        assert!(valid_env_name("LC_TEST_VAR"));
        assert!(valid_env_name("_x1"));
        assert!(!valid_env_name("1X"));
        assert!(!valid_env_name("A-B"));
        assert!(!valid_env_name(""));
        assert!(reserved_env("claude", "MEOWO_X"));
        assert!(reserved_env("claude", "meowo_pty_launch"));
        // claude 的多账号隔离目录变量。
        assert!(reserved_env("claude", "CLAUDE_CONFIG_DIR"));
        assert!(!reserved_env("claude", "LC_TEST_VAR"));
    }

    /// 验收 #6：什么都没填时，启动与接回的 argv 和改前（插件自己的 launch_argv / resume_argv）逐字一致。
    #[test]
    fn nothing_set_keeps_argv_identical() {
        for agent in meowo_agent::all() {
            assert_eq!(session_argv_with(*agent, vec![]), agent.launch_argv(), "{}", agent.id().as_str());
            assert_eq!(resume_argv_with(*agent, vec![], "SID"), agent.resume_argv("SID"), "{}", agent.id().as_str());
        }
    }

    /// 验收 #3：用户参数紧跟程序，在 resume 子命令和会话 id 之前。
    #[test]
    fn user_args_go_right_after_the_program() {
        let claude = meowo_agent::by_id("claude").unwrap();
        let extra = split(r#"--foo "a b""#);
        let argv = resume_argv_with(claude, extra.clone(), "SID").unwrap();
        let head = claude.launch_argv();
        assert_eq!(&argv[..head.len()], head.as_slice());
        assert_eq!(&argv[head.len()..head.len() + 2], extra.as_slice());
        assert_eq!(argv.last().map(String::as_str), Some("SID"));
        let new = session_argv_with(claude, extra.clone());
        assert_eq!(&new[head.len()..], extra.as_slice());
    }

    #[test]
    fn batch_scripts_go_through_cmd_call() {
        let argv: Vec<String> = [r"C:\dir with space\wrap.CMD", "--foo", "a b"].map(String::from).to_vec();
        let out = batch_safe_argv(&argv);
        if cfg!(windows) {
            assert_eq!(&out[1..4], ["/d", "/c", "call"]);
            assert_eq!(&out[4..], argv.as_slice());
        } else {
            assert_eq!(out.as_ref(), argv.as_slice());
        }
        let exe: Vec<String> = [r"C:\bin\claude.exe", "--x"].map(String::from).to_vec();
        assert_eq!(batch_safe_argv(&exe).as_ref(), exe.as_slice());
        // 不带空白的 npm shim 保持直接起（redteam-2 N1：call 会改写 `^` 和 `/?`）。
        let shim: Vec<String> = [r"C:\Users\me\AppData\Roaming\npm\gemini.cmd", "--msg", "a^b c", "/?"]
            .map(String::from)
            .to_vec();
        assert_eq!(batch_safe_argv(&shim).as_ref(), shim.as_slice());
    }

    /// redteam-1 P1 的真实复现：带空格目录里的 .cmd 包装脚本 + 需要加引号的参数，经 portable-pty
    /// （与会话同一个库、同样 `CommandBuilder::new(argv[0]).args(argv[1..])`）拉起，脚本要收到原样参数。
    /// 不走 batch_safe_argv 时 cmd 会在空格处截断脚本路径，日志文件根本不会生成。
    #[cfg(windows)]
    #[test]
    fn batch_wrapper_in_spaced_dir_receives_quoted_args() {
        use portable_pty::{native_pty_system, CommandBuilder, PtySize};
        let dir = std::env::temp_dir()
            .join(format!("meowo-batch-{}", std::process::id()))
            .join("dir with space");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("wrap.cmd");
        let log = dir.join("out.log");
        std::fs::write(
            &script,
            "@echo off\r\n>\"%~dp0out.log\" echo A1=[%~1] A2=[%~2] A3=[%~3] LC=[%LC_TEST_VAR%]\r\n",
        )
        .unwrap();
        let argv: Vec<String> = vec![
            script.to_string_lossy().into_owned(),
            "--foo".into(),
            "a b".into(),
            r"C:\Users\John Smith\.meowo\mcp\x.json".into(),
        ];
        let spawn = batch_safe_argv(&argv);
        let pair = native_pty_system()
            .openpty(PtySize { rows: 24, cols: 80, pixel_width: 0, pixel_height: 0 })
            .unwrap();
        let mut cmd = CommandBuilder::new(&spawn[0]);
        cmd.args(&spawn[1..]);
        cmd.env("LC_TEST_VAR", "hello");
        let mut child = pair.slave.spawn_command(cmd).unwrap();
        drop(pair.slave);
        // ConPTY 下要有人读输出，否则子进程可能卡在写屏上。
        let mut reader = pair.master.try_clone_reader().unwrap();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while matches!(std::io::Read::read(&mut reader, &mut buf), Ok(n) if n > 0) {}
        });
        let status = child.wait().unwrap();
        let text = std::fs::read_to_string(&log).unwrap_or_default();
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
        assert!(status.success(), "退出码 {status:?}");
        assert_eq!(
            text.trim(),
            r"A1=[--foo] A2=[a b] A3=[C:\Users\John Smith\.meowo\mcp\x.json] LC=[hello]"
        );
    }

    #[test]
    fn empty_config_is_dropped() {
        let mut s = crate::settings::Settings::default();
        edit(&mut s, "claude", |c| c.args = "--x".into());
        assert!(s.agent_launch.contains_key("claude"));
        edit(&mut s, "claude", |c| c.args.clear());
        assert!(!s.agent_launch.contains_key("claude"));
    }
}

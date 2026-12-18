//! 账号空闲判定：替账号刷新登录前，确认没有进程跑在这个账号上。
//!
//! 刷新会轮换 refresh token，正在这个账号上跑的 CLI 手里那份随之作废，下次它自己刷新就失败、
//! 要用户重新登录。所以只在没人用这个账号时才刷新；拿不准就当作在用。

use std::ffi::OsString;

/// 一个进程里判定要用到的部分。
struct ProcInfo {
    name: String,
    cmd: Vec<String>,
    /// 读不到（权限不够等）时为 None。
    env: Option<Vec<(String, String)>>,
}

/// 判定一个进程跑在哪个账号上要用的信息。
pub(super) struct AccountProbe<'a> {
    /// 这家的进程名白名单。
    pub process_names: &'a [&'a str],
    /// 账号私有目录的环境变量（默认账号为空）。
    pub identity: &'a [(String, String)],
    /// 这家用来区分账号的变量名。
    pub keys: &'a [String],
    /// Meowo 存这家账号的目录：变量指向它下面才算别的账号；用户自己全局设了变量的仍算默认账号。
    pub profiles_dir: &'a str,
}

/// 这个账号上有没有进程在跑。
pub(super) fn account_idle(probe: &AccountProbe) -> bool {
    let me = std::process::id();
    !snapshot()
        .into_iter()
        .filter(|(pid, _)| *pid != me)
        .any(|(_, p)| runs_on_account(&p, probe))
}

fn snapshot() -> Vec<(u32, ProcInfo)> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::new()
            .with_cmd(UpdateKind::Always)
            .with_environ(UpdateKind::Always),
    );
    sys.processes()
        .iter()
        .map(|(pid, p)| {
            let environ = p.environ();
            // 真实进程的环境变量不会是空的：空就是没读到。
            let env = (!environ.is_empty()).then(|| environ.iter().filter_map(split_env).collect());
            let info = ProcInfo {
                name: p.name().to_string_lossy().into_owned(),
                cmd: p.cmd().iter().map(|a| a.to_string_lossy().into_owned()).collect(),
                env,
            };
            (pid.as_u32(), info)
        })
        .collect()
}

fn split_env(pair: &OsString) -> Option<(String, String)> {
    let pair = pair.to_string_lossy();
    let (k, v) = pair.split_once('=')?;
    Some((k.to_string(), v.to_string()))
}

fn runs_on_account(p: &ProcInfo, probe: &AccountProbe) -> bool {
    let agent = is_agent(p, probe.process_names);
    let Some(env) = &p.env else {
        return agent;
    };
    if probe.identity.is_empty() {
        // 默认账号：这家的进程、且没有指向 Meowo 账号目录的区分变量。
        return agent
            && !probe
                .keys
                .iter()
                .any(|k| env_get(env, k).is_some_and(|v| under(v, probe.profiles_dir)));
    }
    // 带着这个账号身份变量的进程（CLI 本身、它拉起的工具和 MCP）都算在用这个账号。
    probe
        .identity
        .iter()
        .all(|(k, v)| env_get(env, k).is_some_and(|got| same_value(got, v)))
}

/// 进程名在这家的白名单里；或是 node/bun 这类运行时、命令行里带着这家的名字（npm 装的 CLI）。
fn is_agent(p: &ProcInfo, process_names: &[&str]) -> bool {
    let name = p.name.to_ascii_lowercase();
    if process_names.contains(&name.as_str()) {
        return true;
    }
    let stem = name.strip_suffix(".exe").unwrap_or(&name);
    if !matches!(stem, "node" | "bun" | "deno") {
        return false;
    }
    let cmd = p.cmd.join(" ").to_ascii_lowercase();
    process_names
        .iter()
        .map(|n| n.strip_suffix(".exe").unwrap_or(n))
        .any(|n| cmd.contains(n))
}

fn env_get<'a>(env: &'a [(String, String)], key: &str) -> Option<&'a str> {
    // Windows 的环境变量名不分大小写。
    env.iter()
        .find(|(k, _)| if cfg!(windows) { k.eq_ignore_ascii_case(key) } else { k == key })
        .map(|(_, v)| v.as_str())
}

/// 变量值多是目录：分隔符、结尾斜杠、Windows 上的大小写都不算差别。
fn norm(s: &str) -> String {
    let s = s.replace('\\', "/");
    let s = s.trim_end_matches('/').to_string();
    if cfg!(windows) { s.to_lowercase() } else { s }
}

fn same_value(a: &str, b: &str) -> bool {
    norm(a) == norm(b)
}

fn under(path: &str, dir: &str) -> bool {
    norm(path).starts_with(&format!("{}/", norm(dir)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMES: &[&str] = &["claude", "claude.exe"];

    fn proc(name: &str, cmd: &[&str], env: Option<&[(&str, &str)]>) -> ProcInfo {
        ProcInfo {
            name: name.into(),
            cmd: cmd.iter().map(|s| s.to_string()).collect(),
            env: env.map(|e| e.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()),
        }
    }

    fn keys() -> Vec<String> {
        vec!["CLAUDE_CONFIG_DIR".into()]
    }

    const PROFILES: &str = "C:\\Users\\u\\.meowo\\profiles\\claude";

    fn runs(p: &ProcInfo, identity: &[(String, String)]) -> bool {
        let keys = keys();
        runs_on_account(p, &AccountProbe { process_names: NAMES, identity, keys: &keys, profiles_dir: PROFILES })
    }

    fn work() -> Vec<(String, String)> {
        vec![("CLAUDE_CONFIG_DIR".into(), "C:\\Users\\u\\.meowo\\profiles\\claude\\work".into())]
    }

    #[test]
    fn profile_is_busy_when_any_process_carries_its_identity() {
        let cli = proc("claude.exe", &[], Some(&[("CLAUDE_CONFIG_DIR", "C:/Users/u/.meowo/profiles/claude/work/")]));
        assert!(runs(&cli, &work()), "分隔符、结尾斜杠不算差别");
        // 只有 Windows 的路径不分大小写。
        let lower = proc("claude.exe", &[], Some(&[("CLAUDE_CONFIG_DIR", "c:/users/u/.meowo/profiles/claude/work")]));
        assert_eq!(runs(&lower, &work()), cfg!(windows), "大小写只在 Windows 上不算差别");
        // CLI 拉起的工具进程也带着身份变量。
        let tool = proc("bash.exe", &[], Some(&[("CLAUDE_CONFIG_DIR", "C:\\Users\\u\\.meowo\\profiles\\claude\\work")]));
        assert!(runs(&tool, &work()));
        let other = proc("claude.exe", &[], Some(&[("CLAUDE_CONFIG_DIR", "C:\\Users\\u\\.meowo\\profiles\\claude\\home")]));
        assert!(!runs(&other, &work()), "别的账号不算");
        let default = proc("claude.exe", &[], Some(&[("PATH", "x")]));
        assert!(!runs(&default, &work()), "默认账号的进程不算");
    }

    #[test]
    fn default_account_counts_agent_processes_without_identity() {
        let cli = proc("claude.exe", &[], Some(&[("PATH", "x")]));
        assert!(runs(&cli, &[]));
        let npm = proc("node.exe", &["node", "C:\\npm\\node_modules\\@anthropic-ai\\claude-code\\cli.js"], Some(&[("PATH", "x")]));
        assert!(runs(&npm, &[]), "npm 装的 CLI 跑在 node 里");
        let profiled = proc("claude.exe", &[], Some(&[("CLAUDE_CONFIG_DIR", "C:\\Users\\u\\.meowo\\profiles\\claude\\work")]));
        assert!(!runs(&profiled, &[]), "跑在 Meowo 的别的账号上");
        // 用户自己全局设了 CLAUDE_CONFIG_DIR：仍是默认账号。
        let global = proc("claude.exe", &[], Some(&[("CLAUDE_CONFIG_DIR", "D:\\claude-home")]));
        assert!(runs(&global, &[]), "全局变量不算别的账号");
        let unrelated = proc("node.exe", &["node", "server.js"], Some(&[("PATH", "x")]));
        assert!(!runs(&unrelated, &[]));
    }

    /// 本机实测：在一个 Claude 会话里跑（继承 CLAUDE_CONFIG_DIR），该账号应判为在用，没人用的目录判为空闲。
    #[test]
    #[ignore = "读本机进程，手动跑"]
    fn probe_live_processes() {
        let dir = std::env::var("CLAUDE_CONFIG_DIR").expect("在 Claude 账号会话里跑");
        let identity = |d: &str| vec![("CLAUDE_CONFIG_DIR".to_string(), d.to_string())];
        let keys = keys();
        let idle = |identity: &[(String, String)]| {
            account_idle(&AccountProbe { process_names: NAMES, identity, keys: &keys, profiles_dir: PROFILES })
        };
        let started = std::time::Instant::now();
        assert!(!idle(&identity(&dir)), "当前账号有 claude 在跑");
        eprintln!("扫描耗时 {:?}", started.elapsed());
        assert!(idle(&identity("C:\\nobody\\uses\\this")));
    }

    #[test]
    fn unreadable_env_counts_as_busy_only_for_agent_processes() {
        let cli = proc("claude.exe", &[], None);
        assert!(runs(&cli, &work()), "拿不准就当在用");
        assert!(runs(&cli, &[]));
        let svc = proc("svchost.exe", &[], None);
        assert!(!runs(&svc, &work()));
    }
}

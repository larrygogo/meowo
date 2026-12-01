//! 把「装完 agent 后新出现的 PATH 目录」补进本进程的 PATH。
//!
//! 基础档 agent 靠进程 PATH 检测（`meowo_agent::launch::resolve_on_path`），而进程 PATH 是 Meowo
//! 启动那一刻的快照（见 `envpath.rs` 开头）。用户在终端里装好一个 agent，安装器把 bin 目录写进
//! 持久 PATH（Windows 注册表 / shell rc），Meowo 看不见，就一直判「没装」，「再检查一次」也没用。
//!
//! 只追加、不删除：进程里已有的目录（包括 Meowo 自己补的）原样保留，新目录排在后面，
//! 不改变已有命令的解析结果。拉起的 agent 继承进程 PATH，于是也找得到新装的东西。

/// 读一次持久 PATH，把进程 PATH 里还没有的目录追加进去。返回新增了几个目录。
/// 读不到持久 PATH（非 Windows/macOS、注册表或 shell 出错）时什么都不做。
pub(crate) fn refresh_process_path() -> usize {
    let Some(persistent) = persistent_path() else {
        return 0;
    };
    let current = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<std::path::PathBuf> = std::env::split_paths(&current).collect();
    let before = dirs.len();
    for dir in std::env::split_paths(&std::ffi::OsString::from(persistent)) {
        if dir.as_os_str().is_empty() || dirs.iter().any(|d| same_dir(d, &dir)) {
            continue;
        }
        dirs.push(dir);
    }
    let added = dirs.len() - before;
    if added > 0 {
        if let Ok(joined) = std::env::join_paths(&dirs) {
            std::env::set_var("PATH", joined);
        }
    }
    added
}

fn same_dir(a: &std::path::Path, b: &std::path::Path) -> bool {
    let norm = |p: &std::path::Path| {
        let s = p.to_string_lossy().replace('\\', "/");
        let s = s.trim_end_matches('/').to_string();
        if cfg!(windows) {
            s.to_ascii_lowercase()
        } else {
            s
        }
    };
    norm(a) == norm(b)
}

/// Windows：机器级 + 用户级 PATH（注册表持久值，`%VAR%` 已展开），分号连接。
#[cfg(target_os = "windows")]
fn persistent_path() -> Option<String> {
    let parts: Vec<String> = crate::envpath::persistent_path_values()
        .into_iter()
        .map(|v| crate::envpath::expand_env(&v))
        .collect();
    (!parts.is_empty()).then(|| parts.join(";"))
}

/// macOS：从 Finder 起的 App 只有系统默认 PATH，安装器写进 `~/.zshrc` 之类的目录只有登录 shell
/// 才看得见。起一个交互式登录 shell 打印 PATH；rc 里的输出与我们的值用标记隔开，5 秒拿不到就放弃。
#[cfg(target_os = "macos")]
fn persistent_path() -> Option<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    const START: &str = "__MEOWO_PATH_START__";
    const END: &str = "__MEOWO_PATH_END__";
    let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/zsh".into());
    let mut child = Command::new(shell)
        .args(["-ilc", &format!("printf '%s%s%s' '{START}' \"$PATH\" '{END}'")])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    let start = out.rfind(START)? + START.len();
    let end = start + out[start..].find(END)?;
    let path = out[start..end].trim();
    (!path.is_empty()).then(|| path.to_string())
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn persistent_path() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_dir_ignores_trailing_separators_and_windows_case() {
        assert!(same_dir(std::path::Path::new("/a/b/"), std::path::Path::new("/a/b")));
        if cfg!(windows) {
            assert!(same_dir(
                std::path::Path::new(r"C:\Users\X\AppData\Roaming\npm"),
                std::path::Path::new("c:/users/x/appdata/roaming/npm/")
            ));
        }
        assert!(!same_dir(std::path::Path::new("/a/b"), std::path::Path::new("/a/c")));
    }
}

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
/// 才看得见。起一个交互式登录 shell，把 PATH 写进临时文件；5 秒没写完就放弃。
///
/// Why 写文件不走管道：rc 里拉起的后台进程会继承 stdout，管道的写端就一直不关，读线程永远等不到
/// 结尾、也收不回来（每 30 秒漏一个线程）。写文件时 shell 的 stdout 直接丢给 /dev/null，没有要等的管道。
#[cfg(target_os = "macos")]
fn persistent_path() -> Option<String> {
    use std::process::{Command, Stdio};
    let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/zsh".into());
    let out = std::env::temp_dir().join(format!("meowo-path-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&out);
    let mut child = Command::new(shell)
        // 路径作 $1 传，不拼进命令串，免得目录名里的引号或空格出事。
        .args(["-ilc", "printf '%s' \"$PATH\" > \"$1\"", "meowo-path"])
        .arg(&out)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let finished = loop {
        match child.try_wait() {
            Ok(Some(_)) => break true,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            _ => break false,
        }
    };
    if !finished {
        let _ = child.kill();
        let _ = child.wait();
    }
    let path = std::fs::read_to_string(&out).ok();
    let _ = std::fs::remove_file(&out);
    let path = path?.trim().to_string();
    (finished && !path.is_empty()).then_some(path)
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

    /// 真起一次登录 shell（只在 macOS CI 上跑）：能拿到 PATH，且不留临时文件。
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_login_shell_path_is_read_and_cleaned_up() {
        let path = persistent_path().expect("登录 shell 没给出 PATH");
        assert!(path.split(':').any(|dir| dir == "/usr/bin"), "{path}");
        let leftover = std::env::temp_dir().join(format!("meowo-path-{}.txt", std::process::id()));
        assert!(!leftover.exists());
    }
}

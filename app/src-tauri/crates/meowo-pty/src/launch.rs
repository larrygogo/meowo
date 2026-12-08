//! 起进程用的 argv 处理（纯函数）。从宿主 agent_launch 下沉（终端解耦第 2b 步）：托管 PTY 起进程时要用。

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
pub fn batch_safe_argv(argv: &[String]) -> std::borrow::Cow<'_, [String]> {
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

#[cfg(test)]
mod tests {
    use super::*;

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
}

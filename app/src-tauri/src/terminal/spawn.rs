//! 在外部终端里拉起进程：终端安装探测（wt/pwsh/iTerm2/Ghostty）、命令行拼接与转义、
//! 代理/密钥环境变量注入前缀、spawn_in_terminal。
//! 从 terminal.rs 按职责拆出（只搬不改）。

use super::*;

/// iTerm2 是否安装（任意常见位置）：先查标准路径，再用 mdfind 按 bundle id 兜底。
#[cfg(target_os = "macos")]
pub(crate) fn iterm_installed() -> bool {
    use std::path::Path;
    if Path::new("/Applications/iTerm.app").exists() {
        return true;
    }
    if let Ok(home) = std::env::var("HOME") {
        if Path::new(&home).join("Applications/iTerm.app").exists() {
            return true;
        }
    }
    std::process::Command::new("mdfind")
        .arg("kMDItemCFBundleIdentifier == 'com.googlecode.iterm2'")
        .output()
        .map(|o| !String::from_utf8_lossy(&o.stdout).trim().is_empty())
        .unwrap_or(false)
}

/// Ghostty 是否安装（任意常见位置）：先查标准路径，再用 mdfind 按 bundle id 兜底。
#[cfg(target_os = "macos")]
pub(crate) fn ghostty_installed() -> bool {
    use std::path::Path;
    if Path::new("/Applications/Ghostty.app").exists() {
        return true;
    }
    if let Ok(home) = std::env::var("HOME") {
        if Path::new(&home).join("Applications/Ghostty.app").exists() {
            return true;
        }
    }
    std::process::Command::new("mdfind")
        .arg("kMDItemCFBundleIdentifier == 'com.mitchellh.ghostty'")
        .output()
        .map(|o| !String::from_utf8_lossy(&o.stdout).trim().is_empty())
        .unwrap_or(false)
}

/// 读设置得出「打开未连接会话」用的终端宿主（macOS）。缺省 Terminal.app；
/// 选了 iTerm2 但未安装时回退 Terminal.app（避免 AppleScript 静默失败）。
///
/// 注意：设置为 ghostty 时这里也落到 Terminal.app——Ghostty 没有 AppleScript 支持，
/// 聚焦（按 tty 定位窗口）与 focus 流程里的 resume 回退都无法定位它；只有
/// `spawn_in_terminal` 的**新开终端**路径支持 Ghostty。这是已知取舍，不是疏漏。
#[cfg(target_os = "macos")]
pub(crate) fn resume_terminal_kind() -> crate::term_script::TermKind {
    use crate::term_script::TermKind;
    match crate::term_script::resume_kind_from_setting(&load_settings().resume_terminal) {
        TermKind::ITerm2 if iterm_installed() => TermKind::ITerm2,
        TermKind::ITerm2 => TermKind::Terminal,
        other => other,
    }
}

/// 把 `cwd` 收敛成「可安全传给 wt -d」的目录：必须非空、真实存在的目录，且不含会破坏 wt
/// 命令行解析的元字符(`;` `"`)。不满足则返回 None（调用方退化为不带 -d）。
/// 在 PATH 各目录中查找指定文件是否存在。不 spawn `where` 子进程——GUI 进程冷启动后
/// 首次 spawn 控制台子进程要数秒（新建 conhost + 杀软扫描），而同步命令跑在主线程，
/// 会把整个事件循环（所有窗口）堵死，这正是 0.2.0 设置页在 Windows 上"卡死"的根因。
/// 用 symlink_metadata 而非 exists()：wt.exe 通常是 App Execution Alias
/// （APPEXECLINK reparse point），fs::metadata 跟随它会失败、误判为不存在。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn path_has_exe(path_var: &std::ffi::OsStr, exe: &str) -> bool {
    std::env::split_paths(path_var).any(|dir| dir.join(exe).symlink_metadata().is_ok())
}

/// Windows Terminal（wt.exe）是否在 PATH 上。进程内缓存：安装状态运行期间基本不变，
/// resume_session 每次恢复会话都要查询，保持微秒级。
#[cfg(target_os = "windows")]
pub(crate) fn wt_available() -> bool {
    use std::sync::OnceLock;
    static WT_ON_PATH: OnceLock<bool> = OnceLock::new();
    *WT_ON_PATH.get_or_init(|| std::env::var_os("PATH").is_some_and(|p| path_has_exe(&p, "wt.exe")))
}

/// PowerShell 7（pwsh.exe）是否在 PATH 上。进程内缓存，同 wt_available。
/// 一键安装用它优先于 Windows PowerShell 5.1（见 build_install_command 说明）。
#[cfg(target_os = "windows")]
pub(crate) fn pwsh_available() -> bool {
    use std::sync::OnceLock;
    static PWSH_ON_PATH: OnceLock<bool> = OnceLock::new();
    *PWSH_ON_PATH
        .get_or_init(|| std::env::var_os("PATH").is_some_and(|p| path_has_exe(&p, "pwsh.exe")))
}

/// 定位 Windows Terminal 的 settings.json（Store 版 / Preview / 未打包版三处）。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn wt_settings_path() -> Option<PathBuf> {
    let base = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    [
        r"Packages\Microsoft.WindowsTerminal_8wekyb3d8bbwe\LocalState\settings.json",
        r"Packages\Microsoft.WindowsTerminalPreview_8wekyb3d8bbwe\LocalState\settings.json",
        r"Microsoft\Windows Terminal\settings.json",
    ]
    .into_iter()
    .map(|rel| base.join(rel))
    .find(|p| p.is_file())
}

/// 去掉 JSONC 注释（WT settings.json 允许 // 与 /* */，且字符串里常有 URL 的 //）。
/// 按字节扫描、正确跳过字符串与转义，不破坏多字节 UTF-8（profile 名可能含中文）。纯函数便于单测。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn strip_jsonc_comments(src: &str) -> String {
    let b = src.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    let mut in_str = false;
    while i < b.len() {
        let c = b[i];
        if in_str {
            out.push(c);
            if c == b'\\' && i + 1 < b.len() {
                out.push(b[i + 1]); // 保留转义字符，避免把 \" 误判为字符串结束
                i += 2;
                continue;
            }
            if c == b'"' {
                in_str = false;
            }
            i += 1;
        } else if c == b'"' {
            in_str = true;
            out.push(c);
            i += 1;
        } else if c == b'/' && i + 1 < b.len() && b[i + 1] == b'/' {
            i += 2;
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if c == b'/' && i + 1 < b.len() && b[i + 1] == b'*' {
            i += 2;
            while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(b.len());
        } else {
            out.push(c);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| src.to_string())
}

/// 从 WT settings.json 的 JSON 取默认 profile 名：defaultProfile 为 GUID 时在 profiles.list
/// 按 guid 找 name（大小写不敏感）；本身是名字则直接用。找不到则 None。纯函数便于单测。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn parse_wt_default_profile(v: &serde_json::Value) -> Option<String> {
    let def = v.get("defaultProfile").and_then(|x| x.as_str())?.trim();
    if def.is_empty() {
        return None;
    }
    if !def.starts_with('{') {
        return Some(def.to_string()); // 直接配的是 profile 名
    }
    // 新格式 profiles.list 是数组；老格式 profiles 直接是数组。
    let list = v.get("profiles").and_then(|p| {
        p.get("list")
            .and_then(|l| l.as_array())
            .or_else(|| p.as_array())
    })?;
    list.iter().find_map(|prof| {
        let guid = prof.get("guid").and_then(|g| g.as_str())?;
        guid.eq_ignore_ascii_case(def)
            .then(|| {
                prof.get("name")
                    .and_then(|n| n.as_str())
                    .map(str::to_string)
            })
            .flatten()
    })
}

/// 用户 WT 默认 profile 名（多为 PowerShell）。进程内缓存：与 wt_available 一致，运行期基本不变
/// （改了默认 profile 需重启 app 才生效）。读不到/解析失败/无匹配 → None，调用方退化为不带 -p。
#[cfg(target_os = "windows")]
pub(crate) fn wt_default_profile() -> Option<String> {
    use std::sync::OnceLock;
    static PROFILE: OnceLock<Option<String>> = OnceLock::new();
    PROFILE
        .get_or_init(|| {
            let raw = std::fs::read_to_string(wt_settings_path()?).ok()?;
            let v: serde_json::Value = serde_json::from_str(&strip_jsonc_comments(&raw)).ok()?;
            parse_wt_default_profile(&v)
        })
        .clone()
}

#[cfg(target_os = "windows")]
pub(crate) fn safe_cwd(cwd: Option<&str>) -> Option<String> {
    let d = cwd?.trim();
    // 含 ; " 会破坏命令行解析；以 - 开头会被 wt 当成选项（真实 Windows 路径不会以 - 开头）。
    if d.is_empty() || d.contains([';', '"']) || d.starts_with('-') {
        return None;
    }
    std::path::Path::new(d).is_dir().then(|| d.to_string())
}

/// macOS resume 的 cwd 准入：None/空白走无目录脚本（合法）；给了目录就必须真实存在——
/// 目录已删时 AppleScript 里 `cd` 失败被 `&&` 短路，resume 根本没跑，osascript 却返回成功
/// （假恢复：终端空空，DB 却已乐观复活）。与 Windows 侧 safe_cwd 的 is_dir 校验同一纪律。
/// 纯函数便于在非 macOS 上单测。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn mac_resume_cwd_valid(cwd: Option<&str>) -> bool {
    match cwd.map(str::trim).filter(|d| !d.is_empty()) {
        Some(dir) => std::path::Path::new(dir).is_dir(),
        None => true,
    }
}

/// 把 resume 命令 argv 拼成交给 `powershell -Command` / `cmd /k` 的单行命令串。
/// kimi/codex 的可执行是 USERPROFILE 下的绝对路径，用户名可含空格 / $ / ' / % 等合法字符：
/// - PowerShell：含空白或 $ ` ' 的参数用**单引号字面量**包裹（内嵌单引号翻倍）——双引号内 $ 与反引号
///   仍会被插值展开（如 C:\Users\a$b 被吞成 C:\Users\a），单引号内一切按字面处理；带引号的命令路径
///   需以调用运算符 `&` 前缀。
/// - cmd：含空白的参数加双引号。cmd 没有字面量引用机制，引号内成对的 %VAR% 仍会展开——属 cmd 本身
///   限制，用户名含 % 的机器请改用 wt/powershell（此处不做 ^ 转义：引号内 ^ 会按字面残留）。
///
/// 纯函数便于单测。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn shell_join_for_windows(args: &[String], powershell: bool) -> String {
    if powershell {
        let quoted: Vec<String> = args
            .iter()
            .map(|a| {
                if a.chars().any(char::is_whitespace)
                    || a.contains([
                        '$', '`', '\'', '"', '&', ';', '|', '<', '>', '(', ')', '{', '}',
                    ])
                {
                    format!("'{}'", a.replace('\'', "''"))
                } else {
                    a.clone()
                }
            })
            .collect();
        let joined = quoted.join(" ");
        if quoted.first().is_some_and(|f| f.starts_with('\'')) {
            format!("& {joined}")
        } else {
            joined
        }
    } else {
        args.iter()
            .map(|a| {
                if a.chars().any(char::is_whitespace) {
                    format!("\"{a}\"")
                } else {
                    a.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// 把 agent 命令串包进 `try { … } finally { … }`，退出时收回 TUI 遗留的 DEC 私有模式。
///
/// 外部终端是 `-NoExit`：agent 退出后窗口**留在 shell 提示符**，而 agent 崩溃 / 被
/// Ctrl-C 强退时来不及自己收模式。残留的鼠标上报（1000/1002/1003）会让终端把每一次
/// 鼠标移动都当输入灌进 shell 的 stdin，PSReadLine 逐个回显——屏幕上字符不停地刷
/// （实拍报告「退出 agent 后管道内的字符一直在刷」）；括号粘贴 2004 让之后的粘贴带上
/// `ESC[200~`；备用屏 1049 把 shell 关进没有 scrollback 的那一屏；`?25l` 让光标消失。
/// attach 客户端有同款收回（reporter 的 `MODES_OFF`），这条路没有客户端进程可依靠，
/// 只能由 shell 自己在 agent 之后补一句。
///
/// 用 `finally` 而不是 `;` 追加：Ctrl-C 会中断整条命令串，`;` 后的语句根本不执行——
/// 而那**正是**最需要收回的场景（正常 `/exit` 的 agent 自己就收了）。finally 在
/// PipelineStoppedException 下照常执行。
///
/// ESC 用 `[char]27` 而非双引号插值：`"$e[?1003l"` 里 PowerShell 会把 `$e[` 当索引解析。
/// 序列内容与顺序见 reporter 的 `MODES_OFF`（鼠标/粘贴在前、备用屏在后）。全部幂等。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn wrap_with_terminal_restore(cmd: &str) -> String {
    const MODES: &str = "'?1003l','?1002l','?1000l','?1006l','?1005l','?1015l','?2004l','?1049l','?1047l','?47l','?25h','0m'";
    format!(
        "try{{ {cmd} }}finally{{$e=[char]27;[Console]::Write(((@({MODES})|ForEach-Object{{$e+'['+$_}}) -join ''))}}"
    )
}

// ═══ 代理环境变量的注入前缀 ═══
//
// codex / kimi 没法从配置文件配代理（见 meowo_agent::proxy 的能力表），只认进程环境变量。而
// `Command::env()` 在这里**靠不住**：wt 会把请求交给**已存在的** Windows Terminal 实例去开标签、
// wezterm 交给 mux server、macOS 的 Terminal.app 更是早就在跑了——新进程都不是我们的子进程，
// 继承不到我们设的 env。唯一可靠的办法是把赋值**写进命令串**本身。
//
// 于是代理串（用户填的）会进到 shell 命令里 → 三种 shell 各自的转义必须做对，否则就是注入面。
// 值虽已过 validate（无空格、协议白名单、host/port 合法），仍按「一律正确转义」处理，不赌。

/// 所有启动路径都先清掉继承的代理变量。否则「直连」只是没有新增变量，仍会继承 Meowo
/// 自己启动时的 HTTPS_PROXY / ALL_PROXY；自定义 HTTP 代理也可能被旧的 ALL_PROXY 抢走。
pub(crate) const PROXY_ENV_KEYS: [&str; 8] = [
    "HTTPS_PROXY",
    "HTTP_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "https_proxy",
    "http_proxy",
    "all_proxy",
    "no_proxy",
];

/// 把 env 装进**我们自己 spawn 的**子进程（powershell / cmd）。密钥因此完全不经命令行——
/// 命令行是同用户任意进程可读的（`Get-CimInstance Win32_Process`），而中转 API key 与带
/// `user:pass@` 的代理地址都在这份 env 里。先清掉继承的代理变量，语义同 `env_prefix_powershell`
/// 的 `$env:K=$null`（「直连」必须名副其实，不能让父进程的代理漏下去）。
#[cfg(target_os = "windows")]
fn apply_env_to_child(command: &mut std::process::Command, env: &[(String, String)]) {
    // 先剥离父进程继承的 agent 会话标记与 profile 目录（如从 Orca / Claude 终端拉起 Meowo 时
    // 漏进来的 `CLAUDE_CONFIG_DIR` / `CLAUDECODE`），再清代理变量，最后覆写目标账号 env。
    crate::clean_env::strip_inherited_agent_env_cmd(command, true);
    for key in PROXY_ENV_KEYS {
        command.env_remove(key);
    }
    for (key, value) in env {
        command.env(key, value);
    }
}

/// wt / wezterm 专用的 env 注入前缀：赋值写进临时文件，命令串里只出现文件路径。
///
/// 这两个终端**不是我们的子进程**（wezterm 由 mux server 起、wt 交给已存在的实例），
/// [`apply_env_to_child`] 那条路走不通，只能经命令串——而命令串（哪怕 base64 编码）
/// 对同机同用户进程完全可读。起因与 macOS 的 [`env_source_prefix_posix`] 一模一样。
///
/// 文件落在 `%TEMP%`（`C:\Users\<u>\AppData\Local\Temp`，继承的 ACL 就是「本人 + SYSTEM +
/// Administrators」，与 unix 0600 等效），`create_new` 杜绝符号链接/抢占覆写，命令跑完即删。
///
/// **不用 `. 'x.ps1'` 点源**：那属于脚本文件执行，受 ExecutionPolicy 管辖，Restricted 策略下
/// 直接失败。改用 `Get-Content` 逐行 `Set-Item env:`——它是普通 cmdlet 调用，不受策略限制，
/// 也不必引入 `Invoke-Expression`。行格式 `KEY=VALUE`，按**首个** `=` 切分（代理地址里的
/// `=` 不会被切坏）；值含换行的无法用行格式承载，直接丢弃（API key / 代理地址都是单行）。
///
/// env 为空时不建文件，只回清理语句——没有秘密可藏，少一个临时文件少一处失败点。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn env_source_prefix_windows(env: &[(String, String)]) -> Result<String, String> {
    let clear: String = PROXY_ENV_KEYS
        .iter()
        .copied()
        .chain(crate::clean_env::inherited_agent_env_keys(true))
        .map(|k| format!("$env:{k}=$null; "))
        .collect();
    let usable: Vec<&(String, String)> = env
        .iter()
        .filter(|(k, v)| !k.contains(['\r', '\n']) && !v.contains(['\r', '\n']))
        .collect();
    if usable.is_empty() {
        return Ok(clear);
    }
    let mut content = String::new();
    for (key, value) in &usable {
        content.push_str(&format!("{key}={value}\n"));
    }
    let dir = std::env::temp_dir();
    for _ in 0..3 {
        let mut token = [0u8; 8];
        if getrandom::fill(&mut token).is_err() {
            token = u64::from(std::process::id()).to_le_bytes();
        }
        let token_hex: String = token.iter().map(|b| format!("{b:02x}")).collect();
        let path = dir.join(format!("meowo-env-{}-{token_hex}.txt", std::process::id()));
        let Ok(mut file) = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        else {
            continue;
        };
        use std::io::Write as _;
        if let Err(error) = file.write_all(content.as_bytes()) {
            let _ = std::fs::remove_file(&path);
            return Err(format!("写入启动配置失败：{error}"));
        }
        drop(file);
        // PowerShell 单引号字面量:内嵌单引号翻倍转义(与 env_prefix_powershell 同源)。
        let quoted = path.to_string_lossy().replace('\'', "''");
        return Ok(format!(
            "{clear}Get-Content -LiteralPath '{quoted}' | ForEach-Object {{ $i = $_.IndexOf('='); if ($i -gt 0) {{ Set-Item -Path ('env:' + $_.Substring(0, $i)) -Value $_.Substring($i + 1) }} }}; Remove-Item -Force -LiteralPath '{quoted}'; "
        ));
    }
    Err("无法创建 env 注入临时文件".into())
}

/// POSIX shell 参数逐项单引号包裹并拼接；单引号按 `'\''` 转义。
///
/// 例：`["a", "b'c"] -> "'a' 'b'\''c'"`。
///
/// 刻意留在 cfg 之外（allow 而非 cfg 门控）：纯字符串逻辑全平台可编译可单测，
/// Ghostty 本身也支持 Linux——将来加 Linux 终端集成时直接复用（纪律同 `resume_argv_for`）。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn shell_join_for_posix(args: &[String]) -> String {
    args.iter()
        .map(|arg| format!("'{}'", arg.replace('\'', r"'\''")))
        .collect::<Vec<_>>()
        .join(" ")
}

/// 组装给 Ghostty 执行的一条 `sh -lc` 命令。
///
/// - `env_prefix` 形如 `source '<tmp>' && rm -f '<tmp>' && `（见 `env_source_prefix_posix`）；
/// - `cwd` 非空时先 `cd` 到目标目录（转义同上）；
/// - `argv` 逐项按 POSIX 单引号规则转义并拼接。
///
/// `argv` 为空时返回 `None`，调用方应视为不可执行。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn ghostty_shell_command(cwd: Option<&str>, argv: &[String], env_prefix: &str) -> Option<String> {
    if argv.is_empty() {
        return None;
    }
    let run = format!("{env_prefix}{}", shell_join_for_posix(argv));
    let cmd = match cwd.map(str::trim) {
        Some("") | None => run,
        Some(dir) => format!("cd '{}' && {run}", dir.replace('\'', r"'\''")),
    };
    Some(cmd)
}

/// 用 Ghostty 新开终端并执行恢复命令。
///
/// 经 `open -na Ghostty --args -e /bin/sh -lc <cmd>` 拉起——`open` 走 LaunchServices，
/// `Command::env` 传不进去，env 注入只能靠命令里 source 临时文件（正好与既有纪律一致）。
/// `-n` 是必须的：不带它时对已运行的应用 `--args` 根本不会送达；代价是每次都新起一个
/// Ghostty 实例。返回值表示是否成功发起 spawn（不等待命令执行完成）。
#[cfg(target_os = "macos")]
fn resume_session_ghostty(cwd: Option<&str>, argv: &[String], env_prefix: &str) -> bool {
    let Some(cmd) = ghostty_shell_command(cwd, argv, env_prefix) else {
        return false;
    };
    // spawn_detached：拉起后后台 wait 回收，常驻进程下不留 <defunct> 僵尸。
    crate::fsutil::spawn_detached(
        std::process::Command::new("open")
            .args(["-na", "Ghostty", "--args", "-e", "/bin/sh", "-lc", &cmd]),
    )
    .is_ok()
}

/// macOS 恢复会话的 env 注入文件：赋值写进临时文件（unix 下创建即 0600），终端命令只出现
/// `source '<tmp>' && rm -f '<tmp>' && ` 前缀——密钥值不再落在可见命令行上。
///
/// 起因：恢复会话的 env 带着中转 API key（ANTHROPIC_API_KEY / KIMI_MODEL_API_KEY
/// 等），此前由内联前缀（已删除的 `env_prefix_posix`）拼成 `K='sk-…' `
/// 直接进终端命令——iTerm2 会把这行命令写进 ~/.zsh_history，Terminal.app 则留在滚动
/// 缓冲区，都是明文落盘。
/// 文件由恢复命令 source 成功后立即自删；命令若没来得及执行（窗口被直接关掉），残留文件
/// 权限 0600 仅本人可读，并随 $TMPDIR 周期清理。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn env_source_prefix_posix(env: &[(String, String)]) -> Result<String, String> {
    // source 进来的赋值必须 export 才会传给恢复出来的子进程；unset 清掉继承的代理变量与
    // 父 agent 会话标记/profile 目录（防止外层 `CLAUDE_CONFIG_DIR` 覆盖默认账号恢复），
    // 值按 POSIX 单引号规则转义（`'` → `'\''`）。
    let unset_keys: Vec<&str> = PROXY_ENV_KEYS
        .iter()
        .copied()
        .chain(crate::clean_env::inherited_agent_env_keys(true))
        .collect();
    let mut content = format!("unset {}\n", unset_keys.join(" "));
    for (key, value) in env {
        content.push_str(&format!(
            "export {key}='{}'\n",
            value.replace('\'', r"'\''")
        ));
    }
    let dir = std::env::temp_dir();
    // create_new 杜绝符号链接/抢占覆写；撞名（概率可忽略）换名重试。
    for _ in 0..3 {
        let mut token = [0u8; 8];
        if getrandom::fill(&mut token).is_err() {
            // OS RNG 不可用属于极端退化；混入进程号即可，文件本就是 0600。
            token = u64::from(std::process::id()).to_le_bytes();
        }
        let token_hex: String = token.iter().map(|b| format!("{b:02x}")).collect();
        let path = dir.join(format!("meowo-env-{}-{token_hex}", std::process::id()));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        // 0600 必须与创建同一步完成：先建后 chmod 会留出一个默认权限的窗口期，
        // 而密钥内容恰好在这个窗口期内写入。
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let Ok(mut file) = options.open(&path) else {
            continue;
        };
        use std::io::Write as _;
        if let Err(error) = file.write_all(content.as_bytes()) {
            let _ = std::fs::remove_file(&path);
            return Err(format!("写入启动配置失败：{error}"));
        }
        drop(file);
        // 路径按同一套单引号规则转义后拼进 source/rm（temp_dir 一般不会带引号，纪律不松）。
        let quoted = path.to_string_lossy().replace('\'', r"'\''");
        return Ok(format!("source '{quoted}' && rm -f '{quoted}' && "));
    }
    Err("无法创建 env 注入临时文件".into())
}

/// 在 `cwd` 打开一个终端并运行 `argv`，终端类型由 `terminal`（同 settings.resume_terminal 取值）决定。
/// resume（`claude --resume <id>`）与 new（裸 `claude`）共用——唯一区别是传入的 argv。成功返回 true。
/// Windows：powershell/cmd/wezterm/wt，缺失回退链同 resume 旧逻辑；wt 分支独立传 argv 不拼 shell 串。
#[cfg(target_os = "windows")]
pub(crate) fn spawn_in_terminal(
    argv: &[String],
    cwd: Option<&str>,
    terminal: &str,
    env: &[(String, String)],
) -> bool {
    spawn_windows(argv, cwd, terminal, env, None)
}

/// 外部终端通常由另一个进程开标签。只收到终端的启动回执还不知道命令有没有执行。
/// 在独立临时目录中只写状态，不放参数或环境。观察结束后目录自动清理。
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) fn spawn_resume_in_terminal(
    argv: &[String],
    cwd: Option<&str>,
    terminal: &str,
    env: &[(String, String)],
    attempt: &meowo_reporter::resume::Attempt,
) -> bool {
    use std::time::{Duration, Instant};
    let Ok(dir) = tempfile::tempdir() else { return false };
    let receipt = dir.path().join("startup");
    #[cfg(target_os = "windows")]
    let spawned = spawn_windows(argv, cwd, terminal, env, Some(&receipt));
    #[cfg(target_os = "macos")]
    let spawned = {
        let mut wrapped = vec![
            "/bin/sh".to_string(), "-c".into(),
            r#"r=$1; shift; printf 'started:%s' "$$" > "$r" || exit 1; "$@"; rc=$?; if [ -f "$r" ]; then if [ "$rc" = 0 ]; then printf finished > "$r"; else printf failed > "$r"; fi; fi; exit "$rc""#.into(),
            "meowo-resume".into(), receipt.to_string_lossy().into_owned(),
        ];
        wrapped.extend_from_slice(argv);
        spawn_in_terminal(&wrapped, cwd, terminal, env)
    };
    if !spawned { return false; }
    attempt.spawned();
    let start = Instant::now();
    let mut running = None;
    loop {
        match std::fs::read_to_string(&receipt).as_deref() {
            Ok("failed") => return false,
            Ok("finished") => return true,
            Ok(value) if value.starts_with("started:") => {
                let elapsed = running.get_or_insert_with(Instant::now).elapsed();
                if elapsed >= Duration::from_secs(3)
                    || (elapsed >= Duration::from_secs(1) && attempt.connected())
                {
                    // 外壳被中断就再也写不出失败结果。核对写启动回执的进程，不能只看遗留文件。
                    let Some(pid) = value[8..].parse::<u32>().ok().filter(|p| *p > 0) else { return false };
                    #[cfg(target_os = "windows")]
                    let alive = crate::proc::snapshot_processes().contains_key(&pid);
                    #[cfg(target_os = "macos")]
                    let alive = i32::try_from(pid).is_ok_and(|pid| {
                        // SAFETY: 信号 0 只检查当前用户启动的外壳是否仍存在。
                        unsafe { libc::kill(pid, 0) == 0 }
                    });
                    // 探活时命令可能正好结束，再读一次以终态为准。
                    match std::fs::read_to_string(&receipt).as_deref() {
                        Ok("finished") => return true,
                        Ok(latest) if latest == value => return alive,
                        _ => continue,
                    }
                }
            }
            _ if start.elapsed() >= Duration::from_secs(10) => return false,
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[cfg(target_os = "windows")]
fn spawn_windows(
    argv: &[String],
    cwd: Option<&str>,
    terminal: &str,
    env: &[(String, String)],
    receipt: Option<&std::path::Path>,
) -> bool {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

    let dir = safe_cwd(cwd);
    // 选了 wt/默认但没装 wt → 回退 PowerShell；选了 wezterm 但已卸载 → 落回 wt/powershell。
    let eff = match terminal {
        "powershell" => "powershell",
        "cmd" => "cmd",
        "wezterm" if wezterm::available() => "wezterm",
        _ if wt_available() => "wt",
        _ => "powershell",
    };
    // wt / wezterm 不是我们的子进程,env 只能经命令串注入,密钥于是落在命令行上——
    // 同机任意同用户进程 `Get-CimInstance Win32_Process` 就能读走(EDR/脚本块日志同样留存)。
    // 改成临时文件承载(见 env_source_prefix_windows);powershell/cmd 是我们自己 spawn 的,
    // 走 Command::env 连命令行都不碰,最干净。macOS 早就为同一问题改过(env_source_prefix_posix)。
    let outsourced_prefix = match eff {
        "wezterm" | "wt" => match env_source_prefix_windows(env) {
            Ok(prefix) => prefix,
            Err(error) => {
                eprintln!("准备终端环境变量失败：{error}");
                return false;
            }
        },
        _ => String::new(),
    };
    let spawned: std::io::Result<()> = match eff {
        "powershell" => {
            // env 直接进子进程环境,不拼进 -Command:密钥不上命令行。
            let cmd = external_windows_command(argv, receipt);
            let mut c = Command::new("powershell");
            c.args(["-NoExit", "-Command", &cmd]);
            apply_env_to_child(&mut c, env);
            if let Some(d) = &dir {
                c.current_dir(d);
            }
            c.creation_flags(CREATE_NEW_CONSOLE).spawn().map(|_| ())
        }
        "cmd" => {
            // cmd 没有能覆盖 %, !, ^, 嵌套引号等全部情况的字面 argv 语法。把真实 argv 放进
            // PowerShell EncodedCommand，cmd 只看到固定开关与 base64，避免用户路径/中转模型变成语法。
            // env 同样走子进程环境(cmd 是我们的子进程,内层 powershell 继承它)。
            let wrapped = encoded_windows_command(argv, "", receipt);
            let cmd = shell_join_for_windows(&wrapped, false);
            let mut c = Command::new("cmd");
            c.raw_arg("/k").raw_arg(cmd);
            apply_env_to_child(&mut c, env);
            if let Some(d) = &dir {
                c.current_dir(d);
            }
            c.creation_flags(CREATE_NEW_CONSOLE).spawn().map(|_| ())
        }
        // wezterm / wt 都不是我们的子进程（前者由 mux server 起、后者交给已存在的 wt 实例），
        // Command::env() 传不过去 → 有代理要注入时，改成让它们跑一层 PowerShell 来设变量。
        // 无代理时保持原样（直接跑 agent），把行为变更严格限制在用了代理的用户身上。
        "wezterm" => wezterm::resume(
            dir.as_deref(),
            &encoded_windows_command(argv, &outsourced_prefix, receipt),
        ),
        _ => {
            let mut args: Vec<String> = vec!["-w".into(), "0".into(), "nt".into()];
            if let Some(p) = wt_default_profile() {
                args.push("-p".into());
                args.push(p);
            }
            if let Some(d) = &dir {
                args.push("-d".into());
                args.push(d.clone());
            }
            args.extend(encoded_windows_command(argv, &outsourced_prefix, receipt));
            Command::new("wt").args(&args).spawn().map(|_| ())
        }
    };
    match spawned {
        Ok(()) => true,
        Err(e) => {
            eprintln!("打开终端 {eff} 失败：{e}");
            false
        }
    }
}

/// 给「不是我们子进程」的终端（wt / wezterm）用：把 argv 包进一层 PowerShell，好让代理环境变量
/// 能经命令串设进去。即使 `env` 为空也要包一层，以落实「直连」必须清掉继承代理的语义。
///
/// 必须使用 `-EncodedCommand`：Windows Terminal 会把普通 `-Command` 参数里的 `;` 重新解释成
/// 自己的多命令分隔符，于是八条清理环境变量语句会各开一个 tab，并把末尾 agent 路径的引号拆坏。
#[cfg(any(test, target_os = "windows"))]
fn external_windows_command(argv: &[String], receipt: Option<&std::path::Path>) -> String {
    let command = shell_join_for_windows(argv, true);
    let Some(path) = receipt else { return wrap_with_terminal_restore(&command) };
    let path = path.to_string_lossy().replace('\'', "''");
    // 只在恢复观察期回报错误。长会话日后退出时不得重建已清理的回执。
    let failure = format!("if ([IO.File]::Exists('{path}')) {{ [IO.File]::WriteAllText('{path}','failed') }}");
    let success = format!("if ([IO.File]::Exists('{path}')) {{ [IO.File]::WriteAllText('{path}','finished') }}");
    wrap_with_terminal_restore(&format!(
        "[IO.File]::WriteAllText('{path}', ('started:' + $PID)); try {{ {command}; if ($?) {{ {success} }} else {{ {failure} }} }} catch {{ {failure}; throw }}"
    ))
}

#[cfg(any(test, target_os = "windows"))]
fn encoded_windows_command(argv: &[String], env_prefix: &str, receipt: Option<&std::path::Path>) -> Vec<String> {
    use base64::Engine;

    // 环境变量赋值留在 try 外：它们要对 agent 退出后用户在同一窗口手敲的命令继续生效。
    let cmd = format!(
        "{env_prefix}{}",
        external_windows_command(argv, receipt)
    );
    let utf16le: Vec<u8> = cmd.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let encoded = base64::engine::general_purpose::STANDARD.encode(utf16le);
    vec![
        "powershell".into(),
        "-NoExit".into(),
        "-EncodedCommand".into(),
        encoded,
    ]
}

/// macOS 版：按 terminal 选 Terminal.app/iTerm2/Ghostty（iTerm2/Ghostty 未装回退 Terminal）。
/// Terminal/iTerm2 走 AppleScript；Ghostty 无 AppleScript，走 `open -na`。成功 true。
#[cfg(target_os = "macos")]
pub(crate) fn spawn_in_terminal(
    argv: &[String],
    cwd: Option<&str>,
    terminal: &str,
    env: &[(String, String)],
) -> bool {
    if terminal.eq_ignore_ascii_case("ghostty") && ghostty_installed() {
        // env/cwd 的处理次序与下方 AppleScript 路径一字不差：先建密钥注入文件，再验 cwd。
        let Ok(env_prefix) = env_source_prefix_posix(env) else {
            return false;
        };
        if !mac_resume_cwd_valid(cwd) {
            return false;
        }
        return resume_session_ghostty(cwd, argv, &env_prefix);
    }
    use crate::term_script::TermKind;
    let kind = match crate::term_script::resume_kind_from_setting(terminal) {
        TermKind::ITerm2 if iterm_installed() => TermKind::ITerm2,
        TermKind::ITerm2 => TermKind::Terminal,
        other => other,
    };
    // env 里可能带中转 API key：写进 0600 临时文件由终端命令 source，不再拼进可见命令行
    // （iTerm2 会把它写进 shell history，Terminal.app 留在滚动缓冲区）。建不出文件时宁可
    // 恢复失败（调用方回滚乐观复活），也不回退到把密钥敲进终端的旧形式。
    let Ok(env_prefix) = env_source_prefix_posix(env) else {
        return false;
    };
    // cwd 必须真实存在：目录已删时 AppleScript 里 cd 失败被 && 短路，resume 没跑却返回成功
    // （假恢复）。返回 false 由调用方回滚乐观复活。
    if !mac_resume_cwd_valid(cwd) {
        return false;
    }
    crate::macos::terminal::resume_session_mac(cwd, argv, kind, &env_prefix)
}

/// 其它平台无终端集成。
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub(crate) fn spawn_in_terminal(
    _argv: &[String],
    _cwd: Option<&str>,
    _terminal: &str,
    _env: &[(String, String)],
) -> bool {
    false
}

#[cfg(test)]
mod proxy_env_tests {
    use super::*;

    fn decode_wrapped_command(wrapped: &[String]) -> String {
        use base64::Engine;

        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&wrapped[3])
            .unwrap();
        let utf16: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        String::from_utf16(&utf16).unwrap()
    }

    fn env(v: &str) -> Vec<(String, String)> {
        vec![
            ("HTTPS_PROXY".into(), v.into()),
            ("HTTP_PROXY".into(), v.into()),
        ]
    }

    #[test]
    fn windows_prefix_sets_vars_before_the_command() {
        let p = env_source_prefix_windows(&env("http://127.0.0.1:7890")).unwrap();
        // 清理继承的代理在前(直连语义),读取文件设值在后。
        assert!(p.starts_with("$env:HTTPS_PROXY=$null; "));
        assert!(p.contains("Set-Item -Path ('env:' + "));
        // 与命令串拼起来必须是「先设值、再执行」。
        let cmd = format!(
            "{p}{}",
            shell_join_for_windows(&["claude".to_string()], true)
        );
        assert!(cmd.starts_with("$env:HTTPS_PROXY="));
        assert!(cmd.ends_with("claude"));
        if let Some(path) = p
            .split_once("Get-Content -LiteralPath '")
            .and_then(|(_, rest)| rest.split_once('\''))
            .map(|(x, _)| x.to_string())
        {
            let _ = std::fs::remove_file(path);
        }
    }

    /// 恢复会话的 env 带着中转 API key：赋值必须写进 0600 临时文件，可见命令行只剩
    /// `source <tmp> && rm -f <tmp> &&`——否则 iTerm2 把它写进 ~/.zsh_history、
    /// Terminal.app 留在滚动缓冲区，都是明文落盘。
    #[test]
    fn posix_env_moves_secrets_into_a_sourced_file() {
        let secret_env = vec![
            ("ANTHROPIC_API_KEY".to_string(), "sk-ant-secret".to_string()),
            (
                "HTTPS_PROXY".to_string(),
                "http://127.0.0.1:7890".to_string(),
            ),
        ];
        let prefix = env_source_prefix_posix(&secret_env).unwrap();
        // 可见命令行只有 source/rm 与文件路径——密钥值绝不能出现在其中。
        assert!(prefix.starts_with("source '"));
        assert!(prefix.contains("' && rm -f '"));
        assert!(prefix.ends_with("' && "));
        assert!(!prefix.contains("sk-ant-secret"), "prefix={prefix}");
        assert!(!prefix.contains("7890"), "prefix={prefix}");
        // source 与 rm 指向同一文件；文件内容含 unset 清理与 export 赋值。
        let path = prefix
            .trim_start_matches("source '")
            .split('\'')
            .next()
            .unwrap();
        assert!(prefix.contains(&format!("rm -f '{path}'")));
        let content = std::fs::read_to_string(path).unwrap();
        assert!(content.starts_with("unset HTTPS_PROXY HTTP_PROXY ALL_PROXY NO_PROXY "));
        assert!(content.contains("export ANTHROPIC_API_KEY='sk-ant-secret'\n"));
        assert!(content.contains("export HTTPS_PROXY='http://127.0.0.1:7890'\n"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600,
                "密钥文件必须创建即 0600"
            );
        }
        std::fs::remove_file(path).unwrap();
    }

    /// env 文件的转义纪律：值里的单引号闭合不了，注入留在字符串里。
    #[test]
    fn posix_env_file_escapes_quotes_in_values() {
        let evil = vec![("K".to_string(), "a'b;calc".to_string())];
        let prefix = env_source_prefix_posix(&evil).unwrap();
        let path = prefix
            .trim_start_matches("source '")
            .split('\'')
            .next()
            .unwrap();
        let content = std::fs::read_to_string(path).unwrap();
        assert!(content.contains(r"export K='a'\''b;calc'"));
        std::fs::remove_file(path).unwrap();
    }

    /// 代理串是用户输入，会被拼进 shell 命令串——转义必须挡住「闭合引号后接命令」的注入。
    /// 值虽已过 validate（无空格、协议白名单），这里仍按「一律正确转义」把关，不赌。
    /// POSIX 臂见 `posix_env_file_escapes_quotes_in_values`。
    #[test]
    fn quoting_survives_a_value_with_quotes() {
        let evil = vec![("HTTPS_PROXY".to_string(), "http://a'b;calc".to_string())];

        // Windows：值根本不进命令串(powershell/cmd 走 Command::env,wt/wezterm 走临时文件),
        // 注入面因此消失——断言值原样落盘、命令串里找不到它。
        let prefix = env_source_prefix_windows(&evil).unwrap();
        assert!(!prefix.contains("calc"), "值不该出现在命令串里：{prefix}");
        let path = prefix
            .split_once("Get-Content -LiteralPath '")
            .and_then(|(_, rest)| rest.split_once('\''))
            .map(|(p, _)| p.to_string())
            .expect("前缀里应含文件路径");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "HTTPS_PROXY=http://a'b;calc\n"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn empty_env_clears_inherited_proxy_before_launching() {
        // off 的意义是直连，故空 env 也必须清掉继承的代理，而不是原样启动。
        assert!(env_source_prefix_windows(&[])
            .unwrap()
            .contains("$env:ALL_PROXY=$null;"));
        // POSIX 的空 env unset 由 posix_env_moves_secrets_into_a_sourced_file 覆盖。
        let argv = vec![
            "claude".to_string(),
            "--resume".to_string(),
            "abc".to_string(),
        ];
        let wrapped = encoded_windows_command(&argv, &env_source_prefix_windows(&[]).unwrap(), None);
        assert_eq!(wrapped[0], "powershell");
        assert_eq!(wrapped[2], "-EncodedCommand");
        assert!(
            !wrapped[3].contains(';'),
            "WT 可见的参数里不能再出现命令分隔符"
        );
        assert!(decode_wrapped_command(&wrapped).contains("$env:ALL_PROXY=$null;"));
    }

    /// wt / wezterm 的 env 注入不得把值留在命令串上:命令行对同用户任意进程可读,而这份 env
    /// 里有中转 API key 与可能带 user:pass 的代理地址。值应只存在于临时文件中。
    #[test]
    fn wt_env_values_live_in_a_file_not_on_the_command_line() {
        let secrets = vec![
            ("ANTHROPIC_API_KEY".to_string(), "sk-secret-123".to_string()),
            (
                "HTTPS_PROXY".to_string(),
                "http://u:p@127.0.0.1:7890".to_string(),
            ),
        ];
        let prefix = env_source_prefix_windows(&secrets).unwrap();
        // 前缀里只有清理语句、文件路径与读取命令,没有任何密钥。
        assert!(
            !prefix.contains("sk-secret-123"),
            "密钥泄漏进命令串:{prefix}"
        );
        assert!(!prefix.contains("u:p@"), "代理凭据泄漏进命令串:{prefix}");
        assert!(prefix.starts_with("$env:HTTPS_PROXY=$null; "));
        assert!(prefix.contains("Get-Content -LiteralPath '"));
        // 落盘的文件确实带着值,且按首个 '=' 切分不会切坏代理地址。
        let path = prefix
            .split_once("Get-Content -LiteralPath '")
            .and_then(|(_, rest)| rest.split_once('\''))
            .map(|(p, _)| p.to_string())
            .expect("前缀里应含文件路径");
        let body = std::fs::read_to_string(&path).unwrap();
        assert!(body.contains("ANTHROPIC_API_KEY=sk-secret-123\n"));
        assert!(body.contains("HTTPS_PROXY=http://u:p@127.0.0.1:7890\n"));
        // 命令跑完自删;这里手工清掉测试残留。
        assert!(prefix.contains("Remove-Item -Force -LiteralPath '"));
        let _ = std::fs::remove_file(&path);

        // 空 env 不建文件,只回清理语句(没有秘密可藏,少一处失败点)。
        let bare = env_source_prefix_windows(&[]).unwrap();
        assert!(!bare.contains("Get-Content"));
        assert!(bare.contains("$env:ALL_PROXY=$null; "));
    }

    /// 外部终端是 `-NoExit`：agent 退出后窗口留在 shell 提示符。agent 崩溃 / 被 Ctrl-C
    /// 强退时来不及自己收 DEC 私有模式，残留的鼠标上报会让终端把每次鼠标移动都当输入
    /// 灌进 shell、逐个回显——屏幕上字符不停地刷（实拍报告）。
    ///
    /// 收回必须挂 `finally`：Ctrl-C 中断整条命令串，`;` 追加的语句根本不执行，而那正是
    /// 最需要收回的场景（正常 `/exit` 的 agent 自己就收了）。
    #[test]
    fn external_terminal_command_restores_modes_on_exit() {
        let wrapped = wrap_with_terminal_restore("& 'C:/x/claude.exe' --resume ID");
        assert!(
            wrapped.starts_with("try{ & 'C:/x/claude.exe' --resume ID }finally{"),
            "原命令整条进 try：{wrapped}"
        );
        // 鼠标上报全家 + 括号粘贴 + 备用屏 + 光标，与 reporter 的 MODES_OFF 同一份清单。
        for mode in [
            "?1003l", "?1002l", "?1000l", "?1006l", "?1005l", "?1015l", "?2004l", "?1049l",
            "?1047l", "?47l", "?25h",
        ] {
            assert!(wrapped.contains(mode), "收回清单缺 {mode}：{wrapped}");
        }
        // ESC 走 [char]27：双引号插值里 `$e[` 会被 PowerShell 当成索引解析。
        assert!(
            wrapped.contains("[char]27"),
            "ESC 必须用 [char]27：{wrapped}"
        );
        assert!(!wrapped.contains("\"$e["), "不得用双引号插值：{wrapped}");
    }

    /// wt / wezterm 不是我们的子进程（前者交给已存在的 wt 实例、后者交给 mux server），
    /// Command::env() 传不过去 → 必须包一层 PowerShell 把赋值写进命令串。
    #[test]
    fn wt_and_wezterm_get_wrapped_in_a_shell_when_proxied() {
        let argv = vec![
            "C:/x/codex.exe".to_string(),
            "resume".to_string(),
            "sid".to_string(),
        ];
        let prefix = env_source_prefix_windows(&env("http://127.0.0.1:7890")).unwrap();
        let w = encoded_windows_command(&argv, &prefix, None);
        assert_eq!(w[0], "powershell");
        assert_eq!(w[1], "-NoExit");
        assert_eq!(w[2], "-EncodedCommand");
        assert!(!w[3].contains(';'), "WT 不得把脚本拆成多个 tab：{}", w[3]);
        let decoded = decode_wrapped_command(&w);
        assert!(decoded.starts_with("$env:HTTPS_PROXY=$null; "));
        // 值走临时文件,命令串里只有读取语句(见 wt_env_values_live_in_a_file_not_on_the_command_line)。
        assert!(decoded.contains("Get-Content -LiteralPath '"));
        assert!(
            !decoded.contains("127.0.0.1:7890"),
            "代理值不该出现在命令串里"
        );
        assert!(decoded.contains("codex.exe"), "原命令必须还在：{decoded}");
        // 环境变量赋值在 try 外（要对退出后手敲的命令继续生效），agent 命令在 try 内，
        // 终端模式收回在 finally（见 wrap_with_terminal_restore）。
        assert!(
            decoded.contains("try{ ") && decoded.contains("resume sid }finally{"),
            "agent 命令必须整条落在 try 块里：{decoded}"
        );
        assert!(decoded.ends_with("}"), "finally 块收尾：{decoded}");
        if let Some(path) = prefix
            .split_once("Get-Content -LiteralPath '")
            .and_then(|(_, rest)| rest.split_once('\''))
            .map(|(p, _)| p.to_string())
        {
            let _ = std::fs::remove_file(path);
        }
    }

    /// 外部终端（Windows wt/wezterm 与 macOS 终端）在写入目标账号 env 之前，必须先清掉
    /// 继承的父 agent 会话标记与 profile 目录（否则切回默认账号时外层 `CLAUDE_CONFIG_DIR`
    /// 会穿透进子进程，触发 `No conversation found`）。
    #[test]
    fn external_terminal_env_prefixes_clear_inherited_agent_and_profile_vars() {
        let win_bare = env_source_prefix_windows(&[]).unwrap();
        for key in [
            "CLAUDE_CONFIG_DIR",
            "CLAUDECODE",
            "CLAUDE_CODE_ENTRYPOINT",
            "CODEX_HOME",
            "MEOWO_PROFILE",
            "AGY_LLM_GATEWAY_URL",
            "AGY_LLM_GATEWAY_API_KEY",
            "AGY_LLM_GATEWAY_MODELS",
            "AGY_LLM_GATEWAY_HEADERS",
            "AGY_LLM_GATEWAY_WIRE_PROTOCOL",
        ] {
            assert!(
                win_bare.contains(&format!("$env:{key}=$null; ")),
                "Windows 前缀应清理 {key}: {win_bare}"
            );
        }

        let posix_prefix = env_source_prefix_posix(&[(
            "CLAUDE_CONFIG_DIR".to_string(),
            "/tmp/claude-acct".to_string(),
        )])
        .unwrap();
        let path = posix_prefix
            .trim_start_matches("source '")
            .split('\'')
            .next()
            .unwrap();
        let content = std::fs::read_to_string(path).unwrap();
        std::fs::remove_file(path).unwrap();
        let first_line = content.lines().next().unwrap_or("");
        for key in [
            "CLAUDE_CONFIG_DIR",
            "CLAUDECODE",
            "CLAUDE_CODE_ENTRYPOINT",
            "CODEX_HOME",
            "MEOWO_PROFILE",
        ] {
            assert!(
                first_line.split_whitespace().any(|tok| tok == key),
                "POSIX unset 行应清理 {key}: {first_line}"
            );
        }
        assert!(
            content.contains("export CLAUDE_CONFIG_DIR='/tmp/claude-acct'\n"),
            "清理后仍应正常导出目标账号的 CLAUDE_CONFIG_DIR: {content}"
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn apply_env_to_child_strips_inherited_agent_env_before_setting_target() {
        let mut cmd = std::process::Command::new("cmd");
        apply_env_to_child(
            &mut cmd,
            &[("CLAUDE_CONFIG_DIR".into(), "C:/target-acct".into())],
        );
        let envs: std::collections::HashMap<_, _> = cmd
            .get_envs()
            .map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|s| s.to_string_lossy().into_owned())))
            .collect();
        assert_eq!(envs.get("CLAUDECODE"), Some(&None));
        assert_eq!(envs.get("CODEX_HOME"), Some(&None));
        assert_eq!(envs.get("MEOWO_PROFILE"), Some(&None));
        assert_eq!(
            envs.get("CLAUDE_CONFIG_DIR"),
            Some(&Some("C:/target-acct".to_string())),
            "剥离父级后目标账号的显式 env 必须保留"
        );
    }

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    #[test]
    fn missing_transcript_keeps_target_profile_only_when_history_is_shared() {
        assert_eq!(
            fallback_profile_when_transcript_missing(
                Some("acct-2".to_string()),
                None,
                true,
            ),
            Some("acct-2".to_string()),
            "共享历史目录已链通时，扫描不到单条 transcript 也不得回退到旧账号"
        );
        assert_eq!(
            fallback_profile_when_transcript_missing(
                None,
                Some("acct-old".to_string()),
                true,
            ),
            None,
            "切回默认账号且共享历史已链通时，应保留默认账号"
        );
        assert_eq!(
            fallback_profile_when_transcript_missing(
                Some("acct-2".to_string()),
                Some("acct-old".to_string()),
                false,
            ),
            Some("acct-old".to_string()),
            "未共享历史或链接失败时，维持原安全回退逻辑"
        );
    }

    /// macOS resume 的 cwd 准入：None/空白合法（走无目录脚本）；给了目录就必须真实存在，
    /// 否则 AppleScript 里 cd 失败被 && 短路，resume 没跑却返回成功（假恢复）。
    #[test]
    fn mac_resume_cwd_valid_requires_existing_dir() {
        assert!(mac_resume_cwd_valid(None));
        assert!(mac_resume_cwd_valid(Some("")));
        assert!(mac_resume_cwd_valid(Some("   ")));
        let dir = std::env::temp_dir();
        assert!(mac_resume_cwd_valid(dir.to_str()));
        assert!(!mac_resume_cwd_valid(Some(
            "C:/definitely-not-exist/meowo-xyz-123"
        )));
        // 文件不是目录，同样拒收。
        let file = dir.join("meowo-cwd-valid-test-file");
        std::fs::write(&file, b"x").unwrap();
        assert!(!mac_resume_cwd_valid(file.to_str()));
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn ghostty_shell_command_quotes_everything() {
        let argv = vec![
            "claude".to_string(),
            "--resume".to_string(),
            "id'123".to_string(),
        ];
        let cmd =
            ghostty_shell_command(Some("/tmp/a b/c'd"), &argv, "source '/tmp/e' && ").expect("cmd");
        assert_eq!(
            cmd,
            "cd '/tmp/a b/c'\\''d' && source '/tmp/e' && 'claude' '--resume' 'id'\\''123'"
        );
    }

    #[test]
    fn ghostty_shell_command_handles_cwdless_and_empty_argv() {
        let argv = vec!["codex".to_string(), "resume".to_string(), "sid".to_string()];
        let cmd = ghostty_shell_command(None, &argv, "source '/tmp/e' && ").expect("cmd");
        assert_eq!(cmd, "source '/tmp/e' && 'codex' 'resume' 'sid'");
        assert!(ghostty_shell_command(None, &[], "source '/tmp/e' && ").is_none());
    }

    /// open_verified 的白名单复核：测试进程自身不是 agent，必须被拦下（NotAgent）——
    /// 这正是 pid 复用场景的防线：句柄钉住后按镜像路径复核，不杀错进程。
    #[cfg(target_os = "windows")]
    #[test]
    fn open_verified_rejects_the_non_agent_test_process() {
        match AgentProcessHandle::open_verified(std::process::id() as i64) {
            AgentProcessOpen::NotAgent => {}
            AgentProcessOpen::Opened(_) => panic!("非 agent 进程不得通过白名单复核"),
            AgentProcessOpen::Exited => panic!("当前进程明明活着，不该判成 Exited"),
        }
    }

    /// 打不开句柄的 pid 一律按 Exited 归类（调用方再以判活复核区分自然退出与权限问题）。
    #[cfg(target_os = "windows")]
    #[test]
    fn open_verified_reports_exited_for_unopenable_pids() {
        for pid in [0, -1, i64::MAX, 0x0FFF_FFFF] {
            assert!(
                matches!(
                    AgentProcessHandle::open_verified(pid),
                    AgentProcessOpen::Exited
                ),
                "pid={pid} 应判为 Exited"
            );
        }
    }
}

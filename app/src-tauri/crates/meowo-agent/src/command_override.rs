//! 用户在设置 › Agent 里给某家填的「自定义命令」（程序路径或名字）。
//!
//! 宿主（meowo-app）读设置后调 [`set_all`] 灌进来；本 crate 的 `launch_argv` / `is_installed`
//! 都先问这里。放在 crate 内而不是让各调用方自己替换，是因为调用方有几十处（登录、版本探测、
//! 安装后检测、会话启动、探针），漏一处就会出现「设置里改了命令、某个入口仍拉起原程序」。
//!
//! 只换程序，不带参数：参数和环境变量只用于交互会话，由宿主在会话启动处追加。
//! 其它进程不调 [`set_all`]，表为空，行为与改前完全一致；reporter 的版本探测要与宿主一致，
//! 探测前调 [`load_from_settings_file`]。

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::RwLock;

static OVERRIDES: RwLock<BTreeMap<String, String>> = RwLock::new(BTreeMap::new());

/// 整表替换（键＝agent id，值＝用户填的原文，已去首尾空白；空值不该出现在表里）。
pub fn set_all(map: BTreeMap<String, String>) {
    let cleaned = map
        .into_iter()
        .filter_map(|(id, raw)| {
            let raw = clean(&raw);
            (!raw.is_empty()).then_some((id, raw))
        })
        .collect();
    *OVERRIDES.write().unwrap_or_else(|e| e.into_inner()) = cleaned;
}

/// 该 agent 的自定义命令原文。None = 没设，用 Meowo 自己探测到的程序。
pub fn get(id: &str) -> Option<String> {
    OVERRIDES
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(id)
        .cloned()
}

/// 设了自定义命令时的启动 argv 首元素。
///
/// 找得到 → 解析后的程序（PATH 上的 npm `.cmd` shim 给完整路径，原因见
/// [`crate::launch::resolve_on_path`]）；找不到 → **原文**。故意不退回默认程序：用户明确
/// 指定了程序，悄悄换成别的会让包装脚本、代理设置全部失效而不自知；原文交给进程启动，
/// 失败时报错里能看到用户填的那串。
pub fn launch_head(id: &str) -> Option<String> {
    let raw = get(id)?;
    Some(resolve(&raw).unwrap_or(raw))
}

/// 设了自定义命令、但找不到这个程序时返回原文（给启动前的报错与设置页提示用）。
pub fn missing(id: &str) -> Option<String> {
    get(id).filter(|raw| resolve(raw).is_none())
}

/// 去首尾空白和一对包住整串的引号。资源管理器「复制为路径」（Ctrl+Shift+C）复制出来的路径
/// 自带双引号，不去掉就会把存在的程序误报成「找不到」（审查 redteam-1 P2）。
pub fn clean(raw: &str) -> String {
    let t = raw.trim();
    let unquoted = ['"', '\'']
        .iter()
        .find_map(|q| {
            t.strip_prefix(*q)
                .and_then(|rest| rest.strip_suffix(*q))
                .filter(|inner| !inner.contains(*q))
        })
        .unwrap_or(t);
    unquoted.trim().to_string()
}

/// 宿主之外的进程（reporter 的版本探测）从 settings.json 读自定义命令灌进表。读不到或没有就清空。
pub fn load_from_settings_file(path: &Path) {
    let map = std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|v| v.get("agent_launch").and_then(|v| v.as_object()).cloned())
        .map(|obj| {
            obj.into_iter()
                .filter_map(|(id, cfg)| Some((id, cfg.get("command")?.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default();
    set_all(map);
}

/// 把用户填的程序解析成能交给进程启动的形式；找不到返回 None。
///
/// - 带目录（含路径分隔符或是绝对路径）：必须是存在的文件。`~/` 开头按用户主目录展开。
/// - 裸名：按 PATH 找，规则与 Meowo 自己找 agent 时一致（`.exe`、npm 的 `.cmd` shim）；
///   用户写了扩展名（`foo.exe`、`foo.cmd`）也认。
/// - 包住整串的一对引号先去掉（见 [`clean`]）。
pub fn resolve(raw: &str) -> Option<String> {
    let cleaned = clean(raw);
    let raw = cleaned.as_str();
    if raw.is_empty() {
        return None;
    }
    let expanded = expand_home(raw);
    let path = Path::new(&expanded);
    if path.is_absolute() || path.components().count() > 1 {
        return (path.is_file() && directly_runnable(path)).then(|| expanded.clone());
    }
    if let Some(head) = crate::launch::resolve_on_path(raw) {
        return Some(head);
    }
    // 用户自己写了扩展名：原样在 PATH 上找，命中给完整路径（`.cmd` 必须完整路径才起得来）。
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join(raw))
            .find(|p| p.is_file())
            .map(|p| p.to_string_lossy().into_owned())
    })
}

/// Windows 上进程启动只认 .exe/.com 和（经 cmd 的）.cmd/.bat；.ps1、.py 之类填进来会在新建
/// 会话时才报原始的 CreateProcessW 错误，这里当作「找不到能运行的程序」就地报（redteam-2 N3）。
/// 其他平台靠可执行位，不在这里判断。
fn directly_runnable(path: &Path) -> bool {
    if !cfg!(windows) {
        return true;
    }
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ["exe", "com", "cmd", "bat"].contains(&e.to_ascii_lowercase().as_str()))
}

fn expand_home(raw: &str) -> String {
    let rest = raw
        .strip_prefix("~/")
        .or_else(|| raw.strip_prefix("~\\"));
    match (rest, crate::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest).to_string_lossy().into_owned(),
        _ => raw.to_string(),
    }
}

#[cfg(test)]
pub(crate) fn test_guard() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("meowo-cmdov-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn absolute_path_must_exist() {
        let dir = tmp("abs");
        let exe = dir.join("wrapper.cmd");
        std::fs::write(&exe, "@echo off\r\n").unwrap();
        let s = exe.to_string_lossy().into_owned();
        assert_eq!(resolve(&s).as_deref(), Some(s.as_str()));
        assert_eq!(resolve(&format!("  {s}  ")).as_deref(), Some(s.as_str()));
        assert!(resolve(&dir.join("nope.exe").to_string_lossy()).is_none());
        // 目录不是程序。
        assert!(resolve(&dir.to_string_lossy()).is_none());
        // Windows 上 .ps1 不能直接起，当作找不到。
        let ps1 = dir.join("wrap.ps1");
        std::fs::write(&ps1, "").unwrap();
        assert_eq!(resolve(&ps1.to_string_lossy()).is_none(), cfg!(windows));
    }

    #[test]
    fn quoted_paths_from_copy_as_path_resolve() {
        let dir = tmp("quoted").join("dir with space");
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("wrap.cmd");
        std::fs::write(&exe, "@echo off\r\n").unwrap();
        let s = exe.to_string_lossy().into_owned();
        assert_eq!(resolve(&format!("\"{s}\"")).as_deref(), Some(s.as_str()));
        assert_eq!(resolve(&format!("  '{s}' ")).as_deref(), Some(s.as_str()));
        // 不是一对包住整串的引号就不动。
        assert_eq!(clean(r#""a" b "c""#), r#""a" b "c""#);
    }

    #[test]
    fn settings_file_feeds_the_table() {
        let _g = test_guard();
        let dir = tmp("settingsfile");
        let path = dir.join("settings.json");
        std::fs::write(
            &path,
            r#"{"agent_launch":{"meowo-test-agent":{"command":"\"Z:/x/y.exe\"","args":""}}}"#,
        )
        .unwrap();
        load_from_settings_file(&path);
        assert_eq!(get("meowo-test-agent").as_deref(), Some("Z:/x/y.exe"));
        load_from_settings_file(&dir.join("missing.json"));
        assert!(get("meowo-test-agent").is_none());
    }

    #[test]
    fn empty_is_not_a_command() {
        assert!(resolve("   ").is_none());
    }

    #[test]
    fn missing_program_keeps_raw_text_instead_of_default() {
        let _g = test_guard();
        let bogus = "Z:\\definitely\\not\\here\\claude.exe".to_string();
        set_all(BTreeMap::from([("meowo-test-agent".to_string(), bogus.clone())]));
        assert_eq!(launch_head("meowo-test-agent").as_deref(), Some(bogus.as_str()));
        assert_eq!(missing("meowo-test-agent").as_deref(), Some(bogus.as_str()));
        set_all(BTreeMap::new());
        assert!(launch_head("meowo-test-agent").is_none());
    }

    #[test]
    fn blank_entries_are_dropped() {
        let _g = test_guard();
        set_all(BTreeMap::from([("meowo-test-agent".to_string(), "   ".to_string())]));
        assert!(get("meowo-test-agent").is_none());
        set_all(BTreeMap::new());
    }
}

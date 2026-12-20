//! 交给用户的文件（MCP 工具 send_file）与 AI 主动提醒（notify_user）。任务 20261123-agent-abilities。
//!
//! send_file：复制一份快照到 `<数据根>/files/sent/<内容指纹>/<原文件名>`，对话里显示成文件卡。
//! 存快照而不是记原路径：之后 agent 再改原文件，用户拿到的仍是交付那一刻的版本（Claude.ai
//! present_files 的坑是用户下载到旧版，调研 research/landscape.md 第 2 节）。同内容重复交只存一份。
//!
//! notify_user：进度只留在对话里，操作和决定沿用待审批提醒，失败沿用出错开关。
//! 回执如实告诉 agent 结果，不假装成功（竞品「工具说成功、手机没收到」的坑）。

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::watch::{decision_toast, NotifyKind};
use meowo_agent::images::NotifyLevel as Level;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// 回执里给前端认的文件卡摘要行开头（FileCard.tsx 认这个）。
pub(crate) const FILE_MARKER: &str = "[File: ";
/// 提醒回执的摘要行开头（NotifyLine 认这个）：级别、内容、实际去向。
pub(crate) const NOTIFY_MARKER: &str = "[Notify: ";
/// 单个文件上限：再大复制一次就要好几秒、占一大块磁盘，交付物（安装包、报告、日志包）远到不了。
pub(crate) const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
/// 交付目录总量上限：超出按最近一次交付时间删最旧的。
const TOTAL_CAP: u64 = 2 * 1024 * 1024 * 1024;
const CAPTION_MAX: usize = 300;
const PREVIEW_MAX_BYTES: usize = 24 * 1024;

/// 交付目录：`<数据根>/files/sent`。手机下载路由与桌面「打开 / 另存为」只认这里面的文件。
pub(crate) fn files_root() -> PathBuf {
    crate::setup::meowo_dir().join("files").join("sent")
}

pub(crate) fn send_file(args: &Value) -> Result<Value, String> {
    send_into(&files_root(), args).map(|text| json!({ "text": text }))
}

fn send_into(root: &Path, args: &Value) -> Result<String, String> {
    let raw = args.get("path").and_then(Value::as_str).map(str::trim).unwrap_or("");
    if raw.is_empty() {
        return Err("没给文件路径：path 要填本机文件的路径".into());
    }
    if raw.contains("://") {
        return Err("send_file 只交本机文件，不接受网址。要交网上的文件，先用你自己的下载工具存到本地".into());
    }
    // 网络共享路径（UNC）在碰文件系统之前就拒：send_file 免逐次确认，若它肯读 UNC，网页里一句提示注入
    // 就能让 agent 不弹确认地发起一次 SMB 连接、带出 NTLM 凭据（与 send_image 的 local_source 同一条线）。
    // 只认本机盘上的绝对路径（与前端 assetSrc、send_image 共用 is_local_absolute 规则）。
    if !meowo_agent::images::is_local_absolute(raw) {
        if raw.starts_with("\\\\") || raw.starts_with("//") {
            return Err(format!("send_file 只交本机磁盘上的文件，不接受网络共享路径：{raw}"));
        }
        return Err(format!("路径要是本机的绝对路径：{raw}"));
    }
    let source = PathBuf::from(raw);
    let meta = std::fs::metadata(&source).map_err(|_| format!("找不到这个文件：{raw}"))?;
    if meta.is_dir() {
        return Err(format!(
            "这是一个文件夹：{raw}。send_file 一次交一个文件，先把文件夹打成 zip 再交"
        ));
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(format!(
            "文件有 {}，超过 {} 的上限：{raw}。压缩后再交，或者在回复里告诉用户文件在哪",
            human_size(meta.len()),
            human_size(MAX_FILE_BYTES)
        ));
    }
    let name = source
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.trim().is_empty())
        .ok_or_else(|| format!("认不出文件名：{raw}"))?;
    std::fs::create_dir_all(root).map_err(|e| format!("建交付目录失败：{e}"))?;
    let (snapshot, size, digest) = snapshot_into(root, &source, &name)?;
    let preview = text_preview(&snapshot, &name);
    prune(root, TOTAL_CAP, Some(&root.join(&digest)));
    let caption = args
        .get("caption")
        .and_then(Value::as_str)
        .map(|c| c.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|c| !c.is_empty())
        .map(|c| c.chars().take(CAPTION_MAX).collect::<String>());
    let card = json!({
        "name": name,
        "size": size,
        "path": snapshot.to_string_lossy(),
        "sha256": digest,
        "caption": caption,
        "preview": preview.as_ref().map(|p| p.text.as_str()),
        "previewTruncated": preview.as_ref().is_some_and(|p| p.truncated),
    });
    Ok(format!(
        "文件原件已保存：{name}（{}）。对话里会显示文件卡，文本格式会附一段内容预览，原件可以打开或下载。用户拿到的是现在这一份，之后改了原文件要重新交。\n{FILE_MARKER}{card}]",
        human_size(size)
    ))
}

struct TextPreview {
    text: String,
    truncated: bool,
}

/// 只给手机预览明确的文本格式，并限制体积。二进制和不完整 UTF-8 不进入回执，
/// 这样文件卡不会因为一份日志或压缩包把聊天记录撑大。
fn text_preview(path: &Path, name: &str) -> Option<TextPreview> {
    let ext = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
    if !matches!(
        ext.as_str(),
        "md" | "markdown" | "txt" | "text" | "csv" | "tsv" | "json" | "jsonl" | "yaml" | "yml" | "toml" | "xml" | "log" | "sql"
    ) {
        return None;
    }
    let mut bytes = Vec::new();
    let mut input = std::fs::File::open(path).ok()?;
    std::io::Read::by_ref(&mut input)
        .take((PREVIEW_MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    let truncated = bytes.len() > PREVIEW_MAX_BYTES;
    if truncated {
        bytes.truncate(PREVIEW_MAX_BYTES);
    }
    if truncated {
        while std::str::from_utf8(&bytes).is_err() {
            bytes.pop();
        }
    }
    let text = String::from_utf8(bytes).ok()?;
    Some(TextPreview { text, truncated })
}

/// 边复制边算指纹：先写进交付目录里的临时文件，算完再挪到 `<指纹>/f/<文件名>`（文件单放一层，
/// 不会和同目录的「最近交付」标记重名：交一个叫 `delivered` 的文件也不会被覆盖）。同内容已交过就
/// 只刷新时间（回收按它算新旧），不再存第二份。
fn snapshot_into(root: &Path, source: &Path, name: &str) -> Result<(PathBuf, u64, String), String> {
    let mut input = std::fs::File::open(source).map_err(|e| format!("读不了这个文件：{e}"))?;
    let temp = root.join(format!(".incoming-{}-{}", std::process::id(), nanos()));
    let result = (|| {
        let mut output = std::fs::File::create(&temp).map_err(|e| format!("写快照失败：{e}"))?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0u8; 256 * 1024];
        let mut size = 0u64;
        loop {
            let read = input.read(&mut buffer).map_err(|e| format!("读文件失败：{e}"))?;
            if read == 0 {
                break;
            }
            size += read as u64;
            if size > MAX_FILE_BYTES {
                return Err(format!("文件在复制时变得超过 {} 的上限", human_size(MAX_FILE_BYTES)));
            }
            hasher.update(&buffer[..read]);
            output.write_all(&buffer[..read]).map_err(|e| format!("写快照失败：{e}"))?;
        }
        output.flush().map_err(|e| format!("写快照失败：{e}"))?;
        let digest: String = hasher.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect();
        Ok((size, digest))
    })();
    let (size, digest) = match result {
        Ok(ok) => ok,
        Err(error) => {
            let _ = std::fs::remove_file(&temp);
            return Err(error);
        }
    };
    let dir = root.join(&digest);
    let target = dir.join("f").join(name);
    if target.is_file() {
        let _ = std::fs::remove_file(&temp);
    } else {
        std::fs::create_dir_all(dir.join("f")).map_err(|e| format!("建交付目录失败：{e}"))?;
        if let Err(error) = std::fs::rename(&temp, &target) {
            let _ = std::fs::remove_file(&temp);
            return Err(format!("存快照失败：{error}"));
        }
    }
    touch(&dir);
    Ok((target, size, digest))
}

fn nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

/// 刷新目录时间：回收按「最近一次交付」排新旧。
fn touch(dir: &Path) {
    let marker = dir.join("delivered");
    let _ = std::fs::write(&marker, nanos().to_string());
}

fn delivered_at(dir: &Path) -> std::time::SystemTime {
    std::fs::metadata(dir.join("delivered"))
        .and_then(|m| m.modified())
        .or_else(|_| std::fs::metadata(dir).and_then(|m| m.modified()))
        .unwrap_or(std::time::UNIX_EPOCH)
}

fn dir_size(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| match e.metadata() {
                    Ok(m) if m.is_dir() => dir_size(&e.path()),
                    Ok(m) if m.is_file() => m.len(),
                    _ => 0,
                })
                .sum()
        })
        .unwrap_or(0)
}

/// 总量超过上限时按最近一次交付时间删最旧的整份（`<指纹>/` 目录）；刚交的那份不删。
/// 还清掉中途失败留下的临时文件。删掉的在对话里显示「已失效」（前端读不到文件时）。
pub(crate) fn prune(root: &Path, cap: u64, keep: Option<&Path>) {
    let Ok(entries) = std::fs::read_dir(root) else { return };
    let mut dirs: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(".incoming-") {
            // 一小时以前的半截临时文件：复制中途崩了留下的。
            let stale = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > Duration::from_secs(3600));
            if stale {
                let _ = std::fs::remove_file(&path);
            }
            continue;
        }
        if path.is_dir() {
            dirs.push((delivered_at(&path), dir_size(&path), path));
        }
    }
    let mut total: u64 = dirs.iter().map(|d| d.1).sum();
    dirs.sort_by_key(|d| d.0);
    for (_, size, path) in dirs {
        if total <= cap {
            break;
        }
        if keep.is_some_and(|k| k == path.as_path()) {
            continue;
        }
        if std::fs::remove_dir_all(&path).is_ok() {
            total = total.saturating_sub(size);
        }
    }
}

pub(crate) fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// 交付目录里的一个文件（桌面「打开 / 在文件夹中显示 / 另存为」、手机下载共用的校验）：
/// 展开 `..`、符号链接、junction 后必须仍在交付目录里，且是文件。
pub(crate) fn delivered_file(path: &str) -> Option<PathBuf> {
    delivered_in(&files_root(), path)
}

fn delivered_in(root: &Path, path: &str) -> Option<PathBuf> {
    let real = meowo_agent::images::resolve_within(&[root.to_path_buf()], Path::new(path))?;
    real.is_file().then_some(real)
}

#[tauri::command]
pub(crate) async fn open_delivered_file(path: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let file = delivered_file(&path).ok_or("delivered/missing")?;
        crate::fsutil::open_with_default_app(&file)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn reveal_delivered_file(path: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let file = delivered_file(&path).ok_or("delivered/missing")?;
        crate::fsutil::reveal_target(&file)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 另存为：源只认交付目录（这条命令不能变成「复制任意文件」）；目标来自系统保存框。
#[tauri::command]
pub(crate) async fn save_delivered_file(path: String, dest: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let file = delivered_file(&path).ok_or("delivered/missing")?;
        let dest = PathBuf::from(dest.trim());
        if dest.as_os_str().is_empty() || dest.is_dir() {
            return Err("delivered/invalid_dest".to_string());
        }
        std::fs::copy(&file, &dest)
            .map(|_| ())
            .map_err(|e| format!("delivered/write_failed: {e}"))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 文件卡打开时问一句：快照还在不在（被回收了就显示「已失效」）。
#[tauri::command]
pub(crate) async fn delivered_file_exists(path: String) -> bool {
    tauri::async_runtime::spawn_blocking(move || delivered_file(&path).is_some())
        .await
        .unwrap_or(false)
}

// ── notify_user ────────────────────────────────

/// 提醒卡共用现有通知开关和灵动岛种类，避免显示为失败却受「等待输入」开关控制。
pub(crate) fn notify_route(level: Level) -> (NotifyKind, &'static str) {
    match level {
        Level::NeedsYou | Level::Action => (NotifyKind::Blocked, "blocked"),
        Level::Error => (NotifyKind::Error, "error"),
        _ => (NotifyKind::Waiting, "waiting"),
    }
}

/// 这次提醒怎么处理。回执按它（加上各路的实际去向）如实写给 agent。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decision {
    ChatOnly,
    /// 同一会话刚提醒过：合并，哪一路都不发。
    Throttled,
    /// 用户正看着这个会话，话照样显示在对话里。
    Viewing,
    /// 发：灵动岛与 Bark 照发；系统通知看用户按种类的开关（toast）。
    Deliver { toast: bool },
}

/// 同一会话两次提醒的最短间隔：再密就合并。「需要你决定」的窗口短一些（卡住了就该叫到人），
/// 但不是不限：agent 进了循环或被注入「每步都 needs_you」，也不能每次弹一条长驻通知、推一条加急。
const THROTTLE: Duration = Duration::from_secs(60);
const THROTTLE_NEEDS_YOU: Duration = Duration::from_secs(15);
const MESSAGE_MAX: usize = 300;

/// 普通提醒、失败、需要本人介入各自限频，避免预览刚就绪就把失败或登录提示合并掉。
type NotifyTimes = HashMap<(i64, NotifyKind), Instant>;
static LAST_NOTIFY: Mutex<Option<NotifyTimes>> = Mutex::new(None);

/// 纯判定（单测用）。toast_enabled = 通知总开关且这一类勾着（与 watch.rs notify_kind_enabled 同一判据）。
/// 与 watch.rs liveness 同一套：总开关与种类开关只管电脑系统通知，Bark 只看它自己的暂停；
/// 正在查看时只弹需要本人操作或决定的提醒。
pub(crate) fn decide(level: Level, toast_enabled: bool, viewing: bool, since_last: Option<Duration>) -> Decision {
    if level == Level::Progress {
        return Decision::ChatOnly;
    }
    let urgent = decision_toast(notify_route(level).0);
    let window = if urgent { THROTTLE_NEEDS_YOU } else { THROTTLE };
    if since_last.is_some_and(|d| d < window) {
        return Decision::Throttled;
    }
    if viewing && !urgent {
        return Decision::Viewing;
    }
    Decision::Deliver { toast: toast_enabled }
}

/// 回执正文与对话卡片上的去向。不说没做到的事：
/// Bark 没设置、暂停了、刚推过同样内容都写明；网络发送结果拿不到，只说「已交给手机推送」。
pub(crate) fn receipt(decision: Decision, push: Option<crate::push::PushOutcome>) -> (String, &'static str) {
    use crate::push::PushOutcome;
    match decision {
        Decision::ChatOnly => ("进度已显示在对话里，未发送外部通知。".into(), "chat"),
        Decision::Throttled => (
            "同一会话刚提醒过，这条合并了，哪一路都没有再发。不要频繁提醒。".into(),
            "throttled",
        ),
        Decision::Viewing => (
            "用户正在看这个会话，没有弹通知、也没推手机；你的话会显示在对话里。".into(),
            "viewing",
        ),
        Decision::Deliver { toast } => {
            let desktop = if toast {
                "已弹出电脑系统通知"
            } else {
                "用户关了这类电脑通知，没有弹"
            };
            let phone = match push {
                Some(PushOutcome::Queued) => "已交给手机推送（Bark）发送，能不能送到取决于网络",
                Some(PushOutcome::Duplicate) => "手机推送刚发过同样的内容，这次没有再推",
                Some(PushOutcome::Paused) => "用户暂停了手机推送，没有推",
                Some(PushOutcome::NotSet) | None => "用户没设置手机推送",
            };
            let reached = toast || push == Some(PushOutcome::Queued);
            (format!("{desktop}；{phone}。"), if reached { "shown" } else { "disabled" })
        }
    }
}

/// 判定并记账（调用方持锁），只对发出的通知计时。
fn admit(
    last: &mut NotifyTimes,
    session_id: i64,
    level: Level,
    toast_enabled: bool,
    viewing: bool,
    now: Instant,
) -> Decision {
    let key = (session_id, notify_route(level).0);
    let since_last = last.get(&key).map(|at| now.duration_since(*at));
    let decision = decide(level, toast_enabled, viewing, since_last);
    if matches!(decision, Decision::Deliver { .. }) {
        last.insert(key, now);
    }
    decision
}

fn notify_card(args: &Value, level: Level, message: &str) -> Value {
    let mut card = json!({ "level": level.as_str(), "message": message });
    if level == Level::Progress {
        if let Some(percent) = args["percent"].as_u64().filter(|n| *n <= 100) {
            card["percent"] = json!(percent);
        }
    }
    // 链接只放在对话卡片，避免把查询参数一起推到锁屏。可选字段有误时仍保留正文。
    if let Some(raw) = args["url"].as_str().map(str::trim).filter(|s| s.len() <= 2048) {
        if let Ok(url) = url::Url::parse(raw) {
            if matches!(url.scheme(), "http" | "https") && url.username().is_empty() && url.password().is_none() {
                card["url"] = json!(url.as_str());
            }
        }
    }
    card
}

pub(crate) fn notify_user(app: &tauri::AppHandle, session_id: i64, args: &Value) -> Result<Value, String> {
    use tauri::Manager;
    let message: String = args
        .get("message")
        .and_then(Value::as_str)
        .map(|m| m.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default()
        .chars()
        .take(MESSAGE_MAX)
        .collect();
    if message.is_empty() {
        return Err("没给提醒内容：message 要写一两句话".into());
    }
    let level = Level::parse(args.get("level").and_then(Value::as_str));
    let settings = crate::settings::load_settings();
    let chat_focused = app
        .get_window("chat")
        .and_then(|window| window.is_focused().ok())
        .unwrap_or(false);
    let viewed = app
        .try_state::<crate::AppState>()
        .map(|state| state.ptys.viewed_session_ids())
        .unwrap_or_default();
    let viewing = crate::watch::is_viewing_session(chat_focused, &viewed, session_id);
    let toast_enabled = crate::settings::notify_kind_enabled(&settings, notify_route(level).1);
    let now = Instant::now();
    // 判定与记账在同一把锁里：两条提醒同时到也只放过一条。
    let decision = {
        let mut guard = LAST_NOTIFY.lock().unwrap_or_else(|e| e.into_inner());
        admit(guard.get_or_insert_with(HashMap::new), session_id, level, toast_enabled, viewing, now)
    };
    let push = match decision {
        Decision::Deliver { toast } => Some(crate::watch::show_agent_notification(
            app,
            &settings,
            session_id,
            level,
            &message,
            toast,
        )),
        _ => None,
    };
    let (text, outcome) = receipt(decision, push);
    let mut card = notify_card(args, level, &message);
    card["outcome"] = json!(outcome);
    Ok(json!({ "text": format!("{text}\n{NOTIFY_MARKER}{card}]") }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("meowo-files-{tag}-{}-{}", std::process::id(), nanos()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn card_of(text: &str) -> Value {
        let start = text.find(FILE_MARKER).unwrap() + FILE_MARKER.len();
        serde_json::from_str(text[start..].trim_end().trim_end_matches(']')).unwrap()
    }

    #[test]
    fn delivers_a_snapshot_that_later_edits_do_not_touch() {
        let work = temp_dir("work");
        let root = temp_dir("root");
        let source = work.join("报告.txt");
        std::fs::write(&source, b"v1").unwrap();
        let text = send_into(&root, &json!({ "path": source.to_string_lossy(), "caption": "  第一版\n报告 " })).unwrap();
        let card = card_of(&text);
        assert_eq!(card["name"], "报告.txt");
        assert_eq!(card["size"], 2);
        assert_eq!(card["caption"], "第一版 报告");
        let snapshot = PathBuf::from(card["path"].as_str().unwrap());
        assert!(snapshot.starts_with(&root));
        std::fs::write(&source, b"v2 changed").unwrap();
        assert_eq!(std::fs::read(&snapshot).unwrap(), b"v1");
        // 同内容再交一次：同一份快照，不存第二份。
        std::fs::write(&source, b"v1").unwrap();
        let again = card_of(&send_into(&root, &json!({ "path": source.to_string_lossy() })).unwrap());
        assert_eq!(again["path"], card["path"]);
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
    }

    #[test]
    fn text_files_include_a_small_preview_but_binary_files_do_not() {
        let work = temp_dir("preview-work");
        let root = temp_dir("preview-root");
        let text = work.join("规则.md");
        std::fs::write(&text, "# 标题\n\n第一段\n").unwrap();
        let card = card_of(&send_into(&root, &json!({ "path": text.to_string_lossy() })).unwrap());
        assert_eq!(card["preview"], "# 标题\n\n第一段\n");
        assert_eq!(card["previewTruncated"], false);

        let binary = work.join("archive.zip");
        std::fs::write(&binary, [0, 159, 146, 150]).unwrap();
        let card = card_of(&send_into(&root, &json!({ "path": binary.to_string_lossy() })).unwrap());
        assert!(card["preview"].is_null());
        assert_eq!(card["previewTruncated"], false);
    }

    #[test]
    fn text_preview_truncates_on_a_utf8_boundary() {
        let work = temp_dir("preview-truncate-work");
        let root = temp_dir("preview-truncate-root");
        let text = work.join("长文本.txt");
        std::fs::write(&text, "界".repeat(PREVIEW_MAX_BYTES)).unwrap();
        let card = card_of(&send_into(&root, &json!({ "path": text.to_string_lossy() })).unwrap());
        let preview = card["preview"].as_str().unwrap();
        assert!(preview.len() <= PREVIEW_MAX_BYTES);
        assert_eq!(card["previewTruncated"], true);
        assert!(std::str::from_utf8(preview.as_bytes()).is_ok());
    }

    #[test]
    fn rejects_folders_missing_files_urls_and_relative_paths() {
        let root = temp_dir("root2");
        let work = temp_dir("work2");
        let err = |args: Value| send_into(&root, &args).unwrap_err();
        assert!(err(json!({ "path": work.to_string_lossy() })).contains("文件夹"));
        assert!(err(json!({ "path": work.join("nope.zip").to_string_lossy() })).contains("找不到"));
        assert!(err(json!({ "path": "https://example.com/a.zip" })).contains("网址"));
        assert!(err(json!({ "path": "a.zip" })).contains("绝对路径"));
        // 网络共享路径：在碰文件系统之前就拒（不发起 SMB 连接）。
        for unc in [r"\\attacker.example\s\a.txt", "//attacker.example/s/a.txt", r"\\?\UNC\host\s\a.txt"] {
            assert!(err(json!({ "path": unc })).contains("网络共享"), "{unc}");
        }
        assert!(err(json!({})).contains("path"));
    }

    /// 桌面打开 / 另存为、手机下载只认交付目录：`..` 跳出去、目录本身、目录外的文件都不认。
    #[test]
    fn only_files_inside_the_delivery_root_are_served() {
        let root = temp_dir("root4");
        let outside = temp_dir("outside4");
        std::fs::write(outside.join("secret.txt"), b"x").unwrap();
        let source = outside.join("ok.txt");
        std::fs::write(&source, b"ok").unwrap();
        let card = card_of(&send_into(&root, &json!({ "path": source.to_string_lossy() })).unwrap());
        let snapshot = card["path"].as_str().unwrap().to_string();
        assert!(delivered_in(&root, &snapshot).is_some());
        let escape = root.join("..").join(outside.file_name().unwrap()).join("secret.txt");
        assert!(delivered_in(&root, &escape.to_string_lossy()).is_none());
        assert!(delivered_in(&root, &outside.join("secret.txt").to_string_lossy()).is_none());
        assert!(delivered_in(&root, &root.to_string_lossy()).is_none());
    }

    /// 交一个叫 delivered 的文件：快照内容不会被「最近交付」标记覆盖。
    #[test]
    fn a_file_named_like_the_marker_keeps_its_content() {
        let work = temp_dir("work5");
        let root = temp_dir("root5");
        for name in ["delivered", ".delivered"] {
            let source = work.join(name);
            std::fs::write(&source, b"payload").unwrap();
            let card = card_of(&send_into(&root, &json!({ "path": source.to_string_lossy() })).unwrap());
            assert_eq!(std::fs::read(card["path"].as_str().unwrap()).unwrap(), b"payload", "{name}");
        }
    }

    #[test]
    fn prune_drops_the_oldest_delivery_but_keeps_the_new_one() {
        let root = temp_dir("root3");
        for (i, name) in ["old", "mid", "new"].iter().enumerate() {
            let dir = root.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("f.bin"), vec![0u8; 100]).unwrap();
            touch(&dir);
            std::thread::sleep(Duration::from_millis(20 + i as u64));
        }
        prune(&root, 150, Some(&root.join("new")));
        assert!(!root.join("old").exists());
        assert!(!root.join("mid").exists());
        assert!(root.join("new").exists());
    }

    #[test]
    fn notify_progress_stays_in_chat_and_does_not_delay_completion() {
        let mut last = HashMap::new();
        let now = Instant::now();
        for viewing in [true, false] {
            let decision = admit(&mut last, 1, Level::parse(Some("progress")), true, viewing, now);
            assert_eq!(receipt(decision, None).1, "chat");
        }
        assert!(last.is_empty());
        assert_eq!(admit(&mut last, 1, Level::Done, true, false, now), Decision::Deliver { toast: true });
    }

    #[test]
    fn notify_action_and_failure_survive_recent_ordinary_updates() {
        let mut last = HashMap::new();
        let now = Instant::now();
        let mut send = |level, viewing| admit(&mut last, 1, Level::parse(Some(level)), true, viewing, now);
        let delivered = Decision::Deliver { toast: true };
        assert_eq!(send("preview", false), delivered);
        assert_eq!(send("review", false), Decision::Throttled);
        assert_eq!(send("warning", false), Decision::Throttled);
        assert_eq!(send("error", false), delivered);
        assert_eq!(send("error", false), Decision::Throttled);
        assert_eq!(send("action", true), delivered);
        assert_eq!(send("needs_you", true), Decision::Throttled);
    }

    #[test]
    fn notify_decisions_follow_settings_viewing_and_throttle() {
        // 种类开关只管电脑通知：关了照样发（Bark、灵动岛），只是不弹 toast。
        assert_eq!(decide(Level::Done, false, false, None), Decision::Deliver { toast: false });
        assert_eq!(decide(Level::Done, true, false, None), Decision::Deliver { toast: true });
        assert_eq!(decide(Level::Done, true, true, None), Decision::Viewing);
        assert_eq!(decide(Level::Info, true, true, None), Decision::Viewing);
        // 需要你决定：正看着也发；限频窗口短一些，但不是不限。
        assert_eq!(decide(Level::NeedsYou, true, true, None), Decision::Deliver { toast: true });
        assert_eq!(decide(Level::NeedsYou, true, false, Some(Duration::from_secs(1))), Decision::Throttled);
        assert_eq!(decide(Level::NeedsYou, true, false, Some(Duration::from_secs(16))), Decision::Deliver { toast: true });
        assert_eq!(decide(Level::Done, true, false, Some(Duration::from_secs(10))), Decision::Throttled);
        assert_eq!(decide(Level::Done, true, false, Some(Duration::from_secs(61))), Decision::Deliver { toast: true });
        assert_eq!(Level::parse(Some("needs_you")), Level::NeedsYou);
        assert_eq!(Level::parse(Some("whatever")), Level::Done);
    }

    /// 回执不说没做到的事：手机推送没设置、暂停、刚推过都写明；两路都没送到时卡片上是 disabled。
    #[test]
    fn notify_receipts_say_what_actually_happened() {
        notify_receipts_cases();
    }

    /// 刚发过一条「做完了」，10 秒后的「需要你决定」照发；同档连发才合并；别的会话互不影响。
    #[test]
    fn needs_you_is_not_swallowed_by_a_recent_done() {
        let mut last = HashMap::new();
        let t0 = Instant::now();
        assert_eq!(admit(&mut last, 1, Level::Done, true, false, t0), Decision::Deliver { toast: true });
        let t10 = t0 + Duration::from_secs(10);
        assert_eq!(admit(&mut last, 1, Level::NeedsYou, true, false, t10), Decision::Deliver { toast: true });
        assert_eq!(admit(&mut last, 1, Level::NeedsYou, true, false, t10 + Duration::from_secs(5)), Decision::Throttled);
        assert_eq!(admit(&mut last, 1, Level::Done, true, false, t10), Decision::Throttled);
        assert_eq!(admit(&mut last, 2, Level::Done, true, false, t10), Decision::Deliver { toast: true });
        // 被合并、被「正在看」挡下的不记时间：之后那条不会因此被延后。
        assert_eq!(admit(&mut last, 3, Level::Info, true, true, t0), Decision::Viewing);
        assert_eq!(admit(&mut last, 3, Level::Info, true, false, t0 + Duration::from_secs(1)), Decision::Deliver { toast: true });
    }

    fn notify_receipts_cases() {
        use crate::push::PushOutcome;
        let (text, outcome) = receipt(Decision::Deliver { toast: false }, Some(PushOutcome::Queued));
        assert!(text.contains("关了这类电脑通知") && text.contains("已交给手机推送"), "{text}");
        assert_eq!(outcome, "shown");
        let (text, outcome) = receipt(Decision::Deliver { toast: false }, Some(PushOutcome::NotSet));
        assert!(text.contains("没设置手机推送"), "{text}");
        assert_eq!(outcome, "disabled");
        let (text, _) = receipt(Decision::Deliver { toast: true }, Some(PushOutcome::Duplicate));
        assert!(text.contains("已弹出电脑系统通知") && text.contains("刚发过同样的内容"), "{text}");
        assert!(!text.contains("手机也会收到"));
        assert_eq!(receipt(Decision::Throttled, None).1, "throttled");
        assert_eq!(receipt(Decision::Viewing, None).1, "viewing");
    }

    #[test]
    fn human_sizes() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(22_235_771), "21.2 MB");
        assert_eq!(human_size(512 * 1024 * 1024), "512 MB");
    }
}

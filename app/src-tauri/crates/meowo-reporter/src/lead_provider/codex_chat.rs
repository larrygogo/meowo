//! Codex 对话的原生文件改动。app-server 会给主会话发成功通知，即使没有 PostToolUse hook。

use super::{lead, reserve_owner};
use serde_json::Value;
use std::path::{Component, Path, PathBuf};

/// 只在 app-server 的 item/completed 通知上调用。只取路径，文件核验与认领交给工作线程，
/// 不在分发 RPC 的读线程检查磁盘。回放的日志、回合结束时推算的完成都不能作为认领证据。
pub fn codex_chat_claim(
    cwd: &str,
    main: &str,
    params: &Value,
) -> Option<impl FnOnce() + Send + 'static> {
    let item = &params["item"];
    if main.is_empty()
        || main.len() > 128
        || !main
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        || params["threadId"].as_str()? != main
        || item["type"] != "fileChange"
        || item["status"] != "completed"
    {
        return None;
    }
    let mut file: Option<&Path> = None;
    for change in item["changes"].as_array()? {
        let Some(path) = task_file(change) else {
            continue;
        };
        // 同一次补丁涉及两个不同任务时，不猜它在推进哪一个。
        if file.is_some_and(|prior| prior.parent() != path.parent()) {
            return None;
        }
        file = Some(path);
    }
    let cwd = PathBuf::from(cwd);
    let file = lead::strip_verbatim(cwd.join(file?));
    let main = main.to_owned();
    Some(move || {
        let Some(task) = verified_task(&cwd, &file) else { return };
        // 面板按 .owner 查找。仅原子地补齐缺失的归属，不改 active，不改写现有登记表。
        reserve_owner(&task, &main);
    })
}

fn verified_task(cwd: &Path, file: &Path) -> Option<PathBuf> {
    // 面板使用真实项目路径，工具可能上报别名（如 macOS 的 /var 和 /private/var）。
    // 只解析 .lead 之前的前缀，保留原任务名和文件名，防止链接把写入重定向到另一任务。
    let task = file.parent()?;
    let base = task.parent()?.parent()?;
    let root = lead::strip_verbatim(base.canonicalize().ok()?).join(".lead");
    if !lead::lead_dirs(cwd).contains(&root) {
        return None;
    }
    let expected = root.join(task.file_name()?);
    let real = lead::strip_verbatim(file.canonicalize().ok()?);
    (real == expected.join(file.file_name()?) && real.is_file()).then_some(expected)
}

fn task_file(change: &Value) -> Option<&Path> {
    let kind = &change["kind"];
    let op = kind["type"].as_str().or_else(|| kind.as_str())?;
    if !matches!(op, "add" | "update")
        || !kind["move_path"].is_null()
        || !kind["movePath"].is_null()
    {
        return None;
    }
    let file = Path::new(change["path"].as_str()?);
    let task = file.parent()?;
    if task.parent()?.file_name()? != ".lead"
        || !lead::slug_ok(task.file_name()?.to_str()?)
        || file.components().any(|part| part == Component::ParentDir)
    {
        return None;
    }
    matches!(
        file.file_name()?.to_str()?,
        "SPEC.md" | "progress.md" | "acceptance.json" | "decisions.md" | "gate.json"
    )
    .then_some(file)
}

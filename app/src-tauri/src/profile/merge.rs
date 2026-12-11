//! 把一个账号合并进默认账号：数据目录递归并入（不覆盖）、会话归属改挂默认账号、账号从设置移除。

use super::*;

/// 把一个账号**合并进默认账号**：数据目录递归并入、会话改挂默认账号、账号从设置移除。
///
/// 与删除账号的根本区别是**数据全留下**。安全约束（顺序不能换）：
/// 1. 文件合并用**不覆盖**语义——目标已存在的一律跳过，默认账号的凭据/配置天然不会被碰；
///    `history.jsonl` 特判为按行追加去重。任何一步失败整体中止，settings/DB 都不动。
/// 2. 文件并入完成后才把会话改挂默认账号、从 settings 移除 profile。
/// 3. 最后 best-effort 删 profile 目录——数据在默认目录已有副本，删不掉只是残留，无害。
#[tauri::command]
pub(crate) async fn merge_profile_into_default(
    app: tauri::AppHandle,
    provider: String,
    id: String,
) -> Result<(), String> {
    let changed = provider.clone();
    let result = tauri::async_runtime::spawn_blocking(move || merge_into_default(&provider, &id))
        .await
        .map_err(|e| e.to_string())?;
    if result.is_ok() {
        notify_active_profile_changed(&app, &changed);
    }
    result
}

/// 合并的同步实现（命令只是它的 spawn_blocking 包装；集成测试直接调它）。
pub fn merge_into_default(provider: &str, id: &str) -> Result<(), String> {
    let plugin = meowo_agent::by_id(provider).ok_or("未知 agent")?;
    // profile 必须在册且目录还在（同 exists 的口径：防「设置里有、目录没了」的半态）。
    if !exists(provider, id) {
        return Err("没有这个账号".to_string());
    }
    // 进行中的会话 reporter 仍会把 profile id 写回 sessions.profile——此刻合并会让它们
    // 变成设置里查不到的幽灵账号，先请用户结束这些会话。
    let store = crate::open_store(&crate::db_path())?;
    let live = store
        .profile_live_session_count(provider, id)
        .map_err(|e| e.to_string())?;
    if live > 0 {
        return Err(coded("profile/has-live-sessions", live));
    }

    let src = data_dir(provider, Some(id)).ok_or("找不到该账号的数据目录")?;
    let dst = data_dir(provider, None).ok_or("找不到默认账号的数据目录")?;
    // 文件合并失败 → 整体中止：settings/DB 尚未动，重试不会有半态。
    merge_dir_no_overwrite(&src, &dst)?;

    // 数据已并入，再把会话归属并过去。
    store
        .rehome_profile_sessions(provider, id)
        .map_err(|e| e.to_string())?;
    crate::settings::update_settings(|s| {
        let list = s.profiles.get_mut(provider).ok_or("没有这个账号")?;
        let pos = list.iter().position(|p| p.id == id).ok_or("没有这个账号")?;
        list.remove(pos);
        if s.active_profile.get(provider).is_some_and(|a| a == id) {
            s.active_profile.remove(provider);
        }
        Ok(())
    })?;
    // 用量缓存按 agent 分键、不按 profile：账号集合变了，那份额度的归属就说不清了
    // （与 set_active_profile 清缓存同理由）。
    crate::account::clear_cached_usage(plugin.id());

    // best-effort 删 profile 目录：merge_dir_no_overwrite 已保证会话日志无损并入
    // （前缀取超集、真分叉存 .bak 侧车），此刻删源目录不会销毁任何唯一副本。
    let root = profile_root(provider, id);
    if root.is_dir() {
        if let Err(e) = std::fs::remove_dir_all(&root) {
            eprintln!(
                "Meowo profile[{provider}/{id}]: 合并后删除账号目录失败（数据已并入默认账号，残留目录无害）：{e}"
            );
        }
    }
    Ok(())
}

/// 递归把 `src` 并入 `dst`，**不覆盖**：目标已存在的文件一律跳过。
/// 两类例外（都是追加式日志，跳过等于丢数据）：
/// - `history.jsonl`：目标已存在时按行追加去重（两边的会话历史都保住）；
/// - 其余 `*.jsonl`（transcript 等会话日志）：走 [`merge_jsonl_no_loss`] 的无损消解。
///   跨 profile 恢复会在默认目录留下同名**陈旧**副本（`sync_claude_session_files` 的
///   拷贝产物），若按「已存在即跳过」处理，唯一含有后续消息的新副本就永远并不过来，
///   随后的删目录把它销毁——对话历史被不可逆地截断到陈旧副本。
pub(super) fn merge_dir_no_overwrite(src: &std::path::Path, dst: &std::path::Path) -> Result<(), String> {
    // 目标根目录可能压根不存在：`data_dir(provider, None)` 只算路径、不建目录，一个从没在
    // 默认账号下跑过该 agent 的用户点「合并进默认账号」时，~/.claude 就是不存在的。
    // 下面只为**子**目录建目录，成不成于是取决于 read_dir 先吐出目录还是文件——先目录就
    // 顺带建出来了，先文件就 fs::copy 报「系统找不到指定的路径」。这一行把它定死。
    std::fs::create_dir_all(dst).map_err(|e| coded("profile/create-dir-failed", e))?;
    for entry in std::fs::read_dir(src).map_err(|e| coded("profile/read-dir-failed", e))? {
        let entry = entry.map_err(|e| coded("profile/read-dir-failed", e))?;
        let name = entry.file_name();
        let from = entry.path();
        let to = dst.join(&name);
        // 链接（junction / 符号链接）不合并：账号里的链接是共享 skill 时建的（见 [`share`]），
        // 指向默认目录本身。活链接跟进去等于拿默认目录跟自己合并；死链接会走到下面的
        // fs::copy，报「拒绝访问」，整个合并中止（做空审查问题 1）。
        if entry.file_type().is_ok_and(|t| t.is_symlink()) {
            continue;
        }
        if from.is_dir() {
            if !to.exists() {
                std::fs::create_dir_all(&to).map_err(|e| coded("profile/create-dir-failed", e))?;
            }
            merge_dir_no_overwrite(&from, &to)?;
        } else if name == "history.jsonl" && to.is_file() {
            merge_history_jsonl(&from, &to)?;
        } else if to.is_file() && name.to_string_lossy().ends_with(".jsonl") {
            merge_jsonl_no_loss(&from, &to)?;
        } else if !to.exists() {
            // 目标没有才复制——默认账号的凭据/配置绝不会被覆盖。
            std::fs::copy(&from, &to)
                .map_err(|e| coded("profile/copy-failed", format!("{}: {e}", from.display())))?;
        }
    }
    Ok(())
}

/// 追加式日志（`*.jsonl`）同名冲突的**无损**消解：
/// - 一方是另一方的前缀（同一会话的不同进度快照）→ 目标保留/换成超集，零丢失；
/// - 真分叉（两边各自长出了内容）→ 目标不动，源侧完整存为 `.merge-conflict.bak`
///   侧车。合并后删除 profile 目录不再可能销毁唯一副本；`.bak` 不以 `.jsonl` 结尾，
///   不会被 claude 的 transcript 扫描（按 `<sid>.jsonl` 命名）误认。
pub(super) fn merge_jsonl_no_loss(from: &std::path::Path, to: &std::path::Path) -> Result<(), String> {
    let read = |p: &std::path::Path| {
        std::fs::read(p)
            .map_err(|e| coded("profile/read-file-failed", format!("{}: {e}", p.display())))
    };
    let src = read(from)?;
    let dst = read(to)?;
    if dst.len() >= src.len() && dst.starts_with(&src) {
        return Ok(()); // 目标已是超集（或相同），源无新内容。
    }
    if src.starts_with(&dst) {
        // 源是目标的续写（目标停在陈旧副本）：用超集覆盖——旧内容一字节不少。
        std::fs::copy(from, to)
            .map_err(|e| coded("profile/copy-failed", format!("{}: {e}", from.display())))?;
        return Ok(());
    }
    // 真分叉：哪边都不能丢。默认侧优先保位，源侧存侧车（重名时递增序号，不覆盖旧侧车）。
    let name = to
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let mut bak = to.with_file_name(format!("{name}.merge-conflict.bak"));
    let mut n = 1;
    while bak.exists() {
        n += 1;
        bak = to.with_file_name(format!("{name}.merge-conflict-{n}.bak"));
    }
    std::fs::copy(from, &bak)
        .map_err(|e| coded("profile/copy-failed", format!("{}: {e}", from.display())))?;
    Ok(())
}

/// history.jsonl 特判：把源文件里**目标还没有的行**追加到目标末尾（按整行去重，保住两边历史）。
fn merge_history_jsonl(src: &std::path::Path, dst: &std::path::Path) -> Result<(), String> {
    let existing = std::fs::read_to_string(dst)
        .map_err(|e| coded("profile/read-file-failed", format!("history.jsonl: {e}")))?;
    // mut + insert 判重：源文件**自己**也可能有重复行（两个 profile 从同一份历史分叉出来，
    // 各自又追加过同样的命令）。只对着目标查的话，那些行会被原样追加两遍。
    let mut known: std::collections::HashSet<&str> = existing.lines().collect();
    let incoming = std::fs::read_to_string(src)
        .map_err(|e| coded("profile/read-file-failed", format!("history.jsonl: {e}")))?;
    let mut append = String::new();
    // 目标末尾没有换行时先补一个，否则追加的第一行会黏在既有末行上。
    if !existing.is_empty() && !existing.ends_with('\n') {
        append.push('\n');
    }
    for line in incoming.lines() {
        // insert 返回 false = 这行已经见过（目标里有，或本次已追加过一次）。
        if line.is_empty() || !known.insert(line) {
            continue;
        }
        append.push_str(line);
        append.push('\n');
    }
    if append.is_empty() {
        return Ok(());
    }
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(dst)
        .map_err(|e| coded("profile/write-file-failed", format!("history.jsonl: {e}")))?;
    file.write_all(append.as_bytes())
        .map_err(|e| coded("profile/write-file-failed", format!("history.jsonl: {e}")))?;
    Ok(())
}

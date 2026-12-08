//! 对话窗会话的标题：第一句发出后请 agent 起一个短标题，写进库（侧栏、看板、顶栏都读它）。
//!
//! 终端里的 Claude、Kimi、Codex 都会在第一句后自己起标题，对话窗用的协议（Claude 的 SDK 模式、
//! `kimi acp`、`codex app-server`）都不起，标题一直是首句的截断（2026-12-08 用户反馈；本机实测
//! Claude 对话会话 506 个 0 个有标题，Kimi 26 个里 22 个没有，Codex 4 个全没有）。各家怎么起见各自宿主：
//! Claude 发 `generate_session_title`，Kimi 调它的 `chat_title` 接口，Codex 开一个临时线程。
//! OpenCode、Antigravity 在对话窗里照样自己起，不用管。

/// 起标题的等待上限：各家都是小模型起一句短标题，实测几秒。
pub(crate) const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);
/// 描述最多给这么多字：首句可能贴了长日志，起标题用不着全文。
pub(crate) const DESCRIPTION_CHARS: usize = 2000;

/// 起标题用的描述：有库里的旧标题用它（恢复的会话，那是最初那句的截断，比新说的一句更能代表整段对话），
/// 否则用这一句；截到 [`DESCRIPTION_CHARS`]，空白返回 None。
pub(crate) fn description(stored: Option<&str>, text: &str) -> Option<String> {
    // 「(未命名会话)」是建行时的占位（store 里写死的同一串），不是对话内容。
    let source = stored
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "(未命名会话)")
        .unwrap_or(text.trim());
    (!source.is_empty()).then(|| source.chars().take(DESCRIPTION_CHARS).collect())
}

/// 库里这条会话现在的标题。
pub(crate) fn stored(sid: i64) -> Option<String> {
    crate::open_store(&crate::db_path()).ok()?.session_title(sid).ok().flatten()
}

/// 采用 agent 起的标题：用户在等标题的这几秒里改了名（库里上锁）就不覆盖。
pub(crate) fn adopt(app: &tauri::AppHandle, sid: i64, title: &str) {
    if let Ok(store) = crate::open_store(&crate::db_path()) {
        let _ = store.adopt_agent_title(sid, title, crate::now_ms());
    }
    crate::watch::emit_board_changed(app, "chat-title");
}

/// 这家自己的记录里已经有这条会话的标题（Claude 的 `ai-title`/`custom-title`、Codex 的线程名……）。
/// 恢复、分叉出来的会话据此决定还要不要起。
pub(crate) fn agent_has_title(provider: &str, cwd: &str, agent_session_id: &str) -> bool {
    meowo_agent::by_id(provider)
        .and_then(|agent| agent.telemetry())
        .and_then(|telemetry| telemetry.transcript())
        .and_then(|spec| spec.resolve_title(None, Some(cwd), agent_session_id))
        .is_some()
}

/// 标题文字：去掉首尾空白与包着的引号，空白当没有。模型偶尔会把标题加上引号回来。
pub(crate) fn clean(raw: &str) -> Option<String> {
    let t = raw.trim().lines().next().unwrap_or_default().trim();
    let t = t.trim_matches(|c| matches!(c, '"' | '\'' | '“' | '”' | '「' | '」' | '`')).trim();
    (!t.is_empty()).then(|| t.chars().take(80).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn description_prefers_stored_title_and_skips_placeholder() {
        assert_eq!(description(None, "  修一下标题  ").as_deref(), Some("修一下标题"));
        assert_eq!(description(Some("最初那句"), "新的一句").as_deref(), Some("最初那句"));
        assert_eq!(description(Some("(未命名会话)"), "新的一句").as_deref(), Some("新的一句"));
        assert_eq!(description(Some("  "), "   "), None);
        let long = "字".repeat(DESCRIPTION_CHARS + 50);
        assert_eq!(description(None, &long).map(|d| d.chars().count()), Some(DESCRIPTION_CHARS));
    }

    #[test]
    fn clean_strips_quotes_and_extra_lines() {
        assert_eq!(clean("  “排查标题”  ").as_deref(), Some("排查标题"));
        assert_eq!(clean("\"Fix title sync\"\n多余的话").as_deref(), Some("Fix title sync"));
        assert_eq!(clean("  "), None);
    }
}

//! 对话窗会话的标题：第一句发出后请 agent 起一个短标题，写进库（侧栏、看板、顶栏都读它）。
//!
//! 终端里的 Claude、Kimi、Codex 都会在第一句后自己起标题，对话窗用的协议（Claude 的 SDK 模式、
//! `kimi acp`、`codex app-server`）都不起，标题一直是首句的截断（2026-12-08 用户反馈；本机实测
//! Claude 对话会话 506 个 0 个有标题，Kimi 26 个里 22 个没有，Codex 4 个全没有）。各家怎么起见各自宿主：
//! Claude 发 `generate_session_title`，Kimi 调它的 `chat_title` 接口，Codex 开一个临时线程。
//! OpenCode、Antigravity 在对话窗里自己起：OpenCode 走 SSE `session.updated`，Antigravity 等 ACP 宿主走 `session_info_update`。

/// 一个进程里起标题最多失败这么多次，之后不再起。失败多是额度用完、没有登录、网络不通，每句话都再起一次
/// 只会反复白耗额度和请求。
pub(crate) const MAX_FAILURES: u32 = 3;

/// 一条会话「起标题」的状态：已起过或正在起时不再起；失败满 [`MAX_FAILURES`] 次后不再起。三家宿主共用。
pub(crate) struct TitleGate {
    busy_or_done: std::sync::atomic::AtomicBool,
    failures: std::sync::atomic::AtomicU32,
}

impl TitleGate {
    /// `done`：会话已经有标题（恢复、分叉带过来的），一开始就不起。
    pub(crate) fn new(done: bool) -> Self {
        Self { busy_or_done: done.into(), failures: 0.into() }
    }

    /// 占住这一次起标题。已起过、正在起或失败次数用完 → false。
    pub(crate) fn begin(&self) -> bool {
        use std::sync::atomic::Ordering;
        self.failures.load(Ordering::Relaxed) < MAX_FAILURES && !self.busy_or_done.swap(true, Ordering::AcqRel)
    }

    /// 这次没起成：记一次失败，放开让下一句再试（次数用完就不再放开）。
    pub(crate) fn failed(&self) {
        use std::sync::atomic::Ordering;
        self.failures.fetch_add(1, Ordering::Relaxed);
        self.busy_or_done.store(false, Ordering::Release);
    }

    /// 这次不算尝试（这句话是空白，没有可起标题的内容）：放开，不记失败。
    pub(crate) fn skip(&self) {
        self.busy_or_done.store(false, std::sync::atomic::Ordering::Release);
    }

    /// agent 自己把标题推过来了（如 ACP 的 `session_info_update`）：标成已起过，不再额外请求。
    pub(crate) fn mark_done(&self) {
        self.busy_or_done.store(true, std::sync::atomic::Ordering::Release);
    }
}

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

/// 换引擎接过来的对话已经有标题：标题说的是整段对话，不让新引擎按中途一句重新起。
pub(crate) fn kept(sid: i64, adopt: Option<&super::adapter::Adopt>) -> bool {
    adopt.is_some() && !still_provisional(sid)
}

/// 采用 agent 起的标题：用户在等标题的这几秒里改了名（库里上锁）就不覆盖。换过引擎的对话同 [`kept`]，
/// 有的 Agent 不等宿主要就自己推标题过来。
pub(crate) fn adopt(app: &tauri::AppHandle, sid: i64, title: &str) {
    if let Ok(store) = crate::open_store(&crate::db_path()) {
        if store.has_retired_native(sid).unwrap_or(false) && !still_provisional(sid) {
            return;
        }
        let _ = store.adopt_agent_title(sid, title, crate::now_ms());
    }
    crate::watch::emit_board_changed(app, "chat-title");
}

/// 库里的标题还停在首句：占位、空，或等于首句的截断。恢复的会话据此决定还要不要起——Kimi 起的标题
/// 只写进库（不往运行中的 kimi 的 state.json 里写，它每个回合都会重写那个文件），用户改过名的也不再是首句。
/// 日志里找不到首句（没导入过的老会话）时当作已有标题，宁可不起也不覆盖。
pub(crate) fn still_provisional(sid: i64) -> bool {
    let stored = stored(sid);
    let stored = stored.as_deref().map(str::trim).unwrap_or_default();
    if stored.is_empty() || stored == "(未命名会话)" {
        return true;
    }
    crate::journal::first_user_text(sid).is_some_and(|first| is_provisional(stored, &first))
}

fn is_provisional(stored: &str, first: &str) -> bool {
    stored == meowo_store::provisional_title(first)
}

/// 读这家自己记录里的标题并清洗（Claude 的 `ai-title`/`custom-title`、Codex 的线程名、Antigravity 的摘要库……）。
pub(crate) fn agent_title(provider: &str, cwd: &str, agent_session_id: &str) -> Option<String> {
    meowo_agent::by_id(provider)
        .and_then(|agent| agent.telemetry())
        .and_then(|telemetry| telemetry.transcript())
        .and_then(|spec| spec.resolve_title(None, Some(cwd), agent_session_id))
        .and_then(|raw| clean(&raw))
}

/// 这家自己的记录里已经有这条会话的标题。恢复、分叉出来的会话据此决定还要不要起。
pub(crate) fn agent_has_title(provider: &str, cwd: &str, agent_session_id: &str) -> bool {
    agent_title(provider, cwd, agent_session_id).is_some()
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
    fn title_gate_stops_after_max_failures_and_skips_do_not_count() {
        let gate = TitleGate::new(false);
        assert!(gate.begin());
        assert!(!gate.begin(), "正在起时不再起");
        gate.skip();
        for _ in 0..MAX_FAILURES {
            assert!(gate.begin());
            gate.failed();
        }
        assert!(!gate.begin(), "失败满 {MAX_FAILURES} 次后不再起");
        assert!(!TitleGate::new(true).begin(), "已有标题的会话不起");
    }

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
    fn provisional_title_is_the_first_prompt_truncation() {
        let first = "继续帮我看看
  这个 PR 的测试为什么挂了";
        assert!(is_provisional("继续帮我看看 这个 PR 的测试为什么挂了", first));
        assert!(!is_provisional("排查 PR 测试失败", first));
        let long = "字".repeat(100);
        assert!(is_provisional(&"字".repeat(60), &long));
    }

    /// 真机：本机库里的 Kimi 对话会话，哪些重新打开后还会起标题（只读）。
    /// `cargo test -p meowo-app --lib real_kimi_still_provisional -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_kimi_still_provisional() {
        let store = crate::open_store(&crate::db_path()).unwrap();
        let kimi = |sid: i64| store.session_provider_opt(sid).ok().flatten().as_deref() == Some("kimi");
        let (mut yes, mut no) = (0, 0);
        for sid in (1..5000).filter(|&sid| kimi(sid) && crate::journal::first_user_text(sid).is_some()) {
            let p = still_provisional(sid);
            if p { yes += 1 } else { no += 1 }
            eprintln!("{sid} 还停在首句={p} 标题={:?}", stored(sid));
        }
        eprintln!("会起标题 {yes} 个，不起 {no} 个");
    }

    #[test]
    fn clean_strips_quotes_and_extra_lines() {
        assert_eq!(clean("  “排查标题”  ").as_deref(), Some("排查标题"));
        assert_eq!(clean("\"Fix title sync\"\n多余的话").as_deref(), Some("Fix title sync"));
        assert_eq!(clean("  "), None);
    }
}

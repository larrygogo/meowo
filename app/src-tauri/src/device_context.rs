use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use tauri::Manager;

const TTL: Duration = Duration::from_secs(300);
static INPUTS: LazyLock<Mutex<Inputs>> = LazyLock::new(Default::default);

#[derive(Default)]
struct Inputs(HashMap<i64, (bool, Instant)>);

impl Inputs {
    fn record(&mut self, session: i64, mobile: bool, now: Instant) {
        self.0.retain(|_, (_, time)| now.duration_since(*time) < TTL);
        self.0.insert(session, (mobile, now));
    }

    fn source(&self, session: i64, now: Instant) -> &'static str {
        match self.0.get(&session) {
            Some((mobile, time)) if now.duration_since(*time) < TTL => {
                if *mobile { "手机桥" } else { "电脑" }
            }
            _ => "未知",
        }
    }
}

static VIEWS: LazyLock<Mutex<HashMap<i64, bool>>> = LazyLock::new(Default::default);

#[tauri::command]
pub(crate) fn report_session_view(session_id: i64, chat: Option<bool>) {
    if let Ok(mut views) = VIEWS.lock() {
        if let Some(chat) = chat {
            views.insert(session_id, chat);
        } else {
            views.remove(&session_id);
        }
    }
}

fn visible_chat(session: i64) -> Option<bool> {
    VIEWS.lock().ok()?.get(&session).copied()
}

pub(crate) fn submitted(data: &str) -> bool {
    data.ends_with(['\r', '\n'])
}

pub(crate) fn needs_hint(tool: &str) -> bool {
    matches!(tool, "browser_open" | "browser_snapshot" | "browser_navigate")
}

pub(crate) fn record_input(session: i64) {
    let mobile = crate::remote::REQUEST_HOST.try_with(|_| ()).is_ok();
    if let Ok(mut inputs) = INPUTS.lock() {
        inputs.record(session, mobile, Instant::now());
    }
}

pub(crate) fn rebind_input(from: i64, to: i64) {
    let Ok(mut inputs) = INPUTS.lock() else { return };
    let Some(previous) = inputs.0.remove(&from) else { return };
    let current = inputs.0.entry(to).or_insert(previous);
    if previous.1 > current.1 {
        *current = previous;
    }
}

pub(crate) fn hint(app: &tauri::AppHandle, session: i64) -> String {
    let source = INPUTS.lock().map(|inputs| inputs.source(session, Instant::now())).unwrap_or("未知");
    let focused = app.get_window("chat").and_then(|window| window.is_focused().ok()).unwrap_or(false);
    let desktop = focused && app.try_state::<crate::AppState>().is_some_and(|state| {
        state.ptys.viewed_session_ids().contains(&session)
    });
    let mobile = crate::managed_terminal::mobile_terminal_active(session);
    let chat = if source == "手机桥" || mobile { None } else { visible_chat(session) };
    let mode = if chat.unwrap_or_else(|| crate::acp::owns_session(session)) {
        "对话模式，可使用图片、表单和交互卡片。"
    } else {
        "终端模式，用纯文本给出结果、选项和下一步，避免依赖卡片。"
    };
    let guidance = if source == "手机桥" || mobile || !desktop {
        "需本人操作时保留页面，说明回电脑接管的步骤。"
    } else {
        "需要本人操作时请用户在电脑面板接管。"
    };
    format!("[喵呜] {mode}近5分钟最近输入来自{source}，电脑会话聚焦={desktop}，手机终端适配中={mobile}。{guidance}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recent_source(session: i64) -> &'static str {
        INPUTS.lock().unwrap().source(session, Instant::now())
    }

    #[tokio::test]
    async fn verify_phone_scope_handoff() {
        let stable = 981226;
        record_input(stable);
        assert_eq!(recent_source(stable), "电脑");
        crate::remote::REQUEST_HOST
            .scope(Some("localhost".to_string()), async {
                tokio::task::spawn_blocking(|| ()).await.unwrap();
                record_input(stable);
            })
            .await;
        assert_eq!(recent_source(stable), "手机桥");
        assert_eq!(recent_source(stable + 1), "未知");
        record_input(stable);
        assert_eq!(recent_source(stable), "电脑");
    }

    #[test]
    fn rebinding_keeps_latest_source() {
        use crate::pty::PtyHost;
        let provisional = -981229;
        let stable = 981229;
        let now = Instant::now();
        {
            let mut inputs = INPUTS.lock().unwrap();
            inputs.record(provisional, false, now - Duration::from_secs(2));
            inputs.record(stable, true, now);
        }
        crate::pty_host::AppPtyHost.reassign_panels(provisional, stable);
        assert_eq!(recent_source(stable), "手机桥");
        assert_eq!(recent_source(provisional), "未知");
    }

    #[test]
    fn verify_first_submit_after_rebinding() {
        use crate::pty::PtyHost;
        let provisional = -981228;
        let stable = 981228;
        assert!(submitted("\r"));
        record_input(provisional);
        assert_eq!(recent_source(provisional), "电脑");
        crate::pty_host::AppPtyHost.reassign_panels(provisional, stable);
        assert_eq!(recent_source(stable), "电脑");
    }

    #[test]
    fn visible_surface_and_input() {
        report_session_view(41, Some(true));
        assert_eq!(visible_chat(41), Some(true));
        report_session_view(41, Some(false));
        assert_eq!(visible_chat(41), Some(false));
        assert_eq!(visible_chat(42), None);
        report_session_view(41, None);
        assert_eq!(visible_chat(41), None);
        assert!(!submitted("\x1b[A"));
        assert!(!submitted("x"));
        assert!(submitted("hello\r"));
        assert!(!needs_hint("browser_evaluate"));
        assert!(needs_hint("browser_snapshot"));
    }

    #[test]
    fn handoff_and_expiry() {
        let mut inputs = Inputs::default();
        let now = std::time::Instant::now();
        inputs.record(1, true, now);
        assert_eq!(inputs.source(1, now), "手机桥");
        assert_eq!(inputs.source(2, now), "未知");
        inputs.record(1, false, now);
        assert_eq!(inputs.source(1, now), "电脑");
        assert_eq!(inputs.source(1, now + TTL), "未知");
    }
}

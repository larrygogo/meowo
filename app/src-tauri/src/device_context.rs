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

pub(crate) fn record_input(session: i64) {
    let mobile = crate::remote::REQUEST_HOST.try_with(|_| ()).is_ok();
    if let Ok(mut inputs) = INPUTS.lock() {
        inputs.record(session, mobile, Instant::now());
    }
}

pub(crate) fn hint(app: &tauri::AppHandle, session: i64) -> String {
    let source = INPUTS.lock().map(|inputs| inputs.source(session, Instant::now())).unwrap_or("未知");
    let focused = app.get_window("chat").and_then(|window| window.is_focused().ok()).unwrap_or(false);
    let desktop = focused && app.try_state::<crate::AppState>().is_some_and(|state| {
        state.ptys.viewed_session_ids().contains(&session)
    });
    let mobile = crate::managed_terminal::mobile_terminal_active(session);
    let mode = if crate::acp::owns_session(session) {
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

//! 记下 leader 经 Meowo 写进托管终端、按回车提交的最近几行（终端按键、对话框、手机都走
//! `write_managed_terminal`）。只给 Lead 终端答复核对来源用（hook_server `/lead/reply`）：
//! reporter 的 `lead prompt` 是普通命令，agent 在 Bash 里也能调（redteam-1 P2 实测伪造成功）；
//! agent 碰不到这条 Tauri 命令，所以「这句话 Meowo 刚替用户写进过终端」就是 leader 亲手输入的凭据。
//!
//! 行重建是尽力而为：退格、Ctrl+U、Ctrl+C 处理，光标移动后的插入不处理——还原错了只会核对不上，
//! 结果是不记答复、请 leader 去卡片上答，不会记错。

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// 回车之后多久内 hook 来核对都算数。Claude Code 空闲时提交到 UserPromptSubmit 是毫秒级；
/// agent 正忙时输入会排队、hook 晚到，超时就退回卡片作答（宁可漏，不可让旧输入被拿去冒充）。
const MAX_AGE: Duration = Duration::from_secs(60);
const KEEP_LINES: usize = 8;
/// 一行最多记这么多字符：答复一般很短，长段粘贴不用存全。
const MAX_LINE: usize = 2000;

#[derive(Default)]
struct Typed {
    line: String,
    /// ESC 序列解析状态：0 普通，1 刚见 ESC，2 在 CSI 里。
    esc: u8,
    lines: VecDeque<(Instant, String)>,
}

static TYPED: Mutex<Option<HashMap<i64, Typed>>> = Mutex::new(None);

impl Typed {
    fn feed(&mut self, data: &str, now: Instant) {
        for c in data.chars() {
            match (self.esc, c) {
                (1, '[') => self.esc = 2,
                // Alt+Enter / Shift+Enter（ESC CR）：输入框里换行，不是提交。
                (1, '\r') => {
                    self.esc = 0;
                    self.push('\n');
                }
                (1, _) => self.esc = 0,
                // CSI 以 0x40..=0x7E 结束（方向键、括号粘贴 200~/201~ 等），整段丢掉。
                (2, c) if ('\u{40}'..='\u{7e}').contains(&c) => self.esc = 0,
                (2, _) => {}
                (_, '\u{1b}') => self.esc = 1,
                (_, '\r') => {
                    let line = std::mem::take(&mut self.line);
                    self.lines.push_back((now, line));
                    while self.lines.len() > KEEP_LINES {
                        self.lines.pop_front();
                    }
                }
                (_, '\n') => self.push('\n'),
                (_, '\u{7f}' | '\u{8}') => {
                    self.line.pop();
                }
                // Ctrl+C / Ctrl+U：清掉正在输入的这一行。
                (_, '\u{3}' | '\u{15}') => self.line.clear(),
                (_, c) if c.is_control() => {}
                (_, c) => self.push(c),
            }
        }
        self.lines.retain(|(at, _)| now.saturating_duration_since(*at) <= MAX_AGE);
    }

    fn push(&mut self, c: char) {
        if self.line.chars().count() < MAX_LINE {
            self.line.push(c);
        }
    }

    /// 最近提交过与 `prompt` 一致的一行：取走它（同一行只能证明一次）。
    fn take(&mut self, prompt: &str, now: Instant) -> bool {
        let want = normalize(prompt);
        if want.is_empty() {
            return false;
        }
        self.lines.retain(|(at, _)| now.saturating_duration_since(*at) <= MAX_AGE);
        let hit = self.lines.iter().rposition(|(_, line)| normalize(line) == want);
        hit.map(|i| self.lines.remove(i)).is_some()
    }
}

fn normalize(text: &str) -> String {
    text.replace("\r\n", "\n").lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

/// `write_managed_terminal` 成功写入后调用。`session_id` 是看板会话 id。
pub(crate) fn feed(session_id: i64, data: &str) {
    let mut map = TYPED.lock().unwrap_or_else(|p| p.into_inner());
    map.get_or_insert_with(HashMap::new).entry(session_id).or_default().feed(data, Instant::now());
}

/// 这个会话最近有没有经 Meowo 提交过这句话（并取走）。
pub(crate) fn take(session_id: i64, prompt: &str) -> bool {
    let mut map = TYPED.lock().unwrap_or_else(|p| p.into_inner());
    map.get_or_insert_with(HashMap::new).get_mut(&session_id).is_some_and(|t| t.take(prompt, Instant::now()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebuilds_submitted_lines() {
        let now = Instant::now();
        let mut t = Typed::default();
        t.feed("通过x\u{7f}，截图OK", now);
        assert!(!t.take("通过，截图OK", now), "没按回车不算提交");
        t.feed("\r", now);
        assert!(t.take("通过，截图OK", now));
        assert!(!t.take("通过，截图OK", now), "同一行只能证明一次");
        // 括号粘贴、方向键被丢掉；Ctrl+U 清行。
        t.feed("乱打\u{15}\u{1b}[200~选 2\u{1b}[201~\u{1b}[D\r", now);
        assert!(t.take("选 2", now));
        // ESC CR 是输入框里换行。
        t.feed("驳回\u{1b}\r截图不对\r", now);
        assert!(t.take("驳回\n截图不对", now));
    }

    #[test]
    fn old_lines_do_not_count() {
        let now = Instant::now();
        let mut t = Typed::default();
        t.feed("允许\r", now);
        assert!(!t.take("允许", now + MAX_AGE + Duration::from_secs(1)));
        assert!(!t.take("允许", now), "过期的行在下一次输入时已被清掉或不再匹配");
    }
}

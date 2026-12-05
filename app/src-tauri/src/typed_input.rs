//! Lead 终端答复：leader 经 Meowo 往托管终端里打字（终端按键、对话框、手机都走
//! `write_managed_terminal`），按回车的那一刻，App 拿这一行对照会话当时挂着的关卡，是答复就当场写
//! （`meowo_reporter::lead::answer_typed_line`），再把要告诉 agent 的话存下，等 UserPromptSubmit hook
//! 经 `/lead/reply` 取走。
//!
//! 为什么在这里写而不在 hook 里写：hook 命令 agent 在 Bash 里也能调；拿原话回来核对也挡不住重放
//! （redteam-1 P2、redteam-2 P1）。这条 Tauri 命令 agent 碰不到，按键流就是 leader 亲手输入的凭据。
//!
//! 行重建是尽力而为：退格、Ctrl+U、Ctrl+C、Esc、方向键处理，光标移动后的插入不处理——还原错了只会
//! 认不出答复，hook 会请 leader 去卡片上答或再回一次，不会记错。

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// 存下的「已记下」多久内等 hook 来取。agent 正忙时输入会排队、hook 晚到；过期只是 agent 少一句
/// 提示（答复已经写了，status 查得到，wait 也会按 .delivered 处理）。
const MAX_AGE: Duration = Duration::from_secs(600);
const KEEP: usize = 8;
/// 一行最多记这么多字符：答复一般很短，长段粘贴不用存全。
const MAX_LINE: usize = 2000;

#[derive(Default)]
struct Typed {
    line: String,
    /// ESC 序列解析状态：0 普通，1 刚见 ESC，2 在 CSI 里，3 SS3（`ESC O x`）等最后一个字符。
    esc: u8,
    /// App 在回车时记了答复的行（已规整）和要告诉 agent 的话。
    saved: VecDeque<(Instant, String, String)>,
}

static TYPED: Mutex<Option<HashMap<i64, Typed>>> = Mutex::new(None);

impl Typed {
    /// 返回这次写入里按回车提交的行。
    fn feed(&mut self, data: &str) -> Vec<String> {
        let mut submitted = Vec::new();
        for c in data.chars() {
            match (self.esc, c) {
                (1, '[') => {
                    self.esc = 2;
                    continue;
                }
                (1, 'O') => {
                    self.esc = 3;
                    continue;
                }
                // Alt+Enter / Shift+Enter（ESC CR）：输入框里换行，不是提交。
                (1, '\r') => {
                    self.esc = 0;
                    self.push('\n');
                    continue;
                }
                // 单按 Esc（打断、关菜单）：ESC 本身丢掉，后面的字照常处理，不吞（redteam-2 P4）。
                (1, _) => self.esc = 0,
                // CSI 以 0x40..=0x7E 结束（方向键、括号粘贴 200~/201~ 等），整段丢掉。
                (2, c) => {
                    if ('\u{40}'..='\u{7e}').contains(&c) {
                        self.esc = 0;
                    }
                    continue;
                }
                (3, _) => {
                    self.esc = 0;
                    continue;
                }
                _ => {}
            }
            match c {
                '\u{1b}' => self.esc = 1,
                '\r' => submitted.push(std::mem::take(&mut self.line)),
                '\n' => self.push('\n'),
                '\u{7f}' | '\u{8}' => {
                    self.line.pop();
                }
                // Ctrl+C / Ctrl+U：清掉正在输入的这一行。
                '\u{3}' | '\u{15}' => self.line.clear(),
                c if c.is_control() => {}
                c => self.push(c),
            }
        }
        submitted
    }

    fn save(&mut self, line: &str, say: String, now: Instant) {
        self.saved.retain(|(at, _, _)| now.saturating_duration_since(*at) <= MAX_AGE);
        self.saved.push_back((now, normalize(line), say));
        while self.saved.len() > KEEP {
            self.saved.pop_front();
        }
    }

    fn push(&mut self, c: char) {
        if self.line.chars().count() < MAX_LINE {
            self.line.push(c);
        }
    }

    /// 取走为这句话存下的「已记下」（只取一次）。
    fn take(&mut self, prompt: &str, now: Instant) -> Option<String> {
        let want = normalize(prompt);
        self.saved.retain(|(at, _, _)| now.saturating_duration_since(*at) <= MAX_AGE);
        let hit = self.saved.iter().rposition(|(_, line, _)| *line == want)?;
        self.saved.remove(hit).map(|(_, _, say)| say)
    }
}

fn normalize(text: &str) -> String {
    text.replace("\r\n", "\n").lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

fn with<T>(session_id: i64, f: impl FnOnce(&mut Typed) -> T) -> T {
    let mut map = TYPED.lock().unwrap_or_else(|p| p.into_inner());
    f(map.get_or_insert_with(HashMap::new).entry(session_id).or_default())
}

/// `write_managed_terminal` 写入前调用：还原行，按回车的行若是对 Lead 关卡的答复就当场写。
/// `session_id` 是看板会话 id。只管 Claude Code：其它 CLI 没有 UserPromptSubmit 接回这句话，
/// 它们的送达也不认这里写的 `.delivered`。
pub(crate) fn feed(db: &Path, session_id: i64, data: &str) {
    let lines = with(session_id, |t| t.feed(data));
    if lines.iter().all(|l| l.trim().is_empty()) {
        return;
    }
    let Ok(store) = meowo_store::Store::open(db) else {
        return;
    };
    let Ok(header) = store.session_header(session_id) else {
        return;
    };
    drop(store);
    if header.provider != "claude" || header.cc_session_id.is_empty() {
        return;
    }
    let registry = db.with_file_name("lead-sessions.json");
    for line in lines {
        if let Some(say) = meowo_reporter::lead::answer_typed_line(header.cwd.as_deref(), &header.cc_session_id, &line, &registry) {
            with(session_id, |t| t.save(&line, say, Instant::now()));
        }
    }
}

#[cfg(test)]
pub(crate) fn save_for_test(session_id: i64, line: &str, say: &str) {
    with(session_id, |t| t.save(line, say.into(), Instant::now()));
}

/// hook 取走为这句话存下的「已记下」。
pub(crate) fn take(session_id: i64, prompt: &str) -> Option<String> {
    with(session_id, |t| t.take(prompt, Instant::now()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebuilds_submitted_lines() {
        let mut t = Typed::default();
        assert!(t.feed("通过x\u{7f}，截图OK").is_empty(), "没按回车不算提交");
        assert_eq!(t.feed("\r"), ["通过，截图OK"]);
        // 括号粘贴、方向键（CSI 与 SS3）被丢掉；Ctrl+U 清行。
        assert_eq!(t.feed("乱打\u{15}\u{1b}[200~选 2\u{1b}[201~\u{1b}[D\u{1b}OA\r"), ["选 2"]);
        // ESC CR 是输入框里换行。
        assert_eq!(t.feed("驳回\u{1b}\r截图不对\r"), ["驳回\n截图不对"]);
        // 单按 Esc 不吞后面的字（redteam-2 P4：曾把「通过」还原成「过」）。
        assert_eq!(t.feed("\u{1b}"), Vec::<String>::new());
        assert_eq!(t.feed("通过\r"), ["通过"]);
    }

    #[test]
    fn saved_reply_is_taken_once() {
        let now = Instant::now();
        let mut t = Typed::default();
        t.save(" 通过 ", "已记下".into(), now);
        assert_eq!(t.take("允许", now), None);
        assert_eq!(t.take("通过", now).as_deref(), Some("已记下"));
        assert_eq!(t.take("通过", now), None, "只取一次");
        t.save("通过", "已记下".into(), now);
        assert_eq!(t.take("通过", now + MAX_AGE + Duration::from_secs(1)), None, "过期不取");
    }
}

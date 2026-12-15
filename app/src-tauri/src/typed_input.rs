//! Lead 终端答复：leader 经 Meowo 往托管终端里打字（终端按键、对话框、手机都走
//! `write_managed_terminal`），按回车的那一刻，App 拿这一行对照会话当时挂着的关卡，是答复就当场写
//! （`meowo_reporter::lead::answer_typed_line`），再把要告诉 agent 的话存下，等 UserPromptSubmit hook
//! 经 `/lead/reply` 取走。
//!
//! 为什么在这里写而不在 hook 里写：hook 命令 agent 在 Bash 里也能调；拿原话回来核对也挡不住重放
//! （redteam-1 P2、redteam-2 P1）。这条 Tauri 命令 agent 碰不到，按键流就是 leader 亲手输入的凭据。
//!
//! 什么算「按回车」：整次写入恰好是一个 `\r`。键盘回车、对话框发送都是正文和回车分两次写
//! （terminalSubmit.ts，TUI 把一次写入当一个输入事件）；粘贴里夹带的换行不算（redteam-3 P1：粘贴一段
//! 含「通过」的多行文字曾被记成答复）。
//!
//! 记之前还要和屏幕对账：按回车那一刻读 Claude Code 输入框的实际画面（meowo_agent::composer），和按键
//! 还原的行一字不差才记。按键还原处理不了行内编辑（Home/Delete/Ctrl+W）、菜单里按的数字等，两边对不上
//! 就不记（redteam-3 P4 曾记成相反的答复）——不记只会请 leader 去卡片上答或再回一次，不会记错。
//!
//! 对话界面会话（Claude Code 以 `-p --input-format stream-json` 跑，没有终端）走 [`submitted`]：App 把
//! leader 在对话框里发的整句写进 CLI 的 stdin，这条管道 agent 碰不到，整句就是 leader 发出的，不用按键
//! 还原和屏幕对账。实测时 leader 在对话界面回「确认」没记下，就是漏了这条路（2026-12-06）。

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
    /// 这次写入是按回车：返回提交的那一行。
    fn feed(&mut self, data: &str) -> Option<String> {
        if data == "\r" {
            self.esc = 0;
            return Some(std::mem::take(&mut self.line));
        }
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
                // 一次写入里的回车：粘贴或一串按键里的换行，不是提交。
                '\r' => self.push('\n'),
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
        None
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

/// 输入框画面与按键还原是不是同一句话：去掉全部空白再比。长句在输入框里会折行（中文折行处没有空格，
/// 英文折行处的空格被吃掉），按字比会把正常的长理由拒掉（redteam-5 实测）；空白不改变答复的意思。
fn same_text(shown: &str, typed: &str) -> bool {
    let squash = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    let typed = squash(typed);
    !typed.is_empty() && squash(shown) == typed
}

fn with<T>(session_id: i64, f: impl FnOnce(&mut Typed) -> T) -> T {
    let mut map = TYPED.lock().unwrap_or_else(|p| p.into_inner());
    f(map.get_or_insert_with(HashMap::new).entry(session_id).or_default())
}

/// `write_managed_terminal` 写入前调用：还原行；这次写入是按回车、且提交的行与输入框画面一致、又是对
/// Lead 关卡的答复，就当场写。`session_id` 是看板会话 id；`composer` 读这一刻输入框里的草稿全文
/// （认不出返回 None）。只管 Claude Code：其它 CLI 没有 UserPromptSubmit 接回这句话。
pub(crate) fn feed(db: &Path, session_id: i64, data: &str, composer: impl FnOnce(&'static dyn meowo_agent::AgentPlugin) -> Option<String>) -> Option<String> {
    let line = with(session_id, |typed| typed.feed(data)).filter(|text| !text.trim().is_empty())?;
    let header = meowo_store::Store::open(db).ok()?.session_header(session_id).ok()?;
    let plugin = meowo_agent::resolve(Some(&header.provider))?;
    if !same_text(&composer(plugin)?, &line) {
        return None;
    }
    if plugin.lead_terminal_answer() && !header.cc_session_id.is_empty() {
        answer(db, session_id, &header.cc_session_id, &line);
    }
    Some(line)
}

/// 对话界面会话里 leader 发出的一整句（`send_acp_prompt` 写进 CLI 之前调用）：是对本会话关卡的答复
/// 就当场写，同终端回车。
pub(crate) fn submitted(db: &Path, session_id: i64, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    if let Some((_, cc_session)) = lead_session(db, session_id) {
        answer(db, session_id, &cc_session, text);
    }
}

/// 这个看板会话能在输入里答 Lead 关卡吗：只有装了 `lead prompt` hook 的那家能把记下的答复送到 agent
/// （插件能力，不按名字判）。能就返回插件和 CLI 的会话 id。
fn lead_session(db: &Path, session_id: i64) -> Option<(&'static dyn meowo_agent::AgentPlugin, String)> {
    let header = meowo_store::Store::open(db).ok()?.session_header(session_id).ok()?;
    let plugin = meowo_agent::resolve(Some(&header.provider)).filter(|p| p.lead_terminal_answer())?;
    (!header.cc_session_id.is_empty()).then_some((plugin, header.cc_session_id))
}

fn answer(db: &Path, session_id: i64, cc_session: &str, line: &str) {
    if let Some(say) = meowo_reporter::lead::answer_typed_line(cc_session, line, &meowo_reporter::lead::publisher::path_beside(db)) {
        with(session_id, |t| t.save(line, say, Instant::now()));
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

    /// 对话界面会话：leader 在对话框里发「确认」，App 写进 CLI 之前就记下本会话发出的那张卡，hook 取得到；
    /// 普通聊天不记。实测漏掉这条路时 leader 回了「确认」没记下（2026-12-06）。
    #[test]
    fn chat_session_line_answers_its_own_card() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let db = root.join("board.db");
        let store = meowo_store::Store::open(&db).unwrap();
        let project = store.upsert_project_by_root(&root.to_string_lossy(), "p", 1).unwrap();
        let (sid, _) = store.start_session(project, "cc-chat", 1).unwrap();
        store.set_session_provider(sid, "claude").unwrap();
        drop(store);
        let task = root.join(".lead").join("20261206-chat");
        std::fs::create_dir_all(&task).unwrap();
        for (name, body) in [("SPEC.md", "# s\n"), ("progress.md", "phase: verify\n"), ("decisions.md", "# d\n"), ("acceptance.json", "[]")] {
            std::fs::write(task.join(name), body).unwrap();
        }
        let path = task.to_string_lossy().into_owned();
        let run = |args: &[&str]| meowo_reporter::lead::command::run(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap();
        run(&["initialize", "--task", &path]);
        std::fs::write(task.join("gate.json"), r#"{"id":"A-1","type":"A","title":"t","summary":"s","options":[],"status":"pending"}"#).unwrap();
        let out = run(&["publish", "--task", &path, "--version", "none"]);
        let version = out["gate"]["version"].as_str().unwrap().to_owned();
        let binding = serde_json::json!({ path.clone(): {"gate": "A-1", "version": version, "session": "cc-chat"} });
        std::fs::write(meowo_reporter::lead::publisher::path_beside(&db), binding.to_string()).unwrap();

        submitted(&db, sid, "顺便看看列表");
        assert_eq!(meowo_reporter::lead::read_gate(&task).unwrap().status, "pending");
        submitted(&db, sid, "确认");
        let gate = meowo_reporter::lead::read_gate(&task).unwrap();
        assert_eq!((gate.status.as_str(), gate.answer.unwrap().choice.as_str()), ("answered", "confirm"));
        assert!(take(sid, "确认").unwrap().contains("已记下关卡 A-1 的答复"));
    }

    #[test]
    fn rebuilds_submitted_lines() {
        let mut t = Typed::default();
        assert_eq!(t.feed("通过x\u{7f}，截图OK"), None, "没按回车不算提交");
        assert_eq!(t.feed("\r").as_deref(), Some("通过，截图OK"));
        // 括号粘贴、方向键（CSI 与 SS3）被丢掉；Ctrl+U 清行。
        t.feed("乱打\u{15}\u{1b}[200~选 2\u{1b}[201~\u{1b}[D\u{1b}OA");
        assert_eq!(t.feed("\r").as_deref(), Some("选 2"));
        // ESC CR 是输入框里换行。
        t.feed("驳回\u{1b}\r截图不对");
        assert_eq!(t.feed("\r").as_deref(), Some("驳回\n截图不对"));
        // 单按 Esc 不吞后面的字（redteam-2 P4：曾把「通过」还原成「过」）。
        t.feed("\u{1b}");
        t.feed("通过");
        assert_eq!(t.feed("\r").as_deref(), Some("通过"));
    }

    /// redteam-3 P1：粘贴里的换行不是提交，含「通过」的多行粘贴不会冒出一行「通过」。
    #[test]
    fn pasted_newlines_are_not_submissions() {
        let mut t = Typed::default();
        assert_eq!(t.feed("\u{1b}[200~第二轮意见汇总\r通过\r其余见附件\u{1b}[201~"), None);
        assert_eq!(t.feed("通过\r"), None, "正文带回车的一次写入也不算按回车");
        assert_eq!(t.feed("\r").as_deref(), Some("第二轮意见汇总\n通过\n其余见附件通过\n"));
    }

    #[test]
    fn wrapped_composer_text_still_matches() {
        assert!(same_text("驳回：第二张截图里的按钮颜色和设计稿\n不一致需要改回来再验", "驳回：第二张截图里的按钮颜色和设计稿不一致需要改回来再验"));
        assert!(!same_text("允许", "不允许"), "行内编辑过的仍对不上");
        assert!(!same_text("驳回：[Pasted text #1]", "驳回：第二张截图不对"));
        assert!(!same_text("", "   "));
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

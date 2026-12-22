//! 对话里换引擎后，新引擎没看过前面的内容：第一句话自动带上一段前文摘录。
//!
//! 摘录只进发给 CLI 的正文，不进对话日志，界面上仍是用户写的那句。带没带过不靠发送结果记：有的适配器在
//! 后台发送，失败时没人回来改标记。改为看日志：换引擎之后已经有回答，就算接上了；没有就下一句再带一次。

use std::collections::HashMap;

use meowo_protocol::earlier;
use meowo_protocol::journal::{JournalBody, JournalItem, JournalRole};
use serde::{Deserialize, Serialize};

/// 会话启动选择里的标记，由换引擎的流程写。
pub(crate) const KEY: &str = "__meowo_handoff";
/// 摘录总长、工具记录合计、单条消息的上限（字符）。
const MAX_TOTAL: usize = 36_000;
const MAX_TOOLS: usize = 8_000;
const MAX_MESSAGE: usize = 8_000;
const MAX_TOOL_OUTPUT: usize = 1_000;

/// `seen` 之后、`at` 之前（日志游标）的内容新引擎没看过。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct Pending {
    pub(crate) seen: i64,
    pub(crate) at: i64,
}

pub(crate) fn mark(args: &mut HashMap<String, String>, pending: Pending) {
    args.insert(KEY.into(), serde_json::json!(pending).to_string());
}

fn stored(sid: i64) -> Option<Pending> {
    serde_json::from_str(crate::session_settings::stored_selections_of(sid).get(KEY)?).ok()
}

/// 这句话要带的前文。斜杠命令原样发，带了前文 CLI 就认不出命令了，留给下一句。
pub(crate) fn for_prompt(sid: i64, text: &str) -> Option<String> {
    if text.trim_start().starts_with('/') {
        return None;
    }
    let pending = stored(sid)?;
    let items = crate::journal::snapshot(sid).ok()?.items;
    if answered(&items, pending.at) {
        // 用完就去掉，长对话不必每句都读一遍日志。
        if let Ok(store) = crate::open_store(&crate::db_path()) {
            let _ = store.remove_launch_key(sid, KEY);
        }
        return None;
    }
    render(&items, pending)
}

/// 还没交到当前引擎手里的前文。
pub(crate) fn unread(sid: i64) -> Option<Pending> {
    let pending = stored(sid)?;
    let items = crate::journal::snapshot(sid).ok()?.items;
    (!answered(&items, pending.at)).then_some(pending)
}

/// 当前引擎是新换上的，用户还没跟它说过话。它的原生会话可能还没存盘，重开时可以另建一个，不会丢内容。
pub(crate) fn unused(sid: i64) -> bool {
    let Some(pending) = stored(sid).filter(|p| p.seen == i64::MIN) else { return false };
    crate::journal::snapshot(sid).is_ok_and(|batch| {
        !batch.items.iter().any(|i| i.ord > pending.at && matches!(&i.body, JournalBody::Message { role: JournalRole::User, .. }))
    })
}

/// 换引擎之后，用户的话（不算斜杠命令）已经得到过回答。
fn answered(items: &[JournalItem], at: i64) -> bool {
    let mut asked = false;
    items.iter().filter(|item| item.ord > at).any(|item| match &item.body {
        JournalBody::Message { role: JournalRole::User, text, .. } => {
            asked = !text.trim_start().starts_with('/');
            false
        }
        JournalBody::Message { role: JournalRole::Assistant, text, .. } => asked && !text.trim().is_empty(),
        JournalBody::ToolCall { .. } | JournalBody::Diff { .. } => asked,
        _ => false,
    })
}

fn render(items: &[JournalItem], pending: Pending) -> Option<String> {
    let rows: Vec<(bool, String)> = items
        .iter()
        .filter(|item| item.ord > pending.seen && item.ord <= pending.at)
        .filter_map(|item| describe(&item.body))
        .collect();
    let picked = pick(&rows);
    if picked.is_empty() {
        return None;
    }
    let mut body = String::new();
    if picked.len() < rows.len() {
        body.push_str("[Some earlier messages were left out.]\n\n");
    }
    for index in picked {
        body.push_str(&rows[index].1);
        body.push_str("\n\n");
    }
    Some(earlier::wrap(&body))
}

/// 一条日志写成摘录里的一段：(是不是工具记录, 文字)。思考过程、提示行不带。
fn describe(body: &JournalBody) -> Option<(bool, String)> {
    match body {
        JournalBody::Message { role, text, .. } if !text.trim().is_empty() => match role {
            JournalRole::User => Some((false, format!("[user] {}", shorten(text.trim(), MAX_MESSAGE)))),
            JournalRole::Assistant => Some((false, format!("[assistant] {}", shorten(text.trim(), MAX_MESSAGE)))),
            JournalRole::Reasoning => None,
        },
        JournalBody::ToolCall { name, title, output, .. } => {
            let mut line = format!("[tool] {name}: {}", shorten(title.trim(), MAX_TOOL_OUTPUT));
            if let Some(output) = output.as_deref().map(str::trim).filter(|o| !o.is_empty()) {
                line.push('\n');
                line.push_str(&shorten(output, MAX_TOOL_OUTPUT));
            }
            Some((true, line))
        }
        JournalBody::Diff { files, .. } if !files.is_empty() => {
            let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
            Some((true, format!("[edited] {}", shorten(&paths.join(", "), MAX_TOOL_OUTPUT))))
        }
        _ => None,
    }
}

/// 放不下时留什么：最初的需求和最近一问一答必留，其余从新到旧；工具记录另有小预算，不挤掉对话。
fn pick(rows: &[(bool, String)]) -> Vec<usize> {
    let talk = |prefix: &str| rows.iter().enumerate().filter(|(_, (_, t))| t.starts_with(prefix)).map(|(i, _)| i).collect::<Vec<_>>();
    let (users, replies) = (talk("[user]"), talk("[assistant]"));
    let must = [users.first(), users.last(), replies.last()].into_iter().flatten().copied();
    let mut picked: Vec<usize> = Vec::new();
    let (mut total, mut tools) = (0, 0);
    for index in must.chain((0..rows.len()).rev()) {
        if picked.contains(&index) {
            continue;
        }
        let (is_tool, text) = &rows[index];
        let size = text.chars().count() + 2;
        if total + size > MAX_TOTAL || (*is_tool && tools + size > MAX_TOOLS) {
            continue;
        }
        total += size;
        tools += if *is_tool { size } else { 0 };
        picked.push(index);
    }
    picked.sort_unstable();
    picked
}

/// 太长的留开头和结尾。
fn shorten(text: &str, max: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max {
        return text.to_string();
    }
    let half = max / 2;
    let (head, tail): (String, String) = (chars[..half].iter().collect(), chars[chars.len() - half..].iter().collect());
    format!("{head}\n[...]\n{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(ord: i64, role: JournalRole, text: &str) -> JournalItem {
        JournalItem {
            id: format!("m{ord}"), ord, seq: ord, turn_id: None, created_at: ord, updated_at: ord,
            body: JournalBody::Message { role, text: text.into(), state: None },
        }
    }

    #[test]
    fn only_unseen_messages_are_carried_and_the_user_text_survives() {
        let items = [
            said(1, JournalRole::User, "早就看过"), said(2, JournalRole::Reasoning, "内部思考"),
            said(3, JournalRole::User, "改登录页"), said(4, JournalRole::Assistant, "改好了"), said(6, JournalRole::User, "之后的话"),
        ];
        let text = render(&items, Pending { seen: 1, at: 5 }).unwrap();
        assert!(text.contains("[user] 改登录页") && text.contains("[assistant] 改好了"));
        for hidden in ["早就看过", "内部思考", "之后的话"] {
            assert!(!text.contains(hidden), "{hidden}");
        }
        assert_eq!(earlier::strip(&format!("{text}继续")), "继续");
        assert!(render(&items, Pending { seen: 4, at: 5 }).is_none(), "没有新内容就不带");
    }

    #[test]
    fn long_history_keeps_the_first_request_and_the_latest_exchange() {
        let mut items = vec![said(1, JournalRole::User, "最初的需求")];
        items.extend((2..60).map(|i| said(i, JournalRole::Assistant, &"长".repeat(5_000 + i as usize))));
        items.push(said(60, JournalRole::User, "最近的问题"));
        items.push(said(61, JournalRole::Assistant, "最近的回答"));
        let text = render(&items, Pending { seen: 0, at: 99 }).unwrap();
        assert!(text.chars().count() < MAX_TOTAL + 1_000);
        for kept in ["最初的需求", "最近的问题", "最近的回答", "left out"] {
            assert!(text.contains(kept), "{kept}");
        }
    }

    #[test]
    fn context_is_carried_until_the_new_agent_really_answers() {
        let mut items = vec![said(1, JournalRole::Assistant, "旧引擎的回答"), said(6, JournalRole::User, "/status")];
        items.push(said(7, JournalRole::Assistant, "命令的输出"));
        assert!(!answered(&items, 5), "斜杠命令的输出不算接上了");
        items.push(said(8, JournalRole::User, "继续"));
        assert!(!answered(&items, 5), "发出去没得到回答，下一句还要带");
        items.push(said(9, JournalRole::Assistant, "好的"));
        assert!(answered(&items, 5));
    }
}

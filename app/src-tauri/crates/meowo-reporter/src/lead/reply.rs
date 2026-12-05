//! 终端里直接回复关卡（2026-12-05 用户：「lead 本身能不能在终端上兜底，不要添加额外的面板之类的」）。
//!
//! 终端视图里没有关卡卡片：leader 只能切回对话页作答。这里在 Claude Code 的 UserPromptSubmit
//! 上读 leader **亲手输入**的那句话，认出是对当前挂起关卡的答复，就走卡片作答的同一路径写入。
//! 答复只来自 hook 收到的用户输入，agent 自己写不出来——保住「agent 不能代答」。
//!
//! 宁可放过、不可错认：只认整句是答复词（后面可跟分隔符 + 意见），带问号的一律不认。
//! 「通过这个方案的话会怎样」不是答复；「通过」「驳回：截图不对」「选 2」才是。

use meowo_protocol::ipc::{LeadGateAnswerDto, LeadGateDto};

#[derive(Debug, PartialEq)]
pub(crate) enum Reply {
    /// 不是答复：照常进对话，什么都不写。
    None,
    /// 是答复，选项需要意见但没写。`label` 是认出的答复词，用来提示 leader 怎么补。
    NeedsNote { label: String },
    Answer(LeadGateAnswerDto),
}

/// 答复词 → 选项 id。同一关卡类型里先比长的（「不通过」先于「通过」）。
fn keywords(kind: &str) -> &'static [(&'static str, &'static str)] {
    match kind {
        "A" => &[("确认开工", "confirm"), ("确认", "confirm"), ("开工", "confirm"), ("confirm", "confirm"),
                 ("要改", "revise"), ("修改", "revise"), ("revise", "revise")],
        "C" => &[("验收通过", "accept"), ("不通过", "reject"), ("通过", "accept"), ("接受", "accept"), ("accept", "accept"),
                 ("驳回", "reject"), ("reject", "reject")],
        "D" => &[("不允许", "deny"), ("不批准", "deny"), ("允许", "approve"), ("批准", "approve"), ("approve", "approve"),
                 ("已完成", "done"), ("完成了", "done"), ("做完了", "done"), ("已做完", "done"), ("done", "done"),
                 ("拒绝", "deny"), ("deny", "deny")],
        _ => &[],
    }
}

/// 后端要求意见的选项。A「要改」、C「驳回」此前只有卡片界面在管（LeadPanel 的 requiresNote）；
/// 终端里没有界面把关，这里补上。Q 的 other 后端本就强制。
fn needs_note(kind: &str, choice: &str) -> bool {
    matches!((kind, choice), ("A", "revise") | ("C", "reject") | ("Q", "other"))
}

const SEPARATORS: &[char] = &[' ', '\t', '\n', '\r', '：', ':', '，', ',', '、', '-', '—', '\u{3000}'];
const TRAILING: &[char] = &['。', '.', '!', '！', '~', '～'];

/// `text` 以 `word` 开头且后面是结尾或分隔符：返回去掉分隔符的余下部分（意见）。
fn after_word<'a>(text: &'a str, word: &str) -> Option<&'a str> {
    let head = text.get(..word.len())?;
    if !head.eq_ignore_ascii_case(word) {
        return None;
    }
    let rest = &text[word.len()..];
    if !rest.is_empty() && !rest.starts_with(SEPARATORS) {
        return None; // 「通过这个方案」：答复词后面直接接了别的字，不是答复
    }
    Some(rest.trim_start_matches(SEPARATORS).trim())
}

fn answer(kind: &str, choice: &str, note: &str, label: &str) -> Reply {
    if needs_note(kind, choice) && note.is_empty() {
        return Reply::NeedsNote { label: label.to_owned() };
    }
    Reply::Answer(LeadGateAnswerDto { choice: choice.to_owned(), note: note.to_owned() })
}

/// B、Q：「选 2」「2」「方案2」按卡片上的顺序（从 1 数）；也认选项 id 和选项名。Q 另认「其他 + 意见」。
fn option_reply(gate: &LeadGateDto, text: &str) -> Reply {
    let digits_from = |s: &str| -> Option<(usize, String)> {
        let prefixed = ["选择", "选", "方案", "第"].iter().find_map(|p| s.strip_prefix(p));
        let s = prefixed.unwrap_or(s).trim_start();
        let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        if end == 0 {
            return None;
        }
        let n: usize = s[..end].parse().ok()?;
        let rest = s[end..].trim_start_matches(['个', '项', '号']);
        // 没有「选 / 方案 / 第」前缀的数字只认整句：「2 天后再说」「1 个问题」不是在选方案。
        if prefixed.is_none() && !rest.trim().is_empty() {
            return None;
        }
        if !rest.is_empty() && !rest.starts_with(SEPARATORS) {
            return None;
        }
        Some((n, rest.trim_start_matches(SEPARATORS).trim().to_owned()))
    };
    if let Some((n, note)) = digits_from(text) {
        return match gate.options.get(n.wrapping_sub(1)) {
            Some(option) => answer(&gate.kind, &option.id, &note, &option.label),
            None => Reply::None,
        };
    }
    // 先比长的：选项名可能互为前缀。
    let mut named: Vec<(&str, &str, &str)> = gate.options.iter()
        .flat_map(|o| [(o.id.as_str(), o.id.as_str(), o.label.as_str()), (o.label.as_str(), o.id.as_str(), o.label.as_str())])
        // 纯数字的 id（agent 常写 "1"/"2"）只走上面的序号规则，否则「2 天后再说」会被当成选 2。
        .filter(|(word, _, _)| !word.trim().is_empty() && !word.chars().all(|c| c.is_ascii_digit()))
        .collect();
    named.sort_by_key(|(word, _, _)| std::cmp::Reverse(word.len()));
    for (word, id, label) in named {
        if let Some(note) = after_word(text, word) {
            return answer(&gate.kind, id, note, label);
        }
    }
    if gate.kind == "Q" && !gate.options.iter().any(|o| o.id == "other") {
        for word in ["其他", "其它", "other"] {
            if let Some(note) = after_word(text, word) {
                return answer("Q", "other", note, word);
            }
        }
    }
    Reply::None
}

/// 把 leader 的一句话解读成对 `gate` 的答复。只对挂起的关卡调用。
pub(crate) fn parse(gate: &LeadGateDto, text: &str) -> Reply {
    let text = text.trim().trim_end_matches(TRAILING).trim();
    // 太长的是在聊别的；带问号的是在问，不是在答。
    if text.is_empty() || text.chars().count() > 500 || text.contains(['?', '？']) {
        return Reply::None;
    }
    let mut words: Vec<(&str, &str)> = keywords(&gate.kind).to_vec();
    if words.is_empty() {
        return option_reply(gate, text);
    }
    words.sort_by_key(|(word, _)| std::cmp::Reverse(word.len()));
    for (word, choice) in words {
        if let Some(note) = after_word(text, word) {
            return answer(&gate.kind, choice, note, word);
        }
    }
    Reply::None
}

#[cfg(test)]
mod tests {
    use super::*;
    use meowo_protocol::ipc::LeadGateOptionDto;

    fn gate(kind: &str) -> LeadGateDto {
        let option = |id: &str, label: &str| serde_json::from_value::<LeadGateOptionDto>(serde_json::json!({"id": id, "label": label, "detail": ""})).unwrap();
        LeadGateDto {
            id: format!("{kind}-1"),
            kind: kind.into(),
            title: "t".into(),
            summary: String::new(),
            options: if matches!(kind, "B" | "Q") { vec![option("front", "放前端"), option("back", "放后端")] } else { vec![] },
            status: "pending".into(),
            answer: None,
            review: None,
            version: Some("v".into()),
        }
    }
    fn ok(choice: &str, note: &str) -> Reply {
        Reply::Answer(LeadGateAnswerDto { choice: choice.into(), note: note.into() })
    }

    #[test]
    fn 固定选项的答复词() {
        assert_eq!(parse(&gate("C"), "通过"), ok("accept", ""));
        assert_eq!(parse(&gate("C"), " 验收通过。"), ok("accept", ""));
        assert_eq!(parse(&gate("C"), "Accept"), ok("accept", ""));
        assert_eq!(parse(&gate("A"), "确认"), ok("confirm", ""));
        assert_eq!(parse(&gate("D"), "允许"), ok("approve", ""));
        assert_eq!(parse(&gate("D"), "做完了"), ok("done", ""));
        assert_eq!(parse(&gate("D"), "不允许"), ok("deny", ""));
    }

    #[test]
    fn 否定词先于肯定词() {
        assert_eq!(parse(&gate("C"), "不通过：第二张截图不对"), ok("reject", "第二张截图不对"));
        assert_eq!(parse(&gate("D"), "不批准"), ok("deny", ""));
    }

    #[test]
    fn 要意见的选项没写意见不记() {
        assert_eq!(parse(&gate("C"), "驳回"), Reply::NeedsNote { label: "驳回".into() });
        assert_eq!(parse(&gate("A"), "要改"), Reply::NeedsNote { label: "要改".into() });
        assert_eq!(parse(&gate("C"), "驳回 截图第二张不对"), ok("reject", "截图第二张不对"));
        assert_eq!(parse(&gate("C"), "通过，下次注意文案"), ok("accept", "下次注意文案"));
    }

    #[test]
    fn 普通聊天不当答复() {
        assert_eq!(parse(&gate("C"), "通过这个方案的话会怎样"), Reply::None);
        assert_eq!(parse(&gate("C"), "通过？"), Reply::None);
        assert_eq!(parse(&gate("C"), "这个能通过吗"), Reply::None);
        assert_eq!(parse(&gate("C"), "顺便看看列表滚动"), Reply::None);
        assert_eq!(parse(&gate("D"), "允许的话会花多少钱?"), Reply::None);
        assert_eq!(parse(&gate("A"), ""), Reply::None);
    }

    #[test]
    fn 方案关卡按序号或名字() {
        assert_eq!(parse(&gate("B"), "选 2"), ok("back", ""));
        assert_eq!(parse(&gate("B"), "2"), ok("back", ""));
        assert_eq!(parse(&gate("B"), "方案1，但要加缓存"), ok("front", "但要加缓存"));
        assert_eq!(parse(&gate("B"), "放后端"), ok("back", ""));
        assert_eq!(parse(&gate("B"), "back"), ok("back", ""));
        assert_eq!(parse(&gate("B"), "选 3"), Reply::None);
        assert_eq!(parse(&gate("B"), "2024 年的数据呢"), Reply::None);
        assert_eq!(parse(&gate("B"), "通过"), Reply::None);
    }

    #[test]
    fn 访谈关卡可以答其他() {
        assert_eq!(parse(&gate("Q"), "其他：上海"), ok("other", "上海"));
        assert_eq!(parse(&gate("Q"), "其他"), Reply::NeedsNote { label: "其他".into() });
        assert_eq!(parse(&gate("Q"), "选1"), ok("front", ""));
    }
}

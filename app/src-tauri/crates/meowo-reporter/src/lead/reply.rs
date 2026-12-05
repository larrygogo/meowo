//! 终端里直接回复关卡（2026-12-05 用户：「lead 本身能不能在终端上兜底，不要添加额外的面板之类的」）。
//!
//! 终端视图里没有关卡卡片：leader 只能切回对话页作答。这里在 Claude Code 的 UserPromptSubmit
//! 上读 leader **亲手输入**的那句话，认出是对当前挂起关卡的答复，就走卡片作答的同一路径写入。
//! 答复只来自 hook 收到的用户输入，agent 自己写不出来——保住「agent 不能代答」。
//!
//! 宁可放过、不可错认：同意类（通过、确认、允许、选 N）只认整句；只有「不」的一方（驳回、要改、
//! 拒绝、其他）能跟意见。带问号的一律不认。「通过，不行」「允许，暂时不」不是答复（redteam-1/2 实测）；
//! 「通过」「驳回：截图不对」「选 2」才是。

use meowo_protocol::ipc::{LeadGateAnswerDto, LeadGateDto};

#[derive(Debug, PartialEq)]
pub(crate) enum Reply {
    /// 不是答复：照常进对话，什么都不写。
    None,
    /// 开头是答复词，但后面的话让意思拿不准（「通过，不行」「选 2 不行」「确认 一下进度」）：不记，
    /// 请 leader 单独再回一句。`label` 是认出的答复词。
    Unsure { label: String },
    /// 是答复，选项需要意见但没写。`label` 是认出的答复词，用来提示 leader 怎么补。
    NeedsNote { label: String },
    Answer(LeadGateAnswerDto),
}

/// 答复词 → 选项 id。同一关卡类型里先比长的（「不通过」先于「通过」）。
fn keywords(kind: &str) -> &'static [(&'static str, &'static str)] {
    match kind {
        "A" => &[("确认开工", "confirm"), ("确认", "confirm"), ("开工", "confirm"), ("同意", "confirm"), ("confirm", "confirm"),
                 ("要改", "revise"), ("修改", "revise"), ("revise", "revise")],
        "C" => &[("验收通过", "accept"), ("不通过", "reject"), ("通过", "accept"), ("接受", "accept"), ("同意", "accept"), ("accept", "accept"),
                 ("驳回", "reject"), ("reject", "reject")],
        "D" => &[("不允许", "deny"), ("不批准", "deny"), ("允许", "approve"), ("批准", "approve"), ("同意", "approve"), ("approve", "approve"),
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

/// 「不」的一方：意见就是理由，可以用空格引出（「驳回 截图不对」）。同意类没有这个待遇。
fn negative(choice: &str) -> bool {
    matches!(choice, "revise" | "reject" | "deny" | "other")
}

/// 引出意见的明确分隔符。
const STRONG: &[char] = &['：', ':', '，', ',', '、', '；', ';', '\n', '\r'];
const SPACES: &[char] = &[' ', '\t', '\u{3000}'];
const TRAILING: &[char] = &['。', '.', '!', '！', '~', '～'];
/// 意见以这些开头：答复词其实是半句话（「拒绝 不了」「驳回 是不会驳回的」「要改 吗」）。
const HEDGE_START: &[&str] = &["不", "没", "别", "吗", "呢", "么", "嘛", "了", "一下", "还是", "的", "得", "能", "可以", "是"];
/// 语气字，不算理由的内容（「驳回 吧」没写理由）。
const FILLER: &[char] = &['吧', '啊', '呀', '哦', '了', '嗯', '呢', '嘛', '么', '吗'];

/// `text` 以 `word` 开头且后面是结尾或分隔符：返回余下部分（未去分隔符）。
fn after_word<'a>(text: &'a str, word: &str) -> Option<&'a str> {
    let head = text.get(..word.len())?;
    if !head.eq_ignore_ascii_case(word) {
        return None;
    }
    let rest = &text[word.len()..];
    if !rest.is_empty() && !rest.starts_with(STRONG) && !rest.starts_with(SPACES) {
        return None; // 「通过这个方案」：答复词后面直接接了别的字，不是答复
    }
    Some(rest)
}

/// 答复词 + 余下部分 → 判定。`whole_only`：英文词、单字选项只认整句（「no, I mean…」「a lot of…」）。
fn judge(kind: &str, choice: &str, rest: &str, label: &str, whole_only: bool) -> Reply {
    let note = rest.trim_start_matches(|c| STRONG.contains(&c) || SPACES.contains(&c)).trim();
    if !note.is_empty() {
        if whole_only {
            return Reply::None;
        }
        // 同意类只认整句：后面接什么都可能把意思翻过来（「允许，暂时不」「通过，我再看看」「选 2，先不急」），
        // 否定词清单永远列不全（redteam-2 P2）。要带话的同意请 leader 在卡片上写。
        if !negative(choice) {
            return Reply::Unsure { label: label.to_owned() };
        }
        let strong = rest.trim_start_matches(SPACES).starts_with(STRONG);
        let substance = note.chars().filter(|c| !FILLER.contains(c) && !c.is_ascii_punctuation() && !STRONG.contains(c)).count();
        let unsure = HEDGE_START.iter().any(|h| note.starts_with(h))
            || note.ends_with(['吗', '呢', '么', '嘛'])
            || substance < 2
            // 「其他」是自由作答，空格后面多半是在聊别的（「其他 问题我们晚点聊」）。
            || (choice == "other" && !strong);
        if unsure {
            return Reply::Unsure { label: label.to_owned() };
        }
    }
    if needs_note(kind, choice) && note.is_empty() {
        return Reply::NeedsNote { label: label.to_owned() };
    }
    Reply::Answer(LeadGateAnswerDto { choice: choice.to_owned(), note: note.to_owned() })
}

fn whole_only(word: &str) -> bool {
    word.is_ascii() || word.chars().count() < 2
}

/// B、Q：「选 2」「2」「方案2」按卡片上的顺序（从 1 数）；也认选项 id 和选项名。Q 另认「其他：意见」。
fn option_reply(gate: &LeadGateDto, text: &str) -> Reply {
    let digits = || -> Option<(usize, &str, bool)> {
        let prefixed = ["选择", "选", "方案", "第"].iter().find_map(|p| text.strip_prefix(p));
        let s = prefixed.unwrap_or(text).trim_start();
        let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        let (n, end) = if end > 0 {
            (s[..end].parse().ok()?, end)
        } else {
            // 「第二个」「方案二」：只认带前缀的单个中文数字。
            let c = s.chars().next().filter(|_| prefixed.is_some())?;
            let n = "一二三四五六七八九".chars().position(|d| d == c)? + 1;
            (n, c.len_utf8())
        };
        let rest = s[end..].trim_start_matches(['个', '项', '号']);
        if !rest.is_empty() && !rest.starts_with(STRONG) && !rest.starts_with(SPACES) {
            return None;
        }
        Some((n, rest, prefixed.is_some()))
    };
    if let Some((n, rest, prefixed)) = digits() {
        // 没有「选 / 方案 / 第」前缀的数字只认整句：「2 天后再说」「1 个问题」不是在选方案。
        if !prefixed && !rest.trim().is_empty() {
            return Reply::None;
        }
        return match gate.options.get(n.wrapping_sub(1)) {
            Some(option) => judge(&gate.kind, &option.id, rest, &format!("选 {n}"), false),
            None => Reply::None,
        };
    }
    // 先比长的：选项名可能互为前缀。
    let mut named: Vec<(&str, &str)> = gate.options.iter()
        .flat_map(|o| [(o.id.as_str(), o.id.as_str()), (o.label.as_str(), o.id.as_str())])
        // 纯数字的 id（agent 常写 "1"/"2"）只走上面的序号规则，否则「2 天后再说」会被当成选 2。
        .filter(|(word, _)| !word.trim().is_empty() && !word.chars().all(|c| c.is_ascii_digit()))
        .collect();
    named.sort_by_key(|(word, _)| std::cmp::Reverse(word.len()));
    for (word, id) in named {
        if let Some(rest) = after_word(text, word) {
            return judge(&gate.kind, id, rest, word, whole_only(word));
        }
    }
    if gate.kind == "Q" && !gate.options.iter().any(|o| o.id == "other") {
        for word in ["其他", "其它", "other"] {
            if let Some(rest) = after_word(text, word) {
                return judge("Q", "other", rest, word, false);
            }
        }
    }
    Reply::None
}

/// 把 leader 的一句话解读成对 `gate` 的答复。
pub(crate) fn parse(gate: &LeadGateDto, text: &str) -> Reply {
    // 全角数字（中文输入法下打的「２」）按半角认。
    let text: String = text.chars().map(|c| match c {
        '０'..='９' => char::from(b'0' + (c as u32 - '０' as u32) as u8),
        c => c,
    }).collect();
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
        if let Some(rest) = after_word(text, word) {
            return judge(&gate.kind, choice, rest, word, word.is_ascii());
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
        assert_eq!(parse(&gate("D"), "同意"), ok("approve", ""));
        assert_eq!(parse(&gate("C"), "同意"), ok("accept", ""));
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
        assert_eq!(parse(&gate("C"), "通过，下次注意文案"), Reply::Unsure { label: "通过".into() });
        assert_eq!(parse(&gate("C"), "驳回 吧"), Reply::Unsure { label: "驳回".into() });
        assert_eq!(parse(&gate("D"), "拒绝 是不可能的，允许"), Reply::Unsure { label: "拒绝".into() });
        assert_eq!(parse(&gate("C"), "驳回：截图不对"), ok("reject", "截图不对"));
    }

    /// redteam-1 P1 实测被认成同意的句子：一律不记（拿不准或不是答复）。
    #[test]
    fn 否定和半句话不当同意() {
        let not_answer = |g: &str, t: &str| !matches!(parse(&gate(g), t), Reply::Answer(_));
        for t in ["通过，不行", "通过 不了，还得改", "通过 是不可能的", "接受 不了这种质量", "通过 还是 驳回 你先给我讲讲区别",
                  "通过 吗", "accept the risk later, first tell me what changed"] {
            assert!(not_answer("C", t), "C {t}");
        }
        for t in ["确认 一下现在做到哪了", "Confirm the build first then ping me"] {
            assert!(not_answer("A", t), "A {t}");
        }
        for t in ["完成了 吗", "done reading, now explain", "拒绝 不了", "允许，等等", "允许，暂时不", "批准，先缓缓", "允许，否", "允许，NO",
                  "允许，开玩笑的", "批准，下个月再说", "允许，但不是现在"] {
            assert!(not_answer("D", t), "D {t}");
        }
        for t in ["方案 2 不行，还是 1 吧", "选 2 不行", "第 1，2 都不要", "放后端 和 放前端 都不好", "back 一下，先别做"] {
            assert!(not_answer("B", t), "B {t}");
        }
        for t in ["通过，我再看看", "通过，然而第二张截图是错的", "确认，等我看完再开工", "选 2，暂时不选", "方案2：先不急"] {
            assert!(!matches!(parse(&gate(if t.starts_with('通') { "C" } else if t.starts_with('确') { "A" } else { "B" }), t), Reply::Answer(_)), "{t}");
        }
        assert!(not_answer("Q", "其他 问题我们晚点聊"));
        assert_eq!(parse(&gate("C"), "通过，不行"), Reply::Unsure { label: "通过".into() });
        assert_eq!(parse(&gate("B"), "选 2 不行"), Reply::Unsure { label: "选 2".into() });
    }

    #[test]
    fn 英文和单字选项只认整句() {
        let opt = |id: &str, label: &str| serde_json::from_value::<LeadGateOptionDto>(serde_json::json!({"id": id, "label": label, "detail": ""})).unwrap();
        let mut q = gate("Q");
        q.options = vec![opt("yes", "是"), opt("no", "否"), opt("a", "甲方案")];
        assert_eq!(parse(&q, "是"), ok("yes", ""));
        assert_eq!(parse(&q, "no"), ok("no", ""));
        assert_eq!(parse(&q, "是，这样的，我先说一下背景"), Reply::None);
        assert_eq!(parse(&q, "no, I mean the other thing"), Reply::None);
        assert_eq!(parse(&q, "a lot of people asked me about this"), Reply::None);
        assert_eq!(parse(&q, "甲方案"), ok("a", ""));
        assert_eq!(parse(&q, "甲方案：但要加缓存"), Reply::Unsure { label: "甲方案".into() });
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
        assert_eq!(parse(&gate("B"), "方案1，但要加缓存"), Reply::Unsure { label: "选 1".into() });
        assert_eq!(parse(&gate("B"), "第二个"), ok("back", ""));
        assert_eq!(parse(&gate("B"), "方案二"), ok("back", ""));
        assert_eq!(parse(&gate("B"), "２"), ok("back", ""));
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

//! 关卡的形状校验与问法提示。
//!
//! 形状（`check_shape`）不对就拒绝发布：题太多、选项太多、题没有 id 或问题、多题卡和单题选项混写。
//! 问法（`advise`）只提示、照常发布，提示原文出现在 publish 的输出里，agent 看到后自己重写再发新卡。
//! 照 Orca 的做法（src/shared/bots/bot-item-ask-advice.ts，PR stablyai/orca#44902：抽样 229 条提问，
//! 67% 把选项写进正文、52% 没有问号、中位长度 424 字；加了提示后回测在旧提问上触发 192/223 次，按钮式提问 0 次）。
//! 实际发出的关卡里也常见同样的毛病：几个问题合成「全部按推荐 / 有要改的」、摘要很长、满屏内部编号和提交号。
//! 先只提示不拦，攒一段数据再决定哪些改成拒绝（同 Orca）。

use meowo_protocol::ipc::LeadGateDto;
use regex::Regex;
use serde::Serialize;
use std::sync::LazyLock;

pub const MAX_QUESTIONS: usize = 5;
pub const MAX_OPTIONS: usize = 8;
/// 问题（多题卡的每一题，单题卡的标题）的字数上限。中文一句话问清，理由写进 detail 或摘要。
const QUESTION_LIMIT: usize = 60;
const TITLE_LIMIT: usize = 40;
/// 摘要上限：C 要写怎么试和证据，放宽一些。
const SUMMARY_LIMIT: usize = 600;
const SUMMARY_LIMIT_C: usize = 1200;
const SUMMARY_LINES: usize = 12;
const SUMMARY_LINES_C: usize = 24;

pub fn check_shape(gate: &LeadGateDto) -> Result<(), String> {
    if gate.options.len() > MAX_OPTIONS { return Err("lead/gate_too_many_options".into()); }
    if gate.questions.is_empty() { return Ok(()); }
    if !matches!(gate.kind.as_str(), "B" | "Q") { return Err("lead/gate_questions_kind".into()); }
    if gate.questions.len() > MAX_QUESTIONS { return Err("lead/gate_too_many_questions".into()); }
    if !gate.options.is_empty() { return Err("lead/gate_question_invalid".into()); }
    let mut ids = std::collections::HashSet::new();
    for q in &gate.questions {
        if q.options.len() > MAX_OPTIONS { return Err("lead/gate_too_many_options".into()); }
        let mut options = std::collections::HashSet::new();
        if q.id.trim().is_empty() || q.prompt.trim().is_empty() || !ids.insert(q.id.as_str())
            || q.options.iter().any(|o| o.id.trim().is_empty() || o.label.trim().is_empty() || !options.insert(o.id.as_str()))
            || q.options.iter().filter(|o| o.recommended).count() > 1 {
            return Err("lead/gate_question_invalid".into());
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Advice {
    pub code: &'static str,
    pub tip: String,
}

static CODE_OR_LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)```.*?```|`[^`\n]*`|\]\([^)]*\)|https?://\S+|[A-Za-z]:[\\/]\S+|(?:^|\s)/[\w.-]+(?:/[\w.-]+)+").unwrap());
static HEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[0-9a-f]{7,40}\b").unwrap());
static CHECK_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[A-Z]\d{1,2}\b").unwrap());
static GATE_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[ABCDQ]-[\w-]*\d{6,}[\w-]*|\bpublication-\d+\b|\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b").unwrap());
/// 正文里列选项、而 options 是空的：「选 1 / 选 2」「方案 A」「1. … 推荐」。
static PROSE_CHOICE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"选\s*[1-9]|回\s*[1-9]|方案\s*[A-Da-d一二三]|[（(]推荐[）)]|(?m)^\s*[A-Da-d][.、)）]\s").unwrap());
/// 把几件事合成一个选项。
static BUNDLED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"全部按推荐|都按推荐|全部同意|全部接受|有要改的|有需要改|其余按推荐").unwrap());
/// 摘要里一条条列着带推荐答案的问题。
static NUMBERED_ASK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*(?:\*\*)?\d+[.、]\s*.*(?:？|\?|推荐)").unwrap());
/// 常见的大写字母加数字，不是内部编号。
const CHECK_ID_ALLOW: [&str; 4] = ["H5", "P0", "P1", "S3"];

fn plain(text: &str) -> String {
    CODE_OR_LINK.replace_all(text, " ").into_owned()
}

fn jargon(text: &str) -> bool {
    let text = plain(text);
    GATE_ID.is_match(&text)
        || HEX.find_iter(&text).any(|m| m.as_str().bytes().any(|b| b.is_ascii_digit()) && m.as_str().bytes().any(|b| b.is_ascii_alphabetic()))
        || CHECK_ID.find_iter(&text).any(|m| !CHECK_ID_ALLOW.contains(&m.as_str()))
}

fn ends_as_question(text: &str) -> bool {
    let t = text.trim_end();
    t.ends_with('？') || t.ends_with('?')
}

/// 只返回最要紧的几条，按顺序：合成选项、选项写在正文、没有问号、问题太长、标题太长、摘要太长、内部编号。
pub fn advise(gate: &LeadGateDto) -> Vec<Advice> {
    let mut out = Vec::new();
    let mut push = |code: &'static str, tip: &str| out.push(Advice { code, tip: tip.to_owned() });
    let asks = matches!(gate.kind.as_str(), "B" | "Q");
    let labels: Vec<&str> = gate.options.iter().map(|o| o.label.as_str())
        .chain(gate.questions.iter().flat_map(|q| q.options.iter().map(|o| o.label.as_str()))).collect();
    if asks && (labels.iter().any(|l| BUNDLED.is_match(l)) || (gate.questions.is_empty() && NUMBERED_ASK.find_iter(&gate.summary).count() >= 2)) {
        push("bundled_choices", "几件事合成了一道题。每个决定写成 questions 里的一道题（最多 5 题），各带自己的选项，不要写「全部按推荐 / 有要改的」。");
    }
    if asks && gate.options.is_empty() && gate.questions.is_empty() && PROSE_CHOICE.is_match(&plain(&gate.summary)) {
        push("prose_choices", "选项写在了摘要正文里。把每个选项写进 options（或 questions 的 options），推荐项标 recommended，卡片上才有按钮。");
    }
    let prompts: Vec<&str> = if gate.questions.is_empty() { vec![gate.title.as_str()] } else { gate.questions.iter().map(|q| q.prompt.as_str()).collect() };
    if asks && prompts.iter().any(|p| !ends_as_question(p)) {
        push("no_question", "问题要写成一句以问号结尾的问话（多题卡看每题的 prompt，单题卡看标题）。");
    }
    if asks && prompts.iter().any(|p| p.chars().count() > QUESTION_LIMIT) {
        push("long_question", "问题控制在一句话、60 字以内，为什么这么问、推荐理由写进 detail 或摘要。");
    }
    if gate.title.chars().count() > TITLE_LIMIT {
        push("long_title", "标题控制在 40 字以内，用大白话写这件事是什么。");
    }
    let (limit, lines) = if gate.kind == "C" { (SUMMARY_LIMIT_C, SUMMARY_LINES_C) } else { (SUMMARY_LIMIT, SUMMARY_LINES) };
    if gate.summary.chars().count() > limit || gate.summary.lines().filter(|l| !l.trim().is_empty()).count() > lines {
        push("long_summary", "摘要太长。只写 leader 做决定要知道的；完整方案、证据放进任务目录的文件，摘要里写文件名或链接。");
    }
    let texts = std::iter::once(gate.title.as_str()).chain(std::iter::once(gate.summary.as_str()))
        .chain(gate.questions.iter().flat_map(|q| [q.prompt.as_str(), q.detail.as_str()]))
        .chain(labels.iter().copied())
        .chain(gate.options.iter().map(|o| o.detail.as_str()))
        .chain(gate.questions.iter().flat_map(|q| q.options.iter().map(|o| o.detail.as_str())));
    if texts.into_iter().any(jargon) {
        push("jargon", "写给 leader 的文字里出现了内部编号或哈希（验收项编号、关卡 id、提交号、publication-N）。用大白话说它是什么；必须引用时放进代码格式或链接，并写明是什么。");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use meowo_protocol::ipc::{LeadGateOptionDto, LeadGateQuestionDto};

    fn gate(kind: &str, title: &str, summary: &str) -> LeadGateDto {
        LeadGateDto {
            id: "B-1".into(), kind: kind.into(), title: title.into(), summary: summary.into(), options: vec![],
            status: "pending".into(), answer: None, review: None, version: None, questions: vec![],
        }
    }
    fn opt(id: &str, label: &str) -> LeadGateOptionDto {
        LeadGateOptionDto { id: id.into(), label: label.into(), detail: String::new(), recommended: false }
    }
    fn q(id: &str, prompt: &str, options: Vec<LeadGateOptionDto>) -> LeadGateQuestionDto {
        LeadGateQuestionDto { id: id.into(), prompt: prompt.into(), detail: String::new(), options }
    }
    fn codes(g: &LeadGateDto) -> Vec<&'static str> {
        advise(g).into_iter().map(|a| a.code).collect()
    }

    #[test]
    fn clean_multi_question_gate_has_no_advice() {
        let mut g = gate("B", "导出功能怎么分享", "边界理清了，这 2 件要你定。完整方案见 `docs/export.md`。");
        g.questions = vec![q("share", "分享给谁？", vec![opt("public", "随 Meowo 公开"), opt("mine", "只给我加的人")]),
                           q("weeks", "投入上限两周行不行？", vec![opt("two", "两周"), opt("one", "一周")])];
        assert_eq!(codes(&g), Vec::<&str>::new());
        assert_eq!(check_shape(&g), Ok(()));
    }

    #[test]
    fn nine_questions_bundled_into_two_options_are_flagged() {
        // 常见写法：9 个问题写进正文，只给两个选项。
        let summary = "下面 9 个问题。\n\n1. 分享给谁？推荐：公开。\n\n2. 哪些不公开？推荐：个人内容。\n\n3. 关系？推荐：可选扩展。";
        let mut g = gate("Q", "导出功能上线、分享给别人：9 个问题一次答完", summary);
        g.options = vec![opt("accept-all", "全部按推荐"), opt("revise", "有要改的")];
        let c = codes(&g);
        assert!(c.contains(&"bundled_choices"), "{c:?}");
        assert!(c.contains(&"no_question"), "{c:?}");
    }

    #[test]
    fn prose_choices_without_options() {
        let g = gate("B", "revwarden 怎么发布？", "1. 先在私有仓库发布（推荐）\n2. 直接公开\n\n单独回 选 1 / 选 2");
        assert!(codes(&g).contains(&"prose_choices"));
    }

    #[test]
    fn long_question_title_and_summary() {
        let mut g = gate("B", &format!("{}？", "长".repeat(61)), &"字".repeat(700));
        g.options = vec![opt("a", "好")];
        let c = codes(&g);
        assert!(c.contains(&"long_question") && c.contains(&"long_title") && c.contains(&"long_summary"), "{c:?}");
        // C 的摘要放宽到 1200 字。
        let c_gate = gate("C", "验收：外部会话默认隐藏", &"字".repeat(700));
        assert!(!codes(&c_gate).contains(&"long_summary"));
    }

    #[test]
    fn jargon_ignores_code_and_links_and_common_terms() {
        let mut g = gate("B", "要不要合并？", "M6 已过，见 C-20261118-multi-forge-1，版本 1315887c。");
        g.options = vec![opt("a", "合并")];
        assert!(codes(&g).contains(&"jargon"));
        for clean in ["版本见 `1315887c`。", "PR #197 已开：https://github.com/x/y/pull/197", "做成 H5 页面。", "文件在 C:\\Users\\a\\1315887c.md"] {
            let mut g = gate("B", "要不要合并？", clean);
            g.options = vec![opt("a", "合并")];
            assert!(!codes(&g).contains(&"jargon"), "{clean}");
        }
    }

    #[test]
    fn shape_limits() {
        let mut g = gate("B", "选哪个？", "");
        g.questions = (0..6).map(|i| q(&format!("q{i}"), "选哪个？", vec![opt("a", "甲")])).collect();
        assert_eq!(check_shape(&g), Err("lead/gate_too_many_questions".into()));
        g.questions.truncate(1);
        g.questions[0].options = (0..9).map(|i| opt(&format!("o{i}"), "甲")).collect();
        assert_eq!(check_shape(&g), Err("lead/gate_too_many_options".into()));
        g.questions[0].options.truncate(2);
        g.questions[0].options[1].id = "o0".into();
        assert_eq!(check_shape(&g), Err("lead/gate_question_invalid".into()));
        g.questions[0].options[1].id = "o1".into();
        g.options = vec![opt("x", "乙")];
        assert_eq!(check_shape(&g), Err("lead/gate_question_invalid".into()));
        g.options.clear();
        g.kind = "C".into();
        assert_eq!(check_shape(&g), Err("lead/gate_questions_kind".into()));
    }
}

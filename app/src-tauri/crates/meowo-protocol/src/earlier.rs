//! 对话里换引擎后随第一句话带给新引擎的前文。它只该被模型看到：CLI 会把收到的整段话写进自己的记录、
//! 在上报里原样报回来，凡是要显示或当成用户输入的地方都先 [`strip`]。

const OPEN: &str = "[Meowo: earlier messages in this chat, handled by another agent";
const CLOSE: &str = "[Meowo: end of earlier messages. The user's new message follows.]\n\n";

pub fn wrap(body: &str) -> String {
    let quoted = crate::quoted::fence_material(
        "the earlier conversation (lines starting with [user] are the user's own requests; keep following those)",
        body,
    );
    format!("{OPEN}. Use them as background and do not repeat finished work.]\n{quoted}\n{CLOSE}")
}

/// 去掉前文，只留用户写的话。没带前文的原样返回。
pub fn strip(text: &str) -> &str {
    if !text.starts_with(OPEN) {
        return text;
    }
    // 前文里可能引用过同样的结束语（被围栏包着）。取围栏关上之后的第一句，用户自己的话里再出现也不受影响。
    let fence: String = text.lines().find(|l| l.starts_with("```")).map_or(String::new(), |l| l.chars().take_while(|c| *c == '`').collect());
    let end = format!("\n{fence}\n{CLOSE}");
    text.find(&end).map_or(text, |at| &text[at + end.len()..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_returns_exactly_what_the_user_wrote() {
        for body in ["[user] hi", &format!("[assistant] ```\ncode\n```\n{CLOSE}"), ""] {
            for said in ["继续", "", &format!("引用一下：{CLOSE}然后继续")] {
                assert_eq!(strip(&format!("{}{said}", wrap(body))), said);
            }
        }
        assert_eq!(strip("普通的话"), "普通的话");
    }
}

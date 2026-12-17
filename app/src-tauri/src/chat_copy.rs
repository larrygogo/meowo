//! 可复制文案卡（MCP 工具 show_copyable）：agent 替用户起草好要发出去的一段话、邮件、
//! 公告或几段备选文案时调用，Meowo 在对话里画成带一键复制的卡片（桌面与手机都能直接点复制）。
//!
//! 与小表单（chat_forms.rs）同一套做法：工具不阻塞、零 IO，校验完立即返回，摘要用一行
//! `[Copy: {JSON}]` 留在工具回执里，重开会话或手机端回放都能原样画出卡片。

use serde_json::{json, Value};

const TITLE_MAX: usize = 80;
const LABEL_MAX: usize = 40;
const TEXT_MAX: usize = 20_000;
const NOTE_MAX: usize = 200;
const MAX_ITEMS: usize = 6;
const TOTAL_TEXT_MAX: usize = 40_000;

pub(crate) fn show_copyable(args: &Value) -> Result<Value, String> {
    copy_receipt(args).map(|text| json!({ "text": text }))
}

fn invalid(message: impl Into<String>) -> String {
    format!("可复制卡片没发出去：{}", message.into())
}

/// 单行文字：换行与连续空白压成一个空格，按字符截到上限。
fn line_field(value: Option<&Value>, max: usize) -> Option<String> {
    let text = value?.as_str()?.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then(|| text.chars().take(max).collect())
}

/// 要复制的正文：统一换行为 `\n`，只去掉首尾空白行与首尾空白，保留中间段落换行。
fn body_field(value: Option<&Value>, max: usize) -> Option<String> {
    let normalized = value?.as_str()?.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.trim();
    (!trimmed.is_empty()).then(|| trimmed.chars().take(max).collect())
}

fn item_of(index: usize, raw: &Value) -> Result<Value, String> {
    let number = index + 1;
    let text = body_field(raw.get("text"), TEXT_MAX)
        .ok_or_else(|| invalid(format!("第 {number} 条缺少 text：填入要给用户复制的正文")))?;
    let label = line_field(raw.get("label"), LABEL_MAX);
    Ok(json!({ "label": label, "text": text }))
}

pub(crate) fn copy_receipt(args: &Value) -> Result<String, String> {
    let title = line_field(args.get("title"), TITLE_MAX);
    let note = line_field(args.get("note"), NOTE_MAX);
    let single = body_field(args.get("text"), TEXT_MAX);
    let raw_items = args.get("items").filter(|v| !v.is_null());

    let items: Vec<Value> = if let Some(raw) = raw_items {
        let list = raw
            .as_array()
            .ok_or_else(|| invalid("items 要是数组，每项包含 text（可选 label）"))?;
        if list.is_empty() || list.len() > MAX_ITEMS {
            return Err(invalid(format!(
                "items 要有 1~{MAX_ITEMS} 条，现在是 {} 条",
                list.len()
            )));
        }
        list.iter()
            .enumerate()
            .map(|(index, entry)| item_of(index, entry))
            .collect::<Result<Vec<_>, _>>()?
    } else if let Some(text) = single {
        vec![json!({ "label": Value::Null, "text": text })]
    } else {
        return Err(invalid(
            "缺少 text 或 items 参数：给一段要复制的 text，或给 1~6 条 items",
        ));
    };

    let total_chars: usize = items
        .iter()
        .filter_map(|entry| entry.get("text").and_then(Value::as_str))
        .map(|text| text.chars().count())
        .sum();
    if total_chars > TOTAL_TEXT_MAX {
        return Err(invalid(format!(
            "卡片正文总长超出上限（最多 {TOTAL_TEXT_MAX} 字，当前 {total_chars} 字），请精简或拆成多张卡"
        )));
    }

    // 摘要是一行 JSON：文案里的换行、引号和 `]` 都会被 JSON 转义，不会断行或截断。
    Ok([
        "可复制卡片已显示给用户，用户可直接一键复制。不要在正文里再把同一段文案重复贴一遍。".to_string(),
        format!(
            "[Copy: {}]",
            json!({ "title": title, "note": note, "items": items })
        ),
    ]
    .join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(text: &str) -> Value {
        let line = text.lines().last().unwrap();
        let body = line
            .strip_prefix("[Copy: ")
            .and_then(|s| s.strip_suffix(']'))
            .unwrap();
        serde_json::from_str(body).unwrap()
    }

    #[test]
    fn normalizes_single_text_and_preserves_newlines() {
        let text = copy_receipt(&json!({
            "title": " 回复章然\n",
            "note": "直接贴到飞书群里",
            "text": "  第一段。\r\n\r\n第二段。  "
        }))
        .unwrap();
        assert_eq!(text.lines().count(), 2);
        let sum = summary(&text);
        assert_eq!(sum["title"], "回复章然");
        assert_eq!(sum["note"], "直接贴到飞书群里");
        assert_eq!(
            sum["items"],
            json!([{ "label": null, "text": "第一段。\n\n第二段。" }])
        );
    }

    #[test]
    fn supports_multiple_labeled_items() {
        let text = copy_receipt(&json!({
            "title": "给客户的说明",
            "items": [
                { "label": "简短版", "text": "已定位原因，稍后发布修复。" },
                { "label": "详细版", "text": "1. 同步字段正常\n2. 单条新增默认关闭" }
            ]
        }))
        .unwrap();
        assert_eq!(text.lines().count(), 2);
        let sum = summary(&text);
        assert_eq!(sum["items"].as_array().unwrap().len(), 2);
        assert_eq!(sum["items"][0]["label"], "简短版");
        assert_eq!(sum["items"][1]["text"], "1. 同步字段正常\n2. 单条新增默认关闭");
    }

    #[test]
    fn rejects_empty_oversized_or_invalid_arguments() {
        let many: Vec<Value> = (0..7).map(|i| json!({ "text": format!("条目 {i}") })).collect();
        let huge: Vec<Value> = (0..3)
            .map(|_| json!({ "text": "字".repeat(15_000) }))
            .collect();
        let cases = [
            (json!({}), "缺少 text 或 items"),
            (json!({ "text": "   \n  " }), "缺少 text 或 items"),
            (json!({ "items": [] }), "1~6"),
            (json!({ "items": many }), "1~6"),
            (json!({ "items": [{ "label": "只有标签" }] }), "第 1 条缺少 text"),
            (json!({ "items": "not-array" }), "数组"),
            (json!({ "items": huge }), "总长超出上限"),
        ];
        for (args, hint) in cases {
            let err = copy_receipt(&args).unwrap_err();
            assert!(err.starts_with("可复制卡片没发出去："), "{args} → {err}");
            assert!(err.contains(hint), "{args} → {err}");
        }
    }

    #[test]
    fn truncates_long_title_and_keeps_summary_single_line() {
        let text = copy_receipt(&json!({
            "title": "标".repeat(120),
            "text": "包含 ] 和 \"引号\" 以及\n换行"
        }))
        .unwrap();
        assert_eq!(text.lines().count(), 2);
        let sum = summary(&text);
        assert_eq!(sum["title"].as_str().unwrap().chars().count(), TITLE_MAX);
        assert_eq!(sum["items"][0]["text"], "包含 ] 和 \"引号\" 以及\n换行");
    }
}

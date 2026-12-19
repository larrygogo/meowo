//! 主会话记录子任务结果，审查者交付报告。分别核对两份证据，均不改变验收判定。
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Default)]
pub(super) struct Reviews {
    pub issues: Vec<String>,
    pub history: Vec<Review>,
}

#[derive(Default)]
struct Attempt {
    before: bool,
    after: bool,
    result: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Completed,
    Failed,
    Interrupted,
    #[serde(skip_deserializing)]
    Unconfirmed,
    #[serde(skip_deserializing)]
    Invalid,
}

#[derive(Deserialize, Serialize)]
struct Receipt {
    status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

#[derive(Serialize)]
pub(super) struct Review {
    #[serde(flatten)]
    receipt: Receipt,
    report: String,
    delivery: Delivery,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Delivery {
    Complete,
    Missing,
    Unreadable,
    Incomplete,
}

fn real_dir(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_dir())
}

fn read_receipt(path: &Path) -> Option<Receipt> {
    let metadata = path.symlink_metadata().ok()?;
    if !metadata.is_file() || metadata.len() > 8192 {
        return None;
    }
    let result: Receipt = serde_json::from_str(&super::read_checked(path).ok()?).ok()?;
    if !matches!(result.status, Status::Completed)
        && result.reason.as_deref().is_none_or(|s| s.trim().is_empty())
    {
        return None;
    }
    Some(result)
}

// 只认最后一个一级或二级标题下的非空结论。代码块里的模板不算交付。
fn has_conclusion(body: &str) -> bool {
    let mut fence: Option<(char, usize)> = None;
    let mut comment = false;
    let (mut in_section, mut content) = (false, false);
    for line in body.lines() {
        let text = line.trim();
        if let Some((marker, width)) = fence {
            if text.len() >= width && text.trim_matches(marker).is_empty() {
                fence = None;
            }
            continue;
        }
        if comment {
            comment = !text.contains("-->");
            continue;
        }
        if line.starts_with("    ") || line.starts_with('\t') {
            continue;
        }
        if let Some(marker) = text.chars().next().filter(|c| matches!(c, '`' | '~')) {
            let width = text.chars().take_while(|c| *c == marker).count();
            if width >= 3 {
                fence = Some((marker, width));
                continue;
            }
        }
        let text = if let Some((visible, rest)) = text.split_once("<!--") {
            comment = !rest.contains("-->");
            visible.trim()
        } else {
            text
        };
        if ["# ", "## ", "#\t", "##\t"]
            .iter()
            .any(|prefix| text.starts_with(prefix))
        {
            in_section = text
                .strip_prefix("##")
                .is_some_and(|s| s.trim() == "总结论");
            content = false;
        } else if in_section && !text.starts_with('#') {
            // 空标题、列表编号和分隔线只说明模板已经写出，不代表有审查结果。
            let body = text.trim_start_matches(|c: char| c.is_ascii_digit());
            if body != text && matches!(body, "." | ")") {
                continue;
            }
            let line = text.trim_start_matches(['-', '*', '+', ' ']);
            content |= !matches!(line, "[x]" | "[X]") && line.chars().any(char::is_alphanumeric);
        }
    }
    content
}

fn delivery(path: &Path) -> Delivery {
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Delivery::Missing,
        Ok(m) if m.is_file() => match super::read_checked(path) {
            Ok(body) if has_conclusion(&body) => Delivery::Complete,
            Ok(_) => Delivery::Incomplete,
            Err(_) => Delivery::Unreadable,
        },
        _ => Delivery::Unreadable,
    }
}

fn index(name: &str, suffix: &str) -> Option<u32> {
    let digits = name.strip_prefix("redteam-")?.strip_suffix(suffix)?;
    let n = digits.parse::<u32>().ok()?;
    (n > 0 && digits == n.to_string()).then_some(n)
}

/// 面板轮询只读最近一轮。status 另列历次结果，旧轮次的问题不会覆盖重试结果。
pub(super) fn inspect(task: &Path, history: bool) -> Reviews {
    let mut out = Reviews::default();
    let mut attempts = BTreeMap::<u32, Attempt>::new();
    let agents = task.join("agents");
    if !real_dir(&agents) {
        return out;
    }
    for entry in std::fs::read_dir(&agents).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if let Some(n) = index(&name, ".md")
            .or_else(|| index(&name, "-work").filter(|_| real_dir(&entry.path())))
        {
            attempts.entry(n).or_default();
        }
    }
    let snapshots = agents.join("snapshots");
    if real_dir(&snapshots) {
        for entry in std::fs::read_dir(&snapshots)
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if let Some(n) = index(&name, "-result.json") {
                attempts.entry(n).or_default().result = true;
            } else if let Some(n) = index(&name, "-before.txt") {
                attempts.entry(n).or_default().before = true;
            } else if let Some(n) = index(&name, "-after.txt") {
                attempts.entry(n).or_default().after = true;
            }
        }
    }
    let Some(&last) = attempts.keys().next_back() else {
        return out;
    };
    for (n, attempt) in attempts {
        if !history && n != last {
            continue;
        }
        let report = format!("agents/redteam-{n}.md");
        let delivery = delivery(&task.join(&report));
        let receipt = attempt
            .result
            .then(|| read_receipt(&snapshots.join(format!("redteam-{n}-result.json"))))
            .flatten()
            .unwrap_or(Receipt {
                status: if attempt.result {
                    Status::Invalid
                } else {
                    Status::Unconfirmed
                },
                agent: None,
                reason: None,
            });
        // 只有派发前的快照时可能仍在审查。等待超时没有提供结束证据。
        if n == last && (attempt.result || attempt.after || !attempt.before) {
            let outcome = match receipt.status {
                Status::Interrupted if receipt.reason.as_deref() == Some("parent_interrupt") => {
                    Some("lead/review_parent_interrupt:")
                }
                Status::Interrupted => Some("lead/review_interrupted:"),
                Status::Failed => Some("lead/review_failed:"),
                Status::Invalid => Some("lead/review_result_invalid:"),
                _ => None,
            };
            let artifact = match delivery {
                Delivery::Missing => Some("lead/review_report_missing:"),
                Delivery::Incomplete => Some("lead/review_report_incomplete:"),
                Delivery::Unreadable => Some("lead/review_report_unreadable:"),
                Delivery::Complete => None,
            };
            for code in [outcome, artifact].into_iter().flatten() {
                out.issues.push(format!("{code} {report}"));
            }
        }
        if history {
            out.history.push(Review {
                receipt,
                report,
                delivery,
            });
        }
    }
    out
}

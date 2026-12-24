//! 旧对话的派活说明和工具说明随线程固定，`thread/resume` 改不了（0.180 实测，带了也不生效）。
//! 发下一句前补一条开发者消息，让旧对话也按现在的说明做，原有内容不动。
use super::*;
use crate::delegation::coordinator::ROUTING;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

const TOOL: &str = "meowo_dispatch";

/// 补进去的说明都以这句开头，好和建线程时自带的说明分开。
const REPLACES: &str = "以下说明取代这段对话里之前所有关于派子任务的说明";

fn note() -> String {
    format!(
        "{REPLACES}，包括 {TOOL}、meowo_reply 工具自带的说明。{ROUTING}{TOOL} 的参数是 {{\"tasks\":[{{\"goal\":\"…\",\"needsWrite\":true}}]}}，一次最多 4 件。goal 要写全目标、约束、可以改的范围和完成证据。用户点名另一家 Agent 时传 agent（claude 或 codex），同时有几件要改同一个仓库时传 worktree=true。补充要求和返工都用 meowo_reply 的 answer。派出后不影响你继续工作，交付即完成，不用结项。"
    )
}

/// 线程里有派活工具、却看不到现在这份说明。压缩会丢掉补过的消息，所以从最近一次压缩之后算起。
fn outdated(lines: impl Iterator<Item = String>, advice: &str) -> bool {
    let (mut tool, mut own, mut noted) = (false, None, false);
    let holds = |v: &Value| {
        let parts = v["content"].as_array().into_iter().flatten();
        v["role"] == "developer" && parts.filter_map(|c| c["text"].as_str()).any(|t| t.contains(advice))
    };
    for line in lines {
        let compacted = line.contains(r#""type":"compacted""#);
        if !compacted && !line.contains(TOOL) {
            continue;
        }
        let Ok(row) = serde_json::from_str::<Value>(&line) else { continue };
        let item = &row["payload"];
        match row["type"].as_str() {
            Some("session_meta") => {
                let tools = item["dynamic_tools"].as_array().into_iter().flatten();
                for dispatch in tools.filter(|t| t["name"] == TOOL) {
                    // 工具说明随线程保留，压缩也不会丢。已经是现在这份的不用补。
                    tool |= !dispatch["description"].as_str().is_some_and(|d| d.contains(advice));
                }
            }
            Some("compacted") => {
                noted = item["replacement_history"].as_array().is_some_and(|h| h.iter().any(holds));
            }
            Some("response_item") if item["role"] == "developer" => {
                // 建线程时的说明在压缩后 Codex 会照原样补回，后来补的那条不会。
                let added = item["content"].as_array().into_iter().flatten()
                    .any(|c| c["text"].as_str().is_some_and(|t| t.starts_with(REPLACES)));
                if !added {
                    own.get_or_insert(holds(item));
                }
                noted |= holds(item);
            }
            _ => {}
        }
    }
    tool && !own.unwrap_or(false) && !noted
}

pub(super) struct Refresh {
    path: Option<PathBuf>,
    /// 接上旧对话或刚压缩过，发下一句前要核对一次。
    due: AtomicBool,
}

impl Refresh {
    pub(super) fn new(path: Option<PathBuf>, carries_history: bool) -> Self {
        Self { path, due: AtomicBool::new(carries_history) }
    }

    pub(super) fn observe(&self, method: &str, params: &Value) {
        if method == "item/completed" && params["item"]["type"] == "contextCompaction" {
            self.due.store(true, Ordering::SeqCst);
        }
    }

    /// 补说明失败不拦用户的消息，下一句再试。
    pub(super) fn before_turn(&self, session: &CodexSession) {
        let idle = session.turn_id.lock().is_ok_and(|t| t.is_none());
        if session.coordination.is_none() || !idle || !self.due.load(Ordering::SeqCst) {
            return;
        }
        let Some(lines) = self.path.as_deref().and_then(read) else { return };
        if outdated(lines, ROUTING) {
            let params = json!({"threadId":session.thread_id,"items":[
                {"type":"message","role":"developer","content":[{"type":"input_text","text":note()}]}
            ]});
            if session.peer.request("thread/inject_items", params, Some(RPC_TIMEOUT)).is_err() {
                return;
            }
        }
        self.due.store(false, Ordering::SeqCst);
    }
}

fn read(path: &Path) -> Option<impl Iterator<Item = String>> {
    Some(BufReader::new(std::fs::File::open(path).ok()?).lines().map_while(Result::ok))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(tool: &str) -> String {
        json!({"type":"session_meta","payload":{"dynamic_tools":[{"name":tool}]}}).to_string()
    }
    fn message(role: &str, text: &str) -> String {
        json!({"type":"response_item","payload":{"type":"message","role":role,"content":[{"type":"input_text","text":text}]}}).to_string()
    }
    fn check(rows: &[String]) -> bool {
        outdated(rows.iter().cloned(), "meowo_dispatch 新说明")
    }

    #[test]
    fn delegation_parallel_old_threads_get_the_current_advice_once() {
        let old = message("developer", "用户自己的要求 meowo_dispatch 主动派");
        let new = message("developer", "取代之前的。meowo_dispatch 新说明");
        assert!(check(&[meta(TOOL), old.clone()]));
        assert!(!check(&[meta(TOOL), old.clone(), new.clone()]));
        // 用现在的说明建的线程不用补，压缩后 Codex 会自己补回。
        let compacted = json!({"type":"compacted","payload":{"replacement_history":[]}}).to_string();
        assert!(!check(&[meta(TOOL), new.clone(), compacted.clone()]));
        assert!(check(&[meta(TOOL), old.clone(), new.clone(), compacted]));
        let kept = json!({"type":"compacted","payload":{"replacement_history":[
            {"type":"message","role":"developer","content":[{"type":"input_text","text":"meowo_dispatch 新说明"}]}]}});
        assert!(!check(&[meta(TOOL), old.clone(), kept.to_string()]));
        // 用户的话里恰好有同样的文字不算。没有派活工具的更早对话不能让它去调不存在的工具。
        assert!(check(&[meta(TOOL), old.clone(), message("user", "meowo_dispatch 新说明")]));
        assert!(!check(&[meta("other"), old]));
        assert!(note().contains(ROUTING));
        let current = json!({"type":"session_meta","payload":{"dynamic_tools":[{"name":TOOL,"description":"派出执行者。meowo_dispatch 新说明"}]}});
        assert!(!check(&[current.to_string(), message("developer", "用户自己的要求")]));
        // 建线程时没有说明的，补过之后再压缩，仍要再补一次。
        let compacted = json!({"type":"compacted","payload":{"replacement_history":[]}}).to_string();
        let added = message("developer", &format!("{REPLACES}。meowo_dispatch 新说明"));
        assert!(!check(&[meta(TOOL), added.clone()]));
        assert!(check(&[meta(TOOL), added, compacted]));
    }
}

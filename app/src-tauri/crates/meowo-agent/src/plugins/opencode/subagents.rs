//! 子任务和主会话在同一个 OpenCode 库。按父会话的 task 定位，不能全局搜索线程 id。

use super::{store, telemetry};
use crate::transcript::{SubagentRef, SubagentSpec, SubagentStream, TranscriptEvent};
use serde_json::Value;
use std::path::Path;

pub(super) static SUBAGENTS: OpencodeSubagents = OpencodeSubagents;
pub(super) struct OpencodeSubagents;

struct Task {
    start: Option<i64>,
    end: Option<i64>,
    part: String,
    call: String,
    child: String,
    status: Option<String>,
    finished_at: Option<String>,
}

impl Task {
    // 同一 child 可以被再次 resume。无时间边界或同刻发起而无法区分时，只给状态，避免串入另一次正文。
    fn window(&self, tasks: &[Task]) -> Option<std::ops::Range<i64>> {
        let mut others = tasks
            .iter()
            .filter(|t| t.child == self.child && t.part != self.part)
            .peekable();
        // 父会话撤回或清掉后续 task 后，子线程仍保留后续正文。即使只看得到一次调用，
        // 也要尊重它自己的边界，否则先前的委派会重新显示已经撤回的动作。
        if others.peek().is_none() {
            if self.start.is_none() && self.end.is_none() {
                return None;
            }
            return Some(
                self.start.unwrap_or(i64::MIN)
                    ..self.end.map_or(i64::MAX, |end| end.saturating_add(1)),
            );
        }
        let Some(start) = self.start else {
            return Some(0..0);
        };
        let mut until = self.end.map_or(i64::MAX, |end| end.saturating_add(1));
        for other in others {
            match other.start {
                Some(at) if at > start => until = until.min(at),
                Some(at) if at < start => {}
                _ => return Some(0..0),
            }
        }
        Some(start..until)
    }
}

// 以 part_session_idx 限定父会话。只投影 task 的定位和结局，避免读取工具大段输出。
// 旧日志只记 part.id，新日志优先记 callID。即使 metadata 错指别的会话也必须通过 parent_id 校验。
const TASKS: &str = "
    SELECT COALESCE(json_extract(p.data,'$.callID'),''), s.id,
           json_extract(p.data,'$.state.status'), json_extract(p.data,'$.state.time.end'),
           json_extract(p.data,'$.state.error'), p.id, json_extract(p.data,'$.state.time.start')
      FROM part p JOIN session s
        ON s.id = COALESCE(NULLIF(json_extract(p.data,'$.state.metadata.sessionId'),''),
                           json_extract(p.data,'$.state.metadata.sessionID'))
       AND s.parent_id = p.session_id AND s.id <> p.session_id
     WHERE p.session_id = ?1 AND json_extract(p.data,'$.type') = 'tool'
       AND json_extract(p.data,'$.tool') = 'task'
       AND (?2 IS NULL OR p.message_id < ?2)
     ORDER BY p.id DESC";

fn streams(main: &Path, call: Option<&str>, ids: &[String]) -> Option<Vec<SubagentStream>> {
    let (conn, db, parent) = store::source_of(main)?;
    let mut stmt = conn.prepare(TASKS).ok()?;
    let until = store::revert_point(&conn, &parent);
    let tasks = stmt
        .query_map(rusqlite::params![parent, until], |row| {
            let status = match row.get::<_, Option<String>>(2)?.as_deref() {
                Some("completed") => Some("completed"),
                Some("error")
                    if !super::tool_aborted(
                        &row.get::<_, Option<String>>(4)?.unwrap_or_default(),
                    ) =>
                {
                    Some("failed")
                }
                Some("running" | "pending") => Some("running"),
                // 已中断由主链回执展示，不能误报失败。
                _ => None,
            };
            let finished_at = match status {
                Some("completed" | "failed") => {
                    row.get::<_, Option<i64>>(3)?.map(telemetry::iso_from_ms)
                }
                _ => None,
            };
            Ok(Task {
                start: row.get(6)?,
                end: row.get(3)?,
                part: row.get(5)?,
                call: row.get(0)?,
                child: row.get(1)?,
                status: status.map(str::to_string),
                finished_at,
            })
        })
        .ok()?
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let export = |task: &Task| {
        let path = store::export_from(&db, &conn, &task.child, main.parent()?)?;
        Some(SubagentStream {
            time_window_ms: task.window(&tasks),
            path,
            label: None,
            status: task.status.clone(),
            finished_at: task.finished_at.clone(),
        })
    };
    if let Some(call) = call {
        return Some(
            tasks
                .iter()
                .find(|task| !call.is_empty() && task.call == call)
                .or_else(|| tasks.iter().find(|task| task.part == call))
                .filter(|task| ids.is_empty() || ids == std::slice::from_ref(&task.child))
                .and_then(export)
                .into_iter()
                .collect(),
        );
    }
    let mut seen = std::collections::HashSet::new();
    Some(
        ids.iter()
            .filter(|id| seen.insert(id.as_str()))
            .filter_map(|id| {
                // 旧记录仅有线程号时，多个调用共用该线程意味着无法辨别属于哪一次。
                let mut candidates = tasks.iter().filter(|task| &task.child == id);
                let task = candidates.next()?;
                if candidates.next().is_some() {
                    return None;
                }
                export(task)
            })
            .collect(),
    )
}

impl SubagentSpec for OpencodeSubagents {
    fn detect_call(&self, name: &str, input: Option<&Value>) -> Option<SubagentRef> {
        let input = input.unwrap_or(&Value::Null);
        (name == "task").then(|| SubagentRef {
            description: input["description"].as_str().unwrap_or_default().to_owned(),
            agent_type: input["subagent_type"].as_str().map(str::to_owned),
            count: 1,
        })
    }

    fn locate_streams(&self, main: &Path, call: &str) -> Vec<SubagentStream> {
        streams(main, Some(call), &[]).unwrap_or_default()
    }

    fn streams_for_threads(&self, main: Option<&Path>, ids: &[String]) -> Vec<SubagentStream> {
        self.streams_for_delegation(main, ids, None)
    }

    fn streams_for_delegation(
        &self,
        main: Option<&Path>,
        ids: &[String],
        call: Option<&str>,
    ) -> Vec<SubagentStream> {
        main.and_then(|path| streams(path, call, ids))
            .unwrap_or_default()
    }

    fn parse_stream_line(&self, line: &str) -> Vec<TranscriptEvent> {
        telemetry::parse_line(line)
    }
}

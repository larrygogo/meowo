use super::*;
use rusqlite::OptionalExtension;
use serde_json::{json, Value};

// 终端会话可能没有对话日志。无法核实原话时仍保留候选供用户确认。
pub(super) fn verify_source(session: i64, evidence: &str) -> bool {
    let evidence = evidence.trim();
    if evidence.chars().count() < 4 || sensitive(evidence) || transient(evidence) {
        return false;
    }
    let Ok(journal) = history::semantic::journal() else {
        return false;
    };
    journal
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM (
        SELECT body FROM journal_items WHERE session_id=? AND kind='message'
        AND json_valid(body) AND json_extract(body,'$.role')='user' ORDER BY rowid DESC LIMIT 8
    ) WHERE trim(json_extract(body,'$.text'))=?)",
            params![session, evidence],
            |r| r.get(0),
        )
        .unwrap_or(false)
}

pub(crate) fn query_text(args: &Value) -> String {
    let mut query = args["query"].as_str().unwrap_or_default().to_owned();
    for field in ["keywords", "topics"] {
        if let Some(words) = args[field].as_array() {
            for word in words.iter().filter_map(Value::as_str).take(12) {
                query.push(' ');
                query.extend(word.chars().take(40));
            }
        }
    }
    query
}

pub(crate) fn agent_search(session: i64, args: &Value) -> Result<Value, String> {
    let cwd = crate::open_store(&crate::db_path())
        .ok()
        .and_then(|s| s.session_cwd(session).ok().flatten())
        .ok_or("memory/session")?;
    let scopes = Scopes::resolve(Path::new(&cwd), args["project"].as_str());
    let db = open().map_err(|_| "memory/open")?;
    let text = render(&db, &scopes, &query_text(args), session);
    Ok(json!({"text":if text.is_empty(){"没有匹配的记忆"}else{&text}}))
}

pub(crate) fn feedback(session: i64, args: &Value) -> Result<Value, String> {
    let id = args["id"].as_i64().ok_or("memory/id")?;
    let reaction = args["reaction"]
        .as_str()
        .filter(|s| matches!(*s, "helpful" | "irrelevant" | "outdated"))
        .ok_or("memory/feedback")?;
    let db = open().map_err(|_| "memory/open")?;
    let count = db
        .execute(
            "INSERT OR REPLACE INTO memory_feedback SELECT memory,session,? FROM memory_recall
        WHERE session=? AND memory=?",
            params![reaction, session, id],
        )
        .map_err(|_| "memory/write")?;
    if count == 0 {
        return Err("memory/id".into());
    }
    Ok(json!({"text":"已记录反馈"}))
}

fn tag(s: &str) -> bool {
    !s.is_empty() && s.chars().count() <= 64 && !sensitive(s) && !s.chars().any(char::is_control)
}

fn predecessor(
    db: &Connection,
    scope: &str,
    args: &Value,
) -> rusqlite::Result<Option<(i64, i64, String)>> {
    if args.get("supersedes").is_none() {
        return Ok(None);
    }
    let id = args["supersedes"]
        .as_i64()
        .ok_or(rusqlite::Error::InvalidQuery)?;
    let version = args["version"]
        .as_i64()
        .ok_or(rusqlite::Error::InvalidQuery)?;
    db.query_row("SELECT id,version,topic FROM memories JOIN memory_meta USING(id)
        WHERE id=? AND version=? AND scope=? AND body IS NOT NULL AND id NOT IN pending_memory AND id NOT IN memory_archive",
        params![id,version,scope],|r|Ok(Some((r.get(0)?,r.get(1)?,r.get(2)?))))
}

pub(super) fn write(
    db: &Connection,
    scope: &str,
    session: i64,
    text: &str,
    args: &Value,
) -> Result<Value, String> {
    let review = args["review"].as_bool().ok_or("memory/review")?;
    let note = history::normalize(text);
    let text = note.as_str();
    let (default_kind, default_topic) = catalog::classification(text);
    let kind = args["type"].as_str().unwrap_or(default_kind);
    if !matches!(
        kind,
        "preference" | "decision" | "fact" | "correction" | "lesson" | "task"
    ) || (kind == "task" && scope.is_empty())
        || (kind != "task" && transient(text))
    {
        return Err("memory/text".into());
    }
    let completed = args["completed"].as_bool().unwrap_or(false);
    if completed && (kind != "task" || args.get("supersedes").is_none()) {
        return Err("memory/task".into());
    }
    let mut keywords = Vec::new();
    if let Some(values) = args.get("keywords") {
        for word in values.as_array().ok_or("memory/text")? {
            let keyword = word.as_str().filter(|s| tag(s)).ok_or("memory/text")?;
            if keywords.len() >= 12 {
                return Err("memory/text".into());
            }
            keywords.push(keyword);
        }
    }
    let keywords = keywords.join(" ");
    let digest = Sha256::digest(text.as_bytes()).to_vec();
    let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| "memory/write")?;
    let parent = predecessor(&tx, scope, args).map_err(|_| "memory/stale")?;
    let topic = args["topic"]
        .as_str()
        .unwrap_or_else(|| parent.as_ref().map_or(default_topic, |p| &p.2));
    if !topic.is_empty() && !tag(topic) {
        return Err("memory/text".into());
    }
    if let Some((_, _, prior_topic)) = &parent {
        if !prior_topic.is_empty() && prior_topic != topic {
            return Err("memory/topic".into());
        }
    }
    if let Some((old, _, _)) = parent.as_ref() {
        let was_task: bool = tx
            .query_row(
                "SELECT kind='task' FROM memory_meta WHERE id=?",
                [old],
                |r| r.get(0),
            )
            .map_err(|_| "memory/stale")?;
        if was_task != (kind == "task") {
            return Err("memory/task".into());
        }
    }
    let draft = Draft {
        session,
        scope,
        text,
        kind,
        topic,
        keywords,
        digest,
        review,
        completed,
        parent: parent.as_ref().map(|p| (p.0, p.1)),
    };
    let (id, pending) = draft.persist(&tx).map_err(|error| match error {
        rusqlite::Error::QueryReturnedNoRows => "memory/forgotten",
        rusqlite::Error::InvalidQuery => "memory/stale",
        _ => "memory/write",
    })?;
    let source = history::normalize(args["evidence"].as_str().unwrap_or(text));
    let signature = Sha256::digest(source.as_bytes()).to_vec();
    tx.execute(
        "INSERT OR IGNORE INTO memory_sources VALUES(?,?,?)",
        params![id, session, signature],
    )
    .map_err(|_| "memory/write")?;
    let version: i64 = tx
        .query_row("SELECT version FROM memory_meta WHERE id=?", [id], |r| {
            r.get(0)
        })
        .map_err(|_| "memory/write")?;
    tx.commit().map_err(|_| "memory/write")?;
    let state = if pending {
        "待确认"
    } else if completed {
        "已归档"
    } else {
        "已记住"
    };
    Ok(json!({"text":format!("{state} #{id} v{version}"),"id":id,"version":version}))
}

struct Draft<'a> {
    session: i64,
    scope: &'a str,
    text: &'a str,
    kind: &'a str,
    topic: &'a str,
    keywords: String,
    digest: Vec<u8>,
    review: bool,
    completed: bool,
    parent: Option<(i64, i64)>,
}

impl Draft<'_> {
    fn persist(&self, tx: &Connection) -> rusqlite::Result<(i64, bool)> {
        let existing: Option<(i64, bool, bool)> = tx
            .query_row(
                "SELECT id,id IN pending_memory,id IN memory_archive FROM memories
             WHERE scope=? AND digest=? AND body IS NOT NULL",
                params![self.scope, self.digest],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let must_review = self.review || automation::manual_review(tx)?;
        if let Some((id, pending, archived)) = existing {
            if archived || self.parent.is_some() {
                return Err(rusqlite::Error::InvalidQuery);
            }
            if !pending && !must_review {
                tx.execute(
                    "UPDATE memory_review SET checked=unixepoch() WHERE id=?",
                    [id],
                )?;
                tx.execute(
                    "UPDATE memory_meta SET keywords=?1 WHERE id=?2 AND keywords='' AND ?1<>''",
                    params![self.keywords, id],
                )?;
            }
            return Ok((id, pending));
        }
        let blocked: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM memories WHERE scope=? AND digest=? AND body IS NULL)",
            params![self.scope, self.digest],
            |r| r.get(0),
        )?;
        if blocked {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        let prior = match self.parent {
            Some(parent) => Some(parent),
            None if matches!(self.kind, "decision" | "correction" | "preference" | "task") => {
                catalog::current(tx, self.scope, self.topic, 0)?
            }
            _ => None,
        };
        // 仅凭主题相同无法证明用户改变了决定，保留旧版供用户比较。
        let automatic_topic = catalog::classification(self.text).1;
        let ambiguous = prior.is_some()
            && self.parent.is_none()
            && (automatic_topic.is_empty() || automatic_topic != self.topic);
        let pending = must_review || ambiguous;
        tx.execute(
            "INSERT INTO memories(scope,session,digest,body) VALUES(?,?,?,?)",
            params![self.scope, self.session, self.digest, self.text],
        )?;
        let id = tx.last_insert_rowid();
        tx.execute(
            "UPDATE memory_meta SET kind=?,topic=?,keywords=?,source='agent' WHERE id=?",
            params![self.kind, self.topic, self.keywords, id],
        )?;
        if self.completed {
            tx.execute("INSERT INTO memory_completed VALUES(?)", [id])?;
            if !pending {
                tx.execute("INSERT INTO memory_archive VALUES(?)", [id])?;
            }
        }
        if pending {
            tx.execute("INSERT INTO pending_memory VALUES(?)", [id])?;
        }
        if let Some(previous) = prior {
            catalog::link(tx, id, previous, pending)?;
        }
        Ok((id, pending))
    }
}

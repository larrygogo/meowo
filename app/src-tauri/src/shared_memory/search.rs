use super::*;
use std::collections::BTreeSet;

fn terms(text: &str) -> BTreeSet<String> {
    let mut tokens = BTreeSet::new();
    // SQLite 默认分词将整句中文视为一个词，索引和查询两端都补相邻双字。
    for word in text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| s.len() > 1)
    {
        tokens.insert(word.to_owned());
        let chars: Vec<_> = word.chars().collect();
        for pair in chars.windows(2) {
            if pair.iter().all(|c| ('一'..='鿿').contains(c)) {
                tokens.insert(pair.iter().collect());
            }
        }
        for token in word
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|s| s.len() > 1)
        {
            tokens.insert(token.into());
        }
    }
    tokens
}

fn index(text: &str) -> String {
    terms(text).into_iter().collect::<Vec<_>>().join(" ")
}

pub(super) fn refresh(db: &Connection) -> rusqlite::Result<()> {
    let mut stmt=db.prepare("SELECT id,topic,body,keywords FROM memory_dirty JOIN memories USING(id) JOIN memory_meta USING(id)")?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, topic, body, keywords) in rows {
        db.execute("DELETE FROM memory_fts WHERE rowid=?", [id])?;
        if let Some(body) = body {
            db.execute(
                "INSERT INTO memory_fts(rowid,topic,body,aliases) VALUES(?,?,?,?)",
                params![id, index(&topic), index(&body), index(&keywords)],
            )?;
        }
        db.execute("DELETE FROM memory_dirty WHERE id=?", [id])?;
    }
    Ok(())
}

pub(super) fn select(
    db: &Connection,
    scope: &str,
    workspace: &str,
    query: &str,
) -> rusqlite::Result<Vec<Entry>> {
    let tx = db.unchecked_transaction()?;
    refresh(&tx)?;
    let query = query.chars().take(320).collect::<String>();
    let mut tokens = terms(&query);
    // 仓库名本身不能说明当前在问项目中的哪个功能。
    if let Some(name) = Path::new(scope).file_name() {
        if tokens.len() > 1 {
            tokens.remove(&name.to_string_lossy().to_lowercase());
        }
    }
    let expression = tokens
        .iter()
        .take(64)
        .map(|s| format!("\"{s}\""))
        .collect::<Vec<_>>()
        .join(" OR ");
    let filter = (!expression.is_empty()).then_some(expression.as_str());
    let mut items = matching(&tx, Some(scope), filter)?;
    if !workspace.is_empty() {
        items.extend(
            matching(&tx, Some(workspace), filter)?
                .into_iter()
                .filter(|e| e.scope == workspace),
        );
    }
    tx.commit()?;
    if filter.is_none() {
        items.retain(|e| e.kind == "preference" || e.kind == "task");
    } else if tokens.len() >= 5 && query.split_whitespace().count() > 1 {
        items.retain(|entry| {
            let all = terms(&format!(
                "{} {} {}",
                entry.topic, entry.keywords, entry.text
            ));
            all.intersection(&tokens).count() >= 2
        });
    }
    items.sort_by_cached_key(|e| {
        let score = |content: &str| terms(content).intersection(&tokens).count();
        let relevance = score(&e.topic) * 6 + score(&e.text) * 4 + score(&e.keywords) * 2;
        std::cmp::Reverse((
            relevance,
            e.scope == scope,
            e.scope == workspace,
            e.feedback.as_deref() != Some("irrelevant"),
            matches!(e.kind.as_str(), "decision" | "correction"),
            e.id,
        ))
    });
    items.truncate(if tokens.len() > 8 {
        8
    } else if tokens.is_empty() {
        2
    } else {
        5
    });
    Ok(items)
}

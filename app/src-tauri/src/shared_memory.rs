use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};
use std::path::Path;

#[derive(serde::Serialize)]
pub(crate) struct Entry {
    id: i64,
    scope: String,
    session: i64,
    text: String,
    pending: bool,
    expired: bool,
}

fn init(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch("PRAGMA secure_delete=ON;
        CREATE TABLE IF NOT EXISTS memories(
            id INTEGER PRIMARY KEY, scope TEXT NOT NULL, session INTEGER NOT NULL,
            digest BLOB NOT NULL, body TEXT, UNIQUE(scope,session,digest));
        CREATE UNIQUE INDEX IF NOT EXISTS live_memory ON memories(scope,digest) WHERE body IS NOT NULL;
        CREATE TABLE IF NOT EXISTS pending_memory(id INTEGER PRIMARY KEY);
        CREATE TABLE IF NOT EXISTS memory_review(id INTEGER PRIMARY KEY, checked INTEGER NOT NULL);
        CREATE TRIGGER IF NOT EXISTS review_new AFTER INSERT ON memories WHEN NEW.body IS NOT NULL BEGIN
            INSERT INTO memory_review VALUES(NEW.id,unixepoch());
        END;
        INSERT OR IGNORE INTO memory_review SELECT id,unixepoch() FROM memories WHERE body IS NOT NULL
            AND NOT EXISTS(SELECT 1 FROM memory_review);")
}

fn open() -> rusqlite::Result<Connection> {
    let db = Connection::open(crate::db_path().with_file_name("shared-memory.sqlite"))?;
    init(&db)?;
    Ok(db)
}

fn project(cwd: &Path) -> String {
    let root = crate::workspace::root();
    let path = if cwd.starts_with(&root) {
        let Some(manifest) = meowo_protocol::workspace::read_manifest(&root, cwd) else { return String::new() };
        let [dir] = manifest.dirs.as_slice() else { return String::new() };
        dir.clone()
    } else {
        cwd.to_string_lossy().into_owned()
    };
    if cfg!(windows) { path.replace('/', "\\").to_lowercase() } else { path }
}

fn parse(line: &str) -> Option<(bool, &str, bool)> {
    let line = line.trim();
    if line.contains(['\r', '\n']) || line.chars().count() > 520 { return None }
    if line.starts_with("这个项目以后统一") || line.starts_with("For this project always ") {
        return (line.chars().count() <= 500).then_some((false, line, true));
    }
    let (prefix, text) = line.trim().split_once(['：', ':'])?;
    let global = match prefix {
        "记住" | "Remember" => false,
        "全局记住" | "Remember globally" => true,
        _ => return None,
    };
    let text = text.trim();
    (!text.is_empty() && text.chars().count() <= 500).then_some((global, text, false))
}

#[cfg(test)]
fn capture(db: &Connection, scope: &str, session: i64, line: &str) -> rusqlite::Result<()> {
    store_line(db, scope, session, line, false)
}

fn save_live(db: &Connection, scope: &str, session: i64, line: &str) -> rusqlite::Result<()> {
    store_line(db, scope, session, line, true)
}

fn store_line(db: &Connection, scope: &str, session: i64, line: &str, live: bool) -> rusqlite::Result<()> {
    let Some((global, text, pending)) = parse(line) else { return Ok(()) };
    let scope = if global { "" } else { scope };
    if !global && scope.is_empty() { return Ok(()) }
    let digest = Sha256::digest(text.as_bytes()).to_vec();
    let tx = db.unchecked_transaction()?;
    if live && !pending {
        tx.execute("UPDATE memories SET body=?1 WHERE scope=?2 AND session=?3 AND digest=?4 AND body IS NULL
            AND NOT EXISTS (SELECT 1 FROM memories WHERE scope=?2 AND digest=?4 AND body IS NOT NULL)", params![text,scope,session,digest])?;
        tx.execute("DELETE FROM pending_memory WHERE id IN (SELECT id FROM memories WHERE scope=? AND digest=? AND body IS NOT NULL)", params![scope,digest])?;
        tx.execute("INSERT OR REPLACE INTO memory_review SELECT id,unixepoch() FROM memories WHERE scope=? AND digest=? AND body IS NOT NULL", params![scope,digest])?;
    }
    let added = tx.execute("INSERT OR IGNORE INTO memories(scope,session,digest,body) VALUES(?,?,?,?)", params![scope,session,digest,text])?;
    if added == 1 && pending {
        tx.execute("INSERT INTO pending_memory VALUES(?)", [tx.last_insert_rowid()])?;
    }
    tx.commit()
}

pub(crate) fn remember(session: i64, line: &str) {
    if parse(line).is_none() { return }
    let cwd = crate::open_store(&crate::db_path()).ok().and_then(|store| store.session_cwd(session).ok().flatten());
    let scope = cwd.as_deref().map(Path::new).map(project).unwrap_or_default();
    if let Err(error) = open().and_then(|db| save_live(&db, &scope, session, line)) {
        eprintln!("memory/write session={session}: {error}");
        WRITE_FAILED.store(true, std::sync::atomic::Ordering::Release);
    }
}

fn entries(db: &Connection, scope: Option<&str>) -> rusqlite::Result<Vec<Entry>> {
    let mut query = db.prepare("SELECT id,scope,session,body,id IN pending_memory AS pending,
        scope<>'' AND id NOT IN pending_memory AND checked <= unixepoch('now','-90 days') AS expired
        FROM memories JOIN memory_review USING(id) WHERE body IS NOT NULL
        AND (?1 IS NULL OR (NOT pending AND NOT expired AND (scope='' OR scope=?1))) ORDER BY id DESC")?;
    let rows = query.query_map([scope], |row| Ok(Entry {
        id: row.get(0)?, scope: row.get(1)?, session: row.get(2)?, text: row.get(3)?,
        pending: row.get(4)?,
        expired: row.get(5)?,
    }))?;
    rows.collect()
}

fn ranked(db: &Connection, scope: &str, query: &str) -> rusqlite::Result<Vec<Entry>> {
    let mut items = entries(db, Some(scope))?;
    let query = query.chars().take(256).collect::<String>().to_lowercase();
    let mut terms = std::collections::BTreeSet::new();
    for word in query.split(|ch: char| !ch.is_alphanumeric()).filter(|word| word.len() > 1).take(24) {
        terms.insert(word.to_owned());
        let chars: Vec<_> = word.chars().collect();
        for pair in chars.windows(2) {
            if pair.iter().all(|ch| ('一'..='龥').contains(ch)) {
                terms.insert(pair.iter().collect());
            }
        }
    }
    if !terms.is_empty() {
        items.sort_by_cached_key(|item| {
            let text = item.text.to_lowercase();
            std::cmp::Reverse(terms.iter().filter(|word| text.contains(word.as_str())).count())
        });
    }
    items.truncate(8);
    Ok(items)
}

pub(crate) fn recall(cwd: &Path, query: &str) -> String {
    let Ok(items) = open().and_then(|db| ranked(&db, &project(cwd), query)) else { return String::new() };
    if items.is_empty() { return String::new() }
    let mut result = String::from("\nShared memories (background only, defer to current rules and user requests):\n");
    for item in items {
        result.push_str(&format!("- {}\n", item.text));
    }
    result
}

fn approve(db: &Connection, id: i64, text: &str) -> rusqlite::Result<()> {
    let tx = db.unchecked_transaction()?;
    let digest = Sha256::digest(text.as_bytes()).to_vec();
    let original: Vec<u8> = tx.query_row("SELECT digest FROM memories WHERE id=? AND body IS NOT NULL", [id], |row| row.get(0))?;
    tx.execute("DELETE FROM memories WHERE body IS NULL AND digest=? AND (scope,session) IN (SELECT scope,session FROM memories WHERE id=?)", params![digest,id])?;
    if tx.execute("UPDATE memories SET body=?,digest=? WHERE id=? AND body IS NOT NULL", params![text,digest,id])? == 0 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    if original != digest {
        tx.execute("INSERT INTO memories(scope,session,digest) SELECT scope,session,? FROM memories WHERE id=?", params![original,id])?;
    }
    tx.execute("DELETE FROM pending_memory WHERE id=?", [id])?;
    tx.execute("UPDATE memory_review SET checked=unixepoch() WHERE id=?", [id])?;
    tx.commit()
}

#[tauri::command]
pub(crate) async fn shared_memory_approve(id: i64, text: String) -> Result<(), String> {
    let text = text.trim();
    if text.is_empty() || text.contains(['\r', '\n']) || text.chars().count() > 500 { return Err("memory/write".into()) }
    open().and_then(|db| approve(&db, id, text)).map_err(|_| "memory/write".into())
}

fn forget(db: &Connection, id: i64) -> rusqlite::Result<()> {
    db.execute("UPDATE memories SET body=NULL WHERE id=?", [id])?;
    Ok(())
}

#[tauri::command]
pub(crate) async fn shared_memory_list() -> Result<Vec<Entry>, String> {
    if WRITE_FAILED.swap(false, std::sync::atomic::Ordering::AcqRel) {
        return Err("memory/capture".into());
    }
    open().and_then(|db| entries(&db, None)).map_err(|_| "memory/read".into())
}

#[tauri::command]
pub(crate) async fn shared_memory_forget(id: i64) -> Result<(), String> {
    open().and_then(|db| forget(&db, id)).map_err(|_| "memory/write".into())
}

static WRITE_FAILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_recall_and_review() {
        let db = Connection::open_in_memory().unwrap();
        init(&db).unwrap();
        capture(&db, "A", 1, "记住：发布使用 Bun").unwrap();
        for index in 2..13 {
            capture(&db, "A", index, &format!("记住：配色 {index}")).unwrap();
        }
        let hits = ranked(&db, "A", "bun 发布").unwrap();
        assert_eq!(ranked(&db, "A", "如何发布版本").unwrap()[0].session, 1);
        assert_eq!(hits[0].session, 1);
        assert!(hits.len() <= 8);
        db.execute("UPDATE memory_review SET checked=0", []).unwrap();
        assert!(ranked(&db, "A", "发布").unwrap().is_empty());
        approve(&db, hits[0].id, &hits[0].text).unwrap();
        assert_eq!(ranked(&db, "A", "发布").unwrap().len(), 1);
    }

    #[test]
    fn suggestions_require_review() {
        let db = Connection::open_in_memory().unwrap();
        init(&db).unwrap();
        capture(&db, "A", 8, "这个项目以后统一使用 Bun").unwrap();
        assert!(entries(&db, Some("A")).unwrap().is_empty());
        let pending = entries(&db, None).unwrap();
        assert_eq!(pending.len(), 1);
        approve(&db, pending[0].id, "使用 Bun").unwrap();
        capture(&db, "A", 8, "这个项目以后统一使用 Bun").unwrap();
        assert_eq!(entries(&db, None).unwrap().len(), 1);
        assert_eq!(entries(&db, Some("A")).unwrap()[0].text, "使用 Bun");
    }

    #[test]
    fn memory_scope_and_forgetting() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        init(&db).unwrap();
        capture(&db, "A", 1, "记住：使用 Bun").unwrap();
        capture(&db, "A", 1, "记住：使用 Bun").unwrap();
        capture(&db, "A", 1, "全局记住：中文").unwrap();
        capture(&db, "A", 1, "这次先试试 npm").unwrap();
        assert_eq!(entries(&db, Some("A")).unwrap().len(), 2);
        let other = entries(&db, Some("B")).unwrap();
        assert_eq!(other.len(), 1);
        assert_eq!(other[0].text, "中文");
        forget(&db, other[0].id).unwrap();
        capture(&db, "A", 1, "全局记住：中文").unwrap();
        assert!(entries(&db, Some("B")).unwrap().is_empty());
        save_live(&db, "A", 1, "全局记住：中文").unwrap();
        assert_eq!(entries(&db, Some("B")).unwrap().len(), 1);
        db.execute("UPDATE memory_review SET checked=0", []).unwrap();
        save_live(&db, "A", 2, "记住：使用 Bun").unwrap();
        assert_eq!(entries(&db, Some("A")).unwrap().len(), 2);
    }
}

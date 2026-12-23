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
    archived: bool,
    last_session: Option<i64>,
    kind: String,
    topic: String,
    keywords: String,
    version: i64,
    previous: Option<i64>,
    conflict: bool,
    source: String,
    feedback: Option<String>,
    suggestion: Option<String>,
    reference: Option<i64>,
}

fn init(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch("PRAGMA secure_delete=ON;
        CREATE TABLE IF NOT EXISTS memory_recall(session INTEGER, memory INTEGER, seen INTEGER, PRIMARY KEY(session,memory));
        CREATE INDEX IF NOT EXISTS recall_by_memory ON memory_recall(memory,seen);
        CREATE TABLE IF NOT EXISTS memory_progress(session INTEGER PRIMARY KEY,cursor INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS memory_auto(hub TEXT PRIMARY KEY, enabled INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS memory_budget(day TEXT PRIMARY KEY, used INTEGER NOT NULL, attempted INTEGER NOT NULL, failed INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS memory_scan(id INTEGER PRIMARY KEY,cursor INTEGER);
        CREATE TABLE IF NOT EXISTS memory_archive(id INTEGER PRIMARY KEY);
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
            AND NOT EXISTS(SELECT 1 FROM memory_review);")?;
    catalog::init(db)
}

fn open() -> rusqlite::Result<Connection> {
    let db = Connection::open(crate::db_path().with_file_name("shared-memory.sqlite"))?;
    init(&db)?;
    Ok(db)
}

pub(crate) mod automation;
mod history;
#[cfg(test)]
mod regression;
pub(crate) use history::semantic::{review_prompt, submit_review};
pub(crate) mod batch;
mod catalog;
pub(crate) mod maintenance;
mod scopes;
mod search;
mod tools;
pub(crate) use tools::{agent_search, feedback, query_text};
#[cfg(test)]
mod transport;
mod upkeep;
pub(crate) use scopes::agent_save;
use scopes::Scopes;
pub(crate) use upkeep::start;

fn sensitive(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "密码",
        "密钥",
        "令牌",
        "password",
        "api_key",
        "api-key",
        "apikey",
        "api key",
        "token=",
        "token:",
        "bearer ",
        "sk-",
        "private key",
        "secret=",
        "secret:",
        "access_token",
        "token =",
        "token：",
        "authorization:",
        "ghp_",
        "github_pat_",
        "ssh-rsa ",
    ]
    .iter()
    .any(|key| lower.contains(key))
}

fn transient(line: &str) -> bool {
    let text = line.trim_end_matches(['。', '！', '.', '!']).to_lowercase();
    text.contains(['?', '？'])
        || text.ends_with(['吗', '么', '呢'])
        || [
            "这次",
            "临时",
            "比如",
            "假如",
            "如果",
            "能否",
            "是否",
            "要不要",
            "试试",
            "这一次",
            "just this time",
            "for now only",
            "temporarily",
        ]
        .iter()
        .any(|s| text.contains(s))
}

fn parse(line: &str) -> Option<(bool, &str, bool)> {
    let line = line.trim();
    if sensitive(line) || line.contains(['\r', '\n']) || line.chars().count() > 520 {
        return None;
    }
    if !["记住", "工作区记住", "全局记住", "Remember"]
        .iter()
        .any(|s| line.starts_with(s))
        && transient(line)
    {
        return None;
    }
    if let Some(pref) = upkeep::preference(line) {
        return Some((true, pref, false));
    }
    if line.chars().count() <= 180
        && !line.contains(['?', '？'])
        && [
            "这个工作区以后",
            "这个项目默认",
            "我们项目以后",
            "这个仓库以后",
        ]
        .iter()
        .any(|prefix| line.starts_with(prefix))
    {
        return Some((false, line, true));
    }
    if line.starts_with("这个项目以后统一") || line.starts_with("For this project always ")
    {
        return (line.chars().count() <= 500).then_some((false, line, true));
    }
    let (prefix, text) = line.trim().split_once(['：', ':'])?;
    let global = match prefix {
        "记住" | "工作区记住" | "Remember" => false,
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

fn store_line(
    db: &Connection,
    scope: &str,
    session: i64,
    line: &str,
    live: bool,
) -> rusqlite::Result<()> {
    let Some((global, text, pending)) = parse(line) else {
        return Ok(());
    };
    let scope = if global { "" } else { scope };
    if !global && scope.is_empty() {
        return Ok(());
    }
    insert(
        db,
        scope,
        session,
        text,
        pending || upkeep::preference(line).is_some() && automation::manual_review(db)?,
        live && !pending && upkeep::preference(line).is_none(),
    )
}

fn insert(
    db: &Connection,
    scope: &str,
    session: i64,
    text: &str,
    pending: bool,
    live: bool,
) -> rusqlite::Result<()> {
    let tx = db.unchecked_transaction()?;
    insert_in(&tx, scope, session, text, pending, live)?;
    tx.commit()
}

fn insert_in(
    tx: &Connection,
    scope: &str,
    session: i64,
    text: &str,
    pending: bool,
    live: bool,
) -> rusqlite::Result<()> {
    let suggested = pending;
    let pending = suggested && automation::manual_review(tx)?;
    let note = history::normalize(text);
    let text = note.as_str();
    let digest = Sha256::digest(text.as_bytes()).to_vec();
    if !live
        && tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM memories WHERE scope=? AND digest=? AND body IS NULL)",
            params![scope, digest],
            |row| row.get::<_, bool>(0),
        )?
    {
        return Ok(());
    }
    // 重扫旧候选时保留用户之前的复核状态。
    if suggested
        && !pending
        && tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM memories WHERE scope=? AND digest=? AND body IS NOT NULL)",
            params![scope, digest],
            |row| row.get::<_, bool>(0),
        )?
    {
        return Ok(());
    }
    if live && !pending {
        tx.execute("UPDATE memories SET body=?1 WHERE scope=?2 AND session=?3 AND digest=?4 AND body IS NULL
            AND NOT EXISTS (SELECT 1 FROM memories WHERE scope=?2 AND digest=?4 AND body IS NOT NULL)", params![text,scope,session,digest])?;
    }
    if !pending && (live || upkeep::preference(text).is_some()) {
        tx.execute("DELETE FROM pending_memory WHERE id IN (SELECT id FROM memories WHERE scope=? AND digest=? AND body IS NOT NULL)", params![scope,digest])?;
        tx.execute("INSERT OR REPLACE INTO memory_review SELECT id,unixepoch() FROM memories WHERE scope=? AND digest=? AND body IS NOT NULL", params![scope,digest])?;
    }
    let added = tx.execute(
        "INSERT OR IGNORE INTO memories(scope,session,digest,body) VALUES(?,?,?,?)",
        params![scope, session, digest, text],
    )?;
    if added == 1 && pending {
        tx.execute(
            "INSERT INTO pending_memory VALUES(?)",
            [tx.last_insert_rowid()],
        )?;
    }
    if added == 1 || live || (!pending && upkeep::preference(text).is_some()) {
        catalog::capture(
            tx,
            scope,
            text,
            if live {
                "explicit"
            } else if suggested {
                "history"
            } else {
                "rule"
            },
        )?;
    }
    Ok(())
}

pub(crate) fn remember(session: i64, line: &str) {
    if parse(line).is_none() {
        return;
    }
    let cwd = crate::open_store(&crate::db_path())
        .ok()
        .and_then(|store| store.session_cwd(session).ok().flatten());
    let scopes = cwd
        .as_deref()
        .map(|dir| Scopes::resolve(Path::new(dir), None))
        .unwrap_or_default();
    let scope = if line.trim().starts_with("工作区记住")
        || line.trim().starts_with("这个工作区以后")
        || (scopes.project.is_empty()
            && (line.trim().starts_with("记住") || line.trim().starts_with("Remember:")))
    {
        scopes.workspace
    } else {
        scopes.project
    };
    if let Err(error) = open().and_then(|db| save_live(&db, &scope, session, line)) {
        eprintln!("memory/write session={session}: {error}");
        WRITE_FAILED.store(true, std::sync::atomic::Ordering::Release);
    }
}

fn entries(db: &Connection, scope: Option<&str>) -> rusqlite::Result<Vec<Entry>> {
    matching(db, scope, None)
}

fn matching(
    db: &Connection,
    scope: Option<&str>,
    query: Option<&str>,
) -> rusqlite::Result<Vec<Entry>> {
    let mut statement = db.prepare("SELECT id,scope,session,body,id IN pending_memory AS pending,
        (meta.kind='task' OR (scope<>'' AND meta.kind NOT IN ('preference','decision','correction'))) AND id NOT IN pending_memory AND checked <= unixepoch('now','-90 days') AS expired,
        (SELECT session FROM memory_recall WHERE memory=memories.id ORDER BY seen DESC,rowid DESC LIMIT 1), id IN memory_archive,
        meta.kind,meta.topic,meta.keywords,meta.version,meta.previous,meta.conflict,meta.source,
        (SELECT reaction FROM memory_feedback WHERE memory=id ORDER BY rowid DESC LIMIT 1),
        (SELECT reason FROM memory_cleanup WHERE memory=id),(SELECT other FROM memory_cleanup WHERE memory=id)
        FROM memories JOIN memory_review USING(id) JOIN memory_meta meta USING(id) WHERE body IS NOT NULL
        AND (?2 IS NULL OR id IN (SELECT rowid FROM memory_fts WHERE memory_fts MATCH ?2))
        AND (?1 IS NULL OR (id NOT IN memory_archive AND NOT pending AND NOT expired AND (scope='' OR scope=?1))) ORDER BY id DESC")?;
    let rows = statement.query_map(params![scope, query], |row| {
        Ok(Entry {
            id: row.get(0)?,
            scope: row.get(1)?,
            session: row.get(2)?,
            text: row.get(3)?,
            pending: row.get(4)?,
            expired: row.get(5)?,
            last_session: row.get(6)?,
            archived: row.get(7)?,
            kind: row.get(8)?,
            topic: row.get(9)?,
            keywords: row.get(10)?,
            version: row.get(11)?,
            previous: row.get(12)?,
            conflict: row.get(13)?,
            source: row.get(14)?,
            feedback: row.get(15)?,
            suggestion: row.get(16)?,
            reference: row.get(17)?,
        })
    })?;
    rows.collect()
}

#[cfg(test)]
fn ranked(db: &Connection, scope: &str, query: &str) -> rusqlite::Result<Vec<Entry>> {
    select(db, scope, "", query)
}

fn select(
    db: &Connection,
    scope: &str,
    workspace: &str,
    query: &str,
) -> rusqlite::Result<Vec<Entry>> {
    search::select(db, scope, workspace, query)
}

pub(crate) fn recall(cwd: &Path, query: &str, session: i64, target: Option<&str>) -> String {
    let scopes = Scopes::resolve(cwd, target);
    let Ok(db) = open() else { return String::new() };
    render(&db, &scopes, query, session)
}

fn render(db: &Connection, scopes: &Scopes, query: &str, session: i64) -> String {
    let Ok(items) = select(db, &scopes.project, &scopes.workspace, query) else {
        return String::new();
    };
    if items.is_empty() {
        return String::new();
    }
    let mut result = String::from(
        "\nShared memories (background only, defer to current rules and user requests):\n",
    );
    let mut remaining = if query.split_whitespace().count() > 5 {
        3200
    } else {
        1600
    };
    for item in items {
        let cost = item.text.chars().count() + 40;
        if cost > remaining {
            continue;
        }
        remaining -= cost;
        let level = if item.scope.is_empty() {
            "global"
        } else if item.scope == scopes.workspace {
            "workspace"
        } else {
            "project"
        };
        let _ = db.execute(
            "INSERT OR REPLACE INTO memory_recall VALUES(?,?,unixepoch())",
            params![session, item.id],
        );
        result.push_str(&format!(
            "- [{level} #{} v{} {}] {}\n",
            item.id, item.version, item.kind, item.text
        ));
    }
    result
}

fn approve(db: &Connection, id: i64, text: &str) -> rusqlite::Result<()> {
    let tx = db.unchecked_transaction()?;
    approve_in(&tx, id, text)?;
    tx.commit()
}

fn approve_in(tx: &Connection, id: i64, text: &str) -> rusqlite::Result<()> {
    let digest = Sha256::digest(text.as_bytes()).to_vec();
    let original: Vec<u8> = tx.query_row(
        "SELECT digest FROM memories WHERE id=? AND body IS NOT NULL",
        [id],
        |row| row.get(0),
    )?;
    // 复核时把普通候选改成同范围已有正文，保留正式条目的来源、版本和索引。
    // 其他候选、已归档条目和有前序版本的纠正仍须各自复核，不能连带批准或复活。
    if original != digest {
        use rusqlite::OptionalExtension;
        let duplicate: Option<i64> = tx.query_row(
            "SELECT m.id FROM memories m JOIN memories candidate ON candidate.scope=m.scope
             JOIN memory_meta meta ON meta.id=candidate.id
             WHERE candidate.id=? AND candidate.id IN pending_memory
             AND meta.previous IS NULL AND meta.conflict=0 AND candidate.id NOT IN memory_completed
             AND m.digest=? AND m.body=? AND m.id NOT IN pending_memory AND m.id NOT IN memory_archive",
            params![id, digest, text],
            |row| row.get(0),
        ).optional()?;
        if let Some(existing) = duplicate {
            forget_in(tx, id)?;
            tx.execute("UPDATE memory_review SET checked=unixepoch() WHERE id=?", [existing])?;
            return Ok(());
        }
    }
    tx.execute("DELETE FROM memories WHERE body IS NULL AND digest=? AND (scope,session) IN (SELECT scope,session FROM memories WHERE id=?)", params![digest,id])?;
    if tx.execute(
        "UPDATE memories SET body=?,digest=? WHERE id=? AND body IS NOT NULL",
        params![text, digest, id],
    )? == 0
    {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    if original != digest {
        tx.execute("DELETE FROM memory_recall WHERE memory=?", [id])?;
        tx.execute("INSERT INTO memories(scope,session,digest) SELECT scope,session,? FROM memories WHERE id=?", params![original,id])?;
    }
    let scope: String = tx.query_row("SELECT scope FROM memories WHERE id=?", [id], |row| {
        row.get(0)
    })?;
    tx.execute("DELETE FROM memory_archive WHERE id=?", [id])?;
    catalog::approve(tx, id, &scope, text, original != digest)?;
    tx.execute("DELETE FROM pending_memory WHERE id=?", [id])?;
    tx.execute(
        "UPDATE memory_review SET checked=unixepoch() WHERE id=?",
        [id],
    )?;
    Ok(())
}

#[tauri::command]
pub(crate) async fn shared_memory_approve(id: i64, text: String) -> Result<(), String> {
    let text = text.trim();
    if sensitive(text)
        || text.is_empty()
        || text.contains(['\r', '\n'])
        || text.chars().count() > 500
    {
        return Err("memory/write".into());
    }
    let text = text.to_owned();
    tauri::async_runtime::spawn_blocking(move || open().and_then(|db| approve(&db, id, &text)))
        .await
        .map_err(|_| "memory/write")?
        .map_err(|_| "memory/write".into())
}

fn forget(db: &Connection, id: i64) -> rusqlite::Result<()> {
    let tx = db.unchecked_transaction()?;
    forget_in(&tx, id)?;
    tx.commit()
}

fn forget_in(tx: &Connection, id: i64) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM memory_recall WHERE memory=?", [id])?;
    catalog::erase(tx, id)?;
    tx.execute("UPDATE memories SET body=NULL WHERE id=?", [id])?;
    Ok(())
}

#[tauri::command]
pub(crate) async fn recalled_memories(
    session: i64,
) -> Result<Vec<(i64, String, String, i64, String)>, String> {
    tauri::async_runtime::spawn_blocking(move ||{
        let db=open()?;
        let mut stmt=db.prepare("SELECT m.id,m.body,COALESCE(f.reaction,''),meta.version,m.scope FROM memory_recall r JOIN memory_meta meta ON meta.id=r.memory
            JOIN memories m ON m.id=r.memory LEFT JOIN memory_feedback f ON f.session=r.session AND f.memory=m.id
            WHERE r.session=? AND m.body IS NOT NULL AND m.id NOT IN memory_archive AND m.id NOT IN pending_memory ORDER BY r.seen DESC,r.rowid")?;
        let rows=stmt.query_map([session],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?)))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
    }).await.map_err(|_|"memory/read")?.map_err(|_|"memory/read".into())
}

#[tauri::command]
pub(crate) async fn memory_reaction(session: i64, id: i64, reaction: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        feedback(session, &serde_json::json!({"id":id,"reaction":reaction})).map(|_| ())
    })
    .await
    .map_err(|_| "memory/write")?
    .map_err(|_| "memory/write".into())
}

#[tauri::command]
pub(crate) async fn pending_memory_count() -> Result<i64, String> {
    tauri::async_runtime::spawn_blocking(|| {
        open()?.query_row(
            "SELECT count(*) FROM memories WHERE body IS NOT NULL AND id NOT IN memory_archive
             AND (id IN pending_memory OR id IN (SELECT memory FROM memory_cleanup))",
            [],
            |row| row.get::<_, i64>(0),
        )
    })
    .await
    .map_err(|_| "memory/read")?
    .map_err(|_| "memory/read".into())
}

#[tauri::command]
pub(crate) async fn shared_memory_list() -> Result<Vec<Entry>, String> {
    if WRITE_FAILED.swap(false, std::sync::atomic::Ordering::AcqRel) {
        return Err("memory/capture".into());
    }
    tauri::async_runtime::spawn_blocking(|| open().and_then(|db| entries(&db, None)))
        .await
        .map_err(|_| "memory/read")?
        .map_err(|_| "memory/read".into())
}

#[tauri::command]
pub(crate) async fn shared_memory_forget(id: i64) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || open().and_then(|db| forget(&db, id)))
        .await
        .map_err(|_| "memory/write")?
        .map_err(|_| "memory/write".into())
}

static WRITE_FAILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_corrections_and_forgetting() {
        let db = Connection::open_in_memory().unwrap();
        init(&db).unwrap();
        save_live(&db, "A", 1, "以后默认用中文回复。").unwrap();
        assert_eq!(ranked(&db, "B", "").unwrap().len(), 1);
        insert(&db, "", 7, "默认用英文回复", true, false).unwrap();
        save_live(&db, "A", 2, "以后用英文回复").unwrap();
        save_live(&db, "A", 3, "这次先用中文回复").unwrap();
        let active = ranked(&db, "B", "").unwrap();
        assert_eq!(active.len(), 1);
        assert!(active[0].text.contains("英文"));
        forget(&db, active[0].id).unwrap();
        save_live(&db, "A", 4, "以后默认用英文回复。").unwrap();
        assert!(ranked(&db, "B", "").unwrap().is_empty());
    }

    #[test]
    fn equivalent_project_decisions() {
        let db = Connection::open_in_memory().unwrap();
        init(&db).unwrap();
        save_live(&db, "A", 1, "这个项目以后统一使用 Bun。").unwrap();
        save_live(&db, "A", 2, "这个仓库以后统一用 bun").unwrap();
        assert_eq!(entries(&db, None).unwrap().len(), 1);
    }

    #[test]
    fn rejects_sensitive_capture() {
        assert!(parse("记住：密码是 example").is_none());
    }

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
        db.execute("UPDATE memory_review SET checked=0", [])
            .unwrap();
        assert!(ranked(&db, "A", "发布").unwrap().is_empty());
        approve(&db, hits[0].id, &hits[0].text).unwrap();
        assert_eq!(ranked(&db, "A", "发布").unwrap().len(), 1);
    }

    #[test]
    fn manual_suggestions_require_review() {
        let db = Connection::open_in_memory().unwrap();
        init(&db).unwrap();
        db.execute("INSERT INTO memory_auto VALUES('manual-review',1)", [])
            .unwrap();
        capture(&db, "A", 8, "这个项目以后统一使用 Bun").unwrap();
        assert!(entries(&db, Some("A")).unwrap().is_empty());
        let pending = entries(&db, None).unwrap();
        assert_eq!(pending.len(), 1);
        db.execute("DELETE FROM memory_auto", []).unwrap();
        capture(&db, "A", 9, "这个项目以后统一使用 Bun").unwrap();
        assert!(entries(&db, Some("A")).unwrap().is_empty());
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
        db.execute("UPDATE memory_review SET checked=0", [])
            .unwrap();
        save_live(&db, "A", 2, "记住：使用 Bun").unwrap();
        assert_eq!(entries(&db, Some("A")).unwrap().len(), 2);
    }
}

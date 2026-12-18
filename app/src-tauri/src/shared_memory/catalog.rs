use super::*;
use rusqlite::OptionalExtension;

// 老版本也会写同一份数据库。触发器只登记待索引条目，分词由 Rust 在事务内完成。
pub(super) fn init(db: &Connection) -> rusqlite::Result<()> {
    let tx = db.unchecked_transaction()?;
    tx.execute_batch("
    CREATE TABLE IF NOT EXISTS memory_meta(
        id INTEGER PRIMARY KEY, kind TEXT NOT NULL DEFAULT 'fact', topic TEXT NOT NULL DEFAULT '',
        keywords TEXT NOT NULL DEFAULT '', version INTEGER NOT NULL DEFAULT 1,
        previous INTEGER, predecessor_version INTEGER, conflict INTEGER NOT NULL DEFAULT 0,
        source TEXT NOT NULL DEFAULT 'legacy');
    CREATE INDEX IF NOT EXISTS memory_by_topic ON memory_meta(topic);
    CREATE TABLE IF NOT EXISTS memory_feedback(memory INTEGER,session INTEGER,reaction TEXT,PRIMARY KEY(memory,session));
    CREATE TABLE IF NOT EXISTS memory_sources(memory INTEGER,session INTEGER,digest BLOB,PRIMARY KEY(memory,session,digest));
    CREATE TABLE IF NOT EXISTS memory_cleanup(memory INTEGER PRIMARY KEY,other INTEGER,reason TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS memory_keep(memory INTEGER,other INTEGER, PRIMARY KEY(memory,other));
    CREATE TABLE IF NOT EXISTS memory_audit(scope TEXT PRIMARY KEY,signature BLOB NOT NULL);
    CREATE TRIGGER IF NOT EXISTS keep_edit AFTER UPDATE OF body ON memories WHEN NEW.body IS NOT OLD.body BEGIN
        DELETE FROM memory_keep WHERE memory=NEW.id OR other=NEW.id;
    END;
    CREATE TRIGGER IF NOT EXISTS cleanup_edit AFTER UPDATE OF body ON memories BEGIN
        DELETE FROM memory_cleanup WHERE memory=NEW.id OR other=NEW.id;
    END;
    CREATE TRIGGER IF NOT EXISTS cleanup_archive AFTER INSERT ON memory_archive BEGIN
        DELETE FROM memory_cleanup WHERE memory=NEW.id OR other=NEW.id;
    END;
    CREATE TABLE IF NOT EXISTS memory_completed(id INTEGER PRIMARY KEY);
    CREATE TABLE IF NOT EXISTS memory_workspace_scan(hub TEXT PRIMARY KEY,cursor INTEGER);
    CREATE TABLE IF NOT EXISTS memory_dirty(id INTEGER PRIMARY KEY);
    CREATE VIRTUAL TABLE IF NOT EXISTS memory_fts USING fts5(topic,body,aliases);
    INSERT INTO memory_fts(memory_fts,rank) SELECT 'secure-delete',1 WHERE NOT EXISTS(SELECT 1 FROM memory_fts_config WHERE k='secure-delete');
    CREATE TRIGGER IF NOT EXISTS memory_created AFTER INSERT ON memories WHEN NEW.body IS NOT NULL BEGIN
        INSERT OR IGNORE INTO memory_meta(id) VALUES(NEW.id);
        INSERT OR IGNORE INTO memory_dirty VALUES(NEW.id);
    END;
    CREATE TRIGGER IF NOT EXISTS memory_changed AFTER UPDATE OF body ON memories BEGIN
        INSERT OR IGNORE INTO memory_meta(id) VALUES(NEW.id);
        INSERT OR IGNORE INTO memory_dirty VALUES(NEW.id);
        DELETE FROM memory_fts WHERE rowid=NEW.id;
        UPDATE memory_meta SET keywords='',topic='' WHERE id=NEW.id AND NEW.body IS NULL;
    END;
    CREATE TRIGGER IF NOT EXISTS memory_tags AFTER UPDATE OF topic,keywords ON memory_meta BEGIN
        INSERT OR IGNORE INTO memory_dirty VALUES(NEW.id);
    END;
    INSERT OR IGNORE INTO memory_dirty SELECT id FROM memories WHERE body IS NOT NULL AND id NOT IN (SELECT id FROM memory_meta);
    INSERT OR IGNORE INTO memory_meta(id) SELECT id FROM memory_dirty;
    ")?;
    let legacy = tx
        .prepare(
            "SELECT id,body FROM memories JOIN memory_meta USING(id)
        WHERE source='legacy' AND body IS NOT NULL AND id IN memory_dirty",
        )?
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, body) in legacy {
        let (kind, topic) = classification(&body);
        tx.execute(
            "UPDATE memory_meta SET kind=?,topic=? WHERE id=?",
            params![kind, topic, id],
        )?;
    }
    search::refresh(&tx)?;
    tx.commit()
}

pub(super) fn classification(text: &str) -> (&'static str, &'static str) {
    if let Some(pref) = upkeep::preference(text) {
        return (
            "preference",
            if pref.contains("文回复") {
                "reply.language"
            } else {
                "reply.style"
            },
        );
    }
    if ["项目统一使用 ", "项目默认使用 "].iter().any(|prefix| {
        text.strip_prefix(prefix)
            .is_some_and(|name| matches!(name, "npm" | "pnpm" | "Bun" | "Yarn"))
    }) {
        return ("decision", "project.package-manager");
    }
    ("fact", "")
}

pub(super) fn current(
    db: &Connection,
    scope: &str,
    topic: &str,
    except: i64,
) -> rusqlite::Result<Option<(i64, i64)>> {
    if topic.is_empty() {
        return Ok(None);
    }
    db.query_row("SELECT id,version FROM memories JOIN memory_meta USING(id)
        WHERE scope=? AND topic=? AND id<>? AND body IS NOT NULL AND id NOT IN pending_memory AND id NOT IN memory_archive
        ORDER BY id DESC LIMIT 1",params![scope,topic,except],|r|Ok((r.get(0)?,r.get(1)?))).optional()
}

pub(super) fn link(
    db: &Connection,
    id: i64,
    prior: (i64, i64),
    pending: bool,
) -> rusqlite::Result<()> {
    db.execute("UPDATE memory_meta SET previous=?1,predecessor_version=?2,version=max(version,?2+1),conflict=?3 WHERE id=?4",
        params![prior.0,prior.1,pending,id])?;
    if !pending {
        db.execute("INSERT OR IGNORE INTO memory_archive VALUES(?)", [prior.0])?;
    }
    Ok(())
}

pub(super) fn capture(
    db: &Connection,
    scope: &str,
    text: &str,
    source: &str,
) -> rusqlite::Result<()> {
    let (kind, topic) = classification(text);
    let (id, pending): (i64, bool) = db.query_row(
        "SELECT id,id IN pending_memory FROM memories WHERE scope=? AND body=?",
        params![scope, text],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    db.execute(
        "UPDATE memory_meta SET kind=?1,topic=?2,source=?3 WHERE id=?4 AND source='legacy'",
        params![kind, topic, source, id],
    )?;
    if !pending {
        db.execute("DELETE FROM memory_archive WHERE id=?", [id])?;
    }
    if let Some(previous) = current(db, scope, topic, id)? {
        link(db, id, previous, pending)?;
    }
    Ok(())
}

pub(super) fn approve(
    db: &Connection,
    id: i64,
    scope: &str,
    text: &str,
    edited: bool,
) -> rusqlite::Result<()> {
    let (parent,expected,topic,pending):(Option<i64>,Option<i64>,String,bool)=db.query_row(
        "SELECT previous,predecessor_version,topic,id IN pending_memory FROM memory_meta WHERE id=?",[id],
        |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
    if pending {
        if let Some(old) = parent.zip(expected) {
            let valid:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM memory_meta JOIN memories USING(id)
                WHERE id=? AND version=? AND scope=? AND body IS NOT NULL AND id NOT IN memory_archive AND id NOT IN pending_memory)",
                params![old.0,old.1,scope],|r|r.get(0))?;
            if !valid {
                return Err(rusqlite::Error::InvalidQuery);
            }
            link(db, id, old, false)?;
        }
    }
    if let Some(previous) = current(db, scope, &topic, id)? {
        link(db, id, previous, false)?;
    }
    db.execute(
        "UPDATE memory_meta SET version=version+?1,conflict=0,source='approved',
        keywords=CASE WHEN ?1 THEN '' ELSE keywords END WHERE id=?2",
        params![edited, id],
    )?;
    if pending
        && db.query_row("SELECT ? IN memory_completed", [id], |r| {
            r.get::<_, bool>(0)
        })?
    {
        db.execute("INSERT OR IGNORE INTO memory_archive VALUES(?)", [id])?;
    }
    upkeep::supersede(db, scope, text)
}

pub(super) fn erase(db: &Connection, id: i64) -> rusqlite::Result<()> {
    db.execute("DELETE FROM memory_completed WHERE id=?", [id])?;
    db.execute("DELETE FROM memory_feedback WHERE memory=?", [id])?;
    db.execute("DELETE FROM pending_memory WHERE id=?", [id])?;
    db.execute("DELETE FROM memory_archive WHERE id=?", [id])?;
    db.execute(
        "UPDATE memory_meta SET previous=NULL,predecessor_version=NULL,conflict=0 WHERE previous=?",
        [id],
    )?;
    Ok(())
}

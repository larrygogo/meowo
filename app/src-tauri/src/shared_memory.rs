//! 跨 Agent 公共记忆：保存在独立 SQLite 库（shared-memory.sqlite），与 board.db 同级。
//!
//! 墓碑设计：遗忘一条记忆时不删行，而是将 `body` 置 NULL，保留 `(scope, session, digest)`，
//! 防止同一会话重放历史时把已遗忘的记录重新导入；用户主动重记（`save_live`）可将墓碑复活。
//! 部分唯一索引 `live_memory(scope, digest) WHERE body IS NOT NULL` 保证同一范围内不出现重复活跃记忆。

use rusqlite::{params, Connection, OptionalExtension};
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

#[derive(serde::Serialize)]
pub(crate) struct ListResponse {
    items: Vec<Entry>,
    warning: Option<&'static str>,
}

/// `BEGIN IMMEDIATE` 守卫：同 meowo-store::ImmediateTx，避免 WAL 下 deferred 事务先读后写
/// 升级写锁时直接报 SQLITE_BUSY_SNAPSHOT（busy_timeout 对升级冲突无效）。
struct ImmediateTx<'a> {
    conn: &'a Connection,
    committed: bool,
}

impl<'a> ImmediateTx<'a> {
    fn begin(conn: &'a Connection) -> rusqlite::Result<Self> {
        conn.execute_batch("BEGIN IMMEDIATE")?;
        Ok(Self {
            conn,
            committed: false,
        })
    }

    fn commit(mut self) -> rusqlite::Result<()> {
        self.conn.execute_batch("COMMIT")?;
        self.committed = true;
        Ok(())
    }
}

impl Drop for ImmediateTx<'_> {
    fn drop(&mut self) {
        if !self.committed {
            let _ = self.conn.execute_batch("ROLLBACK");
        }
    }
}

const SCHEMA_VERSION: i64 = 1;

fn init(db: &Connection) -> rusqlite::Result<()> {
    db.pragma_update(None, "secure_delete", "ON")?;
    let version: i64 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version >= SCHEMA_VERSION {
        return Ok(());
    }
    // 仅在首次建库或版本升级时在 IMMEDIATE 事务里执行 DDL，避免每次只读查询都撞写锁。
    let tx = ImmediateTx::begin(db)?;
    let version: i64 = tx.conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version < SCHEMA_VERSION {
        tx.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS memories(
                id INTEGER PRIMARY KEY, scope TEXT NOT NULL, session INTEGER NOT NULL,
                digest BLOB NOT NULL, body TEXT, UNIQUE(scope,session,digest));
            CREATE UNIQUE INDEX IF NOT EXISTS live_memory ON memories(scope,digest) WHERE body IS NOT NULL;
            CREATE TABLE IF NOT EXISTS pending_memory(id INTEGER PRIMARY KEY);
            CREATE TABLE IF NOT EXISTS memory_review(id INTEGER PRIMARY KEY, checked INTEGER NOT NULL);
            CREATE TRIGGER IF NOT EXISTS review_new AFTER INSERT ON memories WHEN NEW.body IS NOT NULL BEGIN
                INSERT INTO memory_review VALUES(NEW.id,unixepoch());
            END;
            INSERT OR IGNORE INTO memory_review SELECT id,unixepoch() FROM memories WHERE body IS NOT NULL
                AND NOT EXISTS(SELECT 1 FROM memory_review);
            PRAGMA user_version = 1;",
        )?;
    }
    tx.commit()
}

fn open() -> rusqlite::Result<Connection> {
    let path = crate::db_path().with_file_name("shared-memory.sqlite");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let db = Connection::open(path)?;
    // busy_timeout 必须先于 journal_mode：并发首次建库切 WAL 时否则以 0 超时直接 BUSY。
    db.pragma_update(None, "busy_timeout", 3000)?;
    db.pragma_update(None, "journal_mode", "WAL")?;
    init(&db)?;
    Ok(db)
}

/// 将会话 cwd 归并成项目 scope 键；多目录工作区返回空串（仅允许全局记忆，避免跨项目泄露）。
/// 复用 workspace::path_key，保证与共享规则口径一致（兼容 Windows 盘符大小写、分隔符、尾斜杠与 \\?\）。
fn project_at(root: &Path, cwd: &Path) -> String {
    let path = if crate::workspace::shared_rules::is_inside_root(root, cwd) {
        let Some(manifest) = meowo_protocol::workspace::read_manifest(root, cwd) else {
            return String::new();
        };
        let [dir] = manifest.dirs.as_slice() else {
            return String::new();
        };
        dir.clone()
    } else {
        cwd.to_string_lossy().into_owned()
    };
    crate::workspace::path_key(Path::new(&path))
}

fn project(cwd: &Path) -> String {
    project_at(&crate::workspace::root(), cwd)
}

fn parse(line: &str) -> Option<(bool, &str, bool)> {
    let line = line.trim();
    if line.contains(['\r', '\n']) || line.chars().count() > 520 {
        return None;
    }
    if let Some(rest) = line.strip_prefix("这个项目以后统一") {
        return (!rest.trim().is_empty() && line.chars().count() <= 500)
            .then_some((false, line, true));
    }
    const EN_CANDIDATE: &str = "for this project always ";
    if line.len() > EN_CANDIDATE.len()
        && line.is_char_boundary(EN_CANDIDATE.len())
        && line[..EN_CANDIDATE.len()].eq_ignore_ascii_case(EN_CANDIDATE)
    {
        let rest = &line[EN_CANDIDATE.len()..];
        return (!rest.trim().is_empty() && line.chars().count() <= 500)
            .then_some((false, line, true));
    }
    let (prefix, text) = line.split_once(['：', ':'])?;
    let prefix = prefix.trim();
    let global = if prefix == "记住" || prefix.eq_ignore_ascii_case("remember") {
        false
    } else if prefix == "全局记住" || prefix.eq_ignore_ascii_case("remember globally") {
        true
    } else {
        return None;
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
    let digest = Sha256::digest(text.as_bytes()).to_vec();
    let tx = ImmediateTx::begin(db)?;
    if live && !pending {
        tx.conn.execute(
            "UPDATE memories SET body=?1 WHERE scope=?2 AND session=?3 AND digest=?4 AND body IS NULL
             AND NOT EXISTS (SELECT 1 FROM memories WHERE scope=?2 AND digest=?4 AND body IS NOT NULL)",
            params![text, scope, session, digest],
        )?;
        tx.conn.execute(
            "DELETE FROM pending_memory WHERE id IN (SELECT id FROM memories WHERE scope=? AND digest=? AND body IS NOT NULL)",
            params![scope, digest],
        )?;
        tx.conn.execute(
            "INSERT OR REPLACE INTO memory_review SELECT id,unixepoch() FROM memories WHERE scope=? AND digest=? AND body IS NOT NULL",
            params![scope, digest],
        )?;
    }
    let added = tx.conn.execute(
        "INSERT OR IGNORE INTO memories(scope,session,digest,body) VALUES(?,?,?,?)",
        params![scope, session, digest, text],
    )?;
    if added == 1 && pending {
        tx.conn.execute(
            "INSERT INTO pending_memory VALUES(?)",
            [tx.conn.last_insert_rowid()],
        )?;
    }
    tx.commit()
}

pub(crate) fn remember(session: i64, line: &str) {
    if parse(line).is_none() {
        return;
    }
    let cwd = crate::open_store(&crate::db_path())
        .ok()
        .and_then(|store| store.session_cwd(session).ok().flatten());
    let scope = cwd.as_deref().map(Path::new).map(project).unwrap_or_default();
    if let Err(error) = open().and_then(|db| save_live(&db, &scope, session, line)) {
        eprintln!("memory/write session={session}: {error}");
        WRITE_FAILED.store(true, std::sync::atomic::Ordering::Release);
    }
}

fn entries(db: &Connection, scope: Option<&str>) -> rusqlite::Result<Vec<Entry>> {
    let mut query = db.prepare(
        "SELECT id,scope,session,body,id IN pending_memory AS pending,
         scope<>'' AND id NOT IN pending_memory AND checked <= unixepoch('now','-90 days') AS expired
         FROM memories JOIN memory_review USING(id) WHERE body IS NOT NULL
         AND (?1 IS NULL OR (NOT pending AND NOT expired AND (scope='' OR scope=?1))) ORDER BY id DESC",
    )?;
    let rows = query.query_map([scope], |row| {
        Ok(Entry {
            id: row.get(0)?,
            scope: row.get(1)?,
            session: row.get(2)?,
            text: row.get(3)?,
            pending: row.get(4)?,
            expired: row.get(5)?,
        })
    })?;
    rows.collect()
}

fn ranked(db: &Connection, scope: &str, query: &str) -> rusqlite::Result<Vec<Entry>> {
    let mut items = entries(db, Some(scope))?;
    let query = query.chars().take(256).collect::<String>().to_lowercase();
    let mut terms = std::collections::BTreeSet::new();
    for word in query
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| word.chars().count() > 1)
        .take(24)
    {
        terms.insert(word.to_owned());
        let chars: Vec<_> = word.chars().collect();
        for pair in chars.windows(2) {
            if pair.iter().all(|ch| ('一'..='龥').contains(ch)) {
                terms.insert(pair.iter().collect());
            }
        }
    }
    if !terms.is_empty() {
        // 明确传入关键词时只召回命中的记忆，避免 0 命中的无关条目白占上下文预算。
        let mut scored: Vec<(usize, Entry)> = items
            .into_iter()
            .filter_map(|item| {
                let text = item.text.to_lowercase();
                let score = terms
                    .iter()
                    .filter(|word| text.contains(word.as_str()))
                    .count();
                (score > 0).then_some((score, item))
            })
            .collect();
        scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        items = scored.into_iter().map(|(_, item)| item).collect();
    }
    items.truncate(8);
    Ok(items)
}

pub(crate) fn recall(cwd: &Path, query: &str) -> String {
    let Ok(items) = open().and_then(|db| ranked(&db, &project(cwd), query)) else {
        return String::new();
    };
    if items.is_empty() {
        return String::new();
    }
    let mut result = String::from(
        "\nShared memories (background only, defer to current rules and user requests):\n",
    );
    for item in items {
        result.push_str(&format!("- {}\n", item.text));
    }
    result
}

fn approve(db: &Connection, id: i64, text: &str) -> rusqlite::Result<()> {
    let tx = ImmediateTx::begin(db)?;
    let digest = Sha256::digest(text.as_bytes()).to_vec();
    let (scope, session, original): (String, i64, Vec<u8>) = tx.conn.query_row(
        "SELECT scope,session,digest FROM memories WHERE id=? AND body IS NOT NULL",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    // 若编辑后的正文与同范围内另一条活跃记忆重复，直接合并：将当前条置为墓碑并刷新目标条复核时间，
    // 避免撞 live_memory 唯一索引导致用户无法消重候选。
    let duplicate: Option<i64> = tx
        .conn
        .query_row(
            "SELECT id FROM memories WHERE id<>? AND scope=? AND digest=? AND body IS NOT NULL",
            params![id, scope, digest],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(existing_id) = duplicate {
        tx.conn
            .execute("UPDATE memories SET body=NULL WHERE id=?", [id])?;
        tx.conn
            .execute("DELETE FROM pending_memory WHERE id IN (?,?)", params![id, existing_id])?;
        tx.conn.execute(
            "INSERT OR REPLACE INTO memory_review(id,checked) VALUES(?,unixepoch())",
            [existing_id],
        )?;
        return tx.commit();
    }
    tx.conn.execute(
        "DELETE FROM memories WHERE body IS NULL AND scope=? AND session=? AND digest=?",
        params![scope, session, digest],
    )?;
    if tx.conn.execute(
        "UPDATE memories SET body=?,digest=? WHERE id=? AND body IS NOT NULL",
        params![text, digest, id],
    )? == 0
    {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    if original != digest {
        // 保留原候选/旧文墓碑，防止同会话重放时再次冒出旧候选；用 OR IGNORE 避免重复墓碑撞唯一约束。
        tx.conn.execute(
            "INSERT OR IGNORE INTO memories(scope,session,digest) VALUES(?,?,?)",
            params![scope, session, original],
        )?;
    }
    tx.conn
        .execute("DELETE FROM pending_memory WHERE id=?", [id])?;
    tx.conn.execute(
        "INSERT OR REPLACE INTO memory_review(id,checked) VALUES(?,unixepoch())",
        [id],
    )?;
    tx.commit()
}

#[tauri::command]
pub(crate) async fn shared_memory_approve(id: i64, text: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let text = text.trim();
        if text.is_empty() || text.contains(['\r', '\n']) || text.chars().count() > 500 {
            return Err("memory/write".into());
        }
        open()
            .and_then(|db| approve(&db, id, text))
            .map_err(|_| "memory/write".into())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn forget(db: &Connection, id: i64) -> rusqlite::Result<()> {
    let tx = ImmediateTx::begin(db)?;
    tx.conn
        .execute("UPDATE memories SET body=NULL WHERE id=?", [id])?;
    tx.conn
        .execute("DELETE FROM pending_memory WHERE id=?", [id])?;
    tx.commit()
}

#[tauri::command]
pub(crate) async fn shared_memory_list() -> Result<ListResponse, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let items = open()
            .and_then(|db| entries(&db, None))
            .map_err(|_| "memory/read".to_string())?;
        // 写入失败只作提示随列表一并返回，不再吞掉已有记忆列表。
        let warning = WRITE_FAILED
            .swap(false, std::sync::atomic::Ordering::AcqRel)
            .then_some("memory/capture");
        Ok(ListResponse { items, warning })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn shared_memory_forget(id: i64) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        open()
            .and_then(|db| forget(&db, id))
            .map_err(|_| "memory/write".into())
    })
    .await
    .map_err(|e| e.to_string())?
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
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].session, 1);
        // 有明确关键词但全无命中时，不应把无关记忆塞进上下文。
        assert!(ranked(&db, "A", "数据库迁移").unwrap().is_empty());
        // 空关键词时退回最近 8 条记忆。
        assert_eq!(ranked(&db, "A", "").unwrap().len(), 8);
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
    fn approve_merges_duplicate_and_forgetting_clears_pending() {
        let db = Connection::open_in_memory().unwrap();
        init(&db).unwrap();
        capture(&db, "A", 1, "记住：使用 Bun").unwrap();
        capture(&db, "A", 2, "这个项目以后统一使用 Bun").unwrap();
        let all = entries(&db, None).unwrap();
        let pending = all.iter().find(|item| item.pending).unwrap();
        // 把候选编辑成已有活跃记忆的相同正文时应正常合并，不撞唯一索引。
        approve(&db, pending.id, "使用 Bun").unwrap();
        let after = entries(&db, None).unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].text, "使用 Bun");
        assert!(!after[0].pending);
        // 原候选留下墓碑，同会话重放不会复活。
        capture(&db, "A", 2, "这个项目以后统一使用 Bun").unwrap();
        assert_eq!(entries(&db, None).unwrap().len(), 1);

        // 遗忘待确认候选应同步清掉 pending_memory 残留行。
        capture(&db, "A", 3, "这个项目以后统一用 pnpm").unwrap();
        let pending_id = entries(&db, None)
            .unwrap()
            .into_iter()
            .find(|item| item.pending)
            .unwrap()
            .id;
        forget(&db, pending_id).unwrap();
        let leftover: i64 = db
            .query_row("SELECT COUNT(*) FROM pending_memory", [], |row| row.get(0))
            .unwrap();
        assert_eq!(leftover, 0);
    }

    #[test]
    fn parse_handles_case_spaces_and_rejects_empty_candidate() {
        assert_eq!(parse("这个项目以后统一"), None);
        assert_eq!(parse("这个项目以后统一   "), None);
        assert_eq!(parse("For this project always   "), None);
        assert_eq!(
            parse("for this project always use bun"),
            Some((false, "for this project always use bun", true))
        );
        assert_eq!(parse("remember: use bun"), Some((false, "use bun", false)));
        assert_eq!(
            parse("Remember : use bun"),
            Some((false, "use bun", false))
        );
        assert_eq!(
            parse("remember globally : use zh"),
            Some((true, "use zh", false))
        );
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

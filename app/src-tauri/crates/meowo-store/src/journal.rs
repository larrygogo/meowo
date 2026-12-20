//! 对话日志库：对话模式会话的内容（消息、工具调用、改动、状态、回合）。
//!
//! 单独的库文件（`~/.meowo/chat-journal.db`），不进主库 board.db：流式文本写得频繁，不和
//! hook 抢主库的锁；主库的 user_version 也不用动，和它共库的安装版不受影响。取自 Orca 独立的
//! agent-session-domain.db（MIT）。
//!
//! 本层只存 JSON 文本，不认条目结构；结构定义在 meowo-protocol 的 `journal` 模块。
//! 每条会话一个单调递增的游标：每写一条（新增或更新）游标加一，记在这条的 `seq` 上；
//! `ord` 是首次写入时的游标，之后不变，决定显示顺序。

use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};

use crate::StoreError;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS journal_sessions (
    session_id INTEGER PRIMARY KEY,
    cursor INTEGER NOT NULL DEFAULT 0,
    imported_at INTEGER,
    import_source TEXT
);
CREATE TABLE IF NOT EXISTS journal_items (
    session_id INTEGER NOT NULL,
    item_id TEXT NOT NULL,
    ord INTEGER NOT NULL,
    seq INTEGER NOT NULL,
    kind TEXT NOT NULL,
    turn_id TEXT,
    body TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (session_id, item_id)
);
CREATE INDEX IF NOT EXISTS ix_journal_items_seq ON journal_items(session_id, seq);
CREATE INDEX IF NOT EXISTS ix_journal_items_ord ON journal_items(session_id, ord);
";

/// 2：加 (session_id, ord) 索引，长会话首开按显示顺序只取尾部一页（6.14）。建表语句全是 IF NOT EXISTS，
/// 旧库重跑一遍只补上索引。
const USER_VERSION: i64 = 2;

/// 要写入的一条。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalWrite {
    pub item_id: String,
    pub kind: String,
    pub turn_id: Option<String>,
    pub body: String,
    pub at: i64,
}

/// 库里的一条。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalRow {
    pub item_id: String,
    pub ord: i64,
    pub seq: i64,
    pub kind: String,
    pub turn_id: Option<String>,
    pub body: String,
    pub created_at: i64,
    pub updated_at: i64,
}

pub struct JournalStore {
    conn: Connection,
}

impl JournalStore {
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self, StoreError> {
        if let Some(parent) = path.as_ref().parent() {
            std::fs::create_dir_all(parent).ok();
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "busy_timeout", 3000)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        // 日志丢最后几十毫秒可以接受（宿主还有内存里的当前状态），换写入不等 fsync。
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        Self::init(&conn)?;
        Ok(Self { conn })
    }

    pub fn open_in_memory() -> Result<Self, StoreError> {
        let conn = Connection::open_in_memory()?;
        Self::init(&conn)?;
        Ok(Self { conn })
    }

    fn init(conn: &Connection) -> Result<(), StoreError> {
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap_or(0);
        if version >= USER_VERSION {
            return Ok(());
        }
        conn.execute_batch(SCHEMA)?;
        conn.pragma_update(None, "user_version", USER_VERSION)?;
        Ok(())
    }

    /// 写入一批（新增或按 item_id 更新），一个事务。返回写好的行（带 ord、seq），顺序同输入。
    pub fn write(&self, session_id: i64, writes: &[JournalWrite]) -> Result<Vec<JournalRow>, StoreError> {
        if writes.is_empty() {
            return Ok(Vec::new());
        }
        let tx = crate::store::ImmediateTx::begin(&self.conn)?;
        self.conn.execute(
            "INSERT INTO journal_sessions(session_id, cursor) VALUES (?1, 0) ON CONFLICT(session_id) DO NOTHING",
            params![session_id],
        )?;
        let mut cursor: i64 = self.conn.query_row(
            "SELECT cursor FROM journal_sessions WHERE session_id = ?1",
            params![session_id],
            |r| r.get(0),
        )?;
        let mut out = Vec::with_capacity(writes.len());
        for w in writes {
            cursor += 1;
            self.conn.execute(
                "INSERT INTO journal_items(session_id, item_id, ord, seq, kind, turn_id, body, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?3, ?4, ?5, ?6, ?7, ?7)
                 ON CONFLICT(session_id, item_id) DO UPDATE SET
                   seq = excluded.seq, kind = excluded.kind,
                   turn_id = COALESCE(excluded.turn_id, journal_items.turn_id),
                   body = excluded.body, updated_at = excluded.updated_at",
                params![session_id, w.item_id, cursor, w.kind, w.turn_id, w.body, w.at],
            )?;
            out.push(self.row(session_id, &w.item_id)?);
        }
        self.conn.execute(
            "UPDATE journal_sessions SET cursor = ?2 WHERE session_id = ?1",
            params![session_id, cursor],
        )?;
        tx.commit()?;
        Ok(out)
    }

    /// 把一批条目排到现有条目前面（导入旧会话时，导入前已经有新回合写进来）：ord 取在现有最小
    /// ord 之前，seq 照常递增（界面按游标补齐时能收到）。已存在的 item_id 不覆盖。
    pub fn write_before(&self, session_id: i64, writes: &[JournalWrite]) -> Result<(), StoreError> {
        if writes.is_empty() {
            return Ok(());
        }
        let tx = crate::store::ImmediateTx::begin(&self.conn)?;
        self.conn.execute(
            "INSERT INTO journal_sessions(session_id, cursor) VALUES (?1, 0) ON CONFLICT(session_id) DO NOTHING",
            params![session_id],
        )?;
        let mut cursor: i64 = self.conn.query_row(
            "SELECT cursor FROM journal_sessions WHERE session_id = ?1",
            params![session_id],
            |r| r.get(0),
        )?;
        let first: i64 = self.conn.query_row(
            "SELECT COALESCE(MIN(ord), 1) FROM journal_items WHERE session_id = ?1",
            params![session_id],
            |r| r.get(0),
        )?;
        let base = first - writes.len() as i64;
        for (i, w) in writes.iter().enumerate() {
            cursor += 1;
            self.conn.execute(
                "INSERT INTO journal_items(session_id, item_id, ord, seq, kind, turn_id, body, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)
                 ON CONFLICT(session_id, item_id) DO NOTHING",
                params![session_id, w.item_id, base + i as i64, cursor, w.kind, w.turn_id, w.body, w.at],
            )?;
        }
        self.conn.execute(
            "UPDATE journal_sessions SET cursor = ?2 WHERE session_id = ?1",
            params![session_id, cursor],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// 按会话内的条目主键取一条，供分页时补回越过窗口的活动任务。
    pub fn row(&self, session_id: i64, item_id: &str) -> Result<JournalRow, StoreError> {
        Ok(self.conn.query_row(
            "SELECT item_id, ord, seq, kind, turn_id, body, created_at, updated_at
             FROM journal_items WHERE session_id = ?1 AND item_id = ?2",
            params![session_id, item_id],
            read_row,
        )?)
    }

    /// 当前游标；这条会话还没写过是 0。
    pub fn cursor(&self, session_id: i64) -> Result<i64, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT cursor FROM journal_sessions WHERE session_id = ?1",
                params![session_id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0))
    }

    /// 全部条目，按显示顺序。
    pub fn all(&self, session_id: i64) -> Result<Vec<JournalRow>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT item_id, ord, seq, kind, turn_id, body, created_at, updated_at
             FROM journal_items WHERE session_id = ?1 ORDER BY ord",
        )?;
        let rows = stmt.query_map(params![session_id], read_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// 显示顺序上 `before`（不含）之前的最后 `limit` 条，按显示顺序；`before` 为 None 从末尾取。
    /// 第二个值：这一页前面还有没有。长会话首开只读尾部一页，往上翻再读前一页（6.14）。
    pub fn page(&self, session_id: i64, before: Option<i64>, limit: usize) -> Result<(Vec<JournalRow>, bool), StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT item_id, ord, seq, kind, turn_id, body, created_at, updated_at
             FROM journal_items WHERE session_id = ?1 AND ord < ?2 ORDER BY ord DESC LIMIT ?3",
        )?;
        let take = i64::try_from(limit).unwrap_or(i64::MAX - 1) + 1;
        let rows = stmt.query_map(params![session_id, before.unwrap_or(i64::MAX), take], read_row)?;
        let mut rows = rows.collect::<Result<Vec<_>, _>>()?;
        let more = rows.len() > limit;
        rows.truncate(limit);
        rows.reverse();
        Ok((rows, more))
    }

    /// 显示顺序上从 `floor`（含）起的全部条目，以及前面还有没有。界面已经往上翻到 `floor` 时整份重发用。
    pub fn from_ord(&self, session_id: i64, floor: i64) -> Result<(Vec<JournalRow>, bool), StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT item_id, ord, seq, kind, turn_id, body, created_at, updated_at
             FROM journal_items WHERE session_id = ?1 AND ord >= ?2 ORDER BY ord",
        )?;
        let rows = stmt.query_map(params![session_id, floor], read_row)?.collect::<Result<Vec<_>, _>>()?;
        let more: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM journal_items WHERE session_id = ?1 AND ord < ?2)",
            params![session_id, floor],
            |r| r.get(0),
        )?;
        Ok((rows, more))
    }

    /// 显示顺序在 `before_ord`（不含）之前的全部回合行（`kind = 'turn'`），按显示顺序。
    /// 长回合超过首屏分页时，用于补回被裁在前面页面里的回合起点（在跑状态、开始时刻，2026-12-17）。
    pub fn turns_before(&self, session_id: i64, before_ord: i64) -> Result<Vec<JournalRow>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT item_id, ord, seq, kind, turn_id, body, created_at, updated_at
             FROM journal_items WHERE session_id = ?1 AND kind = 'turn' AND ord < ?2 ORDER BY ord",
        )?;
        let rows = stmt.query_map(params![session_id, before_ord], read_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// 这条会话用户说的第一句（对话窗起标题时判断库里标题是不是还停在首句）。
    pub fn first_user_text(&self, session_id: i64) -> Result<Option<String>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT body FROM journal_items WHERE session_id = ?1 AND kind = 'message' ORDER BY ord",
        )?;
        let mut rows = stmt.query(params![session_id])?;
        while let Some(row) = rows.next()? {
            let body: String = row.get(0)?;
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) else { continue };
            if v["role"] == "user" {
                return Ok(v["text"].as_str().map(str::to_string));
            }
        }
        Ok(None)
    }

    /// 游标之后改动过的条目，按改动顺序。
    pub fn since(&self, session_id: i64, cursor: i64) -> Result<Vec<JournalRow>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT item_id, ord, seq, kind, turn_id, body, created_at, updated_at
             FROM journal_items WHERE session_id = ?1 AND seq > ?2 ORDER BY seq",
        )?;
        let rows = stmt.query_map(params![session_id, cursor], read_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// 所有会话里还标着运行中（或等人作答）的条目（会话 id, 条目）。Meowo 被强退时回合、卡片来不及收尾，
    /// 启动时据此补上。
    /// 条目体是紧凑 JSON，先按文本粗筛，调用方再解析确认。
    pub fn running(&self) -> Result<Vec<(i64, JournalRow)>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT session_id, item_id, ord, seq, kind, turn_id, body, created_at, updated_at
             FROM journal_items WHERE body LIKE '%\"state\":\"running\"%' OR body LIKE '%\"state\":\"pending\"%'
             ORDER BY session_id, ord",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                JournalRow {
                    item_id: r.get(1)?,
                    ord: r.get(2)?,
                    seq: r.get(3)?,
                    kind: r.get(4)?,
                    turn_id: r.get(5)?,
                    body: r.get(6)?,
                    created_at: r.get(7)?,
                    updated_at: r.get(8)?,
                },
            ))
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// 这条会话有没有日志（写过任何一条，或导入过，哪怕导入时是空的）。
    pub fn has_session(&self, session_id: i64) -> Result<bool, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM journal_sessions WHERE session_id = ?1",
                params![session_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// 记下这条会话从 CLI 的会话文件导入过（`source` 写来源路径）。
    pub fn mark_imported(&self, session_id: i64, source: &str, at: i64) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO journal_sessions(session_id, cursor, imported_at, import_source) VALUES (?1, 0, ?2, ?3)
             ON CONFLICT(session_id) DO UPDATE SET imported_at = ?2, import_source = ?3",
            params![session_id, at, source],
        )?;
        Ok(())
    }

    pub fn imported(&self, session_id: i64) -> Result<bool, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT imported_at IS NOT NULL FROM journal_sessions WHERE session_id = ?1",
                params![session_id],
                |r| r.get::<_, bool>(0),
            )
            .optional()?
            .unwrap_or(false))
    }
}

fn read_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<JournalRow> {
    Ok(JournalRow {
        item_id: r.get(0)?,
        ord: r.get(1)?,
        seq: r.get(2)?,
        kind: r.get(3)?,
        turn_id: r.get(4)?,
        body: r.get(5)?,
        created_at: r.get(6)?,
        updated_at: r.get(7)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_walk_back_in_display_order() {
        let store = JournalStore::open_in_memory().unwrap();
        let writes: Vec<JournalWrite> = (0..5)
            .map(|i| JournalWrite { item_id: format!("i{i}"), kind: "message".into(), turn_id: None, body: "{}".into(), at: i })
            .collect();
        store.write(7, &writes).unwrap();
        let ids = |rows: &[JournalRow]| rows.iter().map(|r| r.item_id.clone()).collect::<Vec<_>>();
        let (tail, more) = store.page(7, None, 2).unwrap();
        assert_eq!((ids(&tail), more), (vec!["i3".to_string(), "i4".to_string()], true));
        let (prev, more) = store.page(7, Some(tail[0].ord), 2).unwrap();
        assert_eq!((ids(&prev), more), (vec!["i1".to_string(), "i2".to_string()], true));
        let (first, more) = store.page(7, Some(prev[0].ord), 2).unwrap();
        assert_eq!((ids(&first), more), (vec!["i0".to_string()], false));
        let (from, more) = store.from_ord(7, prev[0].ord).unwrap();
        assert_eq!((ids(&from), more), (vec!["i1".into(), "i2".into(), "i3".into(), "i4".into()], true));
        // 整页正好取完：前面没有了
        assert!(!store.page(7, None, 5).unwrap().1);
    }

    #[test]
    fn turns_before_returns_only_turn_rows_before_floor() {
        let store = JournalStore::open_in_memory().unwrap();
        let row = |id: &str, kind: &str, turn: &str, at: i64| JournalWrite {
            item_id: id.into(), kind: kind.into(), turn_id: Some(turn.into()), body: "{}".into(), at,
        };
        store
            .write(7, &[row("turn:t1", "turn", "t1", 1), row("u1", "message", "t1", 2), row("turn:t2", "turn", "t2", 3), row("a2", "message", "t2", 4)])
            .unwrap();
        let before_a2 = store.turns_before(7, 4).unwrap();
        assert_eq!(before_a2.iter().map(|r| r.item_id.as_str()).collect::<Vec<_>>(), ["turn:t1", "turn:t2"]);
        let before_t2 = store.turns_before(7, 3).unwrap();
        assert_eq!(before_t2.iter().map(|r| r.item_id.as_str()).collect::<Vec<_>>(), ["turn:t1"]);
    }

    #[test]
    fn running_finds_only_items_still_marked_running() {
        let s = JournalStore::open_in_memory().unwrap();
        s.write(1, &[w("a", r#"{"kind":"turn","turnId":"t1","state":"running"}"#, 1), w("b", r#"{"kind":"turn","turnId":"t0","state":"completed"}"#, 2)]).unwrap();
        s.write(2, &[w("c", r#"{"kind":"message","role":"assistant","text":"state running","state":"running"}"#, 3)]).unwrap();
        s.write(2, &[w("d", r#"{"kind":"request","requestId":"r1","state":"pending"}"#, 4), w("e", r#"{"kind":"request","requestId":"r0","state":"resolved"}"#, 5)]).unwrap();
        let got: Vec<(i64, String)> = s.running().unwrap().into_iter().map(|(sid, r)| (sid, r.item_id)).collect();
        assert_eq!(got, vec![(1, "a".to_string()), (2, "c".to_string()), (2, "d".to_string())]);
    }

    fn w(id: &str, body: &str, at: i64) -> JournalWrite {
        JournalWrite { item_id: id.into(), kind: "message".into(), turn_id: Some("t1".into()), body: body.into(), at }
    }

    #[test]
    fn update_keeps_order_and_moves_cursor() {
        let s = JournalStore::open_in_memory().unwrap();
        s.write(1, &[w("a", "1", 10), w("b", "2", 11)]).unwrap();
        let rows = s.write(1, &[w("a", "1+", 12)]).unwrap();
        assert_eq!((rows[0].ord, rows[0].seq), (1, 3));
        assert_eq!(s.cursor(1).unwrap(), 3);
        let all = s.all(1).unwrap();
        assert_eq!(all.iter().map(|r| (r.item_id.as_str(), r.body.as_str())).collect::<Vec<_>>(), [("a", "1+"), ("b", "2")]);
        assert_eq!(all[0].created_at, 10);
        assert_eq!(all[0].updated_at, 12);
        // 游标 2 之后只改过 a。
        assert_eq!(s.since(1, 2).unwrap().iter().map(|r| r.item_id.clone()).collect::<Vec<_>>(), ["a"]);
    }

    #[test]
    fn sessions_are_independent() {
        let s = JournalStore::open_in_memory().unwrap();
        s.write(1, &[w("a", "1", 1)]).unwrap();
        s.write(2, &[w("a", "x", 1)]).unwrap();
        assert_eq!(s.cursor(1).unwrap(), 1);
        assert_eq!(s.all(2).unwrap()[0].body, "x");
        assert!(!s.has_session(3).unwrap());
    }

    #[test]
    fn update_without_turn_keeps_turn() {
        let s = JournalStore::open_in_memory().unwrap();
        s.write(1, &[w("a", "1", 1)]).unwrap();
        let mut again = w("a", "2", 2);
        again.turn_id = None;
        s.write(1, &[again]).unwrap();
        assert_eq!(s.all(1).unwrap()[0].turn_id.as_deref(), Some("t1"));
    }

    #[test]
    fn write_before_goes_ahead_of_live_rows() {
        let s = JournalStore::open_in_memory().unwrap();
        s.write(1, &[w("live", "x", 10)]).unwrap();
        s.write_before(1, &[w("old1", "a", 1), w("old2", "b", 2)]).unwrap();
        let ids: Vec<String> = s.all(1).unwrap().into_iter().map(|r| r.item_id).collect();
        assert_eq!(ids, ["old1", "old2", "live"]);
        assert_eq!(s.cursor(1).unwrap(), 3);
        assert_eq!(s.since(1, 1).unwrap().len(), 2);
    }

    #[test]
    fn import_mark_survives_without_items() {
        let s = JournalStore::open_in_memory().unwrap();
        assert!(!s.imported(5).unwrap());
        s.mark_imported(5, "rollout.jsonl", 9).unwrap();
        assert!(s.imported(5).unwrap());
        assert!(s.has_session(5).unwrap());
        assert_eq!(s.cursor(5).unwrap(), 0);
    }
}

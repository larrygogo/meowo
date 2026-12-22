//! 一条对话先后用过的原生会话。对话里换引擎时会话行不变，只改指新的原生会话；换下来的记在这里：
//! - 切回来时用原来的原生会话接回，只补它没看过的内容（`seen` 之后的日志）；
//! - 旧引擎迟到的上报按原生 id 查到这里就忽略，不会当成一条新会话另建卡片。

use crate::store::ImmediateTx;
use crate::{Store, StoreError};
use rusqlite::{params, OptionalExtension};

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS session_bindings (
    native_id   TEXT PRIMARY KEY,
    session_id  INTEGER NOT NULL,
    provider    TEXT NOT NULL,
    profile     TEXT,
    launch_args TEXT,
    seen        INTEGER NOT NULL,
    left_at     INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS ix_session_bindings_session ON session_bindings(session_id);
";

/// 一个原生会话和它的启动选择。`seen`：换下来时对话日志的游标，之后的内容它没看过。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub native_id: String,
    pub provider: String,
    pub profile: Option<String>,
    pub launch_args: Option<String>,
    pub seen: i64,
}

impl Store {
    /// 在切换事务内调用。只能取回这条对话自己的线程，不能把另一条对话的旧记录挪过来。
    pub(crate) fn reclaim_native(&self, sid: i64, native: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "DELETE FROM session_bindings WHERE native_id = ?1 AND session_id = ?2",
            params![native, sid],
        )?;
        if self.is_retired_native(native)? {
            return Err(StoreError::InvalidInput("settings/session_gone".into()));
        }
        Ok(())
    }

    /// 会话行改指另一个原生会话，原来的记成换下来的。`expected` 是调用方看到的当前原生 id：
    /// 期间被别处换过就拒绝，不覆盖。`seen` 是此刻的日志游标。
    pub fn switch_binding(&self, session_id: i64, expected: &str, next: &Binding, seen: i64, now_ms: i64) -> Result<(), StoreError> {
        let tx = ImmediateTx::begin(&self.conn)?;
        self.exchange(session_id, expected, next, seen, now_ms)?;
        tx.commit()
    }

    /// 打开旧线程失败时，它的账号、原设置和上次读到的位置都不能被失败尝试覆盖。
    pub fn restore_binding(&self, sid: i64, failed: &str, old: &Binding, prior: Option<&Binding>, now_ms: i64) -> Result<(), StoreError> {
        let tx = ImmediateTx::begin(&self.conn)?;
        self.exchange(sid, failed, old, i64::MIN, now_ms)?;
        if let Some(prior) = prior {
            self.conn.execute(
                "UPDATE session_bindings SET profile=?3, launch_args=?4, seen=?5, left_at=?6
                 WHERE session_id=?1 AND native_id=?2 AND provider=?7",
                params![sid, prior.native_id, prior.profile, prior.launch_args, prior.seen, now_ms, prior.provider],
            )?;
        }
        tx.commit()
    }

    fn exchange(&self, session_id: i64, expected: &str, next: &Binding, seen: i64, now_ms: i64) -> Result<(), StoreError> {
        let kept = self.conn.execute(
            "INSERT INTO session_bindings (native_id, session_id, provider, profile, launch_args, seen, left_at)
             SELECT cc_session_id, id, COALESCE(provider, ?5), profile, launch_args, ?3, ?4
             FROM sessions WHERE id = ?1 AND cc_session_id = ?2",
            params![session_id, expected, seen, now_ms, crate::models::DEFAULT_PROVIDER],
        )?;
        if kept != 1 || expected == next.native_id {
            return Err(StoreError::InvalidInput("settings/session_gone".into()));
        }
        self.reclaim_native(session_id, &next.native_id)?;
        self.conn.execute(
            "UPDATE sessions SET cc_session_id = ?2, provider = ?3, profile = ?4, launch_args = ?5 WHERE id = ?1",
            params![session_id, next.native_id, next.provider, next.profile, next.launch_args],
        )?;
        Ok(())
    }

    /// 这条对话在某个引擎上最近用过的原生会话。
    pub fn last_binding(&self, session_id: i64, provider: &str) -> Result<Option<Binding>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT native_id, provider, profile, launch_args, seen FROM session_bindings
                 WHERE session_id = ?1 AND provider = ?2 ORDER BY left_at DESC, rowid DESC LIMIT 1",
                params![session_id, provider],
                |r| {
                    Ok(Binding { native_id: r.get(0)?, provider: r.get(1)?, profile: r.get(2)?, launch_args: r.get(3)?, seen: r.get(4)? })
                },
            )
            .optional()?)
    }

    /// 去掉启动选择里的一项，不动同时被改的其他项。
    pub fn remove_launch_key(&self, session_id: i64, key: &str, native: Option<&str>) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE sessions SET launch_args = json_remove(launch_args, ?2) WHERE id = ?1 AND json_valid(launch_args) AND (?3 IS NULL OR cc_session_id = ?3)",
            params![session_id, format!("$.\"{key}\""), native],
        )?;
        Ok(())
    }

    /// 这条对话换过引擎。
    pub fn has_retired_native(&self, session_id: i64) -> Result<bool, StoreError> {
        Ok(self
            .conn
            .query_row("SELECT 1 FROM session_bindings WHERE session_id = ?1 LIMIT 1", [session_id], |_| Ok(()))
            .optional()?
            .is_some())
    }

    /// 这个原生会话是不是某条对话换下来的。
    pub fn is_retired_native(&self, native_id: &str) -> Result<bool, StoreError> {
        Ok(self
            .conn
            .query_row("SELECT 1 FROM session_bindings WHERE native_id = ?1", [native_id], |_| Ok(()))
            .optional()?
            .is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding(native: &str, provider: &str, args: &str) -> Binding {
        Binding { native_id: native.into(), provider: provider.into(), profile: None, launch_args: Some(args.into()), seen: 0 }
    }

    fn chat() -> (Store, i64) {
        let store = Store::open_in_memory().unwrap();
        let project = store.upsert_project_by_root("C:/p", "p", 1).unwrap();
        let (sid, _) = store.start_session(project, "codex-1", 2).unwrap();
        store.set_session_provider(sid, "codex").unwrap();
        store.set_session_launch_args(sid, r#"{"model":"a"}"#).unwrap();
        (store, sid)
    }

    #[test]
    fn switching_away_and_back_keeps_one_row_and_the_original_thread() {
        let (store, sid) = chat();
        store.switch_binding(sid, "codex-1", &binding("claude-1", "claude", "{}"), 7, 10).unwrap();
        let row = store.session_header(sid).unwrap();
        assert_eq!((row.provider.as_str(), row.cc_session_id.as_str()), ("claude", "claude-1"));
        assert!(store.is_retired_native("codex-1").unwrap() && !store.is_retired_native("claude-1").unwrap());

        let old = store.last_binding(sid, "codex").unwrap().unwrap();
        assert_eq!((old.native_id.as_str(), old.seen, old.launch_args.as_deref()), ("codex-1", 7, Some(r#"{"model":"a"}"#)));
        store.switch_binding(sid, "claude-1", &old, 12, 20).unwrap();
        assert_eq!(store.session_header(sid).unwrap().cc_session_id, "codex-1");
        assert!(!store.is_retired_native("codex-1").unwrap(), "正在用的不能算换下来的");
        assert_eq!(store.last_binding(sid, "claude").unwrap().unwrap().seen, 12);
    }

    #[test]
    fn a_retired_thread_cannot_be_reclaimed_by_a_different_chat() {
        let (store, sid) = chat();
        store.switch_binding(sid, "codex-1", &binding("claude-1", "claude", "{}"), 7, 10).unwrap();
        let project = store.upsert_project_by_root("C:/p", "p", 1).unwrap();
        let (other, _) = store.start_session(project, "other", 11).unwrap();
        let retired = store.last_binding(sid, "codex").unwrap().unwrap();
        assert!(store.switch_binding(other, "other", &retired, 5, 12).is_err());
        assert!(store.rebind_session_id(other, "codex-1").is_err());
        assert!(store.start_session(project, "codex-1", 13).is_err());
        assert_eq!(store.session_header(other).unwrap().cc_session_id, "other");
        assert_eq!(store.last_binding(sid, "codex").unwrap(), Some(retired));
    }

    #[test]
    fn rebind_retires_the_superseded_native_id() {
        let (store, sid) = chat();
        store.rebind_session_id(sid, "codex-2").unwrap();
        assert!(store.is_retired_native("codex-1").unwrap());
        assert!(!store.is_retired_native("codex-2").unwrap());
        store.rebind_session_id(sid, "codex-1").unwrap();
        assert!(!store.is_retired_native("codex-1").unwrap());
        assert!(store.is_retired_native("codex-2").unwrap());
    }

    #[test]
    fn a_switch_based_on_an_old_view_changes_nothing() {
        let (store, sid) = chat();
        assert!(store.switch_binding(sid, "stale", &binding("claude-1", "claude", "{}"), 0, 10).is_err());
        assert_eq!(store.session_header(sid).unwrap().cc_session_id, "codex-1");
        // 新原生 id 已被别的会话占用：整笔回滚，不留下换下来的记录。
        let project = store.upsert_project_by_root("C:/p", "p", 1).unwrap();
        store.start_session(project, "taken", 3).unwrap();
        assert!(store.switch_binding(sid, "codex-1", &binding("taken", "claude", "{}"), 0, 10).is_err());
        assert_eq!(store.session_header(sid).unwrap().provider, "codex");
        assert!(!store.is_retired_native("codex-1").unwrap());
    }
}

use super::*;
use meowo_protocol::delegation::{
    DelegationEvent, DelegationSessionKind, DelegationSessionLink, DelegationState,
};
use rusqlite::{types::Type, Row};
use serde::de::DeserializeOwned;

// 协议枚举统一用 serde 的线格式。未知值说明版本不兼容，不能猜成可重派状态。
fn decode<T: DeserializeOwned>(row: &Row<'_>, index: usize) -> rusqlite::Result<T> {
    let value = serde_json::Value::String(row.get(index)?);
    serde_json::from_value(value)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(index, Type::Text, Box::new(e)))
}

pub(super) fn label(value: impl serde::Serialize) -> Result<String, StoreError> {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(s)) => Ok(s),
        _ => Err(invalid("invalid_state")),
    }
}

pub(super) const EVENT: &str = "SELECT e.id,e.dispatch_id,e.version,e.kind,e.body,e.evidence,
    e.created_at,e.delivery,e.claim_id,e.target_id,e.sender_id FROM delegation_events e";

pub(super) const EVENT_WITH_ATTACHMENTS: &str = "SELECT e.id,e.dispatch_id,e.version,e.kind,e.body,e.evidence,
    e.created_at,e.delivery,e.claim_id,e.target_id,e.sender_id,a.paths_json FROM delegation_events e";

pub(super) fn event(row: &Row<'_>) -> rusqlite::Result<DelegationEvent> {
    Ok(DelegationEvent {
        id: row.get(0)?,
        dispatch_id: row.get(1)?,
        version: row.get(2)?,
        kind: decode(row, 3)?,
        body: row.get(4)?,
        evidence: row.get(5)?,
        attachments: Vec::new(),
        created_at: row.get(6)?,
        delivery: decode(row, 7)?,
        claim_id: row.get(8)?,
        target_id: row.get(9)?,
        sender_id: row.get(10)?,
    })
}

pub(super) fn event_with_attachments(row: &Row<'_>) -> rusqlite::Result<DelegationEvent> {
    let mut item = event(row)?;
    if let Some(raw) = row.get::<_, Option<String>>(11)? {
        item.attachments = serde_json::from_str(&raw).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(11, Type::Text, Box::new(e))
        })?;
    }
    Ok(item)
}

impl Store {
    /// 返回所有会话的归属索引，供侧栏、搜索和恢复路径共用。
    ///
    /// 归属必须从 delegation 的持久化 marker 判定。普通旧会话保留为 independent，
    /// child_id 已绑定但父行消失、只留下 child_native_id 的半绑定行，或旧事件能证明
    /// child 身份却没有 marker 的行，均保留为 orphanChild，不能因为父会话不可见就静默删掉。
    pub fn delegate_session_links(&self) -> Result<Vec<DelegationSessionLink>, StoreError> {
        let mut out = Vec::new();
        if !self.has_delegations()? {
            let mut stmt = self
                .conn
                .prepare("SELECT id FROM sessions ORDER BY started_at DESC, id DESC")?;
            let rows = stmt.query_map([], |row| {
                Ok(DelegationSessionLink {
                    session_id: row.get(0)?,
                    kind: DelegationSessionKind::Independent,
                    parent_id: None,
                    dispatch_id: None,
                    task_id: None,
                    state: None,
                    orphan_reason: None,
                })
            })?;
            return rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StoreError::from);
        }

        let mut stmt = self.conn.prepare(
            "SELECT s.id,
                    CASE
                      WHEN d.dispatch_id IS NULL THEN 0
                      WHEN d.child_id IS NOT NULL AND p.id IS NOT NULL THEN 1
                      ELSE 2
                    END AS kind,
                    r.parent_id,d.dispatch_id,d.task_id,d.state,
                    CASE
                      WHEN d.dispatch_id IS NULL OR (d.child_id IS NOT NULL AND p.id IS NOT NULL)
                        THEN NULL
                      WHEN p.id IS NULL THEN 'parent_missing'
                      WHEN d.child_id IS NULL AND d.child_native_id IS NOT NULL THEN 'child_unbound'
                      ELSE 'legacy_marker_missing'
                    END AS orphan_reason
             FROM sessions s
             LEFT JOIN delegation_dispatches d
               ON d.child_id=s.id
               OR (d.child_id IS NULL AND d.child_native_id=s.cc_session_id)
               OR d.dispatch_id=(
                    SELECT e.dispatch_id FROM delegation_events e
                    WHERE (e.sender_id=s.id AND e.kind IN ('progress','idle','question','result','failure'))
                       OR (e.target_id=s.id AND e.kind IN ('request','answer','resume','revise'))
                    ORDER BY e.seq DESC LIMIT 1
               )
             LEFT JOIN delegation_runs r ON r.task_id=d.task_id
             LEFT JOIN sessions p ON p.id=r.parent_id
             ORDER BY s.started_at DESC,s.id DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            let kind: i64 = row.get(1)?;
            let state: Option<String> = row.get(5)?;
            let state = state
                .map(|value| {
                    let value = serde_json::Value::String(value);
                    serde_json::from_value::<DelegationState>(value).map_err(|error| {
                        rusqlite::Error::FromSqlConversionFailure(
                            5,
                            rusqlite::types::Type::Text,
                            Box::new(error),
                        )
                    })
                })
                .transpose()?;
            Ok(DelegationSessionLink {
                session_id: row.get(0)?,
                kind: match kind {
                    0 => DelegationSessionKind::Independent,
                    1 => DelegationSessionKind::DelegatedChild,
                    _ => DelegationSessionKind::OrphanChild,
                },
                parent_id: row.get(2)?,
                dispatch_id: row.get(3)?,
                task_id: row.get(4)?,
                state,
                orphan_reason: row.get(6)?,
            })
        })?;
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// 清空和跨通道接替会令收件人失效。宿主先查一次以免无谓启动，写接续链的事务里再查一次。
    pub fn delegate_check_replacement(&self, sid: i64) -> Result<(), StoreError> {
        if !self.has_delegations()? {
            return Ok(());
        }
        let occupied: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM delegation_runs r
             JOIN delegation_dispatches d USING(task_id)
             WHERE r.parent_id=?1 AND (
               (r.accepted_at IS NULL AND r.retired_at IS NULL AND d.terminated_at IS NULL
                AND d.state<>'submitted')
               OR EXISTS(SELECT 1 FROM delegation_events e WHERE e.dispatch_id=d.dispatch_id
                         AND e.delivery IN ('pending', 'claimed'))))",
            [sid],
            |row| row.get(0),
        )?;
        require(!occupied, "active")
    }

    pub(crate) fn has_delegations(&self) -> Result<bool, StoreError> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='delegation_runs')",
            [],
            |row| row.get(0),
        )?)
    }

    pub(super) fn has_delegation_models(&self) -> Result<bool, StoreError> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='delegation_models')",
            [],
            |row| row.get(0),
        )?)
    }

    // 查询和变更都在调用方的同一个事务中，避免拿到上一代状态和下一代结果的组合。
    pub(super) fn snapshot(&self, dispatch: &str) -> Result<Delegation, StoreError> {
        let (columns, join) = if self.has_delegation_models()? {
            (
                "COALESCE(m.provider,'codex'), m.model",
                "LEFT JOIN delegation_models m USING(task_id)",
            )
        } else {
            // 唯一旧格式的执行者固定为 Codex，用户当时的模型不可推断。
            ("'codex', NULL", "")
        };
        let grants: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='delegation_grants')",
            [], |row| row.get(0),
        )?;
        let (access, grant_join) = if grants {
            (
                "COALESCE(g.workspace_write,r.workspace_write)",
                "LEFT JOIN delegation_grants g USING(dispatch_id)",
            )
        } else {
            ("r.workspace_write", "")
        };
        let (settings_cols, settings_join) = if self.has_delegation_worker_settings()? {
            (
                "ws.permission_mode, ws.effort",
                "LEFT JOIN delegation_worker_settings ws USING(dispatch_id)",
            )
        } else {
            ("NULL, NULL", "")
        };
        let mut task = self.conn.query_row(
            &format!("SELECT r.run_id,r.task_id,r.parent_id,d.child_id,d.child_native_id,
                    d.dispatch_id,d.version,d.generation,r.goal,r.cwd,r.profile_id,{access},
                    d.state, d.terminated_at IS NOT NULL AND r.accepted_at IS NULL AND r.retired_at IS NULL
                      AND NOT EXISTS(SELECT 1 FROM delegation_dispatches n
                         WHERE n.task_id=d.task_id AND n.generation>d.generation), {columns},
                    (SELECT COUNT(*) FROM delegation_runs o WHERE o.parent_id=r.parent_id AND o.seq<=r.seq),
                    {settings_cols}
             FROM delegation_dispatches d JOIN delegation_runs r USING(task_id) {join} {grant_join} {settings_join}
             WHERE d.dispatch_id=?1 AND r.protocol=1"),
            [dispatch],
            |row| Ok(Delegation {
                run_id: row.get(0)?,
                task_id: row.get(1)?,
                parent_id: row.get(2)?,
                child_id: row.get(3)?,
                child_native_id: row.get(4)?,
                dispatch_id: row.get(5)?,
                version: row.get(6)?,
                generation: row.get(7)?,
                goal: row.get(8)?,
                cwd: row.get(9)?,
                profile_id: row.get(10)?,
                workspace_write: row.get(11)?,
                permission_mode: row.get(17)?,
                effort: row.get(18)?,
                state: decode(row,12)?,
                can_reassign: row.get(13)?,
                provider: row.get(14)?,
                model: row.get(15)?,
                number: row.get(16)?,
                delivery_blocked: None,
                events: Vec::new(),
            }),
        ).optional()?.ok_or_else(|| invalid("stale"))?;
        if self.has_delegation_event_attachments()? {
            let mut query = self.conn.prepare(&format!(
                "{EVENT_WITH_ATTACHMENTS}
                 JOIN delegation_dispatches d USING(dispatch_id)
                 LEFT JOIN delegation_event_attachments a ON a.event_seq=e.seq
                 WHERE d.task_id=?1 AND d.generation<=?2 ORDER BY e.seq"
            ))?;
            task.events = query
                .query_map(params![task.task_id, task.generation], event_with_attachments)?
                .collect::<rusqlite::Result<_>>()?;
        } else {
            let mut query = self.conn.prepare(&format!(
                "{EVENT} JOIN delegation_dispatches d USING(dispatch_id)
                 WHERE d.task_id=?1 AND d.generation<=?2 ORDER BY e.seq"
            ))?;
            task.events = query
                .query_map(params![task.task_id, task.generation], event)?
                .collect::<rusqlite::Result<_>>()?;
        }
        Ok(task)
    }

    pub(super) fn latest(&self, parent: i64) -> Result<Option<String>, StoreError> {
        Ok(self.conn.query_row(
            "SELECT d.dispatch_id FROM delegation_runs r JOIN delegation_dispatches d USING(task_id)
             WHERE r.parent_id=?1 ORDER BY r.seq DESC,d.generation DESC LIMIT 1",
            [parent], |row| row.get(0),
        ).optional()?)
    }

    pub(super) fn newest(&self, task: &str) -> Result<Delegation, StoreError> {
        let id: String = self.conn.query_row(
            "SELECT dispatch_id FROM delegation_dispatches WHERE task_id=?1
             ORDER BY generation DESC LIMIT 1",
            [task],
            |row| row.get(0),
        )?;
        self.snapshot(&id)
    }

    // 只和同一件任务的最新代次比。主会话还有别的任务，不影响这一件的操作。
    pub(super) fn current(&self, dispatch: &str) -> Result<Delegation, StoreError> {
        let task = self.newest(&self.snapshot(dispatch)?.task_id)?;
        require(task.dispatch_id == dispatch, "stale")?;
        Ok(task)
    }

    fn newest_of(
        &self,
        parent: i64,
        filter: &str,
        order: &str,
    ) -> Result<Vec<Delegation>, StoreError> {
        let ids = self
            .conn
            .prepare(&format!(
                "SELECT d.dispatch_id FROM delegation_runs r JOIN delegation_dispatches d USING(task_id)
                 WHERE r.parent_id=?1 {filter} AND NOT EXISTS (
                   SELECT 1 FROM delegation_dispatches n
                   WHERE n.task_id=d.task_id AND n.generation>d.generation) ORDER BY r.seq {order}"
            ))?
            .query_map([parent], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        ids.iter().map(|id| self.snapshot(id)).collect()
    }

    pub(super) fn open_tasks(&self, parent: i64) -> Result<Vec<Delegation>, StoreError> {
        self.newest_of(
            parent,
            "AND r.accepted_at IS NULL AND r.retired_at IS NULL",
            "ASC",
        )
    }

    /// 主会话还没有验收的任务，按编号排列，每件取最新代次。停下后仍可重派的也在内。
    pub fn delegate_tasks(&self, parent: i64) -> Result<Vec<Delegation>, StoreError> {
        if !self.has_delegations()? {
            return Ok(Vec::new());
        }
        let tx = self.conn.unchecked_transaction()?;
        let tasks = self.open_tasks(parent)?;
        tx.commit()?;
        Ok(tasks)
    }

    /// 可写的执行者开始或重新开始干活前，同一目录里不能有别的正在改文件的执行者。
    /// 放在各自的写事务里核对，两边同时开工也只有一边能成。
    pub(super) fn check_directory(&self, task: &Delegation) -> Result<(), StoreError> {
        let same = |cwd: &str| {
            let plain = |s: &str| s.replace('\\', "/").trim_end_matches('/').to_lowercase();
            plain(cwd) == plain(&task.cwd)
        };
        let busy = self.open_tasks(task.parent_id)?.iter().any(|d| {
            d.task_id != task.task_id
                && d.workspace_write
                && !d.can_reassign
                && !matches!(d.state, State::Submitted | State::Accepted | State::Stopped)
                && same(&d.cwd)
        });
        require(!busy, "shared_directory")
    }

    /// 重开已交付的执行者之前先核对，免得进程起来了消息却发不出去。
    pub fn delegate_check_directory(&self, dispatch: &str) -> Result<(), StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        let task = self.snapshot(dispatch)?;
        if task.workspace_write {
            self.check_directory(&task)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// 主会话是否还有没做完的任务。交付了就算做完，执行者的会话留着供补充要求。
    pub fn delegate_active(&self, parent: i64) -> Result<bool, StoreError> {
        if !self.has_delegations()? {
            return Ok(false);
        }
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM delegation_runs r JOIN delegation_dispatches d USING(task_id)
             WHERE r.parent_id=?1 AND r.accepted_at IS NULL AND r.retired_at IS NULL
               AND d.terminated_at IS NULL AND d.state<>'submitted')",
            [parent],
            |row| row.get(0),
        )?)
    }

    /// 某一次派发的快照。投递和停止都要认准这一次，不能用主会话最近的任务代替。
    pub fn delegate_dispatch(&self, dispatch: &str) -> Result<Delegation, StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        let task = self.snapshot(dispatch)?;
        tx.commit()?;
        Ok(task)
    }

    pub fn delegate_get(&self, session_id: i64) -> Result<Option<Delegation>, StoreError> {
        if !self.has_delegations()? {
            return Ok(None);
        }
        let tx = self.conn.unchecked_transaction()?;
        let child: Option<String> = tx
            .query_row(
                "SELECT dispatch_id FROM (
                   SELECT dispatch_id,0 AS source_order,0 AS event_seq
                     FROM delegation_dispatches WHERE child_id=?1
                   UNION ALL
                   SELECT dispatch_id,1 AS source_order,seq AS event_seq
                     FROM delegation_events
                    WHERE (sender_id=?1 AND kind IN ('progress','idle','question','result','failure'))
                       OR (target_id=?1 AND kind IN ('request','answer','resume','revise'))
                 ) ORDER BY source_order,event_seq DESC LIMIT 1",
                [session_id],
                |row| row.get(0),
            )
            .optional()?;
        let dispatch = match child {
            Some(id) => Some(id),
            None => self.latest(session_id)?,
        };
        let result = dispatch.map(|id| self.snapshot(&id)).transpose()?;
        tx.commit()?;
        Ok(result)
    }

    /// 交接日志与任务在不同的库。恢复未确认的交接时，只能认当时那次请求的分派，
    /// 不能拿同目录的会话、后续重派或另一个任务的启动结果补写。
    /// 一次工具调用可以派多件，其余各件的请求号在后面接 `#序号`。
    pub fn delegate_requests(
        &self,
        parent: i64,
        request: &str,
    ) -> Result<Vec<Delegation>, StoreError> {
        if !self.has_delegations()? {
            return Ok(Vec::new());
        }
        let tx = self.conn.unchecked_transaction()?;
        let ids = tx
            .prepare(
                "SELECT d.dispatch_id FROM delegation_requests q
                 JOIN delegation_dispatches d USING(dispatch_id)
                 JOIN delegation_runs r USING(task_id)
                 WHERE q.parent_id=?1 AND r.parent_id=q.parent_id
                   AND (q.request_id=?2 OR substr(q.request_id,1,length(?2)+1)=?2||'#')
                 ORDER BY r.seq",
            )?
            .query_map(params![parent, request], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let tasks = ids
            .iter()
            .map(|id| self.snapshot(id))
            .collect::<Result<_, _>>()?;
        tx.commit()?;
        Ok(tasks)
    }

    pub fn delegate_history(&self, parent: i64) -> Result<Vec<Delegation>, StoreError> {
        if !self.has_delegations()? {
            return Ok(Vec::new());
        }
        let tx = self.conn.unchecked_transaction()?;
        let tasks = self.newest_of(parent, "", "DESC")?;
        tx.commit()?;
        Ok(tasks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(db: &Store, native: &str) -> i64 {
        let project = db.upsert_project_by_root("/hierarchy", "hierarchy", 1).unwrap();
        let (sid, _) = db.start_session(project, native, 2).unwrap();
        db.set_session_cwd(sid, "/hierarchy", 3).unwrap();
        db.set_session_provider(sid, "codex").unwrap();
        sid
    }

    #[test]
    fn legacy_child_event_is_retained_as_orphan_when_marker_is_missing() {
        let db = Store::open_in_memory().unwrap();
        let parent = session(&db, "parent");
        let child = session(&db, "child");
        let (task, permit) = db
            .delegate_reserve_bound(
                parent,
                "legacy",
                "recover child",
                "/hierarchy",
                None,
                None,
                false,
                "codex",
                "fixture-model",
            )
            .unwrap();
        db.delegate_bind(parent, &task.dispatch_id, child, &permit.unwrap())
            .unwrap();
        db.conn
            .execute(
                "UPDATE delegation_dispatches SET child_id=NULL,child_native_id=NULL WHERE dispatch_id=?1",
                [&task.dispatch_id],
            )
            .unwrap();

        let link = db
            .delegate_session_links()
            .unwrap()
            .into_iter()
            .find(|link| link.session_id == child)
            .unwrap();
        assert_eq!(link.kind, DelegationSessionKind::OrphanChild);
        assert_eq!(link.parent_id, Some(parent));
        assert_eq!(link.orphan_reason.as_deref(), Some("legacy_marker_missing"));
    }

    #[test]
    fn delegated_child_is_excluded_from_ordinary_counts_but_orphan_is_not() {
        let db = Store::open_in_memory().unwrap();
        let parent = session(&db, "parent-count");
        let child = session(&db, "child-count");
        let (task, permit) = db
            .delegate_reserve_bound(
                parent,
                "count",
                "count child",
                "/hierarchy",
                None,
                None,
                false,
                "codex",
                "fixture-model",
            )
            .unwrap();
        db.delegate_bind(parent, &task.dispatch_id, child, &permit.unwrap())
            .unwrap();

        assert_eq!(db.live_sessions_totals().unwrap().0, 1);
        assert_eq!(db.live_count_candidates().unwrap().iter().map(|row| row.id).collect::<Vec<_>>(), vec![parent]);
        assert_eq!(
            db.live_totals_for(&["parent-count".into(), "child-count".into()])
                .unwrap()
                .0,
            1
        );

        // 真实写路径由外键保护 parent。这里仅模拟旧库损坏后的孤立 marker，验证读取和计数
        // 都不会把它误当成正常 child。
        db.conn.execute_batch("PRAGMA foreign_keys=OFF").unwrap();
        db.conn
            .execute("DELETE FROM sessions WHERE id=?1", [parent])
            .unwrap();
        db.conn.execute_batch("PRAGMA foreign_keys=ON").unwrap();
        let orphan = db
            .delegate_session_links()
            .unwrap()
            .into_iter()
            .find(|link| link.session_id == child)
            .unwrap();
        assert_eq!(orphan.kind, DelegationSessionKind::OrphanChild);
        assert_eq!(db.live_sessions_totals().unwrap().0, 1);
        assert_eq!(db.live_count_candidates().unwrap().iter().map(|row| row.id).collect::<Vec<_>>(), vec![child]);
    }
}

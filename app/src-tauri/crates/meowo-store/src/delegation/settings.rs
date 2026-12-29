//! 仅限用户在执行者输入框手动调整模型、思考档和权限档，不向协调或执行者工具暴露。
//! 现有主表字段保持不变，附表延迟创建以兼容旧库与降级回退。

use super::*;
use rusqlite::params;

pub(super) fn valid_permission_mode(provider: &str, mode: &str) -> bool {
    match provider {
        "codex" => matches!(mode, "readOnly" | "ask" | "approveForMe" | "yolo"),
        "claude" => matches!(
            mode,
            "dontAsk" | "default" | "acceptEdits" | "auto" | "bypassPermissions"
        ),
        _ => false,
    }
}

pub(super) fn permission_grants_write(provider: &str, mode: &str) -> bool {
    match provider {
        "codex" => mode != "readOnly",
        "claude" => mode != "dontAsk",
        _ => false,
    }
}

fn valid_model(model: &str) -> bool {
    !model.is_empty()
        && model.trim() == model
        && model.len() <= 1024
        && !model.chars().any(char::is_control)
}

fn valid_effort(effort: &str) -> bool {
    !effort.is_empty()
        && effort.len() <= 64
        && !effort.starts_with('-')
        && !effort.chars().any(|c| c.is_control() || c.is_whitespace())
}

impl Store {
    pub(super) fn ensure_event_attachments(&self) -> Result<(), StoreError> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS delegation_event_attachments (
               event_seq INTEGER PRIMARY KEY REFERENCES delegation_events(seq),
               paths_json TEXT NOT NULL
             ) STRICT;",
        )?;
        Ok(())
    }

    pub(super) fn ensure_worker_settings(&self) -> Result<(), StoreError> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS delegation_worker_settings (
               dispatch_id TEXT PRIMARY KEY REFERENCES delegation_dispatches(dispatch_id),
               permission_mode TEXT,
               effort TEXT
             ) STRICT;",
        )?;
        Ok(())
    }

    pub(super) fn has_delegation_event_attachments(&self) -> Result<bool, StoreError> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='delegation_event_attachments')",
            [],
            |row| row.get(0),
        )?)
    }

    pub(super) fn has_delegation_worker_settings(&self) -> Result<bool, StoreError> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='delegation_worker_settings')",
            [],
            |row| row.get(0),
        )?)
    }

    /// 供桌面用户从执行者输入框手动调整模型、思考档或权限档。
    /// 协调器工具与执行者工具都不允许调用此方法。
    pub fn delegate_update_settings(
        &self,
        parent: i64,
        dispatch_id: &str,
        model: Option<&str>,
        effort: Option<Option<&str>>,
        permission_mode: Option<&str>,
    ) -> Result<Delegation, StoreError> {
        let tx = ImmediateTx::begin(&self.conn)?;
        self.ensure_worker_settings()?;
        let task = self.current(dispatch_id)?;
        require(task.parent_id == parent, "wrong_session")?;
        require(task.model.is_some(), "model")?;
        require(
            !task.can_reassign && !matches!(task.state, State::Accepted | State::Stopped),
            "invalid_state",
        )?;
        if let Some(next_model) = model {
            require(valid_model(next_model), "model")?;
            self.conn.execute(
                "UPDATE delegation_models SET model=?1 WHERE task_id=?2",
                params![next_model, task.task_id],
            )?;
        }
        if let Some(mode) = permission_mode {
            require(valid_permission_mode(&task.provider, mode), "invalid_input")?;
            let write = permission_grants_write(&task.provider, mode);
            self.conn.execute(
                "INSERT INTO delegation_grants(dispatch_id, workspace_write) VALUES(?1, ?2)
                 ON CONFLICT(dispatch_id) DO UPDATE SET workspace_write=excluded.workspace_write",
                params![dispatch_id, write],
            )?;
            self.conn.execute(
                "INSERT INTO delegation_worker_settings(dispatch_id, permission_mode, effort)
                 VALUES(?1, ?2, NULL)
                 ON CONFLICT(dispatch_id) DO UPDATE SET permission_mode=excluded.permission_mode",
                params![dispatch_id, mode],
            )?;
        }
        if let Some(next_effort) = effort {
            if let Some(level) = next_effort {
                require(valid_effort(level), "invalid_input")?;
            }
            self.conn.execute(
                "INSERT INTO delegation_worker_settings(dispatch_id, permission_mode, effort)
                 VALUES(?1, NULL, ?2)
                 ON CONFLICT(dispatch_id) DO UPDATE SET effort=excluded.effort",
                params![dispatch_id, next_effort],
            )?;
        }
        let updated = self.snapshot(dispatch_id)?;
        tx.commit()?;
        Ok(updated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(db: &Store, native: &str, provider: &str) -> i64 {
        let project = db.upsert_project_by_root("/settings", "settings", 1).unwrap();
        let (sid, _) = db.start_session(project, native, 1).unwrap();
        db.set_session_cwd(sid, "/settings", 2).unwrap();
        db.set_session_provider(sid, provider).unwrap();
        sid
    }

    #[test]
    fn manual_settings_update_persists_model_effort_and_permission_without_plan_mode() {
        let db = Store::open_in_memory().unwrap();
        let parent = session(&db, "p", "codex");
        let child = session(&db, "c", "codex");
        let (reserved, permit) = db
            .delegate_reserve_bound(
                parent, "r1", "goal", "/settings", None, None, false, "codex", "gpt-5",
            )
            .unwrap();
        let task = db
            .delegate_bind(parent, &reserved.dispatch_id, child, &permit.unwrap())
            .unwrap();
        assert!(!task.workspace_write);
        assert_eq!(task.permission_mode, None);
        assert_eq!(task.effort, None);

        // 计划模式与非法调用方均被拒绝。
        assert!(db
            .delegate_update_settings(parent, &task.dispatch_id, None, None, Some("plan"))
            .is_err());
        assert!(db
            .delegate_update_settings(child, &task.dispatch_id, Some("gpt-5.4"), None, None)
            .is_err());

        let updated = db
            .delegate_update_settings(
                parent,
                &task.dispatch_id,
                Some("gpt-5.4"),
                Some(Some("high")),
                Some("approveForMe"),
            )
            .unwrap();
        assert_eq!(updated.model.as_deref(), Some("gpt-5.4"));
        assert_eq!(updated.effort.as_deref(), Some("high"));
        assert_eq!(updated.permission_mode.as_deref(), Some("approveForMe"));
        assert!(updated.workspace_write);

        let cleared = db
            .delegate_update_settings(parent, &task.dispatch_id, None, Some(None), Some("readOnly"))
            .unwrap();
        assert_eq!(cleared.effort, None);
        assert_eq!(cleared.permission_mode.as_deref(), Some("readOnly"));
        assert!(!cleared.workspace_write);
    }

    #[test]
    fn answer_supports_attachment_only_payload_and_checks_duplicates() {
        let db = Store::open_in_memory().unwrap();
        let parent = session(&db, "p2", "claude");
        let child = session(&db, "c2", "claude");
        let (reserved, permit) = db
            .delegate_reserve_bound(
                parent, "r2", "goal", "/settings", None, None, false, "claude", "claude-sonnet-4-6",
            )
            .unwrap();
        let task = db
            .delegate_bind(parent, &reserved.dispatch_id, child, &permit.unwrap())
            .unwrap();

        let only_file = DelegationAction {
            id: "att-1".into(),
            dispatch_id: task.dispatch_id.clone(),
            version: task.version,
            kind: Kind::Answer,
            body: String::new(),
            evidence: None,
            attachments: vec!["C:/tmp/spec.png".into()],
        };
        let next = db.delegate_act(parent, &only_file).unwrap();
        assert_eq!(
            next.events.last().unwrap().attachments,
            vec!["C:/tmp/spec.png".to_string()]
        );
        // 相同附件重放幂等。
        assert_eq!(db.delegate_act(parent, &only_file).unwrap(), next);
        // 同 id 改附件视为冲突。
        let mut altered = only_file.clone();
        altered.attachments = vec!["C:/tmp/other.png".into()];
        assert!(db.delegate_act(parent, &altered).is_err());
    }
}

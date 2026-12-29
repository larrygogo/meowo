use super::*;

impl Store {
    fn readonly_task(
        &self,
        parent: i64,
        dispatch: &str,
        version: u32,
        body: &str,
    ) -> Result<Delegation, StoreError> {
        text(body, 16384)?;
        let task = self.current(dispatch)?;
        require(task.parent_id == parent, "wrong_session")?;
        require(task.version == version, "stale")?;
        require(!task.workspace_write, "invalid_state")?;
        self.verify_parent(&task)?;
        self.verify_child(&task)?;
        check_context(&task.goal, Some(&task), Some(body))?;
        self.check_directory(&task)?;
        Ok(task)
    }

    /// 申请权限前先核对原任务与剩余容量，避免无法交接却已停止原执行者。
    pub fn delegate_check_upgrade(
        &self,
        parent: i64,
        prior_dispatch: &str,
        prior_version: u32,
        body: &str,
    ) -> Result<(), StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        let task = self.readonly_task(parent, prior_dispatch, prior_version, body)?;
        require(
            matches!(
                task.state,
                State::Running | State::Idle | State::Waiting | State::Submitted | State::Paused
            ),
            "invalid_state",
        )?;
        tx.commit()?;
        Ok(())
    }

    /// 仅供宿主收到明确批准并核实原执行者停止后调用。这里的版本是停止回执的版本。
    pub fn delegate_reserve_upgrade(
        &self,
        parent: i64,
        request_id: &str,
        prior_dispatch: &str,
        prior_version: u32,
        body: &str,
    ) -> Result<(Delegation, Option<LaunchPermit>), StoreError> {
        text(request_id, 256)?;
        let tx = ImmediateTx::begin(&self.conn)?;
        self.prepare_delegations()?;
        let repeated: Option<(String, bool)> = self
            .conn
            .query_row(
                "SELECT q.dispatch_id, COALESCE(d.retry_of=?3 AND EXISTS(
                SELECT 1 FROM delegation_events e WHERE e.dispatch_id=q.dispatch_id
                AND e.kind='answer' AND e.sender_id=?1 AND e.target_id IS NULL
                AND e.input_version=?4 AND e.body=?5),0)
             FROM delegation_requests q JOIN delegation_dispatches d USING(dispatch_id)
             WHERE q.parent_id=?1 AND q.request_id=?2",
                params![parent, request_id, prior_dispatch, prior_version, body],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some((id, same)) = repeated {
            require(same, "conflict")?;
            let task = self.snapshot(&id)?;
            self.verify_parent(&task)?;
            tx.commit()?;
            return Ok((task, None));
        }
        let old = self.readonly_task(parent, prior_dispatch, prior_version, body)?;
        require(
            old.state == State::Stopped && old.can_reassign,
            "unverified",
        )?;
        self.clear_late_claims(prior_dispatch)?;
        let version = prior_version + 1;
        let id = self.insert_dispatch(
            &old.task_id,
            old.generation + 1,
            Some(prior_dispatch),
            version,
            true,
        )?;
        self.remember_request(parent, request_id, &id)?;
        // 这份要求会随首次请求一起交接。单独投递会让新执行者收到两次消息。
        self.append(
            parent,
            None,
            version,
            &DelegationAction {
                id: self.next_id()?,
                dispatch_id: id.clone(),
                version: prior_version,
                kind: Kind::Answer,
                body: body.into(),
                evidence: None,
                attachments: Vec::new(),
            },
        )?;
        let task = self.snapshot(&id)?;
        tx.commit()?;
        Ok((task, Some(LaunchPermit(id))))
    }
}

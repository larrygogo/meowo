use super::*;
use read::label;

const MAX_ATTACHMENTS: usize = 12;

fn check_action(action: &DelegationAction) -> Result<(), StoreError> {
    text(&action.id, 256)?;
    text(&action.dispatch_id, 256)?;
    require(action.attachments.len() <= MAX_ATTACHMENTS, "invalid_input")?;
    for path in &action.attachments {
        text(path, 32768)?;
    }
    let allow_empty_body = matches!(
        action.kind,
        Kind::Pause | Kind::Resume | Kind::Stop | Kind::Accept
    ) || (!action.attachments.is_empty()
        && matches!(action.kind, Kind::Answer | Kind::Revise));
    if !action.body.is_empty() || !allow_empty_body {
        text(&action.body, 16384)?;
    }
    if let Some(proof) = &action.evidence {
        text(proof, 16384)?;
    }
    require(
        action.kind != Kind::Result || action.evidence.is_some(),
        "missing_evidence",
    )
}

fn attachments_json(attachments: &[String]) -> Result<Option<String>, StoreError> {
    if attachments.is_empty() {
        return Ok(None);
    }
    Ok(Some(
        serde_json::to_string(attachments).map_err(|_| invalid("invalid_input"))?,
    ))
}

impl Store {
    pub(super) fn append(
        &self,
        sender: i64,
        target: Option<i64>,
        version: u32,
        action: &DelegationAction,
    ) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO delegation_events(dispatch_id,id,input_version,version,kind,body,evidence,
               sender_id,target_id,created_at,delivery) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![
                action.dispatch_id,
                action.id,
                action.version,
                version,
                label(action.kind)?,
                action.body,
                action.evidence,
                sender,
                target,
                now_ms(),
                if target.is_some() {
                    "pending"
                } else {
                    "recorded"
                }
            ],
        )?;
        if let Some(paths_json) = attachments_json(&action.attachments)? {
            let seq = self.conn.last_insert_rowid();
            self.ensure_event_attachments()?;
            self.conn.execute(
                "INSERT INTO delegation_event_attachments(event_seq, paths_json) VALUES(?1, ?2)",
                params![seq, paths_json],
            )?;
        }
        Ok(())
    }

    // 先以原始版本去重。答复和退回在事务内递增版本，超时重试需能取回第一次的结果。
    fn duplicate(&self, sender: i64, a: &DelegationAction) -> Result<bool, StoreError> {
        let wanted_attachments = attachments_json(&a.attachments)?;
        let row: Option<(bool, i64)> = self
            .conn
            .query_row(
                "SELECT input_version=?3 AND kind=?4 AND body=?5 AND evidence IS ?6 AND sender_id=?7, seq
                 FROM delegation_events WHERE dispatch_id=?1 AND id=?2",
                params![
                    a.dispatch_id,
                    a.id,
                    a.version,
                    label(a.kind)?,
                    a.body,
                    a.evidence,
                    sender
                ],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((same_fields, seq)) = row else {
            return Ok(false);
        };
        let stored_attachments: Option<String> = if self.has_delegation_event_attachments()? {
            self.conn
                .query_row(
                    "SELECT paths_json FROM delegation_event_attachments WHERE event_seq=?1",
                    [seq],
                    |r| r.get(0),
                )
                .optional()?
        } else {
            None
        };
        require(same_fields && stored_attachments == wanted_attachments, "conflict")?;
        Ok(true)
    }

    pub fn delegate_act(
        &self,
        sender: i64,
        action: &DelegationAction,
    ) -> Result<Delegation, StoreError> {
        self.apply_delegation_action(sender, action, false, false)
    }

    /// 只由宿主在子会话收到用户直接输入时调用。执行者工具不能把自己的输出记成用户补充。
    pub fn delegate_child_input(
        &self,
        child: i64,
        action: &DelegationAction,
    ) -> Result<Delegation, StoreError> {
        require(action.kind == Kind::Answer, "wrong_session")?;
        self.apply_delegation_action(child, action, true, false)
    }

    /// 先按与正式受理一致的身份、版本和容量规则检查，再去恢复工作进程。
    /// 检查和提交各自持有短事务；启动失败不会消耗请求号或生成未送达的新版本。
    pub fn delegate_preflight(
        &self,
        parent: i64,
        action: &DelegationAction,
    ) -> Result<Delegation, StoreError> {
        require(
            matches!(action.kind, Kind::Answer | Kind::Revise | Kind::Resume),
            "invalid_input",
        )?;
        self.apply_delegation_action(parent, action, false, true)
    }

    fn apply_delegation_action(
        &self,
        sender: i64,
        action: &DelegationAction,
        direct_child_input: bool,
        preflight: bool,
    ) -> Result<Delegation, StoreError> {
        check_action(action)?;
        let tx = ImmediateTx::begin(&self.conn)?;
        let task = self.current(&action.dispatch_id)?;
        if action.kind == Kind::Stop && task.child_id.is_none() && self.duplicate(sender, action)? {
            tx.commit()?;
            return Ok(task);
        }
        if action.kind == Kind::Stop && task.state == State::Reserved && task.child_id.is_none() {
            let stopped = self.stop_reserved(sender, action, &task)?;
            tx.commit()?;
            return Ok(stopped);
        }
        let child = task.child_id.ok_or_else(|| invalid("unverified"))?;
        let from_child = direct_child_input
            || matches!(
                action.kind,
                Kind::Progress | Kind::Idle | Kind::Question | Kind::Failure | Kind::Result
            );
        require(
            sender == if from_child { child } else { task.parent_id }
                && action.kind != Kind::Request,
            "wrong_session",
        )?;
        if self.duplicate(sender, action)? {
            tx.commit()?;
            return Ok(task);
        }
        require(task.version == action.version, "stale")?;
        let (next, target) = match (task.state, action.kind) {
            // 进展只落库，随这件任务的下一次提问、失败或交付一起带给主会话，不单独唤醒它。
            (State::Running, Kind::Progress) => (State::Running, None),
            (State::Running, Kind::Idle) => (State::Idle, Some(task.parent_id)),
            (State::Running, Kind::Question) => (State::Waiting, Some(task.parent_id)),
            (State::Running, Kind::Result) => (State::Submitted, Some(task.parent_id)),
            (State::Running | State::Waiting | State::Idle, Kind::Failure) => {
                (State::Failed, Some(task.parent_id))
            }
            (State::Waiting | State::Running | State::Idle, Kind::Answer)
            | (State::Submitted, Kind::Answer | Kind::Revise)
            // 出错的执行者会话还在，发消息就能接着做。已经确认退出的走重派。
            | (State::Failed, Kind::Answer)
            | (State::Paused, Kind::Resume) => (State::Running, Some(child)),
            (State::Submitted, Kind::Accept | Kind::Complete) => (State::Accepted, None),
            (State::Running | State::Waiting | State::Idle, Kind::Pause) => (State::Pausing, None),
            (
                State::Running
                | State::Idle
                | State::Waiting
                | State::Submitted
                | State::Failed
                | State::Pausing
                | State::Paused,
                Kind::Stop,
            ) => (State::Stopping, None),
            _ => return Err(invalid("invalid_state")),
        };
        if task.state == State::Failed && action.kind == Kind::Answer {
            require(!task.can_reassign, "invalid_state")?;
        }
        if task.state == State::Submitted && next == State::Running && task.workspace_write {
            self.check_directory(&task)?;
        }

        if from_child || target == Some(child) || action.kind == Kind::Complete {
            self.verify_parent(&task)?;
            self.verify_child(&task)?;
        }
        if target == Some(child) {
            check_context(
                &task.goal,
                Some(&task),
                Some(&action.body)
                    .filter(|s| !s.is_empty())
                    .map(String::as_str),
            )?;
        } else if action.kind == Kind::Result {
            check_context(&task.goal, Some(&task), None)?;
        }
        if preflight {
            tx.commit()?;
            return Ok(task);
        }
        // 暂停中仍可改选停止。若沿用暂停的版本，迟到的暂停回执会错误地准许重派。
        let version = task.version + u32::from(target == Some(child) || next == State::Stopping);
        if next != State::Running || version != task.version {
            self.invalidate(&task.dispatch_id)?;
        }
        if next == State::Accepted {
            self.conn.execute(
                "UPDATE delegation_runs SET accepted_at=?1 WHERE task_id=?2",
                params![now_ms(), task.task_id],
            )?;
        }
        self.conn.execute(
            "UPDATE delegation_dispatches SET state=?1,version=?2 WHERE dispatch_id=?3",
            params![label(next)?, version, task.dispatch_id],
        )?;
        self.append(sender, target, version, action)?;
        let updated = self.snapshot(&task.dispatch_id)?;
        tx.commit()?;
        Ok(updated)
    }

    /// 启动途中应用退出会一直停在 reserved。绑定之前执行者收不到任何消息，可以直接算停下。
    /// 若启动仍在进行，它绑定时会发现状态变了，自己关掉进程。
    fn stop_reserved(
        &self,
        sender: i64,
        action: &DelegationAction,
        task: &Delegation,
    ) -> Result<Delegation, StoreError> {
        require(sender == task.parent_id, "wrong_session")?;
        require(task.version == action.version, "stale")?;
        let version = task.version + 1;
        self.conn.execute(
            "UPDATE delegation_dispatches SET state=?1,version=?2,terminated_at=?3 WHERE dispatch_id=?4",
            params![label(State::Stopped)?, version, now_ms(), task.dispatch_id],
        )?;
        self.append(sender, None, version, action)?;
        self.snapshot(&task.dispatch_id)
    }

    /// 必须由宿主核实本次执行确已停止写入。回合结束、发送取消成功、会话关闭都不能单独作证。
    pub fn delegate_terminated(
        &self,
        parent: i64,
        dispatch_id: &str,
        child: i64,
        version: u32,
    ) -> Result<Delegation, StoreError> {
        let tx = ImmediateTx::begin(&self.conn)?;
        let task = self.current(dispatch_id)?;
        require(
            task.parent_id == parent && task.child_id == Some(child) && task.version == version,
            "stale",
        )?;
        let next = match task.state {
            State::Pausing => State::Paused,
            State::Stopping => State::Stopped,
            State::Paused | State::Stopped => task.state,
            _ => return Err(invalid("invalid_state")),
        };
        self.conn.execute(
            "UPDATE delegation_dispatches SET state=?1,terminated_at=COALESCE(terminated_at,?2)
             WHERE dispatch_id=?3",
            params![
                label(next)?,
                (next == State::Stopped).then(now_ms),
                dispatch_id
            ],
        )?;
        let result = self.snapshot(dispatch_id)?;
        tx.commit()?;
        Ok(result)
    }
}

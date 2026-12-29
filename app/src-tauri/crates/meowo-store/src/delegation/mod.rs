//! 只在派发时建表和换索引。启动路径和只读聚合均不需要迁移。

mod actions;
mod inbox;
mod read;
mod settings;
mod upgrade;

use crate::{now_ms, store::ImmediateTx, Store, StoreError};
use meowo_protocol::delegation::{
    Delegation, DelegationAction, DelegationKind as Kind, DelegationState as State,
};
use rusqlite::{params, OptionalExtension};

/// 只有完成占位的宿主拿到本次许可，重读数据库或重放请求不能重建它。
pub struct LaunchPermit(String);

fn invalid(code: &str) -> StoreError {
    StoreError::InvalidInput(format!("delegation/{code}"))
}

fn require(ok: bool, code: &str) -> Result<(), StoreError> {
    ok.then_some(()).ok_or_else(|| invalid(code))
}

fn text(s: &str, max: usize) -> Result<(), StoreError> {
    require(
        !s.trim().is_empty() && !s.contains('\0') && s.chars().count() <= max,
        "invalid_input",
    )
}

// 每次重派也必须装得下完整要求。按 JSON 转义后的 UTF-8 字节计，64 KiB 中预留
// 1 KiB 给角色说明、字段名、来源、最大版本号和代次变化；不删减已受理的用户内容。
fn check_context(
    goal: &str,
    task: Option<&Delegation>,
    extra: Option<&str>,
) -> Result<(), StoreError> {
    let history = task
        .into_iter()
        .flat_map(Delegation::instructions)
        .map(|e| e.body.as_str());
    let all: Vec<_> = std::iter::once(goal).chain(history).chain(extra).collect();
    let bytes = serde_json::to_vec(&all).map_err(|_| invalid("invalid_input"))?;
    require(bytes.len() <= 63 * 1024, "context_limit")
}

impl Store {
    fn next_id(&self) -> Result<String, StoreError> {
        Ok(self
            .conn
            .query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?)
    }

    // 早期版本的两个唯一索引限定每个主会话只有一件任务、一条在途消息。索引不带数据，换掉不影响
    // 正在跑的任务和历史。建表语句不会改已有的同名索引，所以先认出旧的再删。
    fn prepare_delegations(&self) -> Result<(), StoreError> {
        let old: Vec<String> = self
            .conn
            .prepare(
                "SELECT name FROM sqlite_schema WHERE type='index' AND (
                   (name='delegation_active' AND sql LIKE 'CREATE UNIQUE%')
                   OR (name='delegation_inflight' AND sql NOT LIKE '%dispatch_id%'))",
            )?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for name in old {
            self.conn.execute_batch(&format!("DROP INDEX {name}"))?;
        }
        Ok(self.conn.execute_batch(include_str!("schema.sql"))?)
    }

    /// 执行者有自己的家族、账号、模型和目录，不必和主会话相同。
    /// 不核对目录里有没有别人在改。主会话明确要留在当前目录，或目录是刚为它建的，才用这个。
    #[allow(clippy::too_many_arguments)]
    pub fn delegate_reserve_bound(
        &self,
        parent: i64,
        request_id: &str,
        goal: &str,
        cwd: &str,
        profile_id: Option<&str>,
        retry_of: Option<&str>,
        workspace_write: bool,
        provider: &str,
        model: &str,
    ) -> Result<(Delegation, Option<LaunchPermit>), StoreError> {
        self.reserve(parent, request_id, goal, cwd, profile_id, retry_of, workspace_write, provider, model, false)
    }

    /// 同 [`Self::delegate_reserve_bound`]，同一目录里已有执行者在改文件时不登记。
    #[allow(clippy::too_many_arguments)]
    pub fn delegate_reserve_alone(
        &self,
        parent: i64,
        request_id: &str,
        goal: &str,
        cwd: &str,
        profile_id: Option<&str>,
        workspace_write: bool,
        provider: &str,
        model: &str,
    ) -> Result<(Delegation, Option<LaunchPermit>), StoreError> {
        self.reserve(parent, request_id, goal, cwd, profile_id, None, workspace_write, provider, model, true)
    }

    // 事务只包本地操作，不持写锁等模型启动或网络回执。
    #[allow(clippy::too_many_arguments)]
    fn reserve(
        &self,
        parent: i64,
        request_id: &str,
        goal: &str,
        cwd: &str,
        profile_id: Option<&str>,
        retry_of: Option<&str>,
        workspace_write: bool,
        provider: &str,
        model: &str,
        alone: bool,
    ) -> Result<(Delegation, Option<LaunchPermit>), StoreError> {
        require(matches!(provider, "claude" | "codex"), "provider")?;
        require(
            !model.is_empty()
                && model.trim() == model
                && model.len() <= 1024
                && !model.chars().any(char::is_control),
            "model",
        )?;
        text(request_id, 256)?;
        text(goal, 16384)?;
        text(cwd, 32768)?;
        if let Some(id) = profile_id {
            text(id, 256)?;
        }
        let tx = ImmediateTx::begin(&self.conn)?;
        self.prepare_delegations()?;
        let header = self.session_header(parent)?;
        require(
            parent > 0 && header.superseded_by.is_none(),
            "wrong_session",
        )?;
        let is_child: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM delegation_dispatches WHERE child_id=?1)",
            [parent],
            |r| r.get(0),
        )?;
        require(!is_child, "wrong_session")?;

        let check_identity = |task: &Delegation| {
            require(task.provider == provider, "provider")?;
            require(task.model.as_deref() == Some(model), "model")?;
            require(task.profile_id.as_deref() == profile_id, "profile")
        };
        let same_input = |task: &Delegation| {
            task.goal == goal && task.cwd == cwd && task.workspace_write == workspace_write
        };
        let repeat:Option<(String,Option<String>)>=self.conn.query_row(
            "SELECT q.dispatch_id,d.retry_of FROM delegation_requests q
             JOIN delegation_dispatches d USING(dispatch_id) WHERE q.parent_id=?1 AND q.request_id=?2",
            params![parent,request_id],|r|Ok((r.get(0)?,r.get(1)?)),
        ).optional()?;
        if let Some((id, prior)) = repeat {
            let task = self.snapshot(&id)?;
            // 模型在启动后会换成实际用的那个，重放时不能拿当初的写法来比。
            require(
                task.provider == provider
                    && same_input(&task)
                    && retry_of == prior.as_deref(),
                "conflict",
            )?;
            tx.commit()?;
            return Ok((task, None));
        }

        let (task_id, generation, version) = if let Some(prior) = retry_of {
            let old = self.newest(&self.snapshot(prior)?.task_id)?;
            require(old.parent_id == parent, "wrong_session")?;
            require(old.state != State::Accepted, "stale")?;
            check_identity(&old)?;
            require(same_input(&old), "conflict")?;
            let repeated: bool = self.conn.query_row(
                "SELECT retry_of IS ?2 FROM delegation_dispatches WHERE dispatch_id=?1",
                params![old.dispatch_id, prior],
                |r| r.get(0),
            )?;
            if repeated {
                self.remember_request(parent, request_id, &old.dispatch_id)?;
                tx.commit()?;
                return Ok((old, None));
            }
            require(old.dispatch_id == prior, "stale")?;
            require(old.can_reassign, "unverified")?;
            // 已确认未启动的失败没有绑定过子会话，仍允许重试。
            if old.child_id.is_some() {
                self.verify_child(&old)?;
            }
            check_context(goal, Some(&old), None)?;
            if workspace_write {
                self.check_directory(&old)?;
            }
            self.invalidate(&old.dispatch_id)?;
            // 只有新代次才作废上一次的回执。同一派发的请求重试已在上面返回。
            self.clear_late_claims(&old.dispatch_id)?;
            (old.task_id, old.generation + 1, old.version)
        } else {
            check_context(goal, None, None)?;
            // 已交付的不算在做，可以再派一次同样的事。
            let same = |d: &&Delegation| d.goal == goal && d.state != State::Submitted;
            for old in self.open_tasks(parent)?.iter().filter(same) {
                // 同一件事派两次会让两个执行者互相覆盖。停下的旧任务只有改了权限才算另一件。
                require(
                    old.can_reassign && old.workspace_write != workspace_write,
                    "duplicate",
                )?;
                self.conn.execute(
                    "UPDATE delegation_runs SET retired_at=?1 WHERE task_id=?2",
                    params![now_ms(), old.task_id],
                )?;
            }
            let task_id = self.next_id()?;
            self.conn.execute(
                "INSERT INTO delegation_runs(run_id,protocol,parent_id,task_id,goal,cwd,profile_id,workspace_write)
                 VALUES(?1,1,?2,?3,?4,?5,?6,?7)",
                params![self.next_id()?,parent,task_id,goal,cwd,profile_id,workspace_write],
            )?;
            self.conn.execute(
                "INSERT INTO delegation_models(task_id,provider,model) VALUES(?1,?2,?3)",
                params![task_id, provider, model],
            )?;
            (task_id, 1, 1)
        };

        let id = self.insert_dispatch(&task_id, generation, retry_of, version, workspace_write)?;
        self.remember_request(parent, request_id, &id)?;
        let task = self.snapshot(&id)?;
        if alone && workspace_write {
            // 出错时事务回滚，刚登记的一并撤销。
            self.check_directory(&task)?;
        }
        tx.commit()?;
        Ok((task, Some(LaunchPermit(id))))
    }

    fn clear_late_claims(&self, previous: &str) -> Result<(), StoreError> {
        self.ensure_late_claims()?;
        self.conn.execute(
            "DELETE FROM delegation_late_claims WHERE event_seq IN (
                   SELECT seq FROM delegation_events WHERE dispatch_id=?1)",
            [previous],
        )?;
        Ok(())
    }

    fn insert_dispatch(
        &self,
        task_id: &str,
        generation: u32,
        retry_of: Option<&str>,
        version: u32,
        workspace_write: bool,
    ) -> Result<String, StoreError> {
        let id = self.next_id()?;
        self.conn.execute(
            "INSERT INTO delegation_dispatches(dispatch_id,task_id,generation,retry_of,version,state,created_at)
             VALUES(?1,?2,?3,?4,?5,'reserved',?6)",
            params![id,task_id,generation,retry_of,version,now_ms()],
        )?;
        self.conn.execute(
            "INSERT INTO delegation_grants(dispatch_id,workspace_write) VALUES(?1,?2)",
            params![id, workspace_write],
        )?;
        Ok(id)
    }

    // 主会话可以换模型、换账号，执行者不跟着变。只有主会话已被别的会话接替时才不再往来。
    fn verify_parent(&self, task: &Delegation) -> Result<(), StoreError> {
        let parent = self.session_header(task.parent_id)?;
        require(task.model.is_some(), "model")?;
        require(parent.superseded_by.is_none(), "wrong_session")
    }

    /// 派发时可以不指定模型，或只写简称。启动后换成执行者实际用的那个，恢复和重派都以它为准。
    pub fn delegate_resolve_model(
        &self,
        dispatch_id: &str,
        model: &str,
        permit: &LaunchPermit,
    ) -> Result<Delegation, StoreError> {
        text(model, 1024)?;
        let tx = ImmediateTx::begin(&self.conn)?;
        let task = self.current(dispatch_id)?;
        self.launch(task.parent_id, dispatch_id, permit)?;
        self.conn.execute(
            "UPDATE delegation_models SET model=?1 WHERE task_id=?2",
            params![model, task.task_id],
        )?;
        let task = self.snapshot(dispatch_id)?;
        tx.commit()?;
        Ok(task)
    }

    // 重派和写入升级会继承旧成果。执行者身份对不上时，只能保留历史和停止旧任务。
    fn verify_child(&self, task: &Delegation) -> Result<(), StoreError> {
        let child = task.child_id.ok_or_else(|| invalid("unverified"))?;
        let session = self.session_header(child)?;
        require(session.provider == task.provider, "provider")?;
        require(session.profile == task.profile_id, "profile")?;
        require(
            task.child_native_id.as_ref() == Some(&session.cc_session_id)
                && session.cwd.as_ref() == Some(&task.cwd)
                && session.superseded_by.is_none(),
            "wrong_session",
        )
    }

    fn remember_request(
        &self,
        parent: i64,
        request: &str,
        dispatch: &str,
    ) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO delegation_requests(parent_id,request_id,dispatch_id) VALUES(?1,?2,?3)",
            params![parent, request, dispatch],
        )?;
        Ok(())
    }

    fn launch(
        &self,
        parent: i64,
        dispatch: &str,
        permit: &LaunchPermit,
    ) -> Result<Delegation, StoreError> {
        require(permit.0 == dispatch, "wrong_session")?;
        let task = self.current(dispatch)?;
        require(
            task.parent_id == parent && task.state == State::Reserved,
            "stale",
        )?;
        Ok(task)
    }

    pub fn delegate_bind(
        &self,
        parent: i64,
        dispatch_id: &str,
        child: i64,
        permit: &LaunchPermit,
    ) -> Result<Delegation, StoreError> {
        let tx = ImmediateTx::begin(&self.conn)?;
        let task = self.launch(parent, dispatch_id, permit)?;
        self.verify_parent(&task)?;
        let header = self.session_header(child)?;
        text(&header.cc_session_id, 1024)?;
        let occupied:bool=self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM delegation_runs WHERE parent_id=?1)
              OR EXISTS(SELECT 1 FROM delegation_dispatches WHERE child_id=?1 OR child_native_id=?2)",
            params![child,header.cc_session_id],|r|r.get(0),
        )?;
        require(
            child > 0
                && !occupied
                && header.provider == task.provider
                && header.profile == task.profile_id
                && header.cwd.as_deref() == Some(&task.cwd)
                && header.superseded_by.is_none(),
            "wrong_session",
        )?;
        self.conn.execute(
            "UPDATE delegation_dispatches SET child_id=?1, child_native_id=?2,state='running' WHERE dispatch_id=?3",
            params![child,header.cc_session_id,dispatch_id],
        )?;
        // 绑定时命名一次，重开、补充和返工都不覆盖用户的改名。
        let title = task.goal.split_whitespace().collect::<Vec<_>>().join(" ");
        self.adopt_agent_title(child, &title, now_ms())?;
        self.append(
            parent,
            Some(child),
            task.version,
            &DelegationAction {
                id: self.next_id()?,
                dispatch_id: dispatch_id.into(),
                version: task.version,
                kind: Kind::Request,
                body: task.goal,
                evidence: None,
                attachments: Vec::new(),
            },
        )?;
        let result = self.snapshot(dispatch_id)?;
        tx.commit()?;
        Ok(result)
    }

    /// 仅限宿主能确认从未启动的情况。归属未知时保留 reserved，重开也没有第二张许可。
    pub fn delegate_launch_failed(
        &self,
        parent: i64,
        dispatch_id: &str,
        reason: &str,
        permit: &LaunchPermit,
    ) -> Result<Delegation, StoreError> {
        text(reason, 16384)?;
        let tx = ImmediateTx::begin(&self.conn)?;
        let task = self.launch(parent, dispatch_id, permit)?;
        self.conn.execute(
            "UPDATE delegation_dispatches SET state='failed',terminated_at=?1 WHERE dispatch_id=?2",
            params![now_ms(), dispatch_id],
        )?;
        self.append(
            parent,
            None,
            task.version,
            &DelegationAction {
                id: self.next_id()?,
                dispatch_id: dispatch_id.into(),
                version: task.version,
                kind: Kind::Failure,
                body: reason.into(),
                evidence: None,
                attachments: Vec::new(),
            },
        )?;
        let result = self.snapshot(dispatch_id)?;
        tx.commit()?;
        Ok(result)
    }
}

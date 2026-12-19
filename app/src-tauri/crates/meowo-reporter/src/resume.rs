//! 包装进程可以比失败的 CLI 活得更久。只有启动检查和本次主会话的 hook 都到齐，才保存恢复计划。
//! 两个信号可以乱序。计划只在启动它的 App 进程内有效，重启或收不到 hook 时保留旧存档。
use crate::hook::HookEvent;
use meowo_store::{ResumeArchive, Store};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

pub const ENV: &str = "MEOWO_RESUME";

/// /clear 和嵌套 CLI 也会继承环境。新会话仍然按正常流程标记自己的账号。
pub fn token_for(session: &str) -> Option<String> {
    let marker = std::env::var(ENV).ok()?;
    let (token, id) = marker.split_once(':')?;
    (id == session && !token.is_empty()).then(|| token.to_owned())
}

struct Pending {
    archive: ResumeArchive,
    spawned: bool,
    connected: bool,
    external: Option<bool>,
}

static PENDING: LazyLock<Mutex<HashMap<String, Pending>>> = LazyLock::new(Default::default);

/// 失败、判重和中途返回都由 Drop 撤掉本次登记，不能撤掉另一次已启动的恢复。
pub struct Attempt {
    token: String,
    launched: bool,
}

impl Attempt {
    pub fn register(
        archive: ResumeArchive,
        token: String,
        env: &mut Vec<(String, String)>,
    ) -> Self {
        env.push((ENV.into(), format!("{token}:{}", archive.session)));
        let mut pending = PENDING.lock().unwrap_or_else(|p| p.into_inner());
        pending.insert(
            token.clone(),
            Pending {
                archive,
                spawned: false,
                connected: false,
                external: None,
            },
        );
        Self {
            token,
            launched: false,
        }
    }

    pub fn connected(&self) -> bool {
        PENDING
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&self.token)
            .is_some_and(|p| p.connected)
    }

    /// broker 判重之后、等待启动结果之前就让旧回执失效，重启失败也不能恢复旧登记。
    pub fn spawned(&self) {
        let mut pending = PENDING.lock().unwrap_or_else(|p| p.into_inner());
        let Some(mut current) = pending.remove(&self.token) else {
            return;
        };
        current.spawned = true;
        pending.retain(|_, p| !p.spawned || !p.archive.same_session(&current.archive));
        pending.insert(self.token.clone(), current);
    }

    pub fn launched(&mut self, store: &Store, external: bool) {
        let mut pending = PENDING.lock().unwrap_or_else(|p| p.into_inner());
        let Some(current) = pending.get_mut(&self.token) else {
            return;
        };
        self.launched = true;
        current.external = Some(external);
        if current.connected {
            let plan = pending.remove(&self.token).unwrap();
            drop(pending);
            save(store, plan, external);
        }
    }
}

/// PTY 可能连 SessionEnd 都没来得及发。按本次标识撤销，以免迟到的事件污染下一代。
pub fn cancel(token: &str) {
    PENDING
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(token);
}

impl Drop for Attempt {
    fn drop(&mut self) {
        if !self.launched {
            cancel(&self.token);
        }
    }
}

pub(crate) fn observe(
    store: &Store,
    token: &str,
    ev: &HookEvent,
    provider: &str,
    profile: Option<&str>,
) {
    if ev.from_subagent() {
        return;
    }
    let event = meowo_agent::by_id(provider).map_or(ev.hook_event_name.as_str(), |p| {
        p.canonical_event(&ev.hook_event_name)
    });
    match event {
        "SessionStart"
            if ev.cwd.as_deref().is_some_and(|cwd| !cwd.trim().is_empty())
                && !matches!(ev.source.as_deref(), Some("compact" | "clear")) => {}
        "UserPromptSubmit" | "SessionEnd" => {}
        _ => return,
    }
    let mut pending = PENDING.lock().unwrap_or_else(|p| p.into_inner());
    let Some(current) = pending.get_mut(token) else {
        return;
    };
    let plan = &current.archive;
    if !plan.belongs_to(store)
        || plan.session != ev.session_id
        || plan.provider != provider
        || plan.target.as_deref() != profile
    {
        return;
    }
    if event == "SessionEnd" {
        pending.remove(token);
        return;
    }
    current.connected = true;
    if let Some(external) = current.external {
        let plan = pending.remove(token).unwrap();
        drop(pending);
        save(store, plan, external);
    }
}

fn save(store: &Store, plan: Pending, external: bool) {
    if let Err(error) = store.commit_resume(&plan.archive, external) {
        eprintln!("保存恢复设置失败（会话 {}）: {error}", plan.archive.sid);
    }
}

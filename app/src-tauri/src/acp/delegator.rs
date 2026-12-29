//! 委派要用到的厂商差异。委派主流程只认这一层，不按 Agent 身份分支；没有实现的 Agent 不支持委派。

use std::collections::HashMap;

use meowo_protocol::delegation::Delegation;

use super::adapter::Launch;

/// 主会话处在哪些权限档时，写权限可以直接沿用，不必再问。
pub(crate) struct WriteModes {
    pub option: &'static str,
    /// 表示「沿用这家自己的配置」的选项值。
    pub inherited: &'static str,
    pub allowed: &'static [&'static str],
}

pub(crate) trait Delegator: Sync {
    /// 模型看到的宿主工具名前缀。
    fn tool_prefix(&self) -> &'static str {
        ""
    }
    fn write_modes(&self) -> WriteModes;
    /// 主会话此刻是不是完全访问。是的话，执行者的命令不再逐条问用户。
    fn full_access(&self, sid: i64) -> bool;
    /// 主会话此刻实际使用的模型。没有另外指定时，同一家的执行者沿用它。
    fn model(&self, sid: i64, native: &str, choices: &HashMap<String, String>) -> Option<String>;
    fn worker_matches(&self, sid: i64, native: Option<&str>, model: &str) -> bool;
    fn worker_matches_native(&self, sid: i64, native: Option<&str>) -> bool;
    fn worker_needs_restart(&self, _sid: i64) -> bool {
        false
    }
    /// 应用执行者输入框的手动设置变更，返回 true 表示需在空闲时重启进程生效。
    fn update_worker_settings(&self, sid: i64, task: &Delegation) -> Result<bool, String>;
    /// 执行者启动后实际用的模型。
    fn worker_model(&self, sid: i64) -> Option<String>;
    fn start_worker(&self, launch: &Launch, task: &Delegation) -> Result<i64, String>;
    /// 这次派发是否仍属于当前这一轮，没有被中断或补充取代。
    fn may_dispatch(&self, sid: i64, call: &str) -> bool;
    /// 弹一张审批卡，`goal` 列明要授权的全部任务。
    fn approve_write(&self, sid: i64, call: &str, goal: &str) -> Result<bool, String>;
}

/// 正在跑的主会话的委派接口。
pub(crate) fn of(sid: i64) -> Option<&'static dyn Delegator> {
    super::adapter::of(sid)?.delegator()
}

pub(crate) fn for_provider(provider: &str) -> Option<&'static dyn Delegator> {
    let protocol = meowo_agent::registry::by_id(provider)?.chat_protocol()?;
    super::adapter::for_protocol(&protocol).delegator()
}

pub(super) struct Claude;
pub(super) struct Codex;

impl Delegator for Claude {
    fn tool_prefix(&self) -> &'static str {
        "mcp__lead__"
    }
    fn write_modes(&self) -> WriteModes {
        WriteModes {
            option: "permission",
            inherited: "own",
            allowed: &["acceptEdits", "bypassPermissions"],
        }
    }
    fn full_access(&self, sid: i64) -> bool {
        super::claude::full_access(sid)
    }
    fn model(&self, sid: i64, _native: &str, _choices: &HashMap<String, String>) -> Option<String> {
        super::claude::effective_model(sid)
    }
    fn worker_matches(&self, sid: i64, native: Option<&str>, model: &str) -> bool {
        super::claude::worker_matches(sid, native, Some(model))
    }
    fn worker_matches_native(&self, sid: i64, native: Option<&str>) -> bool {
        super::claude::worker_matches_native(sid, native)
    }
    fn worker_needs_restart(&self, sid: i64) -> bool {
        super::claude::worker_needs_restart(sid)
    }
    fn update_worker_settings(&self, sid: i64, task: &Delegation) -> Result<bool, String> {
        super::claude::update_worker_settings(sid, task)
    }
    fn start_worker(&self, launch: &Launch, _task: &Delegation) -> Result<i64, String> {
        super::adapter::for_protocol(&meowo_agent::acp::ChatProtocol::ClaudeStreamJson).start(launch)
    }
    fn worker_model(&self, sid: i64) -> Option<String> {
        super::claude::effective_model(sid)
    }
    fn may_dispatch(&self, sid: i64, call: &str) -> bool {
        super::claude::may_dispatch(sid, call)
    }
    fn approve_write(&self, sid: i64, call: &str, goal: &str) -> Result<bool, String> {
        super::claude::approve_write(sid, call, goal)
    }
}

impl Delegator for Codex {
    fn write_modes(&self) -> WriteModes {
        // 报回的是实际 sandbox 与 approvalPolicy 的组合，不能只看审批档。
        WriteModes {
            option: "approval",
            inherited: "default",
            allowed: &["ask", "approveForMe", "yolo"],
        }
    }
    fn full_access(&self, sid: i64) -> bool {
        super::codex::full_access(sid)
    }
    fn model(&self, sid: i64, native: &str, choices: &HashMap<String, String>) -> Option<String> {
        super::codex::effective_model(sid, native, choices)
    }
    fn worker_matches(&self, sid: i64, native: Option<&str>, model: &str) -> bool {
        super::codex::worker_matches(sid, native, model)
    }
    fn worker_matches_native(&self, sid: i64, native: Option<&str>) -> bool {
        super::codex::worker_matches_native(sid, native)
    }
    fn update_worker_settings(&self, sid: i64, task: &Delegation) -> Result<bool, String> {
        super::codex::update_worker_settings(sid, task)
    }
    fn start_worker(&self, l: &Launch, task: &Delegation) -> Result<i64, String> {
        let policy = crate::delegation::pinned_policy(task)?;
        let sid = super::codex::start(l.app.clone(), l.broker.clone(), l.argv, l.cwd, l.env, Some(policy), None)?;
        super::codex::set_worker_effort(sid, task.effort.as_deref());
        Ok(sid)
    }
    fn worker_model(&self, sid: i64) -> Option<String> {
        super::codex::worker_model(sid)
    }
    fn may_dispatch(&self, sid: i64, call: &str) -> bool {
        super::codex::may_dispatch(sid, call)
    }
    fn approve_write(&self, sid: i64, call: &str, goal: &str) -> Result<bool, String> {
        super::codex::approve_write(sid, call, goal)
    }
}

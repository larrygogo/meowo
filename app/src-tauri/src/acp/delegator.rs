//! 委派要用到的厂商差异。委派主流程只认这一层，不按 Agent 身份分支；没有实现的 Agent 不支持委派。

use std::any::Any;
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
    /// 主会话此刻实际使用的模型。执行者必须用同一个。
    fn model(&self, sid: i64, native: &str, choices: &HashMap<String, String>) -> Option<String>;
    fn worker_matches(&self, sid: i64, native: Option<&str>, model: &str) -> bool;
    fn start_worker(&self, launch: &Launch, task: &Delegation) -> Result<i64, String>;
    /// 占住主会话，派发登记完之前不让它执行别的工具。返回值丢弃时释放。
    fn reserve(&self, sid: i64, call: &str) -> Result<Box<dyn Any>, String>;
    /// 这次派发是否仍属于用户当前的发话，没有被中断或补充取代。
    fn may_dispatch(&self, sid: i64, call: &str) -> bool;
    fn may_upgrade(&self, sid: i64, call: &str) -> bool;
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
    fn model(&self, sid: i64, _native: &str, _choices: &HashMap<String, String>) -> Option<String> {
        super::claude::effective_model(sid)
    }
    fn worker_matches(&self, sid: i64, native: Option<&str>, model: &str) -> bool {
        super::claude::worker_matches(sid, native, Some(model))
    }
    fn start_worker(&self, launch: &Launch, _task: &Delegation) -> Result<i64, String> {
        super::adapter::for_protocol(&meowo_agent::acp::ChatProtocol::ClaudeStreamJson).start(launch)
    }
    fn reserve(&self, sid: i64, call: &str) -> Result<Box<dyn Any>, String> {
        Ok(Box::new(super::claude::reserve_dispatch(sid, call)?))
    }
    fn may_dispatch(&self, sid: i64, call: &str) -> bool {
        super::claude::may_dispatch(sid, call)
    }
    fn may_upgrade(&self, sid: i64, call: &str) -> bool {
        super::claude::valid_upgrade(sid, call)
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
    fn model(&self, sid: i64, native: &str, choices: &HashMap<String, String>) -> Option<String> {
        super::codex::effective_model(sid, native, choices)
    }
    fn worker_matches(&self, sid: i64, native: Option<&str>, model: &str) -> bool {
        super::codex::worker_matches(sid, native, model)
    }
    fn start_worker(&self, l: &Launch, task: &Delegation) -> Result<i64, String> {
        let policy = crate::delegation::pinned_policy(task)?;
        super::codex::start(l.app.clone(), l.broker.clone(), l.argv, l.cwd, l.env, Some(policy), None)
    }
    fn reserve(&self, sid: i64, call: &str) -> Result<Box<dyn Any>, String> {
        super::codex::reserve_dispatch(sid, call)?;
        Ok(Box::new(()))
    }
    fn may_dispatch(&self, sid: i64, call: &str) -> bool {
        super::codex::valid_handover(sid, call) || super::codex::valid_upgrade(sid, call)
    }
    fn may_upgrade(&self, sid: i64, call: &str) -> bool {
        super::codex::valid_upgrade(sid, call)
    }
    fn approve_write(&self, sid: i64, call: &str, goal: &str) -> Result<bool, String> {
        super::codex::approve_write(sid, call, goal)
    }
}

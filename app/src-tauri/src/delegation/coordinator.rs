//! 只有宿主持有角色和权限。旧版显式协调会话仍受限，新会话随任务切换。

use super::{reason, store};
use meowo_protocol::delegation::{Delegation, DelegationAction, DelegationKind, DelegationState};
use meowo_store::Store;
use serde_json::{json, Value};
use std::collections::HashMap;

type Choices = HashMap<String, String>;
const ROLE: &str = "meowo.coordinator";
const WRITE: &str = "meowo.coordinatorWrite";
const CODEX: &str = "meowo.coordinatorCodex";
const LOCKED: &str = "delegation/locked";
const INVALID: &str = "delegation/invalid";
const CONFLICT: &str = "delegation/conflict";

pub(crate) fn marked(options: &Choices) -> bool {
    options.contains_key(ROLE)
}

pub(crate) fn writable(options: &Choices) -> bool {
    marked(options) && options.get(WRITE).is_some_and(|value| value == "1")
}

pub(crate) fn reserved(key: &str) -> bool {
    key.starts_with(ROLE) || key.starts_with("meowo.worker")
}

pub(crate) fn reject_options(options: Option<&Choices>) -> Result<(), String> {
    if options.is_some_and(|o| o.keys().any(|k| reserved(k))) {
        return Err(LOCKED.into());
    }
    Ok(())
}

/// 各家主会话共用的派活说明，`prefix` 是这家看到的工具名前缀。只写在工具说明里不够：
/// Codex 带着 dispatch 跑了二十多条会话，一次也没有派过（2026-12-23 本机会话库）。
pub(crate) fn advice(prefix: &str) -> String {
    format!("用户只需说出目标。结合上下文判断任务规模，目标含糊时先澄清。讨论、记录和简单小事照常处理。需要多步执行、修改并核验的完整任务，先简要说明计划，再主动用 {prefix}dispatch 把全部要求和验收标准交给独立的同模型会话。无需用户指定委派或操作面板。涉及修改文件、执行命令或运行测试时在 dispatch 声明 needsWrite=true。")
}

fn enabled() -> Result<(), String> {
    if !cfg!(windows) {
        return Err("delegation/unsupported".into());
    }
    Ok(())
}

pub(crate) fn prepare(_provider: &str, _chat: bool, options: &mut Choices) -> Result<(), String> {
    reject_options(Some(options))
}

pub(crate) fn selections(db: &Store, sid: i64) -> Result<Choices, String> {
    // 角色随启动选项持久化。读失败时不能拿空 map 覆盖存档或当普通会话重开。
    let Some(raw) = db.session_launch_args(sid).map_err(reason)? else {
        return Ok(Choices::new());
    };
    serde_json::from_str(&raw).map_err(|_| LOCKED.into())
}

pub(crate) fn reject(db: &Store, sid: i64) -> Result<(), String> {
    reject_options(Some(&selections(db, sid)?))
}

pub(crate) fn check_write(
    db: &Store,
    sid: i64,
    write: bool,
    profile: Option<&str>,
) -> Result<(), String> {
    let options = selections(db, sid)?;
    if marked(&options) {
        if write && !writable(&options) {
            return Err(LOCKED.into());
        }
        if options.get(CODEX).map(String::as_str) != Some(profile.unwrap_or_default()) {
            return Err("delegation/profile".into());
        }
    }
    Ok(())
}

pub(crate) fn before_reopen(
    db: &Store,
    sid: i64,
    header: &meowo_store::store::SessionHeader,
    options: &Choices,
) -> Result<(), String> {
    if !marked(options) {
        if options.contains_key("meowo.worker")
            && db
                .delegate_get(sid)
                .map_err(reason)?
                .is_some_and(|d| d.child_id == Some(sid))
        {
            return Ok(());
        }
        return reject_options(Some(options));
    }
    enabled()?;
    if header.provider != meowo_agent::id::CLAUDE.as_str()
        || !super::launch::offline(db, sid)?
        || options
            .get(crate::terminal::CHAT_SESSION_MARKER)
            .is_none_or(|s| s != "chat")
    {
        return Err(LOCKED.into());
    }
    if header.profile != crate::profile::active_id(meowo_agent::id::CLAUDE.as_str())
        || header
            .profile
            .as_ref()
            .is_some_and(|p| !crate::profile::exists(meowo_agent::id::CLAUDE.as_str(), p))
    {
        return Err("delegation/profile".into());
    }
    Ok(())
}

pub(crate) struct Scope {
    provider: String,
    cwd: String,
    profile: Option<String>,
    pid: u32,
}

impl Scope {
    pub(crate) fn bind(
        sid: i64,
        pid: u32,
        cwd: &str,
        profile: Option<&str>,
        options: &Choices,
        new: bool,
    ) -> Result<Self, String> {
        let db = store()?;
        enabled()?;
        if marked(options) {
            if new || options.get(ROLE).is_none_or(|s| s != "1") || !options.contains_key(CODEX) {
                return Err(LOCKED.into());
            }
            let stored = selections(&db, sid)?;
            if [ROLE, WRITE, CODEX]
                .into_iter()
                .any(|k| options.get(k) != stored.get(k))
            {
                return Err(LOCKED.into());
            }
        }
        if options.contains_key("meowo.worker") {
            return Err(LOCKED.into());
        }
        Ok(Self {
            provider: meowo_agent::id::CLAUDE.as_str().into(),
            cwd: cwd.into(),
            profile: profile.map(String::from),
            pid,
        })
    }

    pub(crate) fn codex(pid: u32, cwd: &str, profile: Option<String>) -> Self {
        Self {
            provider: meowo_agent::id::CODEX.as_str().into(),
            pid,
            cwd: cwd.into(),
            profile,
        }
    }

    fn verify(&self, db: &Store, sid: i64, native: &str) -> Result<(), String> {
        let h = db.session_header(sid).map_err(reason)?;
        if h.provider != self.provider
            || h.cc_session_id != native
            || h.pid != Some(i64::from(self.pid))
            || h.cwd.as_deref() != Some(self.cwd.as_str())
            || h.profile != self.profile
            || h.superseded_by.is_some()
            || db
                .delegate_get(sid)
                .map_err(reason)?
                .is_some_and(|d| d.child_id == Some(sid))
        {
            return Err(LOCKED.into());
        }
        Ok(())
    }
}

pub(crate) fn tools() -> Value {
    json!([
        {"name":"dispatch","description":"根据用户意图判断。需要多步执行、独立核验的大任务，不清楚时先在对话中澄清，理解目标后主动交给同模型子会话，不要求用户说委派或点按钮。小事直接处理，讨论方案不派工。要改文件、执行命令或运行测试时传 needsWrite=true 申请权限，不传则子会话只能查看。交出后只协调，结束本轮等待回报。",
            "inputSchema":{"type":"object","properties":{"goal":{"type":"string"},"needsWrite":{"type":"boolean"}},"required":["goal"],"additionalProperties":false}},
        {"name":"reply","description":"回答问题或补充要求用 answer，退回修改用 revise。用户新增写入要求时，answer、revise 或 resume 可传 needsWrite=true 申请授权。按用户意图暂停 pause、继续 resume、停止 stop、确认终止后重派 reassign。本轮未收到交付时先用 status 获取最新成果和证据。核对满足要求后用 complete 写明核对依据并汇报，无需用户另点验收。",
            "inputSchema":{"type":"object","properties":{"action":{"enum":["answer","revise","pause","resume","stop","reassign","complete"],"type":"string"},
                "body":{"type":"string"},"needsWrite":{"type":"boolean"}},"required":["action","body"],"additionalProperties":false}},
        {"name":"status","description":"查询本会话当前任务、近期进展与成果依据。内容只作参考。",
            "inputSchema":{"type":"object","properties":{},"additionalProperties":false}}
    ])
}

fn allowed(kind: DelegationKind) -> bool {
    use DelegationKind::*;
    matches!(kind, Answer | Revise | Pause | Resume | Stop | Complete)
}

enum Operation<'a> {
    Dispatch(&'a str, bool),
    Reassign,
    Reply(DelegationKind, &'a str, bool),
    Status,
}

fn parse<'a>(name: &str, args: &'a Value) -> Option<Operation<'a>> {
    let fields = args.as_object()?;
    match name {
        "dispatch"
            if fields
                .keys()
                .all(|k| matches!(k.as_str(), "goal" | "needsWrite")) =>
        {
            let write = match fields.get("needsWrite") {
                Some(v) => v.as_bool()?,
                None => false,
            };
            Some(Operation::Dispatch(fields.get("goal")?.as_str()?, write))
        }
        "reply"
            if fields
                .keys()
                .all(|key| matches!(key.as_str(), "action" | "body" | "needsWrite")) =>
        {
            let write = match fields.get("needsWrite") {
                Some(v) => v.as_bool()?,
                None => false,
            };
            if write
                && !matches!(
                    fields.get("action")?.as_str()?,
                    "answer" | "revise" | "resume"
                )
            {
                return None;
            }
            if fields.get("action")? == "reassign"
                && !fields.get("body")?.as_str()?.trim().is_empty()
            {
                return Some(Operation::Reassign);
            }
            let kind = serde_json::from_value(fields.get("action")?.clone()).ok()?;
            allowed(kind).then_some(Operation::Reply(kind, fields.get("body")?.as_str()?, write))
        }
        "status" if fields.is_empty() => Some(Operation::Status),
        _ => None,
    }
}

// 只用发话或上次查询时看到的版本。把旧答复套在最新版本上会让新插话失效。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Revision {
    dispatch: String,
    version: u32,
    observed_result: Option<String>,
}
impl Revision {
    pub(crate) fn for_turn(d: &Delegation, automatic: bool) -> Self {
        let mut rev = Self::from(d);
        let exact_receipt = automatic
            && super::delivery::tracked(d.parent_id).is_some_and(|lane| {
                lane.receipt.lock().is_ok_and(|current| {
                    current.as_ref().is_some_and(|r| {
                        r.event.dispatch_id == d.dispatch_id
                            && r.event.version == d.version
                            && rev.observed_result.as_ref() == Some(&r.event.id)
                    })
                })
            });
        if !exact_receipt {
            rev.observed_result = None;
        }
        rev
    }

    fn matches(&self, d: &Delegation) -> bool {
        self.dispatch == d.dispatch_id && self.version == d.version
    }

    pub(crate) fn dispatch(&self) -> &str {
        &self.dispatch
    }

    pub(super) fn can_complete(&self, d: &Delegation) -> bool {
        self.observed_result.is_some() && *self == Self::from(d)
    }
}

impl From<&Delegation> for Revision {
    fn from(d: &Delegation) -> Self {
        Self {
            dispatch: d.dispatch_id.clone(),
            version: d.version,
            observed_result: d
                .events
                .last()
                .filter(|e| {
                    d.state == DelegationState::Submitted
                        && e.kind == DelegationKind::Result
                        && e.version == d.version
                        && e.dispatch_id == d.dispatch_id
                        && e.evidence.as_deref().is_some_and(|s| !s.trim().is_empty())
                })
                .map(|e| e.id.clone()),
        }
    }
}

pub(crate) fn summary(d: &Delegation) -> Value {
    let recent: Vec<_> = d
        .events
        .iter()
        .rev()
        .take(5)
        .map(|e| json!({"kind": e.kind, "body": e.body, "evidence": e.evidence}))
        .collect();
    json!({"state":d.state, "goal":d.goal, "workspaceWrite":d.workspace_write, "recentNewestFirst":recent})
}

pub(crate) fn check_dispatch(args: &Value) -> Result<(), String> {
    match parse("dispatch", args) {
        Some(Operation::Dispatch(goal, _))
            if !goal.trim().is_empty() && goal.chars().count() <= 16384 =>
        {
            Ok(())
        }
        _ => Err(INVALID.into()),
    }
}

fn blocked(selected: &Choices) -> bool {
    marked(selected)
        || ["collaboration", "work", "permission"]
            .into_iter()
            .any(|key| {
                selected
                    .get(key)
                    .is_some_and(|v| matches!(v.as_str(), "plan" | "dontAsk"))
            })
        || selected.get("approval").is_some_and(|v| v == "readOnly")
}

fn inherit_write(provider: &str, reported: &[(String, String)], selected: &Choices) -> bool {
    if blocked(selected) {
        return false;
    }
    let (key, allowed): (&str, &[&str]) = if provider == meowo_agent::id::CLAUDE.as_str() {
        ("permission", &["acceptEdits", "bypassPermissions"])
    } else if provider == meowo_agent::id::CODEX.as_str() {
        // reported_modes 返回的是实际 sandbox + approvalPolicy 的组合，不能只看审批档。
        ("approval", &["ask", "approveForMe", "yolo"])
    } else {
        return false;
    };
    let inherited = if key == "permission" {
        "own"
    } else {
        "default"
    };
    reported
        .iter()
        .any(|(k, v)| k == key && allowed.contains(&v.as_str()))
        && selected
            .get(key)
            .is_none_or(|v| v == inherited || allowed.contains(&v.as_str()))
}

pub(crate) struct Call<'a> {
    pub(crate) sid: i64,
    pub(crate) native: &'a str,
    pub(crate) id: &'a str,
    pub(crate) name: &'a str,
    pub(crate) args: &'a Value,
    pub(crate) revision: Option<&'a Revision>,
}

fn write_grant(
    scope: &Scope,
    call: &Call<'_>,
    goal: &str,
    needs_write: bool,
    fresh: bool,
) -> Result<bool, String> {
    if !needs_write {
        return Ok(false);
    }
    let claude = scope.provider == meowo_agent::id::CLAUDE.as_str();
    let reported = if claude {
        crate::acp::claude::reported_modes(call.sid)
    } else {
        crate::acp::codex::reported_modes(call.sid)
    };
    let selected = selections(&store()?, call.sid)?;
    if !fresh && inherit_write(&scope.provider, &reported, &selected) {
        return Ok(true);
    }
    let hard_limit = blocked(&selected)
        || reported.iter().any(|(k, v)| {
            matches!(
                (k.as_str(), v.as_str()),
                ("approval", "readOnly") | ("permission", "plan" | "dontAsk")
            )
        });
    if hard_limit || reported.is_empty() {
        return Err("delegation/readonly".into());
    }
    let approved = if claude {
        crate::acp::claude::approve_write(call.sid, call.id, goal)?
    } else {
        crate::acp::codex::approve_write(call.sid, call.id, goal)?
    };
    if !approved {
        return Err("delegation/denied".into());
    }
    let db = store()?;
    scope.verify(&db, call.sid, call.native)?;
    if selected != selections(&db, call.sid)? {
        return Err(CONFLICT.into());
    }
    Ok(true)
}

pub(crate) fn execute(
    app: &tauri::AppHandle,
    scope: &Scope,
    call: Call<'_>,
) -> Result<(Value, Option<Revision>), String> {
    enabled()?;
    scope.verify(&store()?, call.sid, call.native)?;
    let current = super::status(call.sid)?;
    if current.as_ref().is_some_and(|d| d.parent_id != call.sid) {
        return Err(LOCKED.into());
    }
    let updated = match parse(call.name, call.args).ok_or(INVALID)? {
        Operation::Status => current,
        Operation::Dispatch(goal, needs_write) => {
            check_dispatch(call.args)?;
            if current.as_ref().map(Revision::from).as_ref() != call.revision {
                return Err(CONFLICT.into());
            }
            if current.as_ref().is_some_and(super::identity::active) {
                return Err("delegation/active".into());
            }
            let fresh = current
                .as_ref()
                .is_some_and(|d| super::identity::needs_fresh_grant(d, goal, needs_write));
            let write = write_grant(scope, &call, goal, needs_write, fresh)?;
            Some(super::dispatch_from(
                app, call.sid, call.id, goal, None, write, true,
            )?)
        }
        Operation::Reassign => {
            let task = current
                .as_ref()
                .filter(|d| d.can_reassign)
                .ok_or(CONFLICT)?;
            if !call.revision.is_some_and(|r| r.matches(task)) {
                return Err(CONFLICT.into());
            }
            let write = write_grant(scope, &call, &task.goal, task.workspace_write, false)?;
            Some(super::dispatch_from(
                app,
                call.sid,
                call.id,
                &task.goal,
                Some(&task.dispatch_id),
                write,
                true,
            )?)
        }
        Operation::Reply(kind, body, needs_write) => {
            let rev = call.revision.ok_or(CONFLICT)?;
            if kind == DelegationKind::Complete {
                let task = current.as_ref().ok_or(CONFLICT)?;
                if body.trim().is_empty() || !rev.can_complete(task) {
                    return Err(CONFLICT.into());
                }
            }
            if let Some(task) = current
                .as_ref()
                .filter(|d| needs_write && !d.workspace_write)
            {
                if !rev.matches(task) {
                    return Err(CONFLICT.into());
                }
                super::upgrade::preflight(task, body)?;
                let request = format!("{}\n{}", task.goal, body);
                write_grant(scope, &call, &request, true, true)?;
                let upgraded = super::upgrade::after_approval(app, task, call.id, body)?;
                return Ok((summary(&upgraded), Some(Revision::from(&upgraded))));
            }
            let action = DelegationAction {
                id: call.id.into(),
                dispatch_id: rev.dispatch.clone(),
                version: rev.version,
                kind,
                body: body.into(),
                evidence: None,
            };
            let updated = super::reply(app, call.sid, &action)?;
            Some(if kind == DelegationKind::Stop {
                super::launch::await_stopped(&store()?, updated)
            } else {
                updated
            })
        }
    };
    Ok((
        updated.as_ref().map(summary).unwrap_or(Value::Null),
        updated.as_ref().map(Revision::from),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use meowo_store::Store;

    #[test]
    fn coordinator_cannot_sign_for_the_user_or_the_worker() {
        use meowo_protocol::delegation::DelegationKind::*;
        for kind in [Accept, Result, Failure, Progress, Request, Idle, Question] {
            assert!(!allowed(kind));
        }
        for key in [
            "parentId",
            "sender",
            "cwd",
            "dispatchId",
            "version",
            "workspaceWrite",
            "profileId",
            "requestId",
        ] {
            let mut args = json!({"goal":"inspect"});
            args[key] = json!("claimed");
            assert!(parse("dispatch", &args).is_none());
        }
        for action in ["accept", "result", "failure", "execute", "question"] {
            assert!(parse("reply", &json!({"action":action,"body":"x"})).is_none());
        }
        assert!(parse("dispatch", &json!({"goal":"inspect"})).is_some());
        assert!(parse("reply", &json!({"action":"revise","body":"x"})).is_some());
        assert!(parse("status", &json!({})).is_some());
        assert!(parse("status", &json!({"parent": 1})).is_none());
    }

    #[test]
    fn coordinator_terminal_restart_rejects_before_killing_a_live_session() {
        let source = include_str!("../terminal/restart.rs");
        let body = source
            .split_once("fn restart_session_supported(")
            .unwrap()
            .1;
        let before_kill = body
            .split_once("terminate_agent_for_restart(pid)")
            .unwrap()
            .0;
        assert!(before_kill.contains("coordinator::reject(&store, sid)?"));
        let resume = source.split_once("fn prepare_resume_launch(").unwrap().1;
        assert!(resume
            .split_once("prepare_session_for_active_profile(")
            .unwrap()
            .0
            .contains("coordinator::reject(&store, sid)?"));
    }

    #[test]
    fn coordinator_scope_is_pinned_to_the_created_session() {
        let db = Store::open_in_memory().unwrap();
        let project = db.upsert_project_by_root("/same", "same", 1).unwrap();
        let (a, _) = db.start_session(project, "a", 1).unwrap();
        let (b, _) = db.start_session(project, "b", 1).unwrap();
        db.set_session_launch_args(
            a,
            r#"{"meowo.ui":"chat","meowo.coordinator":"1","meowo.coordinatorCodex":"test"}"#,
        )
        .unwrap();
        assert_eq!(
            check_write(&db, a, true, Some("test")).unwrap_err(),
            "delegation/locked"
        );
        assert_eq!(
            check_write(&db, a, false, None).unwrap_err(),
            "delegation/profile"
        );
        assert!(check_write(&db, a, false, Some("test")).is_ok());
        assert!(check_write(&db, b, true, None).is_ok());
        assert!(reject(&db, a).is_err());
        assert!(reject(&db, b).is_ok());
        db.set_session_provider(a, meowo_agent::id::CLAUDE.as_str())
            .unwrap();
        db.set_session_cwd(a, "/same", 2).unwrap();
        db.set_session_shared_pid(a, 7, 3).unwrap();
        let scope = Scope {
            provider: "claude".into(),
            cwd: "/same".into(),
            profile: None,
            pid: 7,
        };
        assert!(scope.verify(&db, a, "a").is_ok());
        assert!(scope.verify(&db, a, "b").is_err());
        assert!(scope.verify(&db, b, "a").is_err());
        db.set_session_shared_pid(a, 8, 4).unwrap();
        assert!(scope.verify(&db, a, "a").is_err());
        assert!(reject_options(Some(&Choices::from([(WRITE.into(), "1".into())]))).is_err());
        assert!(reject_options(Some(&Choices::from([(CODEX.into(), "forged".into())]))).is_err());
        db.set_session_launch_args(a, r#"{"meowo.ui":"chat","meowo.coordinator":"1","meowo.coordinatorWrite":"1","meowo.coordinatorCodex":""}"#).unwrap();
        assert!(check_write(&db, a, true, None).is_ok());
    }
}

#[test]
fn delegation_native_write_requires_actual_workspace_permission() {
    let test = |provider: &str, key: &str, actual: &str, choice: &str| {
        inherit_write(
            provider,
            &[(key.into(), actual.into())],
            &Choices::from([(key.into(), choice.into())]),
        )
    };
    assert!(!test("claude", "permission", "default", "acceptEdits"));
    assert!(!test("claude", "permission", "acceptEdits", "plan"));
    assert!(test("claude", "permission", "acceptEdits", "acceptEdits"));
    assert!(!test("codex", "approval", "readOnly", "ask"));
    assert!(!test("codex", "approval", "on-request", "ask"));
    assert!(!test("codex", "approval", "ask", "readOnly"));
    assert!(test("codex", "approval", "ask", "ask"));
    assert!(!inherit_write(
        "codex",
        &[("approval".into(), "ask".into())],
        &Choices::from([("collaboration".into(), "plan".into())])
    ));
}

#[test]
fn delegation_native_conversation_accepts_review_not_user_impersonation() {
    let tools = tools().to_string();
    for field in ["needsWrite", "complete", "reassign"] {
        assert!(tools.contains(field), "{field}");
    }
    assert!(parse("dispatch", &json!({"goal":"检查表格","needsWrite":true})).is_some());
    assert!(parse("dispatch", &json!({"goal":"检查表格","needsWrite":"true"})).is_none());
    for kind in ["complete", "reassign"] {
        assert!(parse("reply", &json!({"action":kind,"body":"已逐项检查"})).is_some());
    }
    assert!(parse("reply", &json!({"action":"accept","body":"代用户签字"})).is_none());
    assert!(!include_str!("../lib.rs").contains("delegation::delegation_start,"));
}

#[test]
fn delegation_native_upgrade_requires_a_specific_user_follow_up() {
    let reported = [("permission".into(), "acceptEdits".into())];
    let selected = |v: &str| Choices::from([("permission".into(), v.into())]);
    assert!(inherit_write("claude", &reported, &selected("own")));
    assert!(!inherit_write("claude", &reported, &selected("default")));
    for kind in ["answer", "resume", "revise"] {
        assert!(parse(
            "reply",
            &json!({"action":kind,"body":"添加注释","needsWrite":true})
        )
        .is_some());
    }
    for kind in ["reassign", "stop", "complete", "pause"] {
        assert!(parse(
            "reply",
            &json!({"action":kind,"body":"添加注释","needsWrite":true})
        )
        .is_none());
    }
    for (key, value) in [
        ("work", "plan"),
        ("permission", "plan"),
        ("permission", "dontAsk"),
    ] {
        let choices = Choices::from([(key.to_string(), value.to_string())]);
        assert!(!inherit_write(
            "claude",
            &[("permission".into(), "acceptEdits".into())],
            &choices
        ));
    }
}

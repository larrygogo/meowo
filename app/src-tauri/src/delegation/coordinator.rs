//! 只有宿主持有角色和权限。旧版显式协调会话仍受限，新会话随任务切换。

use super::dispatch::Order;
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
const AMBIGUOUS: &str = "delegation/ambiguous";
const UNKNOWN: &str = "delegation/unknown_task";
const SHARED: &str = "delegation/worktree 同时进行的任务都能改文件，会互相覆盖，这次没有派出。请在每件的 goal 里写明先用 git worktree add 新建独立的 worktree 和分支，只在里面改，然后重新派。只运行命令、不改文件的任务，或用户要求在当前目录改的，在 goal 里写明不用 worktree 和原因。";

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
/// 但默认要自己做。早先写成「主动交给子会话」，结果单独一件小事也会派出去。
pub(crate) fn advice(prefix: &str) -> String {
    format!("默认自己完成用户交代的事。只有一件事时，即使步骤多、要改代码、要跑测试，也自己做。查资料、排查问题和小修改也自己做，拿不准时自己做。只有这三种情况才用 {prefix}dispatch 派子任务：一是用户明确要求派子任务或并行处理，二是用户交代了两件以上互不相关的事、每件都要多步才能完成（例如各自改代码并跑测试）、同时做更快，三是已有任务在进行、用户又提了一件不相关的事。属于第二种时直接派，不要因为自己能依次做完就不派。查一下或改一处就完的几件小事仍自己做。用户说了不要派，就不派。派发时，互不相关的事各派一件，放进同一次 {prefix}dispatch。对已派出任务的补充或纠正，用 {prefix}reply 交给原来那件，不另派。会改同一批文件或有先后依赖的事不要并行派。执行者看不到这段对话，每件的 goal 都要写全目标、约束、可以改的范围和完成证据。要改文件、执行命令或运行测试的任务传 needsWrite=true。同时有两件以上任务时，每件要改代码的 goal 都必须写明：先用 git worktree add 新建独立的 worktree 和分支，只在里面改，并遵守项目自己的 worktree 规则。改的文件不同也要这样写。只读任务可以共用当前目录。")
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
            && super::own_task(db, sid)?.is_some()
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
            || super::own_task(db, sid)?.is_some()
        {
            return Err(LOCKED.into());
        }
        Ok(())
    }
}

pub(crate) fn tools() -> Value {
    json!([
        {"name":"dispatch","description":"把互不相关的事交给同模型的独立子任务，立即同时执行。默认自己做，仅在三种情况使用：用户明确要求派子任务或并行处理，用户交代了两件以上互不相关且每件都要多步完成的事，已有任务在进行而用户又提了一件不相关的事。只有一件事时自己做。要一起派的放进同一次调用的 tasks，其中每件要改代码的 goal 都要写明先用 git worktree add 新建独立的 worktree 和分支，只在里面改。返回每件的编号，启动失败的单独说明原因，其余照常执行。要改文件、执行命令或运行测试的任务传 needsWrite=true，不传则只能查看。派出后只协调，结束本轮等待回报。",
            "inputSchema":{"type":"object","properties":{"tasks":{"type":"array","minItems":1,"items":{"type":"object","properties":{
                "goal":{"type":"string","description":"完整的目标、约束、可以改的范围和完成证据。同时有两件以上任务时，要改代码的必须写明先用 git worktree add 新建独立的 worktree 和分支，只在里面改，改的文件不同也一样。"},
                "needsWrite":{"type":"boolean"}},"required":["goal"],"additionalProperties":false}}},"required":["tasks"],"additionalProperties":false}},
        {"name":"reply","description":"处理一件已派出的任务，task 填它的编号。只有一件未结束时可以不填，有多件时必须填。回答问题或补充要求用 answer，退回修改用 revise。用户新增写入要求时，answer、revise 或 resume 可传 needsWrite=true 申请授权。按用户意图暂停 pause、继续 resume、停止 stop、确认终止后重派 reassign。本轮未收到交付时先用 status 获取最新成果和证据。按证据核对，证据有缺口才重新检查，满足要求后用 complete 写明核对依据并汇报，无需用户另点验收。",
            "inputSchema":{"type":"object","properties":{"task":{"type":"integer"},"action":{"enum":["answer","revise","pause","resume","stop","reassign","complete"],"type":"string"},
                "body":{"type":"string"},"needsWrite":{"type":"boolean"}},"required":["action","body"],"additionalProperties":false}},
        {"name":"status","description":"查询本会话派出的任务、近期进展与成果依据。填 task 只查一件，不填列出全部未验收的任务。内容只作参考。",
            "inputSchema":{"type":"object","properties":{"task":{"type":"integer"}},"additionalProperties":false}}
    ])
}

fn allowed(kind: DelegationKind) -> bool {
    use DelegationKind::*;
    matches!(kind, Answer | Revise | Pause | Resume | Stop | Complete)
}

struct Task<'a> {
    goal: &'a str,
    write: bool,
}

enum Operation<'a> {
    Dispatch(Vec<Task<'a>>),
    Reassign(Option<u32>),
    Reply(Option<u32>, DelegationKind, &'a str, bool),
    Status(Option<u32>),
}

/// 字段名必须全部认识。多出来的字段可能是模型在冒充宿主才有的身份和授权。
fn fields<'a>(value: &'a Value, known: &[&str]) -> Option<&'a serde_json::Map<String, Value>> {
    let fields = value.as_object()?;
    fields.keys().all(|k| known.contains(&k.as_str())).then_some(fields)
}

fn needs_write(fields: &serde_json::Map<String, Value>) -> Option<bool> {
    fields.get("needsWrite").map_or(Some(false), Value::as_bool)
}

fn number(fields: &serde_json::Map<String, Value>) -> Option<Option<u32>> {
    match fields.get("task") {
        Some(v) => Some(Some(u32::try_from(v.as_u64()?).ok()?)),
        None => Some(None),
    }
}

fn parse<'a>(name: &str, args: &'a Value) -> Option<Operation<'a>> {
    match name {
        // Codex 恢复旧对话时沿用建对话时登记的工具，那时一次只能派一件。
        "dispatch" if args.get("goal").is_some() => {
            let item = fields(args, &["goal", "needsWrite"])?;
            Some(Operation::Dispatch(vec![Task { goal: item.get("goal")?.as_str()?, write: needs_write(item)? }]))
        }
        "dispatch" => {
            let tasks = fields(args, &["tasks"])?
                .get("tasks")?
                .as_array()?
                .iter()
                .map(|item| {
                    let item = fields(item, &["goal", "needsWrite"])?;
                    Some(Task { goal: item.get("goal")?.as_str()?, write: needs_write(item)? })
                })
                .collect::<Option<Vec<_>>>()?;
            (!tasks.is_empty()).then_some(Operation::Dispatch(tasks))
        }
        "reply" => {
            let fields = fields(args, &["task", "action", "body", "needsWrite"])?;
            let (task, write) = (number(fields)?, needs_write(fields)?);
            let action = fields.get("action")?;
            if write && !matches!(action.as_str()?, "answer" | "revise" | "resume") {
                return None;
            }
            let body = fields.get("body")?.as_str()?;
            if action == "reassign" && !body.trim().is_empty() {
                return Some(Operation::Reassign(task));
            }
            let kind = serde_json::from_value(action.clone()).ok()?;
            allowed(kind).then_some(Operation::Reply(task, kind, body, write))
        }
        "status" => Some(Operation::Status(number(fields(args, &["task"])?)?)),
        _ => None,
    }
}

/// 列给模型看的可选任务。报错时一并给出，它才能改对编号，而不是再猜一次。
fn choices(tasks: &[&Delegation]) -> String {
    if tasks.is_empty() {
        return "目前没有可选的任务。".into();
    }
    let list: Vec<_> = tasks
        .iter()
        .map(|d| {
            let state = serde_json::to_value(d.state).unwrap_or_default();
            format!("{} {}（{}）", d.number, super::task_name(&d.goal), state.as_str().unwrap_or_default())
        })
        .collect();
    format!("可选的任务：{}。", list.join("，"))
}

/// 只在没有歧义时才允许省略编号，绝不替模型猜。
fn pick(tasks: &[Delegation], wanted: Option<u32>, reassign: bool) -> Result<&Delegation, String> {
    let open: Vec<_> = tasks.iter().filter(|d| d.can_reassign == reassign).collect();
    let Some(wanted) = wanted else {
        return match open.as_slice() {
            [only] => Ok(only),
            [] => Err(CONFLICT.into()),
            _ => Err(format!("{AMBIGUOUS} 有多件任务，请用 task 指定编号。{}", choices(&open))),
        };
    };
    match tasks.iter().find(|d| d.number == wanted) {
        Some(task) if task.can_reassign == reassign => Ok(task),
        Some(_) => Err(CONFLICT.into()),
        None => Err(format!("{UNKNOWN} 任务 {wanted} 不存在或已结束。{}", choices(&open))),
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

/// 本轮看到的各件任务。每件单独核对，一件有更新不影响对另一件的答复。
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Seen(Vec<Revision>);

impl Seen {
    pub(crate) fn for_turn(sid: i64, automatic: bool) -> Result<Self, String> {
        let tasks = store()?.delegate_tasks(sid).map_err(reason)?;
        Ok(Self(tasks.iter().map(|d| Revision::for_turn(d, automatic)).collect()))
    }

    fn of(&self, d: &Delegation) -> Option<&Revision> {
        self.0.iter().find(|r| r.dispatch == d.dispatch_id)
    }

    /// 只更新刚看过的几件。其余保持原样，不能因为查了一件就当作全都看过。
    pub(crate) fn note(&mut self, shown: Seen) {
        self.0.retain(|r| shown.0.iter().all(|s| s.dispatch != r.dispatch));
        self.0.extend(shown.0);
    }
}

impl<'a> FromIterator<&'a Delegation> for Seen {
    fn from_iter<T: IntoIterator<Item = &'a Delegation>>(tasks: T) -> Self {
        Self(tasks.into_iter().map(Revision::from).collect())
    }
}

pub(crate) fn summary(d: &Delegation) -> Value {
    recent(d, 5)
}

fn recent(d: &Delegation, count: usize) -> Value {
    let recent: Vec<_> = d
        .events
        .iter()
        .rev()
        .take(count)
        .map(|e| json!({"kind": e.kind, "body": e.body, "evidence": e.evidence}))
        .collect();
    json!({"task":d.number, "name":super::task_name(&d.goal), "state":d.state, "canReassign":d.can_reassign,
        "goal":d.goal, "workspaceWrite":d.workspace_write, "recentNewestFirst":recent})
}

pub(crate) fn check_dispatch(sid: i64, args: &Value) -> Result<(), String> {
    let tasks = match parse("dispatch", args) {
        Some(Operation::Dispatch(tasks))
            if tasks.iter().all(|t| !t.goal.trim().is_empty() && t.goal.chars().count() <= 16384) => tasks,
        _ => return Err(INVALID.into()),
    };
    let db = store()?;
    if shares_directory(&tasks, &db.delegate_tasks(sid).map_err(reason)?) {
        let cwd = db.session_header(sid).map_err(reason)?.cwd.unwrap_or_default();
        if !meowo_git::git::related_roots(&cwd).is_empty() {
            return Err(SHARED.into());
        }
    }
    Ok(())
}

/// 有两件以上能改文件的任务同时进行，新派的却没提 worktree。模型时常漏写，在同一个目录里会互相覆盖。
/// 只核对有没有交代，不替它决定：不改文件的任务说明不用即可。
fn shares_directory(tasks: &[Task], open: &[Delegation]) -> bool {
    let writing = tasks.iter().filter(|t| t.write).count()
        + open.iter().filter(|d| d.workspace_write && super::identity::active(d)).count();
    writing > 1 && tasks.iter().any(|t| t.write && !t.goal.to_lowercase().contains("worktree"))
}

/// 一批任务合用一张审批卡，逐件写明能不能改文件。用户只看到需要写入的那几件会误以为只派了这些。
fn card_text(tasks: &[Task]) -> String {
    if let [only] = tasks {
        return only.goal.into();
    }
    let total = tasks.len();
    let rows: Vec<_> = tasks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let access = if t.write { "可以修改文件" } else { "只能查看" };
            format!("{}/{total}（{access}）{}", i + 1, t.goal)
        })
        .collect();
    rows.join("\n\n")
}

/// 逐件报告派发结果。全都没派出去才算这次调用失败。
fn outcome(goals: &[&str], results: &[Result<Delegation, String>], open: &[Delegation]) -> Result<Value, String> {
    let explain = |goal: &str, error: &String| match open.iter().find(|d| d.goal == goal) {
        Some(d) if error == "delegation/duplicate" => {
            let next = if d.can_reassign { "重做请用 reply 的 reassign" } else { "补充要求请用 reply" };
            format!("{error} 和任务 {} 的目标相同。{next}。", d.number)
        }
        _ => error.clone(),
    };
    let errors: Vec<_> = goals
        .iter()
        .zip(results)
        .map(|(goal, r)| r.as_ref().err().map(|e| explain(goal, e)))
        .collect();
    if errors.iter().all(Option::is_some) {
        let mut errors: Vec<_> = errors.into_iter().flatten().collect();
        errors.dedup();
        return Err(errors.join("\n"));
    }
    let rows: Vec<_> = goals
        .iter()
        .zip(results)
        .zip(errors)
        .map(|((goal, result), error)| match result {
            Ok(d) => json!({"task":d.number, "name":super::task_name(goal), "state":d.state, "workspaceWrite":d.workspace_write}),
            Err(_) => json!({"name":super::task_name(goal), "error":error}),
        })
        .collect();
    Ok(json!({"tasks":rows}))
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
    let Some(host) = crate::acp::delegator::for_provider(provider) else {
        return false;
    };
    let modes = host.write_modes();
    let (key, allowed, inherited) = (modes.option, modes.allowed, modes.inherited);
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
    pub(crate) seen: &'a Seen,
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
    let host = crate::acp::delegator::for_provider(&scope.provider).ok_or("delegation/unsupported")?;
    let reported = crate::acp::adapter::of(call.sid)
        .map(|a| a.reported_modes(call.sid))
        .unwrap_or_default();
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
    if !host.approve_write(call.sid, call.id, goal)? {
        return Err("delegation/denied".into());
    }
    let db = store()?;
    scope.verify(&db, call.sid, call.native)?;
    if selected != selections(&db, call.sid)? {
        return Err(CONFLICT.into());
    }
    Ok(true)
}

/// 返回给模型的内容，以及它因此看到的任务版本。
pub(crate) fn execute(
    app: &tauri::AppHandle,
    scope: &Scope,
    call: Call<'_>,
) -> Result<(Value, Seen), String> {
    enabled()?;
    let db = store()?;
    scope.verify(&db, call.sid, call.native)?;
    let tasks = db.delegate_tasks(call.sid).map_err(reason)?;
    let updated = match parse(call.name, call.args).ok_or(INVALID)? {
        Operation::Status(None) => {
            let count = if tasks.len() == 1 { 5 } else { 2 };
            let rows: Vec<_> = tasks.iter().map(|d| recent(d, count)).collect();
            return Ok((json!({"tasks":rows}), tasks.iter().collect()));
        }
        Operation::Status(Some(number)) => {
            // 已验收的也能查。主会话汇报时常要回看刚结束的那件。
            let history = db.delegate_history(call.sid).map_err(reason)?;
            let found = history.into_iter().find(|d| d.number == number);
            found.ok_or_else(|| {
                format!("{UNKNOWN} 没有任务 {number}。{}", choices(&tasks.iter().collect::<Vec<_>>()))
            })?
        }
        Operation::Dispatch(orders) => {
            check_dispatch(call.sid, call.args)?;
            let fresh = tasks.iter().any(|d| {
                orders.iter().any(|o| super::identity::needs_fresh_grant(d, o.goal, o.write))
            });
            let write = orders.iter().any(|o| o.write);
            let granted = write_grant(scope, &call, &card_text(&orders), write, fresh)?;
            let goals: Vec<_> = orders.iter().map(|o| o.goal).collect();
            let batch: Vec<_> = orders
                .iter()
                .map(|o| Order { goal: o.goal.into(), write: o.write && granted, retry_of: None })
                .collect();
            let results = super::dispatch::dispatch(app, call.sid, call.id, &batch)?;
            let open = db.delegate_tasks(call.sid).map_err(reason)?;
            let value = outcome(&goals, &results, &open)?;
            return Ok((value, results.iter().flatten().collect()));
        }
        Operation::Reassign(number) => {
            let task = pick(&tasks, number, true)?;
            if !call.seen.of(task).is_some_and(|r| r.matches(task)) {
                return Err(CONFLICT.into());
            }
            let write = write_grant(scope, &call, &task.goal, task.workspace_write, false)?;
            let order = Order { goal: task.goal.clone(), write, retry_of: Some(task.dispatch_id.clone()) };
            super::dispatch::dispatch(app, call.sid, call.id, &[order])?.remove(0)?
        }
        Operation::Reply(number, kind, body, needs_write) => {
            let task = pick(&tasks, number, false)?;
            let rev = call.seen.of(task).ok_or(CONFLICT)?;
            if kind == DelegationKind::Complete && (body.trim().is_empty() || !rev.can_complete(task)) {
                return Err(CONFLICT.into());
            }
            if needs_write && !task.workspace_write {
                if !rev.matches(task) {
                    return Err(CONFLICT.into());
                }
                super::upgrade::preflight(task, body)?;
                let request = format!("{}\n{}", task.goal, body);
                write_grant(scope, &call, &request, true, true)?;
                super::upgrade::after_approval(app, task, call.id, body)?
            } else {
                let action = DelegationAction {
                    id: call.id.into(),
                    dispatch_id: rev.dispatch.clone(),
                    version: rev.version,
                    kind,
                    body: body.into(),
                    evidence: None,
                };
                let updated = super::reply(app, call.sid, &action)?;
                if kind == DelegationKind::Stop {
                    super::launch::await_stopped(&db, updated)
                } else {
                    updated
                }
            }
        }
    };
    Ok((summary(&updated), std::iter::once(&updated).collect()))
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
            let mut args = json!({"tasks":[{"goal":"inspect"}]});
            args["tasks"][0][key] = json!("claimed");
            assert!(parse("dispatch", &args).is_none());
            args = json!({"tasks":[{"goal":"inspect"}]});
            args[key] = json!("claimed");
            assert!(parse("dispatch", &args).is_none());
        }
        for action in ["accept", "result", "failure", "execute", "question"] {
            assert!(parse("reply", &json!({"action":action,"body":"x"})).is_none());
        }
        assert!(parse("dispatch", &json!({"tasks":[{"goal":"inspect"}]})).is_some());
        assert!(parse("dispatch", &json!({"tasks":[]})).is_none());
        assert!(parse("reply", &json!({"action":"revise","body":"x"})).is_some());
        assert!(parse("status", &json!({})).is_some());
        assert!(parse("status", &json!({"parent": 1})).is_none());
        assert!(parse("status", &json!({"task": 1})).is_some());
        for task in [json!("1"), json!(-1), json!(1.5), json!(null)] {
            assert!(parse("status", &json!({"task": task})).is_none());
            assert!(parse("reply", &json!({"task":task,"action":"stop","body":"x"})).is_none());
        }
    }

    fn tasks(db: &Store, goals: &[&str]) -> Vec<Delegation> {
        let project = db.upsert_project_by_root("/t", "t", 1).unwrap();
        let (sid, _) = db.start_session(project, "p", 1).unwrap();
        db.set_session_cwd(sid, "/t", 2).unwrap();
        db.set_session_provider(sid, "codex").unwrap();
        for goal in goals {
            db.delegate_reserve_bound(sid, goal, goal, "/t", None, None, false, "codex", "m").unwrap();
        }
        db.delegate_tasks(sid).unwrap()
    }

    #[test]
    fn delegation_parallel_number_may_be_omitted_only_when_unambiguous() {
        let db = Store::open_in_memory().unwrap();
        let mut both = tasks(&db, &["修正日期\n细节", "补充说明"]);
        let error = pick(&both, None, false).unwrap_err();
        assert!(error.starts_with(AMBIGUOUS));
        assert!(error.contains("1 修正日期（reserved）") && error.contains("2 补充说明"), "{error}");
        assert_eq!(pick(&both, Some(2), false).unwrap().goal, "补充说明");
        let error = pick(&both, Some(3), false).unwrap_err();
        assert!(error.starts_with(UNKNOWN) && error.contains("1 修正日期"), "{error}");
        // 停下的任务不占用省略编号的资格，但可以点名重派。
        both[0].can_reassign = true;
        assert_eq!(pick(&both, None, false).unwrap().number, 2);
        assert_eq!(pick(&both, None, true).unwrap().number, 1);
        assert_eq!(pick(&both, Some(1), false).unwrap_err(), CONFLICT);
        assert_eq!(pick(&[], None, false).unwrap_err(), CONFLICT);
    }

    #[test]
    fn delegation_parallel_versions_are_tracked_per_task() {
        let db = Store::open_in_memory().unwrap();
        let both = tasks(&db, &["a", "b"]);
        let mut seen: Seen = both.iter().collect();
        let mut moved = both[1].clone();
        moved.version += 1;
        assert!(seen.of(&both[0]).unwrap().matches(&both[0]));
        assert!(!seen.of(&moved).unwrap().matches(&moved));
        seen.note(std::iter::once(&moved).collect());
        assert!(seen.of(&moved).unwrap().matches(&moved));
        assert!(seen.of(&both[0]).unwrap().matches(&both[0]));
        assert_eq!(seen.0.len(), 2);
        assert!(Seen::default().of(&both[0]).is_none());
    }

    #[test]
    fn delegation_parallel_batch_shares_one_card_and_reports_each_result() {
        let args = json!({"tasks":[{"goal":"改日期","needsWrite":true},{"goal":"查资料"}]});
        let Some(Operation::Dispatch(orders)) = parse("dispatch", &args) else {
            panic!("没有识别出一批任务");
        };
        let card = card_text(&orders);
        assert!(card.contains("1/2（可以修改文件）改日期") && card.contains("2/2（只能查看）查资料"));
        assert_eq!(card_text(&orders[..1]), "改日期");

        let db = Store::open_in_memory().unwrap();
        let open = tasks(&db, &["改日期"]);
        let duplicate = || Err("delegation/duplicate".to_string());
        let goals = ["改日期", "查资料"];
        let value = outcome(&goals, &[Ok(open[0].clone()), Err("delegation/unavailable".into())], &open).unwrap();
        assert_eq!(value["tasks"][0]["task"], 1);
        assert_eq!(value["tasks"][1]["error"], "delegation/unavailable");
        let error = outcome(&goals[..1], &[duplicate()], &open).unwrap_err();
        assert!(error.starts_with("delegation/duplicate") && error.contains("任务 1"));
    }

    #[test]
    fn delegation_parallel_writers_must_say_where_they_work() {
        let db = Store::open_in_memory().unwrap();
        let task = |goal, write| Task { goal, write };
        let plain = [task("改 a", true), task("改 b", true)];
        assert!(shares_directory(&plain, &[]));
        assert!(shares_directory(&[task("在 worktree 里改 a", true), task("改 b", true)], &[]));
        assert!(!shares_directory(&[task("在 worktree 里改 a", true), task("不用 Worktree，只跑测试", true)], &[]));
        // 单独一件，或其余只能查看，在当前目录改即可。
        assert!(!shares_directory(&plain[..1], &[]));
        assert!(!shares_directory(&[task("改 a", true), task("查看 b", false)], &[]));
        let mut open = tasks(&db, &["进行中"]);
        assert!(!shares_directory(&plain[..1], &open));
        open[0].workspace_write = true;
        assert!(shares_directory(&plain[..1], &open));
        open[0].state = DelegationState::Accepted;
        assert!(!shares_directory(&plain[..1], &open));
    }

    #[test]
    fn delegation_advice_defaults_to_working_alone() {
        let texts = [advice("x_"), tools()[0]["description"].as_str().unwrap().into()];
        for text in texts {
            for rule in ["默认自己", "明确要求", "两件以上互不相关", "已有任务在进行"] {
                assert!(text.contains(rule), "{rule}");
            }
            assert!(!text.contains("主动"));
        }
        for rule in ["不要并行派", "worktree", "x_reply", "拿不准时自己做", "用户说了不要派，就不派"] {
            assert!(advice("x_").contains(rule), "{rule}");
        }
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
    assert!(parse("dispatch", &json!({"tasks":[{"goal":"检查表格","needsWrite":true}]})).is_some());
    assert!(parse("dispatch", &json!({"tasks":[{"goal":"检查表格","needsWrite":"true"}]})).is_none());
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

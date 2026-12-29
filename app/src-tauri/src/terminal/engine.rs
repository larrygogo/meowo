//! 在原对话里换引擎（Codex、Claude Code、Kimi Code 等之间）。只管对话会话。
//!
//! 会话行、对话日志、标题和排着的消息都不动，只把会话行改指另一个原生会话：
//! - 第一次用这个引擎：新建原生会话，第一句话自动带上前文摘录（`acp::handoff_context`）；
//! - 用过的：接回原来那个，只补它没看过的内容。
//!
//! 失败就指回原来的原生会话再打开一次。换下来的 id 都有记录，旧进程迟到的上报不会另建卡片。

use std::collections::HashMap;

use super::{account, chat, source};
use crate::acp::handoff_context::{self, Pending};
use crate::model_sources::{self, ModelSource};
use meowo_agent::{AgentPlugin, LaunchChoice};
use meowo_protocol::journal::JournalBody;
use meowo_store::bindings::Binding;
use tauri::Manager as _;

const BUSY: &str = "settings/source_busy";
const CHANGED: &str = "settings/session_gone";

type Choices = HashMap<String, String>;

/// 放行程度：(改文件, 跑命令)，越大越宽。只规划档和跟随 CLI 配置的档说不清，不参与比较。
fn breadth(choice: &LaunchChoice) -> Option<(u8, u8)> {
    use meowo_agent::Ask;
    let rank = |ask: Ask| match ask {
        Ask::Always | Ask::Blocked => 0,
        Ask::Risky => 1,
        _ => 2,
    };
    choice.traits.filter(|t| !t.plan_only).map(|t| (rank(t.edits), rank(t.commands)))
}

fn permission_option(agent: &dyn AgentPlugin) -> Option<&'static meowo_agent::LaunchOption> {
    agent.launch_options().iter().find(|o| o.id == "permission" || o.id == "approval")
}

fn picked(agent: &dyn AgentPlugin, args: &Choices) -> Option<&'static LaunchChoice> {
    let option = permission_option(agent)?;
    option.choices.iter().find(|c| Some(c.id) == args.get(option.id).map(String::as_str))
}

/// 目标引擎用哪一档权限：
/// - 前端传入「设置 › Agent」里为目标引擎配置的默认权限且合法时，按设置走（与新建会话一致）；
/// - 未传（老客户端/脚本调用）或值不在声明表里时，退回保守策略：沿用本对话里不比现在宽的非高危档，
///   否则从目标引擎最严的一档开始。
fn set_permission(
    from: &dyn AgentPlugin,
    now: &Choices,
    to: &dyn AgentPlugin,
    preferred: Option<&str>,
    args: &mut Choices,
) -> Result<(), String> {
    if let (Some(option), Some(wanted)) = (permission_option(to), preferred) {
        if let Some(choice) = option.choices.iter().find(|c| c.id == wanted) {
            args.insert(option.id.into(), choice.id.into());
            return Ok(());
        }
    }
    // 没选过、跟随 CLI 配置，或者本来就全放行：任何一档都不算放宽。
    let limit = picked(from, now).filter(|c| !c.risk).and_then(breadth);
    let within = |choice: &LaunchChoice| match (breadth(choice), limit) {
        (Some((edits, commands)), Some((e, c))) => !choice.risk && edits <= e && commands <= c.max(1),
        (None, Some(_)) => false,
        (_, None) => true,
    };
    if let Some(saved) = picked(to, args) {
        // 两边都曾开过完全访问也不沿用。换回去以后需要用户重新选择。
        if !saved.risk && within(saved) {
            return Ok(());
        }
    }
    let strictest = permission_option(to)
        .and_then(|option| {
            let choices = option.choices.iter().filter(|c| !c.risk);
            choices.filter_map(|c| Some((breadth(c)?, option.id, c))).min_by_key(|(b, ..)| *b)
        });
    match strictest {
        Some((_, id, choice)) if within(choice) => {
            args.insert(id.into(), choice.id.into());
            Ok(())
        }
        None if limit.is_none() => Ok(()),
        _ => Err("settings/engine_permission".into()),
    }
}

/// 目标引擎要用的原生会话。
struct Target {
    agent: &'static dyn AgentPlugin,
    profile: Option<String>,
    args: Choices,
    /// 用过的原生会话；None = 新建。
    prior: Option<Binding>,
}

fn target(
    store: &meowo_store::Store,
    sid: i64,
    from: (&dyn AgentPlugin, &Choices),
    agent: &'static dyn AgentPlugin,
    choice: Option<(ModelSource, String)>,
    permission: Option<&str>,
    dir: &str,
) -> Result<Target, String> {
    // 从没得到过它回答的不算用过：Codex 这时还没存盘，接不回来。
    let prior = store
        .last_binding(sid, agent.id().as_str())
        .map_err(|e| e.to_string())?
        .filter(|b| b.seen != i64::MIN && saved_natively(agent, b));
    let mut args: Choices = prior
        .as_ref()
        .and_then(|b| b.launch_args.as_deref())
        .and_then(|json| serde_json::from_str(json).ok())
        .unwrap_or_default();
    args.insert(super::CHAT_SESSION_MARKER.into(), "chat".into());
    set_permission(from.0, from.1, agent, permission, &mut args)?;
    let profile = match choice {
        Some((source, model)) => {
            if args.get("model") != Some(&model) {
                args.remove("effort");
            }
            args.insert("model".into(), model);
            model_sources::select(agent, source, &mut args, std::path::Path::new(dir))?
        }
        None => match &prior {
            Some(binding) => binding.profile.clone(),
            None => crate::profile::active_id(agent.id().as_str()),
        },
    };
    Ok(Target { agent, profile, args, prior })
}

fn saved_natively(agent: &dyn AgentPlugin, binding: &Binding) -> bool {
    let dir = crate::profile::data_dir(agent.id().as_str(), binding.profile.as_deref());
    agent
        .telemetry()
        .and_then(|cap| cap.transcript())
        .and_then(|spec| spec.resume_files(dir.as_deref(), &binding.native_id).ok())
        .is_some_and(|files| !files.is_empty())
}

fn dump(args: &Choices) -> Result<String, String> {
    serde_json::to_string(args).map_err(|e| e.to_string())
}

/// `provider` 是目标引擎，`from` 是菜单里显示的当前引擎。`source`、`model` 不传就用那家当前的账号和默认模型。
#[tauri::command]
pub(crate) async fn switch_session_engine(
    app: tauri::AppHandle,
    session_id: i64,
    from: String,
    provider: String,
    source: Option<ModelSource>,
    model: Option<String>,
    permission: Option<String>,
) -> Result<(), String> {
    if source.is_some() != model.is_some() {
        return Err("settings/model_source_unavailable".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        switch_blocking(&app, session_id, &from, &provider, source.zip(model), permission.as_deref())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn switch_blocking(
    app: &tauri::AppHandle,
    sid: i64,
    from: &str,
    provider: &str,
    choice: Option<(ModelSource, String)>,
    permission: Option<&str>,
) -> Result<(), String> {
    let state = app.state::<crate::AppState>();
    let store = crate::open_store(&state.db_path)?;
    crate::delegation::check_session_change(&store, sid)?;
    crate::delegation::coordinator::reject(&store, sid)?;
    let header = store.session_header(sid).map_err(|_| CHANGED)?;
    if header.provider != from || from == provider || header.archived || header.superseded_by.is_some() {
        return Err(CHANGED.into());
    }
    if header.pending_review.is_some() {
        return Err(BUSY.into());
    }
    let current = meowo_agent::by_id(from).ok_or(CHANGED)?;
    let agent = chat::chat_agent_ready(provider)?;
    crate::agent_launch::check_command(agent)?;
    source::ensure_idle(&state, &store, sid, &header)?;
    let dir = super::validate_new_session_cwd(header.cwd.as_deref().ok_or("terminal/cwd_missing")?)?;
    let previous = store.session_launch_args(sid).map_err(|_| CHANGED)?;
    let now: Choices = previous.as_deref().map(serde_json::from_str).transpose().map_err(|_| CHANGED)?.unwrap_or_default();
    // 可能要现问 CLI 的模型清单，放在占用会话之前。
    let mut to = target(&store, sid, (current, &now), agent, choice, permission, &dir)?;
    // 前文从对话日志取：改动前开的老会话先导入一次。
    crate::chat::ensure_journal_for(sid);

    let _slot = chat::ContinueInChatSlot::take(sid).ok_or(BUSY)?;
    let latest = store.session_header(sid).map_err(|_| CHANGED)?;
    if latest.archived || latest.superseded_by.is_some() || latest.provider != from
        || latest.cc_session_id != header.cc_session_id
        || latest.profile != header.profile
        || store.session_launch_args(sid).map_err(|_| CHANGED)? != previous
    {
        return Err(CHANGED.into());
    }
    source::ensure_idle(&state, &store, sid, &latest)?;
    source::stop_chat(sid)?;

    let restore_activity = || {
        if latest.status == "ended" {
            store.end_session(sid, crate::now_ms()).map_err(|e| e.to_string())
        } else {
            chat::reopen_after_switch(app.clone(), state.ptys.clone(), sid)
        }
    };
    let at = match crate::journal::cursor(sid) {
        Ok(at) => at,
        Err(error) => return source::switch_or_recover(
            || Err(error),
            restore_activity,
        ),
    };
    // 换下来的引擎看到了哪里：自己带着的前文还没用上，就停在它上一次看到的位置。
    let old = Binding {
        native_id: header.cc_session_id.clone(),
        provider: header.provider.clone(),
        profile: header.profile.clone(),
        launch_args: previous.clone(),
        seen: handoff_context::unread(sid).map_or(at, |pending| pending.seen),
    };
    handoff_context::mark(&mut to.args, Pending { seen: to.prior.as_ref().map_or(i64::MIN, |b| b.seen), at });
    let result = source::switch_or_recover(
        || open(app, &store, sid, &header, &old, &to, &dir),
        || {
            if crate::acp::is_active(sid) {
                source::stop_chat(sid)?;
            }
            let native = store.session_header(sid).map_err(|e| e.to_string())?.cc_session_id;
            if native != old.native_id {
                store.restore_binding(sid, &native, &old, to.prior.as_ref(), crate::now_ms()).map_err(|e| e.to_string())?;
            }
            restore_activity()
        },
    );
    if result.is_ok() {
        let (a, b) = (current.display_name(), agent.display_name());
        let body = JournalBody::Status {
            // 旧版界面不认识这种行，会照写 text。
            text: format!("已从 {a} 切换到 {b}"),
            label: Some(format!("{a}\n{b}")),
            presentation: "engine-switched".into(),
        };
        crate::journal::put_now(app, sid, format!("engine-switch:{at}"), None, body);
        crate::acp::failure::clear(sid);
    }
    crate::watch::emit_board_changed(app, "session-engine");
    result
}

fn open(
    app: &tauri::AppHandle,
    store: &meowo_store::Store,
    sid: i64,
    header: &meowo_store::store::SessionHeader,
    old: &Binding,
    to: &Target,
    dir: &str,
) -> Result<(), String> {
    let broker = app.state::<crate::AppState>().ptys.clone();
    let provider = to.agent.id().as_str();
    let args = dump(&to.args)?;
    if let Some(prior) = &to.prior {
        // 先同步再提交。进程在这里退出时，绝不能让旧的完全访问权限早于新权限和前文游标生效。
        if prior.profile != to.profile
            && account::prepare_from_profile(to.agent, &prior.native_id, prior.profile.clone(), to.profile.clone())? != to.profile
        {
            return Err("settings/source_missing_history".into());
        }
        let next = Binding { profile: to.profile.clone(), launch_args: Some(args), ..prior.clone() };
        store.switch_binding(sid, &old.native_id, &next, old.seen, crate::now_ms()).map_err(|e| e.to_string())?;
        chat::reopen_after_switch(app.clone(), broker, sid)?;
    } else {
        super::prepare_launch_profile(provider, to.profile.as_deref(), dir);
        let mut row = header.clone();
        row.provider = provider.into();
        row.profile = to.profile.clone();
        let mut selections = to.args.clone();
        selections.remove(super::CHAT_SESSION_MARKER);
        let (env, argv) = chat::launch_as_given(to.agent, &row, dir, &mut selections)?;
        let adopt = crate::acp::adapter::Adopt { sid, expected: old.native_id.clone(), seen: old.seen, launch_args: args };
        crate::acp::start_into(app.clone(), broker, provider, &argv, dir, &env, &selections, Some(&adopt))?;
    }
    crate::acp::is_active(sid).then_some(()).ok_or_else(|| CHANGED.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moved(from: (&str, &str, &str), to: &str, saved: &[(&str, &str)]) -> Result<Choices, String> {
        moved_with(from, to, None, saved)
    }

    fn moved_with(from: (&str, &str, &str), to: &str, preferred: Option<&str>, saved: &[(&str, &str)]) -> Result<Choices, String> {
        let now = Choices::from([(from.1.to_string(), from.2.to_string())]);
        let mut args: Choices = saved.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let agent = |id| meowo_agent::by_id(id).unwrap();
        set_permission(agent(from.0), &now, agent(to), preferred, &mut args).map(|_| args)
    }

    #[test]
    fn configured_permission_is_applied_when_switching_engines() {
        let claude_ask = ("claude", "permission", "default");
        assert_eq!(moved_with(claude_ask, "codex", Some("yolo"), &[]).unwrap()["approval"], "yolo");
        assert_eq!(moved_with(claude_ask, "codex", Some("ask"), &[("approval", "readOnly")]).unwrap()["approval"], "ask");
        assert_eq!(moved_with(claude_ask, "codex", Some("default"), &[]).unwrap()["approval"], "default");
        assert_eq!(moved_with(claude_ask, "antigravity", Some("fullAccess"), &[]).unwrap()["approval"], "fullAccess");
        // 不在目标引擎声明表里的值退回保守策略，不写脏数据。
        assert_eq!(moved_with(claude_ask, "codex", Some("nonexistent"), &[]).unwrap()["approval"], "readOnly");
    }

    #[test]
    fn full_access_is_never_carried_to_another_agent() {
        for (from, to, option, strictest) in [
            (("claude", "permission", "bypassPermissions"), "codex", "approval", "readOnly"),
            (("codex", "approval", "yolo"), "claude", "permission", "default"),
            (("codex", "approval", "yolo"), "kimi", "permission", "manual"),
            (("kimi", "permission", "auto"), "claude", "permission", "default"),
        ] {
            assert_eq!(moved(from, to, &[]).unwrap()[option], strictest, "{from:?} → {to}");
        }
    }

    #[test]
    fn asking_for_approval_is_not_loosened() {
        let ask = ("claude", "permission", "default");
        assert_eq!(moved(ask, "codex", &[]).unwrap()["approval"], "readOnly");
        // 以前在这条对话里给过它完全访问，现在收紧了：不再沿用。
        assert_eq!(moved(ask, "codex", &[("approval", "yolo")]).unwrap()["approval"], "readOnly");
        // Antigravity 最严的一档也会直接改文件。
        assert_eq!(moved(ask, "antigravity", &[]).unwrap_err(), "settings/engine_permission");
        assert!(moved(("claude", "permission", "own"), "antigravity", &[]).is_ok());
    }

    #[test]
    fn returning_from_full_access_never_reactivates_saved_full_access() {
        let from = ("claude", "permission", "bypassPermissions");
        assert_eq!(moved(from, "codex", &[("approval", "yolo")]).unwrap()["approval"], "readOnly");
        assert_eq!(moved(from, "kimi", &[("permission", "auto")]).unwrap()["permission"], "manual");
    }

    #[test]
    fn going_back_keeps_what_was_chosen_there_unless_it_is_wider() {
        assert_eq!(moved(("claude", "permission", "auto"), "kimi", &[("permission", "yolo")]).unwrap()["permission"], "yolo");
        assert_eq!(moved(("claude", "permission", "auto"), "codex", &[("approval", "yolo")]).unwrap()["approval"], "readOnly");
    }
}

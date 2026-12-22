//! 同一家 Agent 按原会话 ID 接回。目标账号只传给这一轮启动，不能临时改全局账号。
use super::{account, chat, restart};
use crate::model_sources::{self, ModelSource, ResumeSource};
use crate::session_settings;
use meowo_store::{store::SessionHeader, Store};
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};
use tauri::Manager as _;

const BUSY: &str = "settings/source_busy";
const CHANGED: &str = "settings/session_gone";
const UNAVAILABLE: &str = "settings/model_source_unavailable";
static SWITCHING: LazyLock<Mutex<HashSet<i64>>> = LazyLock::new(Default::default);

struct SwitchSlot(i64);
impl SwitchSlot {
    fn claim(sid: i64) -> Result<Self, String> {
        let mut ids = SWITCHING
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if !ids.insert(sid) {
            return Err(BUSY.into());
        }
        Ok(Self(sid))
    }
}
impl Drop for SwitchSlot {
    fn drop(&mut self) {
        SWITCHING
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(&self.0);
    }
}

pub(crate) fn check_not_switching(sid: i64) -> Result<(), String> {
    if SWITCHING
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .contains(&sid)
    {
        return Err(BUSY.into());
    }
    Ok(())
}

fn check_source(
    header: &SessionHeader,
    provider: &str,
    from: &ModelSource,
    source: &ModelSource,
) -> Result<(), String> {
    if header.provider != provider
        || header.profile != from.id
        || from
            .id
            .as_deref()
            .is_some_and(|id| crate::profile::api_of(provider, id).is_some())
            != from.relay
        || source.id == from.id
        || header.archived
        || header.superseded_by.is_some()
        || !crate::session_command::is_safe_id(&header.cc_session_id)
    {
        return Err(CHANGED.into());
    }
    if header.pending_review.is_some() {
        return Err(BUSY.into());
    }
    Ok(())
}

fn replace_model(args: &mut HashMap<String, String>, model: &str) {
    // 即使模型 ID 完全相同，另一家中转也可能不接受原账号的思考档。
    args.remove("effort");
    args.remove("relay_profile");
    args.insert("model".into(), model.into());
}

fn prepare_provider_thread(
    app: &tauri::AppHandle,
    agent: &'static dyn meowo_agent::AgentPlugin,
    route: &ResumeSource,
    dir: &str,
    prior: &str,
) -> Result<Option<String>, String> {
    let Some(protocol) = agent.chat_protocol() else {
        return Ok(None);
    };
    let profile = route.profile.as_deref();
    let env = account::launch_env_for_exact_profile(agent, profile);
    let argv = crate::agent_launch::chat_session_argv(agent, &route.selections);
    let argv = model_sources::launch_argv(agent, profile, &route.selections, argv)?;
    let launch = crate::acp::adapter::Launch {
        app: app.clone(),
        broker: app.state::<crate::AppState>().ptys.clone(),
        provider: agent.id().as_str(),
        options: agent.launch_options(),
        argv: &argv,
        cwd: dir,
        env: &env,
        selections: &route.selections,
    };
    crate::acp::adapter::for_protocol(&protocol).prepare_source_thread(&launch, prior)
}

fn switch_or_recover(
    start: impl FnOnce() -> Result<(), String>,
    recover: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    if start().is_ok() {
        return Ok(());
    }
    if recover().is_ok() {
        Err("settings/source_restored".into())
    } else {
        Err("settings/source_restore_failed".into())
    }
}

fn ensure_idle(
    state: &crate::AppState,
    store: &Store,
    sid: i64,
    header: &SessionHeader,
    chat: bool,
) -> Result<(), String> {
    let history = crate::chat::session_snapshot(state, sid).ok_or(CHANGED)?;
    if !history.connected
        || chat != crate::acp::is_active(sid)
        || (!chat && !state.ptys.is_active(sid))
    {
        return Err(CHANGED.into());
    }
    if !session_settings::host_idle(state, &history)
        || session_settings::lead_holds_restart(header)
        || session_settings::queued_session_settings(sid).is_some()
        || !store.queued_prompts(sid).map_err(|_| BUSY)?.is_empty()
        || crate::session_query::subagents_busy(
            &state.tx_cache,
            &header.provider,
            header.cwd.as_deref(),
            &header.cc_session_id,
        )
    {
        return Err(BUSY.into());
    }
    if !chat {
        let agent = meowo_agent::by_id(&header.provider).ok_or(CHANGED)?;
        if let Some(guard) = agent.composer(crate::probe_cli_version(agent).as_deref()) {
            match session_settings::composer_state(&state.ptys, sid, &guard) {
                Some(true) => {}
                Some(false) => return Err("settings/composer_not_empty".into()),
                None => return Err(BUSY.into()),
            }
        }
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn switch_session_source(
    app: tauri::AppHandle,
    session_id: i64,
    provider: String,
    from: ModelSource,
    source: ModelSource,
    model: String,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        switch_blocking(&app, session_id, &provider, &from, source, &model)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn switch_blocking(
    app: &tauri::AppHandle,
    sid: i64,
    provider: &str,
    from: &ModelSource,
    source: ModelSource,
    model: &str,
) -> Result<(), String> {
    let state = app.state::<crate::AppState>();
    let broker = &state.ptys;
    let store = crate::open_store(&state.db_path)?;
    let agent = meowo_agent::by_id(provider)
        .filter(|a| a.supports_cross_account_resume())
        .ok_or("settings/unsupported")?;
    let header = store.session_header(sid).map_err(|_| CHANGED)?;
    check_source(&header, provider, from, &source)?;
    let chat = crate::acp::is_active(sid);
    ensure_idle(&state, &store, sid, &header, chat)?;
    let cwd = header.cwd.as_deref().ok_or("terminal/cwd_missing")?;
    let dir = super::validate_new_session_cwd(cwd)?;
    crate::agent_launch::check_command(agent)?;
    if chat {
        chat::chat_agent_ready(provider)?;
    } else if super::resolve_resume_plan(&header.cc_session_id, Some(cwd), provider)
        .1
        .is_empty()
    {
        return Err("settings/unsupported".into());
    }
    let previous = store.session_launch_args(sid).map_err(|_| CHANGED)?;
    let old = ResumeSource {
        profile: header.profile.clone(),
        selections: serde_json::from_str(previous.as_deref().unwrap_or("{}"))
            .map_err(|_| CHANGED)?,
    };
    if chat
        != old
            .selections
            .get(chat::CHAT_SESSION_MARKER)
            .is_some_and(|v| v == "chat")
    {
        return Err(CHANGED.into());
    }
    let mut args = old.selections.clone();
    replace_model(&mut args, model);
    let profile =
        model_sources::select(agent, source.clone(), &mut args, std::path::Path::new(&dir))?;
    // 已经聊过的会话若无法定位历史，保留原进程，避免切到空白会话。
    if agent.cross_account_session().is_some()
        && (header
            .last_user_text
            .as_deref()
            .is_some_and(|text| !text.trim().is_empty())
            || store.session_turns(sid).map_err(|_| CHANGED)? > 0)
        && !agent
            .telemetry()
            .and_then(|cap| cap.transcript())
            .is_some_and(|spec| !spec.resume_files(&header.cc_session_id).is_empty())
    {
        return Err("settings/source_missing_history".into());
    }
    let turn = session_settings::turn_of(&store, sid);
    let reported = store
        .session_context(&header.cc_session_id)
        .ok()
        .and_then(|ctx| ctx.model);
    args.insert(session_settings::PIN_TURN.into(), turn.clone());
    args.insert(
        session_settings::PIN_REPORTED.into(),
        reported.unwrap_or_default(),
    );
    let next = ResumeSource {
        profile,
        selections: args,
    };
    let json = serde_json::to_string(&next.selections).map_err(|_| UNAVAILABLE)?;

    // 校验模型可能触发离线 CLI 探测。执行之前再次核对会话，防止旧菜单停掉新一轮任务。
    let _slot = SwitchSlot::claim(sid)?;
    let _host = chat::ContinueInChatSlot::take(sid).ok_or(BUSY)?;
    let current = store.session_header(sid).map_err(|_| CHANGED)?;
    check_source(&current, provider, from, &source)?;
    if current.cc_session_id != header.cc_session_id
        || current.pid != header.pid
        || store.session_launch_args(sid).map_err(|_| CHANGED)? != previous
        || session_settings::turn_of(&store, sid) != turn
    {
        return Err(CHANGED.into());
    }
    model_sources::checked_api(agent, &source)?;
    let size = restart::restart_size(broker, sid);
    ensure_idle(&state, &store, sid, &current, chat)?;
    if !restart::stop_for_restart(broker, sid, chat)? {
        return Err(CHANGED.into());
    }
    let opened = std::cell::Cell::new(false);
    let open = |route: &ResumeSource, native_id: &str| -> Result<(), String> {
        super::prepare_launch_profile(provider, route.profile.as_deref(), &dir);
        if chat {
            chat::reopen_with_source(app.clone(), broker.clone(), sid, false, Some(route))?;
            if !crate::acp::is_active(sid) {
                return Err(CHANGED.into());
            }
        } else {
            let started = restart::start_with_source(
                app.clone(),
                broker.clone(),
                sid,
                Some(dir.clone()),
                native_id.to_owned(),
                provider.to_string(),
                size,
                None,
                Some(route),
            )?;
            if !started || !broker.is_active(sid) {
                return Err(CHANGED.into());
            }
            restart::announce_restart(app, sid);
        }
        opened.set(true);
        Ok(())
    };
    let result = switch_or_recover(
        || {
            // 旧进程完全退出后才同步最后一段记录。缺少记录时禁止退回全局账号。
            let prepared = account::prepare_session_for_profile(
                agent,
                &header.cc_session_id,
                next.profile.clone(),
            )?;
            if prepared != next.profile {
                return Err(UNAVAILABLE.into());
            }
            let prior = &header.cc_session_id;
            let fork = if source.relay != from.relay {
                super::prepare_launch_profile(provider, next.profile.as_deref(), &dir);
                prepare_provider_thread(app, agent, &next, &dir, prior)?
            } else {
                None
            };
            if let Some(id) = &fork {
                store.rebind_session_id(sid, id).map_err(|_| CHANGED)?;
            }
            open(&next, fork.as_ref().unwrap_or(prior))?;
            let live = store.session_header(sid).map_err(|_| CHANGED)?;
            store
                .set_session_source(sid, next.profile.as_deref(), &json)
                .map_err(|_| CHANGED)?;
            let model = next.selections.get("model").map(String::as_str);
            let _ =
                store.set_session_context(&live.cc_session_id, None, None, model, crate::now_ms());
            let _ = store.set_session_effort(&live.cc_session_id, None);
            Ok(())
        },
        || {
            if crate::acp::is_active(sid) || broker.is_active(sid) {
                if !opened.get() {
                    return Err(CHANGED.into());
                }
                restart::stop_for_restart(broker, sid, chat)?;
            }
            store
                .rebind_session_id(sid, &header.cc_session_id)
                .map_err(|_| CHANGED)?;
            // PTY 的启动钩子可能早于失败检测写入目标账号。恢复也要指定原账号，避免跟随全局默认。
            store
                .set_session_source(sid, from.id.as_deref(), previous.as_deref().unwrap_or("{}"))
                .map_err(|_| CHANGED)?;
            model_sources::checked_api(agent, from)?;
            open(&old, &header.cc_session_id)
        },
    );
    crate::watch::emit_board_changed(app, "session-source");
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_blocks_only_the_selected_session_until_the_guard_drops() {
        let first = SwitchSlot::claim(9_876_501).unwrap();
        assert_eq!(check_not_switching(9_876_501).unwrap_err(), BUSY);
        assert!(SwitchSlot::claim(9_876_501).is_err());
        let other = SwitchSlot::claim(9_876_502).unwrap();
        drop(first);
        check_not_switching(9_876_501).unwrap();
        assert!(check_not_switching(9_876_502).is_err());
        drop(other);
    }

    #[test]
    fn switch_is_scoped_to_the_expected_source_and_session() {
        let store = meowo_store::Store::open_in_memory().unwrap();
        let project = store.upsert_project_by_root("C:/p", "p", 1).unwrap();
        let (sid, _) = store.start_session(project, "s-one", 2).unwrap();
        let (other, _) = store.start_session(project, "s-two", 3).unwrap();
        store.set_session_provider(sid, "codex").unwrap();
        let old = r#"{"meowo.ui":"chat","permission":"ask","effort":"high","model":"a"}"#;
        store.set_session_launch_args(sid, old).unwrap();
        let header = store.session_header(sid).unwrap();
        let official = ModelSource {
            id: None,
            relay: false,
        };
        let relay = ModelSource {
            id: Some("work".into()),
            relay: true,
        };
        assert!(check_source(&header, "codex", &official, &relay).is_ok());
        assert!(check_source(&header, "codex", &relay, &official).is_err());
        assert!(check_source(&header, "codex", &official, &official).is_err());
        assert!(check_source(&header, "claude", &official, &relay).is_err());
        let invalid = ModelSource {
            id: None,
            relay: true,
        };
        assert!(check_source(&header, "codex", &invalid, &relay).is_err());
        let mut args = crate::session_settings::stored_selections(&store, sid);
        replace_model(&mut args, "b");
        assert_eq!(args["permission"], "ask");
        assert_eq!(args["meowo.ui"], "chat");
        assert_eq!(args["model"], "b");
        assert!(!args.contains_key("effort"));
        store
            .set_session_source(sid, Some("work"), &serde_json::to_string(&args).unwrap())
            .unwrap();
        assert_eq!(store.session_profile(sid).unwrap().as_deref(), Some("work"));
        assert_eq!(store.session_profile(other).unwrap(), None);
        assert_eq!(store.session_launch_args(other).unwrap(), None);
        store.set_session_source(sid, None, old).unwrap();
        assert_eq!(store.session_profile(sid).unwrap(), None);
        assert_eq!(
            store.session_launch_args(sid).unwrap().as_deref(),
            Some(old)
        );
    }

    #[test]
    fn restart_failure_recovers_the_old_route_without_reporting_success() {
        let mut recovered = false;
        let result = switch_or_recover(
            || Err("failed".into()),
            || {
                recovered = true;
                Ok(())
            },
        );
        assert!(recovered);
        assert_eq!(result.unwrap_err(), "settings/source_restored");
        assert_eq!(
            switch_or_recover(|| Err("failed".into()), || Err("retry".into())).unwrap_err(),
            "settings/source_restore_failed"
        );
        switch_or_recover(|| Ok(()), || panic!()).unwrap();
    }
}

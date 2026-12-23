//! 在原对话里换账号（官方登录与各中转 API 账号之间）。只管对话会话。
//!
//! 顺序：查清楚 → 停掉旧进程 → 同步历史 → 账号和模型一次写进会话行 → 照普通恢复重开。
//! 先落库再重开，应用中途退出时下次打开就落在用户选的账号上，不会一半新一半旧。
//! 重开失败时写回原账号、原模型和原生会话 id，原先已停止的对话保持停止。

use std::collections::HashMap;

use super::{account, chat};
use crate::model_sources::{self, ModelSource};
use crate::session_settings;
use meowo_store::{store::SessionHeader, Store};
use tauri::Manager as _;

const BUSY: &str = "settings/source_busy";
const CHANGED: &str = "settings/session_gone";
const UNAVAILABLE: &str = "settings/model_source_unavailable";

/// 菜单打开后会话可能已经变了：来源对不上、已归档、已被接替、在等审批，都不能照旧菜单执行。
fn check_source(header: &SessionHeader, provider: &str, from: &ModelSource, to: &ModelSource) -> Result<(), String> {
    let relay = header.profile.as_deref().is_some_and(|id| crate::profile::api_of(provider, id).is_some());
    if header.provider != provider
        || header.profile != from.id
        || relay != from.relay
        || to.id == from.id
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

/// 回合、子任务、Lead 等待和正在交出的排队消息都不能被打断。没发出的排队消息留着，切完由新账号接着处理。
pub(super) fn ensure_idle(state: &crate::AppState, store: &Store, sid: i64, header: &SessionHeader) -> Result<(), String> {
    let history = crate::chat::session_snapshot(state, sid).ok_or(CHANGED)?;
    // 重新打开应用后，旧对话要到发第一句话才会启动。此时可以直接用目标账号恢复，
    // 但不能把断开的终端、正在恢复的对话或仍有进程的会话当作已停止的对话。
    let stopped = header.status == "ended" && history.status == "ended" && history.chat_session
        && !history.connected && !history.background && !history.pty_managed
        && !crate::acp::owns_session(sid);
    if !stopped && (!history.connected || !crate::acp::is_active(sid)) {
        return Err(CHANGED.into());
    }
    let delivering = store.queued_prompts(sid).map_err(|_| BUSY)?.iter().any(|item| item.state == "delivering");
    if header.pending_review.is_some()
        || delivering
        || (!stopped && !session_settings::host_idle(state, &history))
        || session_settings::lead_holds_restart(header)
        || session_settings::queued_session_settings(sid).is_some()
    {
        return Err(BUSY.into());
    }
    Ok(())
}

/// 换到新账号后的启动选择：同名模型在另一家的思考档可能不同，旧档位和旧来源一并去掉。
fn retarget(args: &mut HashMap<String, String>, model: &str) {
    args.remove("effort");
    args.remove("relay_profile");
    args.insert("model".into(), model.into());
}

pub(super) fn stop_chat(sid: i64) -> Result<(), String> {
    if !crate::acp::is_active(sid) {
        return Ok(());
    }
    if let Err(error) = crate::acp::stop(sid) {
        if crate::acp::is_active(sid) {
            return Err(error);
        }
    }
    let deadline = std::time::Instant::now() + chat::CONTINUE_IN_CHAT_EXIT_WAIT;
    while crate::acp::is_active(sid) {
        if std::time::Instant::now() > deadline {
            return Err("terminal/restart_stuck".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Ok(())
}

/// 切换失败就退回原样；退回也失败时如实说，不能让用户以为还开着。
pub(super) fn switch_or_recover(
    switch: impl FnOnce() -> Result<(), String>,
    recover: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let Err(error) = switch() else { return Ok(()) };
    eprintln!("[source] 切换失败：{}", crate::redact::redact(&error));
    Err(if recover().is_ok() { "settings/source_restored" } else { "settings/source_restore_failed" }.into())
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
    tauri::async_runtime::spawn_blocking(move || switch_blocking(&app, session_id, &provider, &from, source, &model))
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
    let store = crate::open_store(&state.db_path)?;
    crate::delegation::check_session_change(&store, sid)?;
    crate::delegation::coordinator::reject(&store, sid)?;
    let agent = chat::chat_agent_ready(provider)?;
    if !agent.supports_cross_account_resume() {
        return Err("settings/unsupported".into());
    }
    let header = store.session_header(sid).map_err(|_| CHANGED)?;
    check_source(&header, provider, from, &source)?;
    ensure_idle(&state, &store, sid, &header)?;
    let dir = super::validate_new_session_cwd(header.cwd.as_deref().ok_or("terminal/cwd_missing")?)?;
    crate::agent_launch::check_command(agent)?;

    let previous = store.session_launch_args(sid).map_err(|_| CHANGED)?.unwrap_or_else(|| "{}".into());
    let mut args: HashMap<String, String> = serde_json::from_str(&previous).map_err(|_| CHANGED)?;
    retarget(&mut args, model);
    model_sources::remember_used(&mut args, header.profile.as_deref());
    // 校验目标账号可用、模型在它的清单里。可能要现问 CLI，所以放在占用会话之前。
    let target = model_sources::select(agent, source.clone(), &mut args, std::path::Path::new(&dir))?;
    let next = serde_json::to_string(&args).map_err(|_| UNAVAILABLE)?;

    // 上面的查询可能花几秒：占住会话后再核对一遍，旧菜单不能停掉刚开始的新一轮。
    let _slot = chat::ContinueInChatSlot::take(sid).ok_or(BUSY)?;
    let current = store.session_header(sid).map_err(|_| CHANGED)?;
    check_source(&current, provider, from, &source)?;
    if current.cc_session_id != header.cc_session_id
        || current.profile != header.profile
        || store.session_launch_args(sid).map_err(|_| CHANGED)?.unwrap_or_else(|| "{}".into()) != previous
    {
        return Err(CHANGED.into());
    }
    ensure_idle(&state, &store, sid, &current)?;
    stop_chat(sid)?;

    let reopen = || {
        chat::reopen_after_switch(app.clone(), state.ptys.clone(), sid)?;
        crate::acp::is_active(sid).then_some(()).ok_or_else(|| CHANGED.to_string())
    };
    let result = switch_or_recover(
        || {
            // 旧进程退出后再同步，最后一段记录才完整。同步不到历史时返回的是原账号，不能当成切好了。
            if account::prepare_session_for_profile(agent, &header.cc_session_id, target.clone())? != target {
                return Err("settings/source_missing_history".into());
            }
            store.set_session_source(sid, target.as_deref(), &next, crate::now_ms()).map_err(|e| e.to_string())?;
            reopen()
        },
        || {
            if crate::acp::is_active(sid) {
                stop_chat(sid)?;
            }
            // Codex 跨服务商会分叉出新线程并改指过去，退回时要指回原来的。
            store.rebind_session_id(sid, &header.cc_session_id).map_err(|e| e.to_string())?;
            store.set_session_source(sid, header.profile.as_deref(), &previous, crate::now_ms()).map_err(|e| e.to_string())?;
            if current.status == "ended" {
                store.end_session(sid, crate::now_ms()).map_err(|e| e.to_string())
            } else {
                reopen()
            }
        },
    );
    crate::watch::emit_board_changed(app, "session-source");
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ended_chat_can_switch_before_the_next_prompt_but_terminal_cannot() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::AppState {
            db_path: dir.path().join("board.db"),
            tx_cache: Default::default(),
            chat_mtimes: Default::default(),
            process_snapshots: Default::default(),
            session_runtimes: Default::default(),
            confirms: Default::default(),
            update: Default::default(),
            downloaded_update: Default::default(),
            update_downloading: Default::default(),
            update_download_cancel: tokio::sync::watch::channel(false).0,
            update_cancel_superseded: Default::default(),
            update_rollback: Default::default(),
            update_slot_rollback: Default::default(),
            update_progress: Default::default(),
            ptys: Default::default(),
            bg_ptys: Default::default(),
        };
        let store = crate::open_store(&state.db_path).unwrap();
        let project = store.upsert_project_by_root(dir.path().to_str().unwrap(), "p", 1).unwrap();
        let (sid, _) = store.start_session(project, "closed-chat-switch", 2).unwrap();
        store.set_session_provider(sid, "codex").unwrap();
        store.end_session(sid, 3).unwrap();
        let check = || ensure_idle(&state, &store, sid, &store.session_header(sid).unwrap());
        assert_eq!(check().unwrap_err(), CHANGED);
        store.set_session_launch_args(sid, r#"{"meowo.ui":"chat"}"#).unwrap();
        assert_eq!(check(), Ok(()));
        store.revive_if_ended_running(sid, crate::now_ms()).unwrap();
        assert_eq!(check().unwrap_err(), CHANGED);
    }

    #[test]
    fn only_the_source_shown_in_the_menu_can_be_switched() {
        let store = Store::open_in_memory().unwrap();
        let project = store.upsert_project_by_root("C:/p", "p", 1).unwrap();
        let (sid, _) = store.start_session(project, "s-one", 2).unwrap();
        store.set_session_provider(sid, "codex").unwrap();
        let header = store.session_header(sid).unwrap();
        let official = ModelSource { id: None, relay: false };
        let work = ModelSource { id: Some("work".into()), relay: true };
        assert!(check_source(&header, "codex", &official, &work).is_ok());
        assert!(check_source(&header, "codex", &work, &official).is_err());
        assert!(check_source(&header, "codex", &official, &official).is_err());
        assert!(check_source(&header, "claude", &official, &work).is_err());
    }

    #[test]
    fn account_and_model_change_together_and_only_for_this_session() {
        let store = Store::open_in_memory().unwrap();
        let project = store.upsert_project_by_root("C:/p", "p", 1).unwrap();
        let (sid, _) = store.start_session(project, "s-one", 2).unwrap();
        let (other, _) = store.start_session(project, "s-two", 3).unwrap();
        let old = r#"{"meowo.ui":"chat","permission":"ask","effort":"high","model":"a"}"#;
        store.set_session_launch_args(sid, old).unwrap();
        let mut args = session_settings::stored_selections(&store, sid);
        retarget(&mut args, "b");
        assert_eq!((args["permission"].as_str(), args["meowo.ui"].as_str(), args["model"].as_str()), ("ask", "chat", "b"));
        assert!(!args.contains_key("effort"));
        store.set_session_source(sid, Some("work"), &serde_json::to_string(&args).unwrap(), 9).unwrap();
        assert_eq!(store.session_profile(sid).unwrap().as_deref(), Some("work"));
        assert_eq!(store.session_profile(other).unwrap(), None);
        assert_eq!(store.session_launch_args(other).unwrap(), None);
    }

    #[test]
    fn a_failed_switch_recovers_and_never_reports_success() {
        assert_eq!(switch_or_recover(|| Ok(()), || panic!("成功时不该退回")), Ok(()));
        assert_eq!(switch_or_recover(|| Err("x".into()), || Ok(())).unwrap_err(), "settings/source_restored");
        assert_eq!(switch_or_recover(|| Err("x".into()), || Err("y".into())).unwrap_err(), "settings/source_restore_failed");
    }
}

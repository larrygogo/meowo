//! 尚未交给官方 CLI 的消息由宿主持久持有；领取与取消的原子性在 meowo-store。
//! 已被别的客户端领取时返回 false，界面据此映射 queue/not_editable 与 queue/not_cancellable，
//! 不再把已开始写入的消息说成像仍在本地一样可改可删。

use meowo_protocol::ipc::{PromptQueueChangedDto, QueueDraftDto, QueuedPromptDto};
use meowo_store::QueuedPrompt;
use tauri::{Emitter, Manager};

fn dto(item: QueuedPrompt) -> Result<QueuedPromptDto, String> {
    let draft = serde_json::from_str(&item.draft_json).map_err(|_| "queue/draft_invalid".to_string())?;
    Ok(QueuedPromptDto {
        id: item.id,
        session_id: item.session_id,
        draft,
        state: item.state,
        created_at: item.created_at,
        updated_at: item.updated_at,
    })
}

fn emit(app: &tauri::AppHandle, session_id: i64) {
    let _ = app.emit("prompt-queue-changed", PromptQueueChangedDto { session_id });
}

fn validate(draft: &QueueDraftDto) -> Result<(), String> {
    if draft.prompt.trim().is_empty() && draft.attachments.is_empty() {
        return Err("queue/empty".into());
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn prompt_queue_list(state: tauri::State<'_, crate::AppState>, session_id: i64) -> Result<Vec<QueuedPromptDto>, String> {
    crate::open_store(&state.db_path)
        .map_err(|e| e.to_string())?
        .queued_prompts(session_id)
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(dto)
        .collect()
}

#[tauri::command]
pub(crate) fn prompt_queue_enqueue(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    session_id: i64,
    draft: QueueDraftDto,
) -> Result<QueuedPromptDto, String> {
    validate(&draft)?;
    let draft_json = serde_json::to_string(&draft).map_err(|e| e.to_string())?;
    let item = crate::open_store(&state.db_path)
        .map_err(|e| e.to_string())?
        .enqueue_prompt(session_id, &draft_json, crate::now_ms())
        .map_err(|e| e.to_string())?;
    emit(&app, session_id);
    dto(item)
}

#[tauri::command]
pub(crate) fn prompt_queue_edit(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    session_id: i64,
    id: i64,
    draft: QueueDraftDto,
) -> Result<bool, String> {
    validate(&draft)?;
    let draft_json = serde_json::to_string(&draft).map_err(|e| e.to_string())?;
    let changed = crate::open_store(&state.db_path)
        .map_err(|e| e.to_string())?
        .edit_queued_prompt(session_id, id, &draft_json, crate::now_ms())
        .map_err(|e| e.to_string())?;
    if changed {
        emit(&app, session_id);
    }
    Ok(changed)
}

#[tauri::command]
pub(crate) fn prompt_queue_cancel(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    session_id: i64,
    id: i64,
) -> Result<bool, String> {
    let changed = crate::open_store(&state.db_path)
        .map_err(|e| e.to_string())?
        .cancel_queued_prompt(session_id, id, crate::now_ms())
        .map_err(|e| e.to_string())?;
    if changed {
        emit(&app, session_id);
    }
    Ok(changed)
}

#[tauri::command]
pub(crate) fn prompt_queue_claim(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    session_id: i64,
    id: i64,
) -> Result<Option<QueuedPromptDto>, String> {
    let item = crate::open_store(&state.db_path)
        .map_err(|e| e.to_string())?
        .claim_queued_prompt(session_id, id, crate::now_ms())
        .map_err(|e| e.to_string())?;
    if item.is_some() {
        emit(&app, session_id);
    }
    item.map(dto).transpose()
}

/// 拖拽排序（对照 Kimi Code 客户端的队列）。`ids` 是排好的新顺序，只含还在等待的消息；
/// 有一条已被别处领走或取消就整批不动、返回 false，界面映射 queue/not_reorderable 并刷新列表。
/// 碰数据库，按线程纪律走 async + spawn_blocking（见 src-tauri/CLAUDE.md）。
#[tauri::command]
pub(crate) async fn prompt_queue_reorder(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    session_id: i64,
    ids: Vec<i64>,
) -> Result<bool, String> {
    let db = state.db_path.clone();
    let changed = tauri::async_runtime::spawn_blocking(move || {
        crate::open_store(&db)
            .map_err(|e| e.to_string())?
            .reorder_queued_prompts(session_id, &ids, crate::now_ms())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    if changed {
        emit(&app, session_id);
    }
    Ok(changed)
}

#[tauri::command]
pub(crate) fn prompt_queue_finish(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    session_id: i64,
    id: i64,
    delivered: bool,
) -> Result<bool, String> {
    let changed = crate::open_store(&state.db_path)
        .map_err(|e| e.to_string())?
        .finish_prompt_delivery(session_id, id, delivered, crate::now_ms())
        .map_err(|e| e.to_string())?;
    if changed {
        emit(&app, session_id);
    }
    Ok(changed)
}

#[tauri::command]
pub(crate) fn prompt_queue_retry(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    session_id: i64,
    id: i64,
) -> Result<bool, String> {
    let changed = crate::open_store(&state.db_path)
        .map_err(|e| e.to_string())?
        .retry_queued_prompt(session_id, id, crate::now_ms())
        .map_err(|e| e.to_string())?;
    if changed {
        emit(&app, session_id);
    }
    Ok(changed)
}

#[tauri::command]
pub(crate) fn prompt_queue_orphans(state: tauri::State<'_, crate::AppState>) -> Result<Vec<QueuedPromptDto>, String> {
    crate::open_store(&state.db_path)
        .map_err(|e| e.to_string())?
        .orphaned_prompts()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(dto)
        .collect()
}

#[tauri::command]
pub(crate) fn prompt_queue_restore_orphan(state: tauri::State<'_, crate::AppState>, session_id: i64, id: i64) -> Result<Option<QueuedPromptDto>, String> {
    let item = crate::open_store(&state.db_path)
        .map_err(|e| e.to_string())?
        .take_orphaned_prompt(session_id, id)
        .map_err(|e| e.to_string())?;
    item.map(dto).transpose()
}

/// 用户接着发（停止后再发一句、点发送钮）：停止时扣下的消息放回等待，按先后自动发出。
#[tauri::command]
pub(crate) fn prompt_queue_release(app: tauri::AppHandle, state: tauri::State<'_, crate::AppState>, session_id: i64) -> Result<(), String> {
    let changed = crate::open_store(&state.db_path)
        .map_err(|e| e.to_string())?
        .release_queued_prompts(session_id, crate::now_ms())
        .map_err(|e| e.to_string())?;
    if changed > 0 {
        emit(&app, session_id);
    }
    Ok(())
}

/// 用户按了停止、或对话进程结束：这个会话排着的消息先不发（存库里，所有窗口和手机页都认得）。
pub(crate) fn pause(app: &tauri::AppHandle, session_id: i64) {
    let paused = crate::open_store(&crate::db_path())
        .map_err(|e| e.to_string())
        .and_then(|store| store.pause_queued_prompts(session_id, crate::now_ms()).map_err(|e| e.to_string()));
    match paused {
        Ok(0) => {}
        Ok(_) => emit(app, session_id),
        Err(e) => eprintln!("prompt_queue pause failed sid={session_id}: {e}"),
    }
}

/// 后端兜底队列退回的几条，按发出先后插到排队卡片最前面（redteam-6 N15）。
pub(crate) fn hold_front(app: &tauri::AppHandle, session_id: i64, prompts: Vec<String>) {
    if prompts.is_empty() {
        return;
    }
    let drafts: Result<Vec<String>, String> = prompts
        .into_iter()
        .map(|prompt| serde_json::to_string(&QueueDraftDto { prompt, attachments: vec![] }).map_err(|e| e.to_string()))
        .collect();
    let held = drafts.and_then(|drafts| {
        crate::open_store(&crate::db_path())
            .map_err(|e| e.to_string())?
            .enqueue_prompts_front(session_id, &drafts, crate::now_ms())
            .map_err(|e| e.to_string())
    });
    match held {
        Ok(_) => emit(app, session_id),
        Err(e) => eprintln!("prompt_queue hold failed sid={session_id}: {e}"),
    }
}

#[cfg(not(test))]
pub(crate) fn move_prompt_queue(db: &std::path::Path, from: i64, to: i64) {
    if let Ok(store) = crate::open_store(db) {
        let _ = store.move_queued_prompts(from, to);
    }
}

pub(crate) fn recover_prompt_deliveries(app: &tauri::AppHandle) {
    let db = app.state::<crate::AppState>().db_path.clone();
    if let Ok(store) = crate::open_store(&db) {
        let _ = store.recover_prompt_deliveries();
        pause_after_crash(&store);
        settle_journal_after_crash(&store);
    }
}

/// Meowo 被强退、崩溃时来不及走停止的扣下（cancel/on_closed 都没跑）。回合中接不住话的对话会话里
/// 还排着的，Agent 进程又已经不在，只能是崩溃前留下的：和停止一样扣下，由用户决定（D9、6.11）。
/// 终端会话和 Claude/Codex 对话会话不动（终端照旧自动发；Claude/Codex 不走宿主排队）。
/// Agent 进程还活着的不动：dev 与安装版共用数据目录，那是另一个实例正在跑的回合，排着的要在它结束后
/// 照常自动发（redteam-7 N16）。拿不准时当活着。
fn pause_after_crash(store: &meowo_store::Store) {
    let now = crate::now_ms();
    for sid in store.sessions_with_held_prompts().unwrap_or_default() {
        if agent_alive(store, sid) {
            continue;
        }
        let Ok(Some(provider)) = store.session_provider_opt(sid) else { continue };
        if !held_back_on_restart(&provider, &crate::session_settings::stored_selections_of(sid)) {
            continue;
        }
        if let Err(e) = store.pause_queued_prompts(sid, now) {
            eprintln!("prompt_queue pause after crash failed sid={sid}: {e}");
        }
    }
}

/// 日志里强退前没收尾的回合补成已中断（journal::settle_after_crash）。Agent 进程还活着的会话不动：
/// dev 与安装版共用数据目录，那是另一个实例正在跑的回合。拿不准时当活着，宁可不收。
fn settle_journal_after_crash(store: &meowo_store::Store) {
    crate::journal::settle_after_crash(|sid| agent_alive(store, sid));
}

/// 会话的 Agent 进程此刻是否还活着；查不出来当活着（宁可不扣下、不收尾）。
/// Linux 没有实时判活，沿用「刚启动时没有对话进程还活着」的原假设。
fn agent_alive(store: &meowo_store::Store, sid: i64) -> bool {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    return crate::terminal::session_agent_alive(store, sid).unwrap_or(true);
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (store, sid);
        false
    }
}

/// 重启时要扣下排队消息的会话：对话会话，且这家 Agent 回合中接不住话（走宿主排队）。
fn held_back_on_restart(provider: &str, selections: &std::collections::HashMap<String, String>) -> bool {
    selections.get(crate::terminal::CHAT_SESSION_MARKER).is_some_and(|ui| ui == "chat")
        && crate::acp::adapter::writes_journal(provider)
        && !crate::acp::adapter::mid_turn_input(provider)
}

#[cfg(test)]
mod tests {
    use super::held_back_on_restart;
    use std::collections::HashMap;

    fn ui(v: &str) -> HashMap<String, String> {
        HashMap::from([(crate::terminal::CHAT_SESSION_MARKER.to_string(), v.to_string())])
    }

    #[test]
    fn restart_holds_back_only_chat_sessions_that_queue_on_the_host() {
        for acp in ["kimi", "opencode", "antigravity"] {
            assert!(held_back_on_restart(acp, &ui("chat")), "{acp} 对话会话重启后扣下");
            assert!(!held_back_on_restart(acp, &HashMap::new()), "{acp} 终端会话照旧");
        }
        // Claude、Codex 回合中能接话，不走宿主排队
        assert!(!held_back_on_restart("claude", &ui("chat")));
        assert!(!held_back_on_restart("codex", &ui("chat")));
    }
}

//! 尚未交给官方 CLI 的消息由宿主持久持有；领取与取消的原子性在 meowo-store。
//! 已被别的客户端领取时返回 false，界面据此映射 queue/not_editable 与 queue/not_cancellable，
//! 不再把已开始写入的消息说成像仍在本地一样可改可删。

use meowo_protocol::ipc::{PromptQueueChangedDto, QueueDraftDto, QueuedPromptDto};
use meowo_store::QueuedPrompt;
use tauri::{Emitter, Manager};
use crate::acp::adapter::PromptInput;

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
    crate::delegation::wake(app, session_id);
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

fn combined_input(items: &[QueuedPrompt]) -> Result<PromptInput, String> {
    let mut texts = Vec::new();
    let mut attachments = Vec::new();
    for item in items {
        let draft: QueueDraftDto = serde_json::from_str(&item.draft_json).map_err(|_| "queue/draft_invalid")?;
        let text = draft.prompt.trim();
        if !text.is_empty() {
            texts.push(text.to_owned());
        }
        attachments.extend(draft.attachments.into_iter().map(|file| file.path).filter(|path| !path.is_empty()));
    }
    if texts.is_empty() && attachments.is_empty() {
        return Err("queue/empty".into());
    }
    Ok(PromptInput::user(texts.join("\n\n"), attachments))
}

fn dispatch_chat(
    store: &meowo_store::Store,
    sid: i64,
    id: Option<i64>,
    after_interrupt: bool,
    changed: impl Fn(),
    send: impl FnOnce(PromptInput) -> Result<(), String>,
) -> Result<bool, String> {
    let now = crate::now_ms();
    let items = match (id, after_interrupt) {
        (Some(id), false) => store.claim_queued_prompt(sid, id, now).map(|item| item.into_iter().collect()),
        (None, true) => store.claim_after_interrupt(sid, now),
        _ => return Err("remote/bad_payload".into()),
    }.map_err(|e| e.to_string())?;
    if items.is_empty() {
        return Ok(false);
    }
    changed();
    // 手机可能在正文写入后断线。宿主按适配器的结果结算，不能等到网页收到响应才判断是否交出。
    let result = combined_input(&items).and_then(send);
    store.finish_claimed_prompts(&items, result.is_ok(), crate::now_ms()).map_err(|e| e.to_string())?;
    changed();
    result.map(|_| true)
}

#[tauri::command]
pub(crate) async fn prompt_queue_dispatch_chat(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    session_id: i64,
    id: Option<i64>,
    after_interrupt: bool,
) -> Result<bool, String> {
    let db = state.db_path.clone();
    // 领取、发送、结算放在同一个阻塞任务里。即使请求方断开，也让已领取的任务走完。
    let sent = tauri::async_runtime::spawn_blocking(move || {
        let store = crate::open_store(&db)?;
        dispatch_chat(
            &store, session_id, id, after_interrupt,
            || emit(&app, session_id),
            |input| crate::acp::send_prompt_input_blocking(app.clone(), session_id, input),
        )
    }).await.map_err(|e| e.to_string())??;
    Ok(sent)
}

#[tauri::command]
pub(crate) fn prompt_queue_claim_batch(app: tauri::AppHandle, state: tauri::State<'_, crate::AppState>, session_id: i64) -> Result<Vec<QueuedPromptDto>, String> {
    let items = crate::open_store(&state.db_path).map_err(|error| error.to_string())?
        .claim_batch(session_id, crate::now_ms()).map_err(|error| error.to_string())?;
    if !items.is_empty() {
        emit(&app, session_id);
    }
    items.into_iter().map(dto).collect()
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
    claimed_at: Option<i64>,
) -> Result<bool, String> {
    let changed = crate::open_store(&state.db_path)
        .map_err(|e| e.to_string())?
        .finish_prompt_delivery(session_id, id, delivered, claimed_at, crate::now_ms())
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
        let orphans = settle_journal_after_crash(&store);
        if !orphans.is_empty() {
            watch_orphans(app.clone(), db, orphans);
        }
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
/// 返回因进程还活着而跳过的会话。
fn settle_journal_after_crash(store: &meowo_store::Store) -> Vec<i64> {
    crate::journal::settle_after_crash(|sid| agent_alive(store, sid))
}

/// 盯着启动时跳过的会话，确认没人接管、回合也停了再收尾（journal::settle_orphan）。
/// 跳过的会话可能是另一个实例（dev/安装版）正在跑的回合，也可能是 Meowo 重启后没跟着退出的孤儿进程；
/// 两者分不清，所以只在「进程已退出」或「数据库里这一回合已经停了一会儿」时才收。
fn watch_orphans(app: tauri::AppHandle, db: std::path::PathBuf, mut sids: Vec<i64>) {
    std::thread::spawn(move || {
        while !sids.is_empty() {
            std::thread::sleep(std::time::Duration::from_secs(5));
            let Ok(store) = crate::open_store(&db) else { continue };
            let now = crate::now_ms();
            sids.retain(|&sid| match orphan_verdict(crate::acp::is_active(sid), || agent_alive(&store, sid), store.get_session(sid).ok().map(|s| (s.status, s.last_event_at)), now) {
                OrphanVerdict::Settle => {
                    crate::journal::settle_orphan(&app, sid);
                    false
                }
                OrphanVerdict::Drop => false,
                OrphanVerdict::Wait => true,
            });
        }
    });
}

#[derive(Debug, PartialEq)]
enum OrphanVerdict {
    /// 收尾。
    Settle,
    /// 本实例已经接上了，不再管。
    Drop,
    /// 还在跑，下次再看。
    Wait,
}

/// 回合停了多久才算真停：hook 的「停」和对话宿主的「等输入」都可能比最后一条输出先到一点。
const ORPHAN_QUIET_MS: i64 = 10_000;

/// `session` 是数据库里的（状态, 最后事件时间）；查不到会话当已删除，直接收。
fn orphan_verdict(attached: bool, alive: impl FnOnce() -> bool, session: Option<(String, i64)>, now: i64) -> OrphanVerdict {
    if attached {
        return OrphanVerdict::Drop;
    }
    let Some((status, last_event_at)) = session else { return OrphanVerdict::Settle };
    // 对话宿主开回合时把会话写成 running、结束时写回 waiting（acp/session.rs、claude.rs、codex.rs），
    // Claude 的 hook 也会写；不是 running 且安静了一会儿，说明不管哪个实例在跑，这一回合都结束了。
    if status != "running" && now - last_event_at > ORPHAN_QUIET_MS {
        return OrphanVerdict::Settle;
    }
    if !alive() {
        return OrphanVerdict::Settle;
    }
    OrphanVerdict::Wait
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
    use super::{dispatch_chat, held_back_on_restart, orphan_verdict, OrphanVerdict};
    use meowo_store::Store;
    use std::collections::HashMap;

    #[test]
    fn chat_dispatch_lost_reply_is_already_settled() {
        let store = Store::open_in_memory().unwrap();
        let row = store.enqueue_prompt(7, r#"{"prompt":"读一下","attachments":[]}"#, 12).unwrap();
        let send = |id| dispatch_chat(&store, 7, Some(id), false, || {}, |input| {
            assert_eq!(input.text, "读一下");
            assert!(store.claim_queued_prompt(7, id, 100).unwrap().is_none());
            Ok(())
        });
        // 手机没有收到调用结果。另一端仍能查到最终状态，迟到的旧界面也不能再发。
        let _lost_reply = send(row.id).unwrap();
        assert!(store.queued_prompts(7).unwrap().is_empty());
        assert_eq!(store.queued_prompt(7, row.id).unwrap().unwrap().state, "delivered");
        assert!(!dispatch_chat(&store, 7, Some(row.id), false, || {}, |_| panic!("重复发送")).unwrap());
    }

    #[test]
    fn chat_dispatch_after_interrupt_keeps_order_and_failed_attachments() {
        let store = Store::open_in_memory().unwrap();
        let row = store.enqueue_prompt(7, r#"{"prompt":" 排在前面 ","attachments":[]}"#, 10).unwrap();
        store.pause_queued_prompts(7, 11).unwrap();
        let file = store.enqueue_prompt(7, r#"{"prompt":"","attachments":[{"name":"图.png","image":true,"path":"D:/图.png"}]}"#, 12).unwrap();
        let last = store.enqueue_prompt(7, r#"{"prompt":" 再看图 ","attachments":[]}"#, 13).unwrap();
        let other = store.enqueue_prompt(8, r#"{"prompt":"别的会话","attachments":[]}"#, 14).unwrap();
        assert!(dispatch_chat(&store, 7, None, false, || {}, |_| panic!()).is_err());
        assert!(!dispatch_chat(&store, 7, Some(other.id), false, || {}, |_| panic!()).unwrap());
        assert!(!dispatch_chat(&store, 7, Some(row.id), false, || {}, |_| panic!()).unwrap());
        let result = dispatch_chat(&store, 7, None, true, || {}, |input| {
            assert_eq!(input.text, "排在前面\n\n再看图");
            assert_eq!(input.attachments, ["D:/图.png"]);
            assert!(store.claim_after_interrupt(7, 16).unwrap().is_empty());
            Err("adapter rejected".to_string())
        });
        assert_eq!(result.unwrap_err(), "adapter rejected");
        for original in [row, file, last] {
            let failed = store.queued_prompt(7, original.id).unwrap().unwrap();
            assert_eq!(failed.state, "failed");
            assert_eq!(failed.draft_json, original.draft_json);
        }
        assert_eq!(store.queued_prompts(8).unwrap(), vec![other]);
        assert!(!dispatch_chat(&store, 7, None, true, || {}, |_| panic!("失败不能自动重发")).unwrap());
    }

    #[test]
    fn orphan_turns_settle_only_once_nobody_runs_them() {
        let s = |status: &str, at: i64| Some((status.to_string(), at));
        // 本实例接上了：交给组装器，不再管。
        assert_eq!(orphan_verdict(true, || false, s("waiting", 0), 60_000), OrphanVerdict::Drop);
        // 12-04 实拍：hook 已经记了停、安静超过 10 秒，进程还在也收。
        assert_eq!(orphan_verdict(false, || true, s("waiting", 40_000), 60_000), OrphanVerdict::Settle);
        // 刚停不到 10 秒：再等等，最后几条输出可能还在路上。
        assert_eq!(orphan_verdict(false, || true, s("waiting", 55_000), 60_000), OrphanVerdict::Wait);
        // 还在跑（可能是另一个实例的回合）：等。
        assert_eq!(orphan_verdict(false, || true, s("running", 0), 60_000), OrphanVerdict::Wait);
        // 进程退出了：收。
        assert_eq!(orphan_verdict(false, || false, s("running", 59_000), 60_000), OrphanVerdict::Settle);
        // 会话已删除：收。
        assert_eq!(orphan_verdict(false, || true, None, 60_000), OrphanVerdict::Settle);
    }

    fn ui(v: &str) -> HashMap<String, String> {
        HashMap::from([(crate::terminal::CHAT_SESSION_MARKER.to_string(), v.to_string())])
    }

    #[test]
    fn restart_holds_back_only_chat_sessions_that_queue_on_the_host() {
        // 通用 ACP（Grok、Qwen Code）回合中不能直发，重启后扣下宿主队列。
        for queued in ["grok", "qwen-code"] {
            assert!(held_back_on_restart(queued, &ui("chat")), "{queued} 对话会话重启后扣下");
            assert!(!held_back_on_restart(queued, &HashMap::new()), "{queued} 终端会话照旧");
        }
        // Claude、Codex、Kimi（KAP）、OpenCode（HTTP+SSE）、Antigravity（agy acp 并发插话）回合中能直发。
        for direct in ["claude", "codex", "kimi", "opencode", "antigravity"] {
            assert!(!held_back_on_restart(direct, &ui("chat")), "{direct} 对话会话不走宿主排队");
        }
    }
}

mod account;
mod typed_input;
mod shared_memory;
mod agent_launch;
mod acp;
mod delegation;
mod agent_state_rules;
mod agent_updates;
#[cfg(any(target_os = "macos", test))]
mod app_bundle;
mod bg_inventory;
mod bgpty;
mod browser_agent;
mod browser_emulation;
mod browser_extensions;
mod browser_pane;
mod browser_permission;
mod chat;
mod chat_choices;
mod chat_copy;
mod chat_forms;
mod chat_views;
mod chat_files;
mod chat_orphans;
mod chat_search;
mod chat_images;
mod checkpoints;
mod clean_env;
mod confirm;
mod detect;
mod diaglog;
mod dropzone;
mod editors;
#[cfg(target_os = "windows")]
mod envpath;
mod exit_report;
mod forge;
mod fsutil;
mod forge_accounts;
mod github;
mod git;
mod git_target;
mod git_tool;
mod hook_server;
mod island;
mod items;
mod journal;
mod lead;
mod lead_conversation;
mod lead_native;
mod lead_runtime;
mod mcp_receipts;
mod model_sources;
mod memory_scope;
mod team;
mod team_personal;
// 只有 macOS 的菜单栏用；放在 macos 模块外是为了 Windows 开发机上也能跑单测。
#[cfg(target_os = "windows")]
mod openwith;
mod origin_continue;
mod ports;
mod power;
mod prompt_queue;
mod pty;
mod pty_host;
mod push;
mod redact;
mod relay;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod tray_anim;
// pub：集成测试 `tests/proxy_apply.rs` 要在**独立进程**里跑端到端写入（它会设 CLAUDE_CONFIG_DIR /
// MEOWO_DB 这类进程级环境变量，与 lib 单测并行跑会互相串味）。
#[cfg(target_os = "macos")]
mod macos;
pub mod proxy;
mod remote;
mod remote_preview;
mod remote_update;
mod settings;
pub mod snap;
mod term_script;
mod update_channel;
#[cfg(target_os = "windows")]
mod wezterm;

// 由原 lib.rs 巨石按职责拆出的功能模块（详见各文件头部说明）。
// lib.rs 现只保留：托管状态、数据查询命令、会话读写命令、agent 解析 helper 与 run() 装配。
mod handoff;
mod install;
mod path_refresh;
mod managed_terminal;
mod material;
mod proc;
// pub：集成测试 `tests/profile_merge.rs` 要在**独立进程**里跑端到端合并（它会设
// CLAUDE_CONFIG_DIR / MEOWO_DB 这类进程级环境变量，与 lib 单测并行跑会互相串味）。
pub mod profile;
mod session_command;
mod session_query;
mod session_settings;
mod shell_claude;
mod shell_terminal;
mod snap_layout;
mod terminal;
mod watch;
mod window;
mod worktree;
mod workspace;
mod wtnew;

// run() 的 generate_handler 以裸标识符登记这些命令，须在 crate 根作用域可见。
use chat::{
    capture_screen_region, clipboard_restore, clipboard_set_image, clipboard_text,
    get_chat_history, get_subagent_transcript, probe_subagent_states, refresh_session_model,
    allow_image_preview, refresh_session_todos, save_pasted_attachment,
};
use chat_search::search_chat_transcripts;
use fsutil::{
    workspace_entry, open_workspace_text, read_workspace_page, save_workspace_pages, save_workspace_text,
    file_mention_candidates, list_dir_entries, list_file_openers, open_path_with, read_file_text,
    read_image_preview, reveal_path_in_file_manager, reveal_terminal_path, search_project_files, terminal_paths_exist,
};
use git::{
    git_history, git_history_files, git_history_diff, git_blame, git_branches, git_branch_action,
    git_changes_overview, git_commit, git_diff_summary, git_discard, git_file_diff, git_ignore_dir,
    git_pull_request, git_pull_request_by_url, git_stage, git_unstage, git_untracked_dir_files,
};
use handoff::{copy_session_to_provider, get_session_lineage};
use install::{
    add_agent_to_user_path, agent_path_gap, api_key_login, cancel_install, cancel_login,
    check_provider_hooks, install_agent, login_agent, recheck_agents, installs_in_progress, logout_agent, open_install_log,
    repair_provider_hooks,
};
use lead::{
    answer_lead_gate, lead_provider_installations, lead_task_snapshot, lead_workflow_installed,
    retry_lead_gate_delivery, set_lead_provider_enabled, set_lead_workflow,
};
use team::{set_team_workflow, team_workflow_state};
use team_personal::{create_team_taste, open_team_personal, save_team_personal_config, team_personal_config};
use managed_terminal::{
    attach_background_session, awaiting_interaction_sessions, dismiss_interactive_question,
    managed_terminal_binding, managed_terminal_frame, managed_terminal_grid, managed_terminal_painted,
    managed_terminal_pending_launch, managed_terminal_screen, managed_terminal_snapshot,
    open_attached_terminal, pending_interaction, register_approval_consumer,
    register_terminal_viewer, resize_managed_terminal, fit_remote_terminal, resolve_pending_approval,
    respond_runtime_request, screen_detect_explain, screen_detect_explain_text,
    send_background_prompt, start_managed_terminal, stop_managed_terminal,
    unregister_approval_consumer, unregister_terminal_viewer, write_managed_terminal,
};
#[cfg(test)]
use session_command::is_safe_id;
use session_command::{move_session_rank, rename_session, set_archived};
use session_command::{session_launch_selections, set_session_launch_selection};
use session_query::{
    get_live_sessions_counts, get_live_sessions_page, get_session_admin_page, hide_workspace, pin_workspace,
    recent_cwds,
};
#[cfg(test)]
use session_query::{
    live_sessions_blocking, session_connected, tab_class, LiveContext, PageReq,
    SessionRuntimeIndex, RESUME_GRACE_MS,
};
use terminal::{
    apply_active_profile_to_sessions, focus_session, fork_session, new_session,
    open_automation_settings, open_project_dir, restart_session_supported, resume_session,
    sessions_off_active_profile_count, takeover_managed_terminal,
};
use window::{
    open_chat_window, open_latest_chat, open_new_session_window, open_onboarding, open_settings,
    open_update_window, set_panel_appearance, set_panel_keep_open, show_sticker,
};
// 连接判定的进程事实源统一走 proc::agent_pids_snapshot（按平台分流），
// 由 session_query 缓存成一份跨命令共享的快照；lib 这一层不再直接碰进程表。
use watch::{
    spawn_board_notifier, spawn_db_watcher, spawn_first_import, spawn_liveness_watch,
    spawn_transcript_watcher,
};
#[cfg(not(target_os = "macos"))]
use window::setup_tray;
// settings::set_settings 切语言后调用（全平台）。
pub(crate) use window::apply_language;
// macOS 侧以 crate:: 路径引用这些符号（本机编译不到该平台，re-export 免去改 macos/*.rs）。
// macos::menubar 走 crate::tr / crate::ui_lang / crate::load_settings 构建托盘菜单；
// macos::notify 走 crate::resume_terminal_kind 决定聚焦回退终端。
#[cfg(not(target_os = "windows"))]
pub(crate) use proc::pid_is_agent_ps;
#[cfg(target_os = "macos")]
pub(crate) use settings::{load_settings, tr, ui_lang};
#[cfg(target_os = "macos")]
pub(crate) use terminal::resume_terminal_kind;
#[cfg(target_os = "macos")]
pub(crate) use window::open_settings_window;
// macOS 托盘菜单「使用引导」项走 crate::open_onboarding_window。
#[cfg(target_os = "macos")]
pub(crate) use window::open_onboarding_window;
// macOS 托盘菜单「打开对话窗口」项走 crate::open_latest_chat_window。
#[cfg(target_os = "macos")]
pub(crate) use window::open_latest_chat_window;

use relay::{get_relay_secret_status, get_relay_secrets, list_relay_models, set_relay_secret};
use settings::{
    get_autostart, get_effective_proxy, get_settings, get_sticker_window_state,
    mark_onboarding_seen, open_link, open_url, set_autostart, set_keep_awake, set_push_paused,
    set_settings, set_sticker_window_state, set_workspace_order,
};
use snap::{cursor_over_window, mouse_pressed_outside_window};
// 出屏救援（setup 里开机把贴纸拉回可视区）只在 Windows 做：macOS 面板位置归 menubar 管。
#[cfg(target_os = "windows")]
use snap::pull_on_screen;

use meowo_store::Store;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use tauri_plugin_updater::UpdaterExt;

pub mod setup;
use tauri::{Emitter, State};
// Manager：跨平台都要(install_downloaded_update 在 spawn_blocking 里 app.state::<AppState>(),
// 以及 Windows setup 的 app.get_webview_window("main") 出屏救援/子类化)。
// 曾误加 #[cfg(windows)] 门控 → macOS/Linux 上 .state() 找不到方法(E0599),Windows CI 掩盖。
use tauri::Manager;

/// 托管状态只持有库路径。每个命令按需开短连接——库暂时不可用（被独占锁/损坏/
/// 无权限）时只让该次刷新返回错误，不会在启动时 panic 把整个 app 打挂；
/// 下次 board-changed 事件刷新即自动恢复。
struct AppState {
    db_path: PathBuf,
    /// transcript 增量解析缓存（与后台轮询线程共享 Arc）：避免每次刷新重读整文件。
    tx_cache: Arc<Mutex<meowo_agent::TranscriptCache>>,
    /// 「等长重写」检测所需的 mtime 记录。
    chat_mtimes: Arc<Mutex<chat::ChatMtimes>>,
    /// 会话列表和角标共享的短命进程表快照。
    // Arc:采样(冷路径 30-120ms)在各命令的 spawn_blocking 里做,缓存需跨闭包共享。
    process_snapshots: std::sync::Arc<session_query::ProcessSnapshotCache>,
    /// agent 自建后台会话的索引快照(claude FleetView)。同样在 spawn_blocking 里采样。
    session_runtimes: std::sync::Arc<session_query::SessionRuntimeCache>,
    // Arc:confirm_dialog 的窗口销毁回调要在 'static 闭包里访问待决表。
    confirms: std::sync::Arc<confirm::Confirms>,
    /// 最近一次检查得到的更新包；下载命令复用它，确保检查与下载使用同一份代理策略。
    update: Mutex<Option<tauri_plugin_updater::Update>>,
    /// 已下载且通过 updater 签名校验的安装包。只驻留内存，退出应用后重新下载。
    downloaded_update: Mutex<Option<DownloadedUpdate>>,
    /// 防止主窗自动下载与更新窗口手动下载并发执行。
    update_downloading: AtomicBool,
    /// 下载取消信号（S-13：插件的 download 无取消 API，用 select! 丢未来实现）。
    /// false→true 即请求取消；每次开始下载前重置回 false。
    update_download_cancel: tokio::sync::watch::Sender<bool>,
    /// 这次取消是 Meowo 自己发的（通道没有可装版本、回退窗口关了），不是用户点「取消下载」。
    /// 取消事件带上它，前端就不会把检查已经给出的「已是最新」改回「发现新版本」。
    update_cancel_superseded: AtomicBool,
    /// 「回到正式版」模式：设置页按钮打开更新窗口时置位，更新窗口关闭时清。只对更新窗口发起的
    /// 检查生效（update_channel::plan）；其他窗口的自动检查在此期间不碰 `update` 槽、也下载不了
    /// 回退包——否则主窗每 12 小时的检查会把回退目标冲成 None，或者反过来把它当新版本自动下载。
    update_rollback: AtomicBool,
    /// `update` 槽里放的是回退目标（由回退模式下的检查写入）。
    update_slot_rollback: AtomicBool,
    /// 最近一次下载的进度（已下字节、总字节）。窗口靠事件拿进度，手机远程更新靠轮询读这里。
    update_progress: Mutex<(u64, Option<u64>)>,
    /// 由 Meowo 持有的交互式 PTY。对话窗口与后续 attach 客户端共享同一 broker。
    ptys: pty::PtyBroker,
    /// 搭在 agent 自己托管的后台会话上的旁路连接（claude FleetView）。与 ptys 平行:
    /// 那边的进程是我们 spawn 的、生杀予夺;这边只是连上去看画面。
    bg_ptys: bgpty::BgPtyRegistry,
}

struct DownloadedUpdate {
    update: tauri_plugin_updater::Update,
    bytes: Vec<u8>,
    /// 「回到正式版」下载的降级包。只在更新窗口里点「重启并更新」时安装：退出时的静默安装
    /// 跳过它，更新窗口一关就丢弃——用户关窗即放弃回退，不能退出时被悄悄降级（redteam-2 问题 1）。
    rollback: bool,
}

/// 检查更新的请求超时。插件默认不设超时：代理半死不活（握手成功后不回包）时 check
/// 会永远挂着，前端一直显示「检查中」，12 小时一次的自动检查也跟着排不上。
/// 只给 check 设：tauri-plugin-updater 2.14.1 里 builder.timeout 走 reqwest 的
/// ClientBuilder::timeout（整个请求含读完响应体），而 check 产出的 Update.timeout 固定为
/// None（updater.rs:735），下载不继承，几十 MB 的安装包不会被 30 秒误杀。
const UPDATE_CHECK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// 检查更新失败后的重试次数（不含首次）。见 check_update_inner。
const UPDATE_CHECK_RETRIES: u32 = 2;

/// 下载连续这么久没有新字节就判失败。下载本身不设总超时（慢网下几十 MB 要好几分钟），
/// 只防「连接还在、数据不来」：此前这种情况 update_downloading 永远是 true，之后每轮
/// 检查都回 downloading，自动更新再也触发不了下载，只能重启 Meowo。
const UPDATE_STALL_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

/// 下载停顿看门狗：`progress` 每来一块数据被 notify 一次，连续 `limit` 没动静就返回。
/// 用 notify_one 而不是 notify_waiters：数据块到达时看门狗可能正在重建 sleep、没在等，
/// notify_one 会留一个许可，下一轮 notified() 立即拿到，不会把那块进度漏掉。
async fn stall_watchdog(progress: &tokio::sync::Notify, limit: std::time::Duration) {
    loop {
        tokio::select! {
            _ = progress.notified() => {}
            _ = tokio::time::sleep(limit) => return,
        }
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct AvailableUpdate {
    version: String,
    body: Option<String>,
    download_state: String,
    /// 这是「回到正式版」的目标（版本可能比当前旧）。更新窗口据此换标题和说明。
    rollback: bool,
}

/// 自更新不能直接调用插件的前端 `check()`：其 IPC API 没有暴露 `no_proxy`，传空代理会回退
/// reqwest 的系统代理。这里由后端显式选 `proxy()` 或 `no_proxy()`，使设置里的「直连」名副其实。
#[tauri::command]
async fn check_update(
    app: tauri::AppHandle,
    window: tauri::Window,
) -> Result<Option<AvailableUpdate>, String> {
    check_update_inner(&app, window.label() == "updater").await
}

/// `from_updater`：是不是更新窗口发起的。只有它的检查受回退模式影响（update_channel::plan）；
/// 手机远程更新（remote_update.rs）按 false 走，永远只装当前通道的版本。
async fn check_update_inner(
    app: &tauri::AppHandle,
    from_updater: bool,
) -> Result<Option<AvailableUpdate>, String> {
    let state = app.state::<AppState>();
    let mut builder = app.updater_builder();
    // 「重启并更新」的退出收尾。Windows 上插件装完包直接 `std::process::exit(0)`
    // (tauri-plugin-updater 2.10.1 updater.rs:865)——`RunEvent::Exit` **永不触发**,
    // 于是 exit 分支里的 `ptys.shutdown()` 被整个跳过:托管 PTY 的子进程连同 conhost
    // 被孤儿化、approval-broker.json 留成陈旧端点,正是那段注释点名要防的事。
    //
    // 插件为此留了这个钩子:它在**安装器已拉起、exit 之前**调用。收尾放这里而不是放
    // install 调用前,是因为 install 失败时不该白杀用户的会话。shutdown 幂等,与退出
    // 路径重复调用无害。macOS 的 install 不退进程,照常走 RunEvent::Exit。
    {
        let handle = app.clone();
        builder = builder.on_before_exit(move || {
            remote::direct::mapping::shutdown(&handle);
            // Codex app-server 不在 TUI 的进程树里，收托管终端杀不到它（做空 R1）。
            lead_native::codex_app_server::retire_all();
            crate::acp::retire_all();
            handle.state::<AppState>().ptys.shutdown();
            // 面板里的普通终端平时靠对话窗 Destroyed 回调收（window.rs 关窗兜底的 kill_all），
            // 可插件直接 process::exit，窗口销毁事件同样不会来：pwsh 及其子孙（dev server
            // 之类）会被孤儿化继续占端口。ShellTerminals 先于 updater 命令可用就 manage 了
            // （lib.rs setup），try_state 只是防御。
            if let Some(shells) = handle.try_state::<crate::shell_terminal::ShellTerminals>() {
                shells.kill_all();
            }
        });
    }
    // 通道与回退模式（见 update_channel.rs）。正式通道不调 endpoints()，沿用 tauri.conf.json 的默认地址；
    // 回退模式固定读正式清单，并放开比较器允许降级。
    let rollback_mode = state.update_rollback.load(Ordering::Acquire);
    let plan = update_channel::plan(
        settings::load_settings().update_channel.as_deref(),
        &app.package_info().version.to_string(),
        rollback_mode,
        from_updater,
    );
    let rollback = plan.rollback;
    // 回退进行中、本次是别的窗口的普通检查：只报结果，不改 update / downloaded_update 两个槽，
    // 免得把更新窗口的回退目标冲掉（之后点下载会报「请先检查更新」）。
    let keep_slots = rollback_mode && !from_updater;
    if rollback {
        builder = builder.version_comparator(|_current, remote| {
            update_channel::rollback_accepts(&remote.version.to_string())
        });
    } else if let Some(manifest) = plan.manifest {
        let url = manifest
            .parse()
            .map_err(|e| format!("试用通道地址无效：{e}"))?;
        builder = builder.endpoints(vec![url]).map_err(|e| e.to_string())?;
    }
    if let Some(proxy) = ports::resolve_proxy(None) {
        if meowo_agent::is_socks(&proxy) {
            return Err(
                "软件自更新仅支持 HTTP 代理；当前生效的是 SOCKS 代理，请临时改用 HTTP 代理端口"
                    .into(),
            );
        }
        let url = proxy.parse().map_err(|e| format!("代理地址无效：{e}"))?;
        builder = builder.proxy(url);
    } else {
        builder = builder.no_proxy();
    }
    let updater = builder
        .timeout(UPDATE_CHECK_TIMEOUT)
        .build()
        .map_err(|e| e.to_string())?;
    // 去 GitHub 拿清单偶尔会抖：2026-12-06 用户在手机上点检查报「Could not fetch a valid release JSON
    // from the remote」，同一台电脑连发 3 次检查失败 2 次、随后连续 6 次都成功，清单和网络本身都没问题。
    // 失败就隔 1 秒、2 秒再试，偶发抖动不再直接报给用户；真断网三次都失败，照常报错。
    let mut attempt = 0;
    let update = loop {
        match updater.check().await {
            Ok(update) => break update,
            Err(error) if attempt < UPDATE_CHECK_RETRIES => {
                attempt += 1;
                eprintln!("Meowo update: 检查失败，第 {attempt} 次重试：{error}");
                tokio::time::sleep(std::time::Duration::from_secs(attempt as u64)).await;
            }
            Err(error) => return Err(error.to_string()),
        }
    };
    if keep_slots {
        return Ok(update.as_ref().map(|u| AvailableUpdate {
            version: u.version.clone(),
            body: u.body.clone(),
            download_state: "available".to_string(),
            rollback: false,
        }));
    }
    let ready = if let Some(update) = update.as_ref() {
        let mut slot = state
            .downloaded_update
            .lock()
            .map_err(|_| "内部状态异常，请重启 Meowo".to_string())?;
        // 版本不同，或同版本但一个是回退包一个不是（不该发生，防御），都丢掉旧包。
        if slot.as_ref().is_some_and(|downloaded| {
            downloaded.update.version != update.version || downloaded.rollback != rollback
        }) {
            *slot = None;
        }
        slot.as_ref()
            .is_some_and(|downloaded| downloaded.update.version == update.version)
    } else {
        // 当前通道没有可装的版本（典型：刚关掉「接收试用版」）：之前下好的包、正在下的包都作废，
        // 否则界面说「已是最新」，退出时却把它静默装上（redteam-3 问题 A）。
        *state
            .downloaded_update
            .lock()
            .map_err(|_| "内部状态异常，请重启 Meowo".to_string())? = None;
        if state.update_downloading.load(Ordering::Acquire) {
            state.update_cancel_superseded.store(true, Ordering::Release);
            let _ = state.update_download_cancel.send(true);
        }
        false
    };
    let result = update.as_ref().map(|u| {
        let download_state = if ready {
            "ready"
        } else if state.update_downloading.load(Ordering::Acquire) {
            "downloading"
        } else {
            "available"
        };
        AvailableUpdate {
            version: u.version.clone(),
            body: u.body.clone(),
            download_state: download_state.to_string(),
            rollback,
        }
    });
    *state
        .update
        .lock()
        .map_err(|_| "内部状态异常，请重启 Meowo".to_string())? = update;
    state.update_slot_rollback.store(rollback, Ordering::Release);
    Ok(result)
}

/// 设置页「回到正式版」：进入回退模式后打开更新窗口。窗口已开着时通知它按新模式重查
/// （只有更新窗口听这个事件，自动检查的窗口不受回退模式影响）。
#[tauri::command]
fn open_stable_rollback(app: tauri::AppHandle, state: State<'_, AppState>) {
    state.update_rollback.store(true, Ordering::Release);
    let _ = app.emit("update-mode-changed", ());
    open_update_window(app);
}

/// 更新窗口销毁时调用（window.rs）：退出回退模式，丢掉回退目标和已下载的回退包——关窗即放弃回退。
/// 关窗时回退包还在下载的话，下完落进槽里也带着 rollback 标记，退出时的静默安装会跳过它。
pub(crate) fn end_update_rollback(app: &tauri::AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    state.update_rollback.store(false, Ordering::Release);
    if state.update_slot_rollback.swap(false, Ordering::AcqRel) {
        if let Ok(mut slot) = state.update.lock() {
            *slot = None;
        }
        // 回退包还在下：一并取消。下载事件带 rollback 标记，主窗、设置窗的自动检查不理会，
        // 不会停在「更新已下载」（redteam-3 问题 B）。
        if state.update_downloading.load(Ordering::Acquire) {
            state.update_cancel_superseded.store(true, Ordering::Release);
            let _ = state.update_download_cancel.send(true);
        }
    }
    if let Ok(mut slot) = state.downloaded_update.lock() {
        if slot.as_ref().is_some_and(|downloaded| downloaded.rollback) {
            *slot = None;
        }
    };
}

#[tauri::command]
async fn download_update(app: tauri::AppHandle, window: tauri::Window) -> Result<String, String> {
    download_update_inner(&app, window.label() == "updater").await
}

async fn download_update_inner(app: &tauri::AppHandle, from_updater: bool) -> Result<String, String> {
    let state = app.state::<AppState>();
    let rollback = state.update_slot_rollback.load(Ordering::Acquire);
    // 槽里是回退目标时只有更新窗口能下：主窗的自动下载（拿到「有新版」就下）不能替用户把降级包备好。
    if rollback && !from_updater {
        return Ok("available".to_string());
    }
    let update = state
        .update
        .lock()
        .map_err(|_| "内部状态异常，请重启 Meowo".to_string())?
        .clone()
        .ok_or("请先检查更新")?;
    if state
        .downloaded_update
        .lock()
        .map_err(|_| "内部状态异常，请重启 Meowo".to_string())?
        .as_ref()
        .is_some_and(|downloaded| downloaded.update.version == update.version)
    {
        return Ok("ready".to_string());
    }
    if state
        .update_downloading
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Ok("downloading".to_string());
    }

    let mut downloaded = 0u64;
    // 每次下载前重置取消信号（上次取消/残留状态不能误杀本次下载）。
    let _ = state.update_download_cancel.send(false);
    state.update_cancel_superseded.store(false, Ordering::Release);
    if let Ok(mut p) = state.update_progress.lock() {
        *p = (0, None);
    }
    let mut cancel_rx = state.update_download_cancel.subscribe();
    let progress = tokio::sync::Notify::new();
    // tauri-plugin-updater（2.x）的 download 没有取消 API：用 select! 赛跑取消信号，
    // 取消即丢弃下载 future——reqwest 流随 future drop 中止，字节全在内存、无半成品文件要清。
    // 停顿看门狗同理，判死后丢 future 即中止连接。
    let result = tokio::select! {
        result = update.download(
            |chunk, total| {
                progress.notify_one();
                downloaded = downloaded.saturating_add(chunk as u64);
                // 手机收不到窗口事件，远程更新靠轮询这份进度（remote_update_status）。
                if let Ok(mut p) = state.update_progress.lock() {
                    *p = (downloaded, total);
                }
                let _ = app.emit(
                    "update-download-progress",
                    serde_json::json!({
                        "downloaded": downloaded,
                        "contentLength": total,
                        "rollback": rollback,
                    }),
                );
            },
            || {},
        ) => result,
        _ = cancel_rx.changed() => {
            state.update_downloading.store(false, Ordering::Release);
            let superseded = state.update_cancel_superseded.swap(false, Ordering::AcqRel);
            let _ = app.emit(
                "update-download-cancelled",
                serde_json::json!({ "rollback": rollback, "superseded": superseded }),
            );
            // Meowo 自己取消的（通道里没有可装版本了）：回 "superseded"，发起下载的窗口不据此改状态。
            // 回 "available" 的话，它常晚于检查结果到达，把刚显示的「已是最新」改成「发现新版本」（redteam-4 问题 F）。
            return Ok(if superseded { "superseded" } else { "available" }.to_string());
        }
        _ = stall_watchdog(&progress, UPDATE_STALL_LIMIT) => {
            // 复位 downloading，下一轮 check_update 才会回 available，前端
            // （useUpdate 自动检查拿到 available 就 download）得以重新发起下载。
            state.update_downloading.store(false, Ordering::Release);
            let message = "update/stalled".to_string();
            let _ = app.emit(
                "update-download-failed",
                serde_json::json!({ "message": message, "rollback": rollback }),
            );
            return Err(message);
        }
    };
    state.update_downloading.store(false, Ordering::Release);

    match result {
        Ok(bytes) => {
            let version = update.version.clone();
            *state
                .downloaded_update
                .lock()
                .map_err(|_| "内部状态异常，请重启 Meowo".to_string())? =
                Some(DownloadedUpdate { update, bytes, rollback });
            let _ = app.emit(
                "update-download-finished",
                serde_json::json!({ "version": version, "rollback": rollback }),
            );
            Ok("ready".to_string())
        }
        Err(error) => {
            let message = error.to_string();
            let _ = app.emit(
                "update-download-failed",
                serde_json::json!({ "message": message, "rollback": rollback }),
            );
            Err(message)
        }
    }
}

#[tauri::command]
async fn cancel_update_download(state: State<'_, AppState>) -> Result<(), String> {
    // 没在下载时按 no-op 处理（更新窗关着、下载已完成等竞态）。
    if state.update_downloading.load(Ordering::Acquire) {
        let _ = state.update_download_cancel.send(true);
    }
    Ok(())
}

/// 首启历史导入完成的一次性提示（S-12）：贴纸挂载时拉取，取到即落「已提示」标记，只弹一次。
/// 同步命令：只读一个几十字节的 marker JSON（与 get_settings 同类的小文件现读）。
#[tauri::command]
fn first_import_notice(state: State<'_, AppState>) -> Option<u32> {
    state
        .db_path
        .parent()
        .and_then(watch::take_first_import_notice)
}

#[tauri::command]
async fn install_downloaded_update(app: tauri::AppHandle) -> Result<(), String> {
    // async + spawn_blocking：install 要把几十 MB 安装包落盘并拉起安装进程，同步命令会
    // 让所有窗口在退出前的最后几秒集体「未响应」。State 不能跨进 blocking 闭包，改经
    // AppHandle 在闭包内取。
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let downloaded = state
            .downloaded_update
            .lock()
            .map_err(|_| "内部状态异常，请重启 Meowo".to_string())?
            .take()
            .ok_or("更新尚未下载完成")?;
        if let Err(error) = downloaded.update.install(&downloaded.bytes) {
            let mut slot = state
                .downloaded_update
                .lock()
                .map_err(|_| "内部状态异常，请重启 Meowo".to_string())?;
            if slot.is_none() {
                *slot = Some(downloaded);
            }
            return Err(error.to_string());
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 退出收尾：更新包已下载校验过但用户没点「重启并更新」时，趁退出静默安装，
/// 下次手动启动即新版。任何一步失败都放弃——包只驻内存，下次启动照常重走下载。
fn install_downloaded_on_exit(app: &tauri::AppHandle) {
    // take：用户已点「重启并更新」的话 slot 为空，不会装第二遍。
    // 回退包（降级）不在退出时装：降级只在更新窗口里明确点「重启并更新」时发生。
    let Some(downloaded) = app
        .state::<AppState>()
        .downloaded_update
        .lock()
        .ok()
        .and_then(|mut slot| slot.take())
        .filter(|downloaded| {
            // 下好的是试用版、而现在选的是正式通道（下载后关了「接收试用版」，还没来得及重查）：不装。
            // 按包本身的版本判断，不按下载时读的清单：试用清单里的转正版也是正式版，照装（redteam-4 问题 H）。
            let stable_now = update_channel::effective(
                settings::load_settings().update_channel.as_deref(),
                &app.package_info().version.to_string(),
            ) == update_channel::Channel::Stable;
            !downloaded.rollback
                && !(stable_now && update_channel::is_prerelease(&downloaded.update.version))
        })
    else {
        return;
    };
    #[cfg(windows)]
    {
        // 不复用 update.install()：它固定追加 /R 让 NSIS 装完把应用重新拉起，而这里
        // 用户的意图是退出。自己落盘后传 /S /UPDATE（同 updater 的静默升级路径，见
        // installer.nsi $UpdateMode），不带 /R。本进程尚未死透不碍事：NSIS 侧
        // CheckIfAppIsRunning 在静默模式下自行处理残留进程。
        let path = std::env::temp_dir().join(format!(
            "meowo-update-{}-setup.exe",
            downloaded.update.version
        ));
        if std::fs::write(&path, &downloaded.bytes).is_err() {
            return;
        }
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new(&path)
            .args(["/S", "/UPDATE"])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        // macOS 的 install 是原地覆盖 .app，不拉起新进程也不退出本进程，退出路径直接调。
        let _ = downloaded.update.install(&downloaded.bytes);
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = downloaded;
}

fn now_ms() -> i64 {
    meowo_store::now_ms()
}

pub(crate) fn db_path() -> PathBuf {
    if let Ok(p) = std::env::var("MEOWO_DB") {
        return PathBuf::from(p);
    }
    // 单测绝不碰用户的真实库：没设 MEOWO_DB 的用例原先会打开 ~/.meowo/board.db 并按新 schema
    // 迁移它（2026-12-06 redteam 实证：全量 --lib 把正在用的库提前迁到了新版本，安装版之后写入的
    // 会话错过回填）。测试进程统一落到临时目录下的一份库。这个 cfg(test) 特判必须留在宿主
    // 自己这里：下层 crate 的 cfg(test) 在宿主跑测试时不生效（见 meowo_store::host）。
    #[cfg(test)]
    {
        // 先建好再给出去。几条用例同时首次打开时会抢着建库，偶发 database is locked。
        static PATH: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        return PATH
            .get_or_init(|| {
                let dir = std::env::temp_dir().join(format!("meowo-unit-{}", std::process::id()));
                let path = dir.join("board.db");
                // 进程号会重复使用。目录名和 meowo-git、meowo-pty 约定一致不能改，只清掉以前留下的库。
                for old in ["board.db", "board.db-wal", "board.db-shm"] {
                    let _ = std::fs::remove_file(dir.join(old));
                }
                std::fs::create_dir_all(&dir).unwrap();
                drop(meowo_store::Store::open(&path).unwrap());
                path
            })
            .clone();
    }
    #[allow(unreachable_code)]
    meowo_store::db_path()
}

/// 从旧品牌 cc-kanban 迁移本地数据目录到 ~/.meowo。
/// 仅在 MEOWO_DB 未覆盖、~/.meowo 不存在而 ~/.cc-kanban 存在时执行一次。
pub(crate) fn migrate_legacy_data() {
    if std::env::var("MEOWO_DB").is_ok() {
        return;
    }
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_else(|_| ".".to_string());
    let old_dir = PathBuf::from(&home).join(".cc-kanban");
    let new_dir = PathBuf::from(&home).join(".meowo");
    if !old_dir.exists() || new_dir.exists() {
        return;
    }
    fn copy_dir_all(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dst)?;
        for entry in std::fs::read_dir(src)? {
            let entry = entry?;
            let path = entry.path();
            let dest = dst.join(entry.file_name());
            if path.is_dir() {
                copy_dir_all(&path, &dest)?;
            } else {
                std::fs::copy(&path, &dest)?;
            }
        }
        Ok(())
    }
    if let Err(e) = copy_dir_all(&old_dir, &new_dir) {
        eprintln!("Meowo 迁移旧数据目录失败: {e}");
    } else {
        println!(
            "Meowo 已迁移旧数据目录: {} -> {}",
            old_dir.display(),
            new_dir.display()
        );
    }
}

fn open_store(path: &std::path::Path) -> Result<Store, String> {
    meowo_store::open_store(path)
}

/// 前端/DB 传来的 provider 串 → agent 身份。**未知 id → `None`**，绝不冒名成默认 agent：
/// 那会让一个本版本尚不认识的 agent 被按 claude 去 resume / 装 / 查用量。调用方据此降级
/// （command 报错、读操作跳过 agent 专属能力）。空/缺省 → 默认 agent（老会话没写过 provider 列）。
fn agent_id(provider: &str) -> Option<meowo_agent::AgentId> {
    meowo_agent::resolve(Some(provider)).map(|p| p.id())
}

/// 该 provider 的 transcript 规格（未知 agent / 无遥测能力 / 不读 transcript → None）。
/// claude/codex/kimi 都可提供；是否从中取标题由独立 capability 决定。
fn agent_transcript(provider: &str) -> Option<&'static dyn meowo_agent::TranscriptSpec> {
    meowo_agent::resolve(Some(provider))?
        .telemetry()?
        .transcript()
}

fn agent_resolves_transcript_title(provider: &str) -> bool {
    meowo_agent::resolve(Some(provider))
        .and_then(|agent| agent.telemetry())
        .is_some_and(|telemetry| telemetry.resolves_transcript_title())
}

/// 某 agent 在本机的安装实况。直接走插件注册表——不再按 id 分支到各自的解析入口。
fn install_for(id: meowo_agent::AgentId) -> Option<meowo_agent::Installation> {
    meowo_agent::by_id(id.as_str())?.resolve()
}

/// 返回所有 provider 的账号 + 缓存用量（不联网）。供多 provider 账号面板使用。
/// async + spawn_blocking：account() / usage_supported() 的 claude 分支会调
/// has_oauth_credentials() → read_credentials_root()，macOS 上可 spawn `security` 子进程；
/// 与 refresh_usage 同款写法，确保不占主线程事件循环（防设置页卡死）。
#[tauri::command]
async fn get_accounts() -> Vec<account::ProviderAccountPayload> {
    tauri::async_runtime::spawn_blocking(|| {
        account::all_with_account()
            .map(|p| account::ProviderAccountPayload {
                provider: p.id().as_str().to_string(),
                account: account::account_of_display(p.id()),
                usage: if settings::load_settings().relay.enabled(p.id()) || profile::active_is_api(p.id().as_str()) {
                    None
                } else {
                    account::read_cached_usage(p.id())
                },
                usage_supported: account::usage_supported(p.id()),
                usage_supported_any: account::usage_supported_any(p.id()),
                relay_enabled: settings::load_settings().relay.enabled(p.id()),
                active_is_api: profile::active_is_api(p.id().as_str()),
                pinned_model: profile::pinned_model(p.id()),
                api_profile_id: profile::active_api_models_id(p.id()),
                api_models: profile::active_api_models(p.id()),
                active_profile_name: profile::active_display_name_in(
                    &settings::load_settings(),
                    p.id().as_str(),
                ),
                active_profile_id: profile::active_id(p.id().as_str()),
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

/// 刷新指定 provider 的用量（可触发网络请求，含 60s 限频与失败退避）。
/// 失败返回分类码：`USAGE_UNSUPPORTED` / `USAGE_EXPIRED` / `USAGE_RATE_LIMITED[:秒]` / `USAGE_SERVER` /
/// `USAGE_NETWORK` / `UNAVAILABLE`，前端按码说清原因（之前一律「用量获取失败」）。
#[tauri::command]
async fn refresh_usage(provider: String) -> Result<meowo_agent::ProviderUsage, String> {
    let key = agent_id(&provider).ok_or("未知 agent")?;
    tauri::async_runtime::spawn_blocking(move || {
        account::usage_of(key, true).map_err(|e| usage_error_code(e, account::usage_supported(key)))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 读不到可用凭据时插件可能报得更具体，但「这个登录方式不支持」以能力判定为准；其余分类码原样给，
/// 认不出的（插件自由文本）收成 `UNAVAILABLE`，不把内部说明漏到界面上。
fn usage_error_code(e: String, supported: bool) -> String {
    if !supported {
        return account::USAGE_UNSUPPORTED.to_string();
    }
    const CODES: [&str; 5] = [
        meowo_agent::USAGE_UNSUPPORTED,
        meowo_agent::USAGE_EXPIRED,
        meowo_agent::USAGE_RATE_LIMITED,
        meowo_agent::USAGE_SERVER,
        meowo_agent::USAGE_NETWORK,
    ];
    if CODES.iter().any(|c| e == *c || e.starts_with(&format!("{c}:"))) {
        e
    } else {
        account::UNAVAILABLE.to_string()
    }
}

/// 查看指定 profile 的用量，不改变 active 账号。非 active 结果不写 active 缓存。
#[tauri::command]
async fn refresh_profile_usage(
    provider: String,
    profile: Option<String>,
) -> Result<meowo_agent::ProviderUsage, String> {
    let key = agent_id(&provider).ok_or("未知 agent")?;
    if let Some(id) = profile.as_deref() {
        if !profile::exists(&provider, id) {
            return Err("没有这个账号".into());
        }
    }
    tauri::async_runtime::spawn_blocking(move || {
        account::usage_of_profile(key, profile.as_deref())
            .map_err(|e| usage_error_code(e, account::usage_supported_for_profile(key, profile.as_deref())))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 某账号上次成功取到的用量和时刻，只读本地记录、不联网。查看账号时先显示它，
/// 账号在用不便刷新或刷新失败时，界面靠它接着显示旧数字。
#[tauri::command]
async fn saved_profile_usage(provider: String, profile: Option<String>) -> Result<Option<account::SavedUsage>, String> {
    let key = agent_id(&provider).ok_or("未知 agent")?;
    if let Some(id) = profile.as_deref() {
        if !profile::exists(&provider, id) {
            return Err("没有这个账号".into());
        }
    }
    tauri::async_runtime::spawn_blocking(move || account::saved_profile_usage(key, profile.as_deref()))
        .await
        .map_err(|e| e.to_string())
}

/// 某个账号近 31 天的 token 用量（按 15 分钟分桶）：API 账号拿不到官方额度，界面靠它显示用了多少。
/// 只读会话日志，不联网。
#[tauri::command]
async fn profile_token_usage(
    state: tauri::State<'_, AppState>,
    provider: String,
    profile: String,
) -> Result<account::tokens::ProfileTokenUsage, String> {
    agent_id(&provider).ok_or("未知 agent")?;
    if !profile::exists(&provider, &profile) {
        return Err("没有这个账号".into());
    }
    let db = state.db_path.clone();
    let tx_cache = state.tx_cache.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let store = open_store(&db)?;
        account::tokens::profile_token_usage(&store, &tx_cache, &provider, &profile, account::now_ms_pub())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 返回宿主操作系统标识，供前端按平台调整 UI / 交互。
#[tauri::command]
fn host_os() -> String {
    #[cfg(target_os = "macos")]
    {
        "macos".into()
    }
    #[cfg(target_os = "windows")]
    {
        "windows".into()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "other".into()
    }
}

/// 「打开未连接会话」可选且本机确实可用的终端 key（供设置页过滤下拉项）。
/// macOS：terminal 必有，iterm/ghostty 视安装情况；Windows：powershell/cmd 必有，wt/wezterm 视是否在 PATH。
/// async：丢到线程池跑。同步命令内联在主线程，探测一旦变慢（如 macOS 的 mdfind）
/// 会冻结整个事件循环；设置页每次打开都调它，绝不能赌探测耗时。
#[tauri::command]
async fn available_terminals() -> Vec<String> {
    #[cfg(target_os = "macos")]
    {
        // iterm_installed 可能跑 mdfind（秒级），包 spawn_blocking 以免占住 tokio worker。
        tauri::async_runtime::spawn_blocking(|| {
            let mut v = vec!["terminal".to_string()];
            if terminal::iterm_installed() {
                v.push("iterm".to_string());
            }
            if terminal::ghostty_installed() {
                v.push("ghostty".to_string());
            }
            v
        })
        .await
        .unwrap_or_else(|_| vec!["terminal".to_string()])
    }
    #[cfg(target_os = "windows")]
    {
        let mut v = Vec::new();
        if terminal::wt_available() {
            v.push("wt".to_string());
        }
        if wezterm::available() {
            v.push("wezterm".to_string());
        }
        v.push("powershell".to_string());
        v.push("cmd".to_string());
        v
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        Vec::<String>::new()
    }
}

/// 前端看到的一个 agent。**这是前端认识 agent 的唯一途径**——它不再维护自己的 agent 名单。
///
/// 不含图标与品牌色：那是**视觉资产**，不是 agent 的定义。位图 logo（kimi）与主题相关的品牌色
/// （claude 在浅色/深色下取不同明度）都无法诚实地塞进后端的一个字符串字段里，故留在前端的资产表。
/// 描述符定义与组装在 `meowo_agent::descriptor`（全部字段由插件声明推导），此处仅透传。
///
/// 全部已注册 agent 及其本机安装状态。仿 available_terminals：检测廉价（PATH/文件查询），
/// 仍放 blocking 池避免任何意外阻塞事件循环。
#[tauri::command]
async fn list_agents() -> Vec<meowo_agent::descriptor::AgentDescriptor> {
    tauri::async_runtime::spawn_blocking(|| {
        // 深度档总是列出（没装时新建页给 Meowo 自己的安装入口）；基础档只在本机检测到可执行时才出现，
        // 否则新建页会被几十家没装的 agent 淹没。只为对话界面升上深度档、没有 Meowo 安装器的（grok、qwen-code）
        // 照基础档的规矩：装了才列，没装时名单和升档前一样。
        let deep = meowo_agent::registry::deep();
        let app_installs = |a: &dyn meowo_agent::AgentPlugin| {
            meowo_agent::descriptor::InstallMode::of(a, cfg!(windows)) == meowo_agent::descriptor::InstallMode::App
        };
        meowo_agent::all()
            .iter()
            .filter(|a| (deep.iter().any(|d| d.id() == a.id()) && app_installs(**a)) || a.is_installed())
            .map(|a| meowo_agent::descriptor::AgentDescriptor::of(*a))
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default()
}

/// 全部 agent，含没装的基础档。只给设置 › 账号与用量：那里要给没装的
/// agent 安装入口；其余地方仍用 [`list_agents`]，免得几十家没装的 agent 冒进状态条、侧栏和引导页。
#[tauri::command]
async fn list_all_agents() -> Vec<meowo_agent::descriptor::AgentDescriptor> {
    tauri::async_runtime::spawn_blocking(|| {
        meowo_agent::all()
            .iter()
            .map(|a| meowo_agent::descriptor::AgentDescriptor::of(*a))
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default()
}

/// 设置 › 扩展页：每个**已安装** agent 在用户级装了哪些技能、MCP、命令、钩子、插件（只读，
/// 位置由各插件声明，见 `meowo_agent::extensions`）。只看默认账号。要读好几个配置文件
/// （`~/.claude.json` 可能有几 MB），放 blocking 池。不进远程白名单：手机上用不着，
/// 也没必要把这台电脑装了什么给远端看。
#[tauri::command]
async fn list_agent_extensions() -> Vec<meowo_agent::extensions::AgentExtensionsDto> {
    tauri::async_runtime::spawn_blocking(|| {
        meowo_agent::all()
            .iter()
            .filter_map(|agent| {
                let inst = agent.detect()?;
                Some(meowo_agent::extensions::AgentExtensionsDto {
                    provider: agent.id().as_str().to_string(),
                    display_name: agent.display_name().to_string(),
                    data_dir: inst.data_dir.to_string_lossy().into_owned(),
                    groups: agent.extensions(&inst),
                })
            })
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default()
}

/// 以插件的 `launch_argv` 起子进程跑一个**非交互**子命令，有界等待后返回 stdout 全文。
/// 正常亚秒返回，但一个挂死的 CLI 不该把 blocking 线程一起挂死——过 deadline 即 kill。
/// `probe_cli_version`（`--version`，5s）与 `agent_models`（模型清单，15s）共用；
/// 必须在 blocking 池调用（spawn + sleep 轮询，见 CLAUDE.md 线程纪律）。
pub(crate) fn run_cli_capture_in(
    plugin: &'static dyn meowo_agent::AgentPlugin,
    extra_args: &[&str],
    timeout: std::time::Duration,
    env: &[(String, String)],
    cwd: Option<&std::path::Path>,
) -> Option<String> {
    run_cli_capture_argv(&plugin.launch_argv(), extra_args, None, timeout, env, cwd)
}

/// 同 [`run_cli_capture_in`]，但先往 stdin 写一段请求再关掉（claude 的 `list_models` 控制请求）。
pub(crate) fn run_cli_capture_stdin_in(
    plugin: &'static dyn meowo_agent::AgentPlugin,
    extra_args: &[&str],
    stdin: &str,
    timeout: std::time::Duration,
    env: &[(String, String)],
    cwd: Option<&std::path::Path>,
) -> Option<String> {
    run_cli_capture_argv(&plugin.launch_argv(), extra_args, Some(stdin), timeout, env, cwd)
}

fn run_cli_capture_argv(
    argv: &[String],
    extra_args: &[&str],
    stdin: Option<&str>,
    timeout: std::time::Duration,
    env: &[(String, String)],
    cwd: Option<&std::path::Path>,
) -> Option<String> {
    let mut cmd = std::process::Command::new(argv.first()?);
    cmd.args(&argv[1..])
        .args(extra_args)
        .stdin(if stdin.is_some() {
            std::process::Stdio::piped()
        } else {
            std::process::Stdio::null()
        })
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    cmd.envs(env.iter().cloned());
    if let Some(cwd) = cwd {
        cmd.current_dir(cwd);
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().ok()?;
    // 请求在单独线程里写完就关：写满管道缓冲时不能堵住下面的排水与超时判断。关掉 stdin
    // 后 CLI 读到 EOF，答完请求自己退出。
    if let (Some(request), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let request = request.to_owned();
        std::thread::spawn(move || {
            use std::io::Write as _;
            let _ = pipe.write_all(request.as_bytes());
        });
    }
    // stdout 必须边跑边排水：不排水的话，子进程输出一超过管道缓冲（~64KB）写端就
    // 阻塞，进程永远退不出——轮询只会等到超时把它 kill，还把空结果错误地进了缓存。
    let mut stdout = child.stdout.take()?;
    let drain = std::thread::spawn(move || {
        use std::io::Read as _;
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => {
                let _ = drain.join();
                return None;
            }
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = drain.join();
                return None;
            }
        }
    }
    // kill 之后也要 wait 收尸：写端句柄随进程退出关闭，读线程才能到 EOF；
    // 超时前已读到的部分输出保留返回，不随 kill 一起丢。
    let _ = child.wait();
    let bytes = drain.join().ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

// 外部包管理器升级不会经过安装命令：键包含实况与文件指纹，TTL 补足同路径同元数据替换。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CliVersionKey {
    provider: String,
    variant: String,
    argv: Vec<String>,
    files: Vec<(std::path::PathBuf, u64, Option<std::time::SystemTime>)>,
}

struct CliVersionEntry {
    version: Option<String>,
    checked_at: std::time::Instant,
}

impl CliVersionEntry {
    fn fresh(&self, now: std::time::Instant) -> bool {
        // 短暂失败允许自动重试；成功也有上界，不能要求用户重启 Meowo 才识别外部升级。
        let ttl = if self.version.is_some() { 60 } else { 2 };
        now.saturating_duration_since(self.checked_at) < std::time::Duration::from_secs(ttl)
    }
}

static CLI_VERSION_CACHE: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<CliVersionKey, CliVersionEntry>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

pub(crate) fn invalidate_cli_version_cache(provider: &str) {
    CLI_VERSION_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|key, _| key.provider != provider);
}

fn cli_version_key(provider: &str, variant: &str, argv: Vec<String>) -> CliVersionKey {
    let mut files = Vec::new();
    for (index, arg) in argv.iter().enumerate() {
        let direct = std::path::PathBuf::from(arg);
        let path = if direct.is_file() {
            Some(direct)
        } else if index == 0 && direct.components().count() == 1 {
            let extensions = if cfg!(windows) {
                std::iter::once(String::new())
                    .chain(
                        std::env::var("PATHEXT")
                            .unwrap_or_else(|_| ".EXE;.CMD;.BAT".into())
                            .split(';')
                            .map(str::to_string),
                    )
                    .collect::<Vec<_>>()
            } else {
                vec![String::new()]
            };
            std::env::var_os("PATH").and_then(|paths| {
                std::env::split_paths(&paths).find_map(|dir| {
                    extensions
                        .iter()
                        .map(|ext| dir.join(format!("{arg}{ext}")))
                        .find(|path| path.is_file())
                })
            })
        } else {
            None
        };
        if let Some(path) = path {
            if let Ok(meta) = std::fs::metadata(&path) {
                files.push((
                    path.canonicalize().unwrap_or(path),
                    meta.len(),
                    meta.modified().ok(),
                ));
            }
        }
    }
    CliVersionKey {
        provider: provider.into(),
        variant: variant.into(),
        argv,
        files,
    }
}

fn parse_cli_version(output: &str, product_names: &[&str]) -> Option<String> {
    static VERSION: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^(?:(?P<product>[A-Za-z][A-Za-z0-9 ._/-]*)[ \t]+)?v?([0-9]+\.[0-9]+\.[0-9]+(?:[-+][0-9A-Za-z.+-]+)?)(?:[ \t]+\([^\r\n]*\))?$").expect("版本正则必须有效")
    });
    let normalize = |name: &str| {
        let name = name
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase();
        name.trim_end_matches("version")
            .trim_end_matches("cli")
            .to_string()
    };
    output.lines().find_map(|line| {
        let caps = VERSION.captures(line.trim())?;
        if let Some(product) = caps.name("product") {
            let product = normalize(product.as_str());
            if !product_names.iter().any(|name| normalize(name) == product) {
                return None;
            }
        }
        Some(caps[2].to_string())
    })
}

#[cfg(test)]
mod cli_version_tests {
    use super::{cli_version_key, parse_cli_version, CliVersionEntry};

    #[test]
    fn parses_version_lines_and_rejects_banners() {
        for (text, expected) in [
            ("codex-cli 0.167.2", "0.167.2"),
            ("2.1.322 (Claude Code)", "2.1.322"),
            ("warning: ignored option\n2.5.3", "2.5.3"),
            ("v1.19.3", "1.19.3"),
            // `agy --version` 只打一行裸版本号（1.5.18 实测）。
            ("1.5.18", "1.5.18"),
            // `grok --version` 带短 commit（1.0.106 实测），`qwen --version` 是裸版本号（0.29.1 实测）。
            ("grok 1.0.106 (f5c6f2a85b5a)", "1.0.106"),
            ("0.29.1", "0.29.1"),
        ] {
            assert_eq!(
                parse_cli_version(text, &["codex", "Claude Code", "kimi", "agy", "grok"]).as_deref(),
                Some(expected)
            );
        }
        for text in [
            "login required",
            "warning 1.2.3",
            "",
            "WARNING: update to 1.2.3",
            "0.65",
            "<html>1.2.3</html>",
        ] {
            assert_eq!(parse_cli_version(text, &["codex", "kimi"]), None, "{text}");
        }
    }

    #[test]
    fn cache_failure_retries_and_success_has_a_bounded_lifetime() {
        let now = std::time::Instant::now();
        let failed = CliVersionEntry {
            version: None,
            checked_at: now,
        };
        assert!(failed.fresh(now + std::time::Duration::from_secs(1)));
        assert!(!failed.fresh(now + std::time::Duration::from_secs(2)));
        let ok = CliVersionEntry {
            version: Some("1.2.3".into()),
            checked_at: now,
        };
        assert!(ok.fresh(now + std::time::Duration::from_secs(59)));
        assert!(!ok.fresh(now + std::time::Duration::from_secs(60)));
    }

    #[test]
    fn cache_key_distinguishes_executable_variant_and_file_replacement() {
        let dir = std::env::temp_dir().join(format!(
            "meowo-version-key-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let script = dir.join("cli.js");
        std::fs::write(&script, "old").unwrap();
        let argv = vec!["node".into(), script.to_string_lossy().into_owned()];
        let old = cli_version_key("agent", "native", argv.clone());
        assert_ne!(old, cli_version_key("agent", "legacy", argv.clone()));
        assert_ne!(
            old,
            cli_version_key("agent", "native", vec!["different-exe".into()])
        );
        std::fs::write(&script, "updated content").unwrap();
        assert_ne!(old, cli_version_key("agent", "native", argv));
        std::fs::remove_file(script).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}

/// 探测与缓存使用同一份 argv，避免 PATH/变体切换时拿另一安装的能力驱动当前界面。
pub(crate) fn probe_cli_version(plugin: &'static dyn meowo_agent::AgentPlugin) -> Option<String> {
    let installation = plugin.resolve();
    probe_cli_version_in(plugin, installation.as_ref())
}

pub(crate) fn probe_cli_version_in(
    plugin: &'static dyn meowo_agent::AgentPlugin,
    installation: Option<&meowo_agent::variant::Installation>,
) -> Option<String> {
    let argv = installation.map_or_else(|| plugin.launch_argv(), |inst| inst.launch_argv());
    let variant = installation.map_or("unknown", |inst| inst.variant_tag);
    let key = cli_version_key(plugin.id().as_str(), variant, argv);
    let now = std::time::Instant::now();
    {
        let mut cache = CLI_VERSION_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        cache.retain(|_, entry| entry.fresh(now));
        if let Some(hit) = cache.get(&key) {
            return hit.version.clone();
        }
    }
    let version = run_cli_capture_argv(
        &key.argv,
        &["--version"],
        None,
        std::time::Duration::from_secs(5),
        &[],
        None,
    )
    .and_then(|output| {
        parse_cli_version(
            &output,
            &[
                plugin.id().as_str(),
                plugin.display_name(),
                plugin.launch_stem(),
            ],
        )
    });
    CLI_VERSION_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(
            key,
            CliVersionEntry {
                version: version.clone(),
                checked_at: std::time::Instant::now(),
            },
        );
    version
}

/// 该 agent 支持的模型清单，**问 CLI 自己要**（非交互子命令，见插件的 `model_list_command`）。
///
/// 存在的理由：模型清单必随 CLI 改版漂移，宿主维护一份必然过时；而唯一的替代方案——往会话
/// PTY 里发 `/model`、把弹出的 TUI 菜单靠屏幕识别读回来——要求菜单形态经过取证，opencode
/// 的 `/models` 全屏选择器至今没有取证过。
/// 这条路只要 CLI 有列举子命令就成立，而且完全不打扰正在跑的会话。
///
/// 模型清单受账号与项目配置影响，不能按 provider 永久缓存，失败结果也必须允许重试。
#[tauri::command]
async fn agent_models(provider: String, session_id: Option<i64>) -> Vec<String> {
    tauri::async_runtime::spawn_blocking(move || {
        let Some(plugin) = meowo_agent::resolve(Some(&provider)) else {
            return Vec::new();
        };
        let Some(args) = plugin.model_list_command() else {
            return Vec::new();
        };
        let (env, cwd) = if let Some(session_id) = session_id {
            let Ok(store) = open_store(&db_path()) else {
                return Vec::new();
            };
            let Ok(header) = store.session_header(session_id) else {
                return Vec::new();
            };
            if header.provider != plugin.id().as_str() {
                return Vec::new();
            }
            let Ok(profile) = store.session_profile(session_id) else {
                return Vec::new();
            };
            (profile::env_of(plugin.id(), profile.as_deref()), header.cwd)
        } else {
            (Vec::new(), None)
        };
        run_cli_capture_in(
            plugin,
            args,
            std::time::Duration::from_secs(15),
            &env,
            cwd.as_deref().map(std::path::Path::new),
        )
        .map(|txt| {
            txt.lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
    })
    .await
    .unwrap_or_default()
}

/// 该 agent 在用户本机配置里的模型目录（插件读 CLI 自己的配置文件，见
/// `AgentPlugin::model_catalog`）。对照 Kimi 桌面版：模型菜单一打开就列出，不必先往会话
/// PTY 发 `/model` 弹一次菜单再靠屏幕识别读回来。读文件、不起进程，失败即空表。
/// 多账号会话按其 profile 的环境找配置（kimi 的 `KIMI_CODE_HOME`）。
///
/// 2026-11-14 起清单是切模型的主路线（不再往终端敲 `/model` 识别菜单）：配置读不出时问 CLI 的离线子命令，
/// TUI 对话框机制的会话有服务时用服务列的（见 session_settings::session_catalog）。打开菜单时现读，
/// 用户改了 CLI 配置下次打开就跟上。
#[tauri::command]
async fn agent_model_catalog(
    app: tauri::AppHandle,
    provider: String,
    session_id: Option<i64>,
    cwd: Option<String>,
) -> Vec<meowo_agent::ModelCatalogEntry> {
    tauri::async_runtime::spawn_blocking(move || {
        let Some(plugin) = meowo_agent::resolve(Some(&provider)) else {
            return Vec::new();
        };
        let session = session_id.filter(|id| *id > 0).and_then(|session_id| {
            let store = open_store(&db_path()).ok()?;
            let header = store.session_header(session_id).ok()?;
            if header.provider != plugin.id().as_str() {
                return None;
            }
            let profile = store.session_profile(session_id).ok()?;
            Some((
                session_id,
                profile::env_of(plugin.id(), profile.as_deref()),
                header.cwd,
            ))
        });
        // 没有会话（新建页）时按当前活跃账号的环境读：启动时校验用的也是它（做空 L3）。
        // 目录用新建页填的那个，和发送时同一个缓存键：清单随项目变的家（opencode）发送时就不用再问一次 CLI。
        let (sid, env, cwd) = match session {
            Some((sid, env, cwd)) => (Some(sid), env, cwd),
            None => {
                let active = profile::active_id(plugin.id().as_str());
                let dir = cwd
                    .as_deref()
                    .and_then(|d| terminal::validate_new_session_cwd(d).ok());
                (None, profile::env_of(plugin.id(), active.as_deref()), dir)
            }
        };
        session_settings::session_catalog(
            &db_path(),
            plugin,
            sid,
            &env,
            cwd.as_deref(),
            Some(&app),
        )
    })
    .await
    .unwrap_or_default()
}

/// 对话页能力：按会话查询（provider + cwd），由**安装实况**组装——插件的内置表 ∪ 用户/项目
/// 目录里发现的自定义命令 + 探测到的 CLI 版本。装了新命令、换了版本，下次打开会话就反映。
/// 未知 provider → None，前端降级为不补全、不给模型菜单。
#[tauri::command]
async fn agent_chat_ui(
    provider: String,
    cwd: Option<String>,
    session_id: Option<i64>,
) -> Option<meowo_agent::ChatUi> {
    tauri::async_runtime::spawn_blocking(move || {
        let plugin = meowo_agent::resolve(Some(&provider))?;
        let version = probe_cli_version(plugin);
        let external_session_id = session_id.and_then(|session_id| {
            open_store(&db_path())
                .ok()?
                .session_header(session_id)
                .ok()
                .map(|header| header.cc_session_id)
        });
        Some(plugin.chat_ui(&meowo_agent::ChatUiContext {
            cwd: cwd.as_deref().map(std::path::Path::new),
            version: version.as_deref(),
            session_id: external_session_id.as_deref(),
        }))
    })
    .await
    .ok()
    .flatten()
}

/// 用 Win32 窗口子类化在「移动生效前」硬约束贴纸位置，彻底拖不出屏幕（零抖动，
/// 优于事后 set_position 拉回）。拦截 WM_WINDOWPOSCHANGING，把目标坐标钳进与窗口
/// 相交面积最大的显示器工作区（W-16：并集包围盒在非矩形排布下留「死区」，窗口可被
/// 拖进死区整块消失）。
#[cfg(target_os = "windows")]
mod win_constrain {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
    };
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, SWP_NOMOVE, SWP_NOSIZE, WINDOWPOS, WM_WINDOWPOSCHANGING,
    };

    const SUBCLASS_ID: usize = 0x00CC_4A0B;

    /// 收集所有显示器工作区(rcWork)。
    struct WorkAreas {
        list: Vec<RECT>,
    }

    unsafe extern "system" fn enum_proc(
        hmon: HMONITOR,
        _hdc: HDC,
        _rc: *mut RECT,
        data: LPARAM,
    ) -> i32 {
        let areas = &mut *(data as *mut WorkAreas);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(hmon, &mut mi) != 0 {
            areas.list.push(mi.rcWork);
        }
        1 // TRUE：继续枚举
    }

    fn virtual_work_areas() -> Vec<RECT> {
        let mut areas = WorkAreas { list: Vec::new() };
        unsafe {
            EnumDisplayMonitors(
                std::ptr::null_mut(),
                std::ptr::null(),
                Some(enum_proc),
                &mut areas as *mut WorkAreas as LPARAM,
            );
        }
        areas.list
    }

    /// 两个 RECT 的相交面积（无重叠为 0）。
    fn rect_intersection(a: &RECT, b: &RECT) -> i64 {
        let w = (a.right.min(b.right) - a.left.max(b.left)) as i64;
        let h = (a.bottom.min(b.bottom) - a.top.max(b.top)) as i64;
        if w <= 0 || h <= 0 {
            0
        } else {
            w * h
        }
    }

    unsafe extern "system" fn subclass_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        _ref: usize,
    ) -> LRESULT {
        if msg == WM_WINDOWPOSCHANGING {
            let wp = &mut *(lparam as *mut WINDOWPOS);
            // 仅在真正移动时约束（SWP_NOMOVE 表示这次不改位置）。
            if (wp.flags & SWP_NOMOVE) == 0 {
                // 取窗口尺寸：SWP_NOSIZE（纯移动，拖拽就是这种）下 wp.cx/cy 无效，
                // 必须用 GetWindowRect 取真实尺寸，否则右/下边界算错、能拖出屏幕。
                let (w, h) = if (wp.flags & SWP_NOSIZE) != 0 {
                    let mut rc: RECT = std::mem::zeroed();
                    if GetWindowRect(hwnd, &mut rc) != 0 {
                        (rc.right - rc.left, rc.bottom - rc.top)
                    } else {
                        (0, 0)
                    }
                } else {
                    (wp.cx, wp.cy)
                };
                if w > 0 && h > 0 {
                    let areas = virtual_work_areas();
                    if !areas.is_empty() {
                        let proposed = RECT {
                            left: wp.x,
                            top: wp.y,
                            right: wp.x + w,
                            bottom: wp.y + h,
                        };
                        // W-16：钳进「相交面积最大的显示器」工作区；与所有屏都无交集
                        // （拖拽连续移动不可能到达）时退回并集包围盒兜底。
                        let target = areas
                            .iter()
                            .max_by_key(|a| rect_intersection(&proposed, a))
                            .filter(|a| rect_intersection(&proposed, a) > 0)
                            .copied()
                            .unwrap_or_else(|| {
                                areas.iter().fold(areas[0], |mut acc, a| {
                                    acc.left = acc.left.min(a.left);
                                    acc.top = acc.top.min(a.top);
                                    acc.right = acc.right.max(a.right);
                                    acc.bottom = acc.bottom.max(a.bottom);
                                    acc
                                })
                            });
                        // 钳进目标工作区；窗口比它还大时左上对齐。
                        let max_x = (target.right - w).max(target.left);
                        let max_y = (target.bottom - h).max(target.top);
                        wp.x = wp.x.clamp(target.left, max_x);
                        wp.y = wp.y.clamp(target.top, max_y);
                    }
                }
            }
        }
        DefSubclassProc(hwnd, msg, wparam, lparam)
    }

    /// 给窗口装上位置约束子类（重复调用安全：同 id 覆盖）。`hwnd` 取自 tauri 的 window.hwnd()。
    pub fn install(hwnd: isize) {
        unsafe {
            SetWindowSubclass(hwnd as HWND, Some(subclass_proc), SUBCLASS_ID, 0);
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
/// 把 DLL 搜索路径收紧到「应用目录 + System32」，进程一起来就做（任何 LoadLibrary 之前）。
///
/// 动机是一条真实的加载链：托管 PTY 走 portable-pty，它在 `load_conpty()` 里用**相对
/// 文件名** `ConPtyFuncs::open(Path::new("conpty.dll"))` 尝试 sideload（psuedocon.rs，
/// 上游至 0.9.0 仍如此），相对名会走完整搜索顺序——**当前工作目录也在其中**。而 Meowo
/// 的 cwd 由启动方式决定：从资源管理器双击某目录里的快捷方式、拖文件到图标、或从某个
/// 项目目录起的终端里启动，cwd 就是那个目录。目录里只要躺着一个恶意 `conpty.dll`
/// （压缩包/共享盘/下载目录里被投毒），它就会被加载进本进程——而 ConPTY 句柄等于终端
/// 完全控制权。herdr 为同一问题给 portable-pty 打了 vendored 补丁（哈希校验 + 绝对
/// 路径加载，见 microsoft/terminal#17452）；我们不 vendor，用系统级的搜索路径收紧
/// 达到同一效果：cwd 与 PATH 被整个移出搜索顺序，合法的 sideload（应用目录内）不受影响。
///
/// 幂等且无副作用：Win7+ 恒可用（`SetDefaultDllDirectories` 自 KB2533623），失败也只是
/// 回到默认搜索顺序，不阻断启动——它是纵深防御的一层，不是功能依赖。
fn harden_dll_search_path() {
    #[cfg(target_os = "windows")]
    {
        // SAFETY: 纯进程级标志设置，无指针参数；失败返回 0，无需回滚。
        unsafe {
            windows_sys::Win32::System::LibraryLoader::SetDefaultDllDirectories(
                windows_sys::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
            );
        }
    }
}

pub fn run() {
    // Tauri 的 macOS updater 原地覆盖当前 `.app`，不会把旧外层目录 `cc-kanban.app` 改成
    // `Meowo.app`。在创建任何插件状态前先迁移并从新路径重启，使 updater / autostart 后续都只
    // 看到规范路径。开发态不处在该 bundle 结构中，自动 no-op。
    #[cfg(target_os = "macos")]
    if app_bundle::migrate_legacy_bundle_and_relaunch() {
        return;
    }
    harden_dll_search_path();
    // 安装版把 stderr 接进 ~/.meowo/logs（dev 不接）。要赶在任何 eprintln! 之前。
    diaglog::install();
    // meowo-git 需要的宿主能力：代理读 settings；PR 监视器事件走宿主通知/推送；取消 git 任务杀整棵
    // 子孙树。都是函数指针、不依赖 AppHandle，所以在一切线程和 IPC 之前注册：拆 crate 前这些是编译期
    // 直接调用，注册晚了会有一段时间请求绕过代理、取消 push 留下 git/ssh 孤儿进程。
    meowo_git::host_hooks::set_proxy_resolver(|| ports::resolve_proxy(None));
    meowo_git::host_hooks::set_pr_event_notifier(forge::review::notify_pr_event);
    meowo_git::host_hooks::set_process_killer(proc::kill_descendants);
    // pty 的宿主能力（pty/host.rs）：同样是在一切线程和 IPC 之前注册。
    pty::set_host(&pty_host::AppPtyHost);
    // 关掉系统级「严重错误」模态:空光驱/断链网络盘在被探测(如远程目录浏览的盘符
    // 枚举 is_dir)时,默认会在宿主机弹「请将磁盘插入驱动器」硬模态并卡住调用线程。
    // 进程级一次设定,让这类探测安静地返回错误。
    #[cfg(target_os = "windows")]
    unsafe {
        use windows_sys::Win32::System::Diagnostics::Debug::{
            GetErrorMode, SetErrorMode, SEM_FAILCRITICALERRORS,
        };
        SetErrorMode(GetErrorMode() | SEM_FAILCRITICALERRORS);
    }
    // ConPTY 来源诊断:应用目录里有打包的 conpty.dll(随安装分发 + OpenConsole.exe 宿主,
    // 见 scripts/fetch-conpty.mjs)时 portable-pty 会优先加载它——新版实现修掉了系统
    // conhost 的一批僵死死锁(输出停滞/Resize/Close 挂起),是管道卡死的治本项。缺失则
    // 回退系统 conhost,僵死概率回到用户 OS 版本的水平——这行日志是现场诊断的第一问。
    #[cfg(target_os = "windows")]
    {
        let bundled = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("conpty.dll").exists()))
            .unwrap_or(false);
        eprintln!(
            "ConPTY: {}",
            if bundled {
                "打包版(应用目录 conpty.dll + OpenConsole.exe)"
            } else {
                "系统 conhost(未找到打包版,僵死修复以 OS 版本为准)"
            }
        );
    }
    migrate_legacy_data();
    let path = db_path();
    let tx_cache: Arc<Mutex<meowo_agent::TranscriptCache>> =
        Arc::new(Mutex::new(meowo_agent::TranscriptCache::new()));
    // OS RNG 不可用 → fail-closed 放弃启动：broker token 是 loopback 服务唯一的门闩，
    // 弱随机回退等于把门闩换成摆设（见 pty.rs random_token）。
    let ptys = pty::PtyBroker::new().unwrap_or_else(|e| panic!("PTY broker 启动失败: {e}"));
    let approval_ptys = ptys.clone();
    let exit_ptys = ptys.clone();
    if let Err(error) = ptys.start_attach_server() {
        eprintln!("启动 PTY attach 服务失败: {error}");
    }
    // HTML 视图卡（chat_views.rs）：agent 写的页面从独立的源出，不和主窗口同源。读文件放进阻塞池，
    // 不占 webview 的协议回调线程（长会话里几十张卡同时加载）。
    let builder = tauri::Builder::default().register_asynchronous_uri_scheme_protocol(
        chat_views::SCHEME,
        |_ctx, request, responder| {
            let path = request.uri().path().to_string();
            tauri::async_runtime::spawn_blocking(move || {
                let served = chat_views::serve(
                    &chat_views::views_root(),
                    chat_views::id_from_path(&path),
                    chat_views::DESKTOP_ANCESTORS,
                );
                let mut response = tauri::http::Response::builder().status(served.status);
                for (name, value) in served.headers {
                    response = response.header(name, value);
                }
                responder.respond(response.body(served.body).unwrap_or_default());
            });
        },
    );
    // single-instance 必须最先注册（官方要求，越早越能拦住二次启动）。仅 release：
    // debug 构建豁免——本机开发的常态是「安装版自启 + dev 版并行」，同 identifier 的
    // single-instance 会把 dev 实例当二次启动当场掐死，开发流程整个断掉；双开的已知
    // 代价（discovery 文件互覆、双份轮询）由开发环境自担。线上则根治整类双实例问题：
    // 双击第二次 = 把已有实例的对话窗带到前台，而不是两个进程互抢 approval-broker.json、
    // 对同一会话各拉一个 agent（CLI 报 already in use 秒退）。
    // cfg! 而非 #[cfg]：两个分支都要过编译——release 专属代码若只在 release 编译，
    // dev 的 clippy/CI 全绿也发现不了它坏了（平台专属代码的同款教训，见 CLAUDE.md）。
    let builder = if cfg!(debug_assertions) {
        builder
    } else {
        builder.plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            window::bring_chat_to_front(app);
        }))
    };
    // E2E 构建（cargo --features e2e）才注入 WDIO 内嵌 WebDriver 服务器 + execute/mock/日志桥；
    // 生产构建不含这两个插件（见 Cargo.toml [features].e2e 与 app/e2e/README.md）。
    #[cfg(feature = "e2e")]
    let builder = builder
        .plugin(tauri_plugin_wdio::init())
        .plugin(tauri_plugin_wdio_webdriver::init());
    builder
        // 生产构建关掉 WebView2 浏览器加速键（打印/刷新/另存/原生查找等整族，详见函数注释）。
        // on_page_load 是覆盖全部窗口（含后建的对话/确认窗）的唯一集中挂点。
        .on_page_load(|webview, _payload| window::disable_browser_accelerators(webview))
        // 系统切换明暗后，已开着的 Mica 窗口背板要跟着重套（原因见 material.rs）。
        // 挂在 builder 上才覆盖得到后建的对话/设置等窗口。
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::ThemeChanged(theme) = event {
                material::on_system_theme_changed(window, *theme);
            }
        })
        // W-17：main（贴纸）窗口的几何整体移出本插件——尺寸/置顶统一由 settings.json 的
        // sticker_window 原子持有（settings.rs），位置由灵动岛按记住的中心比例自己摆（island.rs）。此前「位置靠插件、尺寸/吸附边/置顶靠三套
        // localStorage 键」四处分写无原子性，清空 WebView 存储即半吊子状态；且吸附态退出会把
        // 「细条几何」存进插件文件，与 localStorage 的吸附态不同步——重启读不到吸附边却被还原成
        // 细条尺寸，渲染完整贴纸而没真正吸附。denylist 后插件只管其余窗口（位置），且：
        // SIZE 不恢复：main 已不在插件管辖内，对其余窗口维持既有行为（尺寸不自管恢复），
        // 不为本轮改动引入未验证的变化。
        // VISIBLE 也不恢复：设置/对话窗口以 visible:false 创建、前端首帧后才显示（消除白框闪烁），
        // 插件若按上次退出时的「可见」在创建当口就 show，隐藏创建被当场抵消，白框闪烁复发。
        // 可见性完全由代码显式控制（main 由 tauri.conf 的 visible:true，其余窗口自管）。
        // DECORATIONS 也不恢复：装饰由各建窗代码按平台显式设定（macOS 原生 Overlay 标题栏、
        // 非 macOS 无边框自绘），插件把旧版存下的 decorated:false 在创建当口还原回去，
        // macOS 的原生红绿灯/圆角会被当场剥掉（表现为设置/更新等窗口方角无按钮）。
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_state_flags(tauri_plugin_window_state::StateFlags::all().difference(
                    tauri_plugin_window_state::StateFlags::SIZE
                        | tauri_plugin_window_state::StateFlags::VISIBLE
                        | tauri_plugin_window_state::StateFlags::DECORATIONS,
                ))
                .with_denylist(&["main"])
                .build(),
        )
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_positioner::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            db_path: path.clone(),
            tx_cache: tx_cache.clone(),
            chat_mtimes: Arc::new(Mutex::new(chat::ChatMtimes::default())),
            process_snapshots: std::sync::Arc::new(session_query::ProcessSnapshotCache::default()),
            session_runtimes: std::sync::Arc::new(session_query::SessionRuntimeCache::default()),
            bg_ptys: bgpty::BgPtyRegistry::default(),
            confirms: std::sync::Arc::new(confirm::Confirms::default()),
            update: Mutex::new(None),
            downloaded_update: Mutex::new(None),
            update_downloading: AtomicBool::new(false),
            update_download_cancel: tokio::sync::watch::channel(false).0,
            update_cancel_superseded: AtomicBool::new(false),
            update_rollback: AtomicBool::new(false),
            update_slot_rollback: AtomicBool::new(false),
            update_progress: Mutex::new((0, None)),
            ptys,
        })
        .invoke_handler(tauri::generate_handler![
            get_live_sessions_counts,
            get_live_sessions_page,
            get_session_admin_page,
            get_chat_history,
            search_chat_transcripts,
            confirm::confirm_dialog,
            confirm::confirm_dialog_payload,
            confirm::confirm_dialog_result,
            get_subagent_transcript,
            probe_subagent_states,
            refresh_session_model,
            refresh_session_todos,
            save_pasted_attachment,
            allow_image_preview,
            chat_images::resolve_chat_image,
            chat_images::export_chat_image,
            chat_files::open_delivered_file,
            chat_files::reveal_delivered_file,
            chat_files::save_delivered_file,
            chat_files::delivered_file_exists,
            clipboard_set_image,
            capture_screen_region,
            clipboard_restore,
            clipboard_text,
            open_chat_window,
            snap_layout::set_caption_overlay_rects,
            material::window_material,
            start_managed_terminal,
            takeover_managed_terminal,
            fork_session,
            session_launch_selections,
            set_session_launch_selection,
            managed_terminal_snapshot,
            managed_terminal_grid,
            managed_terminal_screen,
            managed_terminal_frame,
            managed_terminal_painted,
            managed_terminal_binding,
            managed_terminal_pending_launch,
            write_managed_terminal,
            resize_managed_terminal, fit_remote_terminal, send_background_prompt,
            acp::send_acp_prompt, acp::cancel_acp_turn, acp::stop_chat_task, acp::undo_chat_turn, acp::continue_chat_turn, acp::takeover_chat_session, journal::chat_journal_snapshot, journal::chat_journal_since, acp::stop_acp_session, terminal::reopen_chat_session, origin_continue::continue_in_origin, terminal::continue_in_chat, terminal::continue_in_terminal, terminal::clear_chat_context, terminal::fork_chat_session, setup::set_agent_hooks, agent_launch::agent_launch_info, agent_launch::set_agent_command,
            agent_launch::set_agent_launch_args, agent_launch::set_agent_env,
            screen_detect_explain,
            screen_detect_explain_text,
            pending_interaction,
            dismiss_interactive_question,
            awaiting_interaction_sessions,
            stop_managed_terminal,
            watch::mark_session_read,
            register_terminal_viewer,
            unregister_terminal_viewer,
            register_approval_consumer,
            unregister_approval_consumer,
            resolve_pending_approval,
            respond_runtime_request,
            open_attached_terminal,
            attach_background_session,
            focus_session,
            resume_session,
            restart_session_supported,
            apply_active_profile_to_sessions,
            sessions_off_active_profile_count,
            open_project_dir,
            open_automation_settings,
            #[cfg(target_os = "macos")]
            macos::notify::notification_authorization_status,
            #[cfg(target_os = "macos")]
            macos::notify::open_notification_settings,
            git_diff_summary,
            git_history,
            git_history_files,
            git_history_diff,
            git_blame,
            git_branches,
            git_branch_action,
            git_changes_overview,
            lead_task_snapshot,
            delegation::delegation_capabilities,
            delegation::delegation_get,
            delegation::delegation_tasks,
            delegation::delegation_history,
            delegation::delegation_session_links,
            delegation::delegation_act,
            delegation::delegation_update_settings,
            answer_lead_gate,
            retry_lead_gate_delivery,
            lead_workflow_installed,
            set_lead_workflow,
            team_workflow_state,
            set_team_workflow,
            team_personal_config,
            save_team_personal_config,
            create_team_taste,
            open_team_personal,
            lead_provider_installations,
            set_lead_provider_enabled,
            git_file_diff,
            git_pull_request,
            git_pull_request_by_url,
            git_stage,
            git_unstage,
            git_discard,
            git::git_discard_undo,
            git_commit,
            git_untracked_dir_files,
            git_ignore_dir,
            worktree::worktree_status,
            worktree::remove_session_worktree,
            worktree::list_cleanable_worktrees,
            worktree::auto::remove_worktree_path,
            forge::git_push,
            forge::git_push_start,
            forge::git_pull_start,
            forge::git_set_identity,
            forge::git_job_status,
            forge::git_forge_status,
            forge::gh_pr_create,
            forge::gh_pr_merge,
            forge::forge_choose_repo,
            git_tool::git_tool_status,
            git_tool::git_identity_set,
            forge_accounts::forge_accounts,
            forge_accounts::forge_account_add,
            forge_accounts::forge_account_remove,
            forge_accounts::forge_login_start,
            forge_accounts::forge_login_cancel,
            forge::badge::sidebar_git_badges,
            forge::review::pr_review,
            forge::review::pr_comment,
            forge::review::pr_line_comment,
            forge::review::pr_monitor_set,
            forge::review::pr_monitor_wake,
            prompt_queue::prompt_queue_list,
            prompt_queue::prompt_queue_enqueue,
            prompt_queue::prompt_queue_edit,
            prompt_queue::prompt_queue_cancel,
            prompt_queue::prompt_queue_claim,
            prompt_queue::prompt_queue_claim_batch,
            prompt_queue::prompt_queue_dispatch_chat,
            prompt_queue::prompt_queue_finish,
            prompt_queue::prompt_queue_reorder,
            prompt_queue::prompt_queue_retry,
            prompt_queue::prompt_queue_release,
            prompt_queue::prompt_queue_orphans,
            prompt_queue::prompt_queue_restore_orphan,
            checkpoints::checkpoint_turns,
            checkpoints::checkpoint_turn_detail,
            checkpoints::checkpoint_file_diff,
            checkpoints::checkpoint_restore,
            checkpoints::checkpoint_undo,
            list_dir_entries,
            read_file_text,
            read_image_preview,
            fsutil::can_preview_file,
            fsutil::open_chat_file,
            search_project_files,
            diaglog::diag_log,
            island::island_layout,
            island::island_drag_begin,
            island::island_drag_update,
            island::island_drag_end,
            island::island_cursor,
            island::island_host,
            island::island_set_visible,
            island::set_menubar_status,
            diaglog::export_diag_log,
            workspace_entry,
            open_workspace_text,
            read_workspace_page,
            save_workspace_pages,
            save_workspace_text,
            file_mention_candidates,
            list_file_openers,
            open_path_with,
            fsutil::export_text_file,
            editors::list_folder_editors,
            editors::open_folder_in,
            reveal_path_in_file_manager,
            reveal_terminal_path,
            terminal_paths_exist,
            browser_pane::browser_pane_open,
            browser_pane::browser_pane_list,
            browser_pane::browser_pane_set_bounds,
            browser_pane::browser_pane_navigate,
            browser_pane::browser_pane_action,
            browser_pane::browser_pane_emulate,
            browser_pane::browser_pane_close,
            browser_pane::browser_pane_set_agent_paused,
            browser_pane::browser_pane_agent_bar_state,
            browser_pane::browser_pane_agent_bar_fit,
            browser_pane::browser_pane_answer_permission,
            browser_pane::browser_pane_reveal_download,
            browser_extensions::browser_ext_list,
            browser_extensions::browser_ext_set_enabled,
            browser_extensions::browser_ext_toggle,
            browser_extensions::browser_ext_add_custom,
            browser_extensions::browser_ext_remove_custom,
            browser_extensions::browser_ext_open_page,
            #[cfg(feature = "e2e")]
            browser_agent::browser_agent_e2e,
            #[cfg(all(feature = "e2e", windows))]
            browser_pane::browser_pane_e2e_native_click,
            #[cfg(feature = "e2e")]
            browser_pane::browser_pane_e2e_agent_bar,
            shell_terminal::shell_terminal_open,
            shell_terminal::shell_terminal_list,
            shell_terminal::shell_terminal_attach,
            shell_terminal::shell_terminal_detach,
            shell_terminal::shell_terminal_write,
            shell_terminal::shell_terminal_resize,
            shell_terminal::shell_terminal_close,
            shell_terminal::shell_terminal_busy,
            shell_terminal::shell_terminal_list_all,
            rename_session,
            set_archived,
            move_session_rank,
            get_autostart,
            set_autostart,
            get_settings,
            set_settings,
            get_sticker_window_state,
            set_sticker_window_state,
            remote::remote_access_info,
            remote::direct::direct_config,
            remote::direct::mapping::direct_port_open,
            remote::direct::mapping::direct_port_close,
            remote::direct::direct_request,
            remote::direct::direct_upload,
            remote::direct::relay::direct_relay,
            remote::direct::relay::direct_relay_address,
            remote::direct::relay::direct_relay_status,
            remote::direct::relay::copy_direct_relay,
            remote::direct::relay::set_direct_relay,
            remote::direct::relay::set_direct_relay_enabled,
            remote::regenerate_remote_token,
            push::test_bark_push,
            mark_onboarding_seen,
            set_workspace_order,
            set_keep_awake,
            set_push_paused,
            get_effective_proxy,
            get_relay_secret_status,
            get_relay_secrets,
            list_relay_models,
            relay::list_profile_api_models,
            set_relay_secret,
            check_update,
            open_stable_rollback,
            download_update,
            cancel_update_download,
            install_downloaded_update,
            first_import_notice,
            open_settings,
            open_onboarding,
            open_update_window,
            set_panel_appearance,
            set_panel_keep_open,
            show_sticker,
            open_link,
            open_url,
            cursor_over_window,
            mouse_pressed_outside_window,
            get_accounts,
            refresh_usage,
            refresh_profile_usage,
            saved_profile_usage,
            profile_token_usage,
            host_os,
            available_terminals,
            list_agents,
            list_all_agents,
            list_agent_extensions,
            agent_chat_ui,
            agent_models,
            agent_model_catalog,
            session_settings::agent_launch_defaults,
            session_settings::agent_dynamic_mode_choices,
            session_settings::apply_session_settings,
            model_sources::model_sources,
            #[cfg(any(target_os = "windows", target_os = "macos"))]
            terminal::source::switch_session_source,
            #[cfg(any(target_os = "windows", target_os = "macos"))]
            terminal::engine::switch_session_engine,
            session_settings::session_live_settings,
            session_settings::record_session_settings,
            session_settings::queue_session_settings,
            session_settings::queued_session_settings,
            session_settings::take_queued_session_settings,
            session_settings::cancel_queued_session_settings,
            agent_updates::check_agent_updates,
            agent_updates::installed_agent_versions,
            profile::list_profiles,
            profile::create_profile,
            profile::api::create_api_profile,
            profile::api::update_api_profile,
            profile::api::set_api_profile_model,
            profile::api::get_profile_api_secret,
            profile::rename_profile,
            profile::set_active_profile,
            profile::delete_profile,
            profile::merge::merge_profile_into_default,
            profile::archive_profile_set_aside,
            new_session,
            copy_session_to_provider,
            get_session_lineage,
            install_agent,
            recheck_agents,
            installs_in_progress,
            cancel_install,
            agent_path_gap,
            add_agent_to_user_path,
            login_agent,
            api_key_login,
            logout_agent,
            cancel_login,
            check_provider_hooks,
            repair_provider_hooks,
            open_install_log,
            recent_cwds,
            hide_workspace,
            pin_workspace,
            workspace::workspace_list,
            workspace::shared_rules_load,
            shared_memory::shared_memory_list,
            shared_memory::pending_memory_count,
            shared_memory::recalled_memories,
            shared_memory::maintenance::edit_recalled_memory,
            shared_memory::memory_reaction,
            shared_memory::automation::memory_automation,
            shared_memory::shared_memory_approve,
            shared_memory::shared_memory_forget,
            shared_memory::batch::shared_memory_batch,
            workspace::shared_rules_status,
            workspace::shared_rules_save,
            workspace::workspace_create,
            workspace::workspace_update,
            items::item_list,
            items::item_get,
            items::item_create,
            items::item_update,
            items::item_set_done,
            items::item_delete,
            items::item_link_session,
            items::item_set_ledger_status,
            items::item_split_ledger,
            items::item_merge,
            items::item_save_image,
            open_new_session_window,
            window::open_session_admin,
            open_latest_chat
        ])
        .setup(move |app| {
            let boot = crate::settings::load_settings();
            island::set_enabled(boot.island_visible);
            crate::acp::prewarm_versions();
            crate::shared_memory::start();
            // hook 事件服务先于任何托管终端启动：之后拉起的终端才拿得到端口（hook_server.rs）。
            hook_server::start();
            // 【临时测试后门，验证外部终端恢复链路，测完删除】
            #[cfg(any(target_os = "windows", target_os = "macos"))]
            terminal::spawn_test_external_resume(app.handle());
            // attach 服务在线程中接收 hook 审批；拿到 AppHandle 后主动推送给对话窗口，
            // 前端轮询仅作为窗口晚打开时的兜底。
            approval_ptys.set_app_handle(app.handle().clone());
            // 托管会话的屏幕状态检测（working/idle/blocked 角标）。在 set_app_handle 之后
            // 启动：状态变化要经 AppHandle 发看板刷新。
            approval_ptys.start_screen_detect();
            // 屏幕规则的在线更新与覆盖文件热加载（照 Orca，见 agent_state_rules.rs）。
            agent_state_rules::spawn();
            // 收掉上次运行遗留的 codex app-server（Lead 原生续跑，TUI 已不在）；放后台线程，不卡启动。
            std::thread::spawn(lead_native::codex_app_server::sweep_on_startup);
            // 上一个 Meowo 被强制结束时留下的对话宿主孤儿进程：收掉并落 ended，免得被看板当成外部会话。
            chat_orphans::reap_on_startup();
            // 已停用的「Meowo 托管」会话：驱动它们的 worker 已删除，还挂着运行/等待的收尾为已结束，
            // 否则看板上永远「运行中」。只改状态列，对话数据保留。后台线程，不卡启动。
            // 用官方 CLI 恢复过、正在跑的（本实例刚启动没有 PTY，只可能在共库的另一个实例或外部终端里）
            // 按进程事实判活，不收尾（做空 R8）。
            std::thread::spawn(|| {
                if let Ok(store) = open_store(&db_path()) {
                    let _ = store.end_retired_managed_sessions(now_ms(), |sid| {
                        crate::terminal::session_agent_alive(&store, sid).unwrap_or(true)
                    });
                }
            });
            // macOS：纯菜单栏 App（隐藏 Dock 图标），main 窗口转 NSPanel，托盘走 menubar 模块。
            #[cfg(target_os = "macos")]
            {
                // bundle 改名后同步刷新旧版留下的 LaunchAgent；先建新项再删旧项，失败不丢设置。
                app_bundle::migrate_legacy_autostart(app.handle());
                app.handle()
                    .set_activation_policy(tauri::ActivationPolicy::Accessory)?;
                // nspanel 插件必须先注册（它 manage(WebviewPanelManager)），to_panel()/get_webview_panel()
                // 才能取到该托管状态；漏注册会在启动时 panic：state() called before manage()。
                // nspanel 是 macOS-only crate，无法放进跨平台 Builder 链，故在此运行时注册。
                app.handle().plugin(tauri_nspanel::init())?;
                crate::macos::panel::convert_main_to_panel(app.handle());
                // 先探一次刘海：菜单栏图标第一次画的时候就要知道该画迷你岛还是徽章。
                crate::macos::notch::refresh();
                crate::macos::menubar::setup_tray(app.handle())?;
                crate::macos::menubar::setup_app_menu(app.handle(), crate::ui_lang(&boot))?;
                crate::macos::notify::init(app.handle());
            }
            #[cfg(not(target_os = "macos"))]
            {
                setup_tray(app)?;
                // 贴纸以 visible:false 创建（消除启动白框闪烁），前端首帧后自行显示
                // （useShowWhenReady，不抢焦点）；这里兜底：前端没起来也要到点可见。
                // macOS 不需要——面板模式的贴纸本就隐藏创建、显隐归 menubar 管。
                if let Some(w) = app.get_webview_window("main") {
                    crate::window::show_after_grace(&w, false);
                }
                // 灵动岛：全屏程序在前台时藏起来，不盖住全屏画面（见 island.rs）。
                #[cfg(target_os = "windows")]
                island::spawn_fullscreen_watch(app.handle().clone());
            }
            // 前端 island_layout 摆好位置之前，若贴纸落在所有显示器之外（多屏拔插/分辨率变化）则救回，避免「找不到」。
            #[cfg(target_os = "windows")]
            if let Some(w) = app.get_webview_window("main") {
                pull_on_screen(&w, false);
                // 开机自启安全网：OS 刚登录时显示器/工作区可能尚未枚举完（多屏、副屏在负坐标、外接屏后上电），
                // 此刻 available_monitors() 为空会让上面的 pull_on_screen 直接跳过救援；而贴纸 skipTaskbar 不进
                // 任务栏，窗口若停在上次副屏(未就绪)的坐标就完全不可见、用户以为「没启动」。这里后台等显示器
                // 就绪后强制(force=true)把窗口钳进相交最大/主显示器工作区，保证可见——且不依赖前端 JS 是否跑起来。
                // clamp 对已在屏内的窗口是 no-op，不会无故移动正常摆放的窗口。
                {
                    let wc = w.clone();
                    std::thread::spawn(move || {
                        for _ in 0..40 {
                            // ~6s
                            if wc
                                .available_monitors()
                                .map(|m| !m.is_empty())
                                .unwrap_or(false)
                            {
                                break;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(150));
                        }
                        pull_on_screen(&wc, true);
                    });
                }
                // 装上位置约束子类：在移动生效前硬钳坐标，彻底拖不出屏幕。
                if let Ok(h) = w.hwnd() {
                    win_constrain::install(h.0 as isize);
                }
            }
            // 无感适配：幂等把 meowo-reporter 接入各 AI CLI（claude: hooks+statusLine；codex/kimi: hooks）。后台跑，失败不影响启动。
            // dev 构建默认不自动接线：hook/statusline 是全局单槽位（~/.claude/settings.json 等），
            // 后启动者必然静默抢线（wiring 的 bundled.or(claimed)），dev 一开安装版的接线就被
            // 改指 target/debug——把槽位留给安装版。手动「修复连接」不经此门，仍可显式接线。
            // 旧的全局 API 中转并入账号列表（只动声明了账号级 API 接入的 agent）。这是数据迁移，
            // 不受上面的接线开关管；幂等，搬完就不再有可搬的。
            std::thread::spawn(|| {
                profile::migrate_global_relay();
                profile::refresh_all_api_models();
            });
            if setup::auto_wire_enabled() {
                std::thread::spawn(|| {
                    setup::apply_all();
                    browser_agent::sync_mcp_files();
                });
            } else {
                eprintln!("Meowo dev: 跳过启动自动接线(hooks/statusline)；需要时用设置页「修复连接」或设 MEOWO_DEV_WIRE=1");
            }
            // 上次进程在写入途中消失时只恢复成失败，不自动重写 CLI。
            prompt_queue::recover_prompt_deliveries(app.handle());
            github::init(app.handle());
            forge::review::start_monitor_worker(app.handle());
            // 远程访问桥（手机浏览器）：manage 生命周期状态后按 settings 决定是否启动。
            // 默认关闭时 apply 是 no-op，不监听任何端口。
            app.manage(shell_terminal::ShellTerminals::default());
            app.manage(browser_pane::BrowserPanes::default());
            browser_agent::init(app.handle());
            app.manage(remote::RemoteRuntime::default());
            app.manage(remote_update::RemoteUpdate::default());
            remote::apply(app.handle());
            // 先起合流线程：其余几个 spawn_* 都经 emit_board_changed 发事件，晚起会让它们的
            // 首批事件退化成直接 emit。
            spawn_board_notifier(app.handle().clone());
            spawn_db_watcher(app.handle().clone(), path.clone());
            // 对话页的 transcript 文件监听（C-14 push 通道）：独立于 board 合流直发
            // chat-transcript，对话窗据此提前拉增量，定时轮询只作最终兜底。
            spawn_transcript_watcher(app.handle().clone(), path.clone());
            // 有会话在跑时防止电脑休眠（设置可关），见 power.rs。
            power::spawn_keep_awake(app.handle().clone());
            lead::spawn_gate_watcher(app.handle().clone());
            // 跨重启通知清场：上一进程残留的 toast 全是死链接（on_activated 是进程内闭包），
            // 在 liveness 补发新 toast 之前整清，保证通知中心里每条都可点（详见函数注释）。
            #[cfg(target_os = "windows")]
            watch::clear_dead_toasts_at_startup(app.handle());
            spawn_liveness_watch(app.handle().clone(), path.clone(), tx_cache.clone());
            spawn_first_import(app.handle().clone(), path.clone());
            // %TEMP%\meowo-paste / meowo-handoff 没有任何 OS 侧回收（Windows 不清 %TEMP%），
            // 启动时后台按 mtime 清过期附件与交接文件（TTL 与回读方的取舍见 chat::PASTE_TTL）。
            chat::spawn_paste_cleanup();
            // 已合并、闲置的 worktree：设置里打开后，后台每 30 分钟清一轮（见 worktree/auto.rs）。
            worktree::spawn_auto_clean(app.handle().clone());
            // 对话图片的持久目录：asset 协议放行 + 后台按总量上限回收（见 chat_images::init）。
            chat_images::init(app.handle());
            // 首次启动直接进入对话，使用引导留在托盘和设置里，避免挡住输入框。
            window::open_startup_chat(app.handle(), boot.onboarding_seen);
            Ok(())
        })
        .build({
            #[allow(unused_mut)]
            let mut context = tauri::generate_context!();
            // dev 构建独立 identifier：与安装版共 identifier 时，WebView2 用户数据目录
            // （%LOCALAPPDATA%\<identifier>\EBWebView）与 window-state 落盘是同一份——
            // 两个应用寄生同一个 WebView2 浏览器进程，dev 热重建的崩溃/重启会连带杀死
            // 安装版的 webview（实拍：贴纸窗 JS 全灭，托盘「找回贴纸」失灵，重启才恢复）；
            // 窗口位置/吸附状态也互相污染。数据目录（~/.meowo）刻意仍共享（用户要求
            // 不分两份数据）——这里隔离的只是「壳」：webview 配置、窗口状态、单实例键。
            #[cfg(debug_assertions)]
            {
                context.config_mut().identifier = "com.larrygogo.meowo.dev".into();
            }
            context
        })
        .expect("error while running tauri application")
        .run(move |app, event| {
            // 托管 PTY 的子进程不随 GUI 一起死：不显式收尾就会被孤儿化（Windows 上 conhost
            // 一并残留）。同时删掉 approval-broker.json，否则下一个 reporter 会拿着已失效的
            // 端点去连一个可能已被回收的端口。
            if matches!(event, tauri::RunEvent::Exit) {
                remote::direct::mapping::shutdown(app);
                // Codex app-server 由 Meowo 直接 spawn、不在 ConPTY 里：不收就会带着正在跑的回合在后台
                // 无人看着继续（做空 R1）。
                lead_native::codex_app_server::retire_all();
                crate::acp::retire_all();
                exit_ptys.shutdown();
                // 面板终端也在这里收：托盘「退出」走 app.exit(0)，tauri-runtime-wry 直接把事件循环
                // 设成 ExitWithCode 再发 RunEvent::Exit，不给窗口发 Destroyed（做空审查读
                // tauri-runtime-wry 2.12.3 lib.rs:4300-4312），window.rs 关窗兜底的 kill_all 不会跑。
                // 与 on_before_exit 同理；kill_all 幂等，窗口先销毁过再来一次无害。
                if let Some(shells) = app.try_state::<crate::shell_terminal::ShellTerminals>() {
                    shells.kill_all();
                }
                // 收尾之后再装：安装器会杀残留进程，先把 PTY 善后做完。
                install_downloaded_on_exit(app);
            }
        });
}

#[cfg(test)]
mod test_data_isolation_tests {
    /// 宿主单测经 meowo-git 读写的 workspaces / forge.json / github.json 必须和宿主的库在同一个临时目录。
    /// 拆 crate 时 meowo-git 自己的 cfg(test) 在宿主测试里不生效，这些路径曾落回用户真实的 ~/.meowo；
    /// 现在靠宿主 dev-dependencies 打开的 test-support 特性兜住，掉了这里就红。
    #[test]
    fn meowo_git_paths_follow_host_test_db() {
        if std::env::var_os("MEOWO_DB").is_some() {
            return; // 显式指库时两边都跟 MEOWO_DB 走，不是这里要防的情况
        }
        let host_dir = super::db_path().parent().unwrap().to_path_buf();
        assert!(host_dir.starts_with(std::env::temp_dir()), "宿主单测库不在临时目录：{}", host_dir.display());
        assert_eq!(crate::workspace::root().parent().unwrap(), host_dir);
    }

    /// 同上，管 meowo-pty：broker 认领、退出时读写的会话库必须和宿主的库是同一份临时库
    /// （终端解耦第 2b 步拆 crate 时补的守卫；掉了 test-support 特性这里就红）。
    #[test]
    fn meowo_pty_db_follows_host_test_db() {
        if std::env::var_os("MEOWO_DB").is_some() {
            return; // 显式指库时两边都跟 MEOWO_DB 走，不是这里要防的情况
        }
        assert_eq!(meowo_pty::db_path(), super::db_path());
    }
}

#[cfg(test)]
mod update_watchdog_tests {
    use super::stall_watchdog;
    use std::time::Duration;
    use tokio::sync::Notify;
    use tokio::time::{sleep, Instant};

    const LIMIT: Duration = Duration::from_secs(60);

    /// 每 30 秒来一块数据、持续 5 分钟：总时长远超阈值，但从没停顿过，看门狗不能叫。
    #[tokio::test(start_paused = true)]
    async fn steady_progress_never_trips() {
        let progress = Notify::new();
        let download = async {
            for _ in 0..10 {
                sleep(Duration::from_secs(30)).await;
                progress.notify_one();
            }
        };
        let finished = tokio::select! {
            _ = download => true,
            _ = stall_watchdog(&progress, LIMIT) => false,
        };
        assert!(finished, "有进度时看门狗误判停顿");
    }

    /// 一直没数据：恰好在阈值时触发。
    #[tokio::test(start_paused = true)]
    async fn no_progress_trips_at_limit() {
        let progress = Notify::new();
        let start = Instant::now();
        stall_watchdog(&progress, LIMIT).await;
        assert_eq!(start.elapsed(), LIMIT);
    }

    /// 先有 3 块进度（90 秒）再断流：从最后一块起算 60 秒触发，而不是从开始算。
    #[tokio::test(start_paused = true)]
    async fn stall_after_progress_trips_from_last_chunk() {
        let progress = Notify::new();
        let start = Instant::now();
        let download = async {
            for _ in 0..3 {
                sleep(Duration::from_secs(30)).await;
                progress.notify_one();
            }
            std::future::pending::<()>().await;
        };
        tokio::select! {
            _ = download => unreachable!(),
            _ = stall_watchdog(&progress, LIMIT) => {}
        }
        assert_eq!(start.elapsed(), Duration::from_secs(90) + LIMIT);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        is_safe_id, live_sessions_blocking, session_connected, tab_class, LiveContext, PageReq,
        SessionRuntimeIndex, RESUME_GRACE_MS,
    };
    use crate::install::{bump_login_epoch, login_epoch};
    use crate::terminal::{
        normalize_tab_title, parse_wt_default_profile, path_has_exe, resume_argv_for,
        shell_join_for_windows, strip_jsonc_comments, tab_match_score,
    };
    use crate::watch::{
        attention, is_viewing_session, should_notify, suppressed_by_viewing, Attention, NotifyKind,
    };

    /// 通知抑制的非对称：用户正看着某会话时不弹它的「等待你回复」（他就在屏幕前），
    /// 但要人做决定的通知（错误/待审批/屏幕阻塞）**永不抑制**——抑制它等于把需要
    /// 决策的事悄悄藏起来。窗口没聚焦则一律不算「正在看」。
    #[test]
    fn viewing_suppresses_only_the_completion_notification() {
        let viewed: std::collections::HashSet<i64> = [7].into_iter().collect();
        // 聚焦 + 停在该会话 = 正在看；换个会话或窗口失焦都不算。
        assert!(is_viewing_session(true, &viewed, 7));
        assert!(!is_viewing_session(true, &viewed, 8));
        assert!(!is_viewing_session(false, &viewed, 7));

        // 正在看：只有「等待你回复」被抑制。
        assert!(suppressed_by_viewing(NotifyKind::Waiting, true));
        for kind in [NotifyKind::Error, NotifyKind::Pending, NotifyKind::Blocked] {
            assert!(
                !suppressed_by_viewing(kind, true),
                "{kind:?} 要人做决定，正在看也必须弹"
            );
        }
        // 没在看：什么都不抑制。
        assert!(!suppressed_by_viewing(NotifyKind::Waiting, false));
    }

    /// 屏幕阻塞通知的让位与去重：错误/已有 pending_review 时不发（那两条各自会发），
    /// 同一次阻塞只发一条，状态离开 blocked 后清空条目、下次阻塞重新通知。
    /// （原测 screen_blocked_fingerprint；阶梯收进 attention 后改测它，规则逐条保留。）
    #[test]
    fn screen_blocked_notification_defers_and_dedupes() {
        // 让位：错误优先、已有 hook 事件驱动的待审批时不重复打扰。
        assert_eq!(
            attention(Some("e"), None, Some("blocked"), "running", false),
            Some(Attention::Error("e"))
        );
        assert_eq!(
            attention(None, Some("approval"), Some("blocked"), "running", false),
            Some(Attention::Pending("approval"))
        );
        // 非 blocked 状态不发。
        assert_eq!(attention(None, None, Some("working"), "running", false), None);
        assert_eq!(attention(None, None, None, "running", false), None);
        // blocked：发，且指纹稳定 —— 同一次阻塞期间不重复弹（agent 不产出、时间戳不动，
        // 指纹刻意不掺 last_event_at，见 Attention 文档）。
        let first = attention(None, None, Some("blocked"), "running", false).map(Attention::fingerprint);
        assert_eq!(first, Some("blocked"));
        assert!(!should_notify(first, first));
        // 阻塞解除 → None（调用方据此清条目），再次阻塞时 prev 为空 → 重新通知。
        assert_eq!(attention(None, None, Some("idle"), "running", false), None);
        assert!(should_notify(None, first));
    }

    /// 宿主侧不得按 agent 身份分支：能力差异一律走 `AgentPlugin` 的能力槽，
    /// 由插件声明（registry.rs 的既定原则「加 agent 只动 plugins/」）。
    ///
    /// 历史上清理过几批：`detect.rs` 的 `match provider`（改为插件声明屏幕规则）、`terminal.rs` 的
    /// `== "claude"`（改为插件声明跨账号会话迁移）、`agent_updates.rs` 的版本来源表与「没有会话文件
    /// 也能在终端接着」（改为启动声明表里的字段）。硬编码回潮不会让任何测试失败、也不会有功能
    /// 报错——只会让下一个 agent 悄悄少一块能力，所以只能靠这里守。
    ///
    /// 扫法（2026-12 重写）：从 `lib.rs`/`main.rs` 顺着 `mod` 声明走完整棵模块树，用 syn 解析，
    /// 剔除 `#[cfg(test)]`/`#[test]` 的条目后找值恰为 agent id 的字符串字面量（宏参数里的也算）。
    /// 旧做法有两个盲区，都实测漏过真分支：
    /// - 文件名单手写，只列了 154 个文件里的 49 个（`agent_updates.rs`、`acp/` 都不在）；
    /// - 逐行数花括号跳过测试模块，字符串里的 `{` 会让计数失衡，把其后的生产代码整段当测试跳过
    ///   （`terminal.rs` 的 `provider != "claude"` 就在名单里，照样漏了）。
    ///
    /// 注释与测试代码不算（写具体 agent 名是正常的举例与固件）。
    #[test]
    fn host_code_does_not_branch_on_agent_identity() {
        // gemini 已退役（2026-11 换成 antigravity），仍在名单里：宿主也不许按这个旧 id 分支。
        const AGENT_IDS: &[&str] = &["claude", "codex", "kimi", "antigravity", "gemini", "opencode", "grok", "qwen-code"];
        // 白名单：（文件, id, 理由）。只放「这个文件本身就是某一家的协议实现」这类，逐个 id 列，
        // 不按文件整个放行——同一文件里冒出别家的名字照样拦。
        const ALLOWED: &[(&str, &str, &str)] = &[
            ("acp/claude.rs", "claude", "Claude stream-json 对话协议的宿主端：按 ChatProtocol::Claude 分派进来，本身只服务这一家"),
            ("acp/claude_journal.rs", "claude", "Claude 对话协议的事件流落盘，只服务这一家"),
            ("acp/codex.rs", "codex", "`codex app-server` 对话协议的宿主端：按 ChatProtocol::Codex 分派进来，本身只服务这一家"),
            ("acp/codex_journal.rs", "codex", "Codex 对话协议的事件流落盘，只服务这一家"),
            ("acp/kap/mod.rs", "kimi", "Kimi KAP（`kimi web --port 0 --json`）对话协议的宿主端：按 ChatProtocol::KimiKap 分派进来，本身只服务这一家"),
            ("acp/kap/interactions.rs", "kimi", "Kimi KAP 交互卡映射：只服务 ChatProtocol::KimiKap 这一家"),
            ("acp/opencode/mod.rs", "opencode", "OpenCode 原生 HTTP+SSE（`opencode serve`）对话协议的宿主端：按 ChatProtocol::OpencodeHttp 分派进来，本身只服务这一家"),
            ("acp/opencode/interactions.rs", "opencode", "OpenCode HTTP+SSE 交互卡映射：只服务 ChatProtocol::OpencodeHttp 这一家"),
        ];

        let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let root = manifest.join("src");
        let mut files = Vec::new();
        for entry in ["lib.rs", "main.rs"] {
            collect_production_files(&root.join(entry), &mut files);
        }
        // 从宿主拆出去、宿主经再导出原样使用的 crate 也是宿主代码（托管终端、git 工作区），一并守。
        // meowo-agent 是插件层，按 agent 分支是它的本职，不在此列。
        for krate in ["crates/meowo-pty/src/lib.rs", "crates/meowo-git/src/lib.rs"] {
            collect_production_files(&manifest.join(krate), &mut files);
        }
        files.sort();
        files.dedup();
        // 模块树没走通（入口改名、路径算错）会静默把守卫变成空转——先钉住下限。
        assert!(files.len() > 100, "只扫到 {} 个宿主源文件，模块树遍历可能失灵", files.len());

        let mut offences = Vec::new();
        let mut used = std::collections::HashSet::new();
        for path in &files {
            let rel = path.strip_prefix(&root).or_else(|_| path.strip_prefix(manifest)).unwrap().to_string_lossy().replace('\\', "/");
            let ast = parse_source(path);
            let mut finder = AgentIdLiterals { ids: AGENT_IDS, hits: Vec::new() };
            syn::visit::Visit::visit_file(&mut finder, &ast);
            for (line, id) in finder.hits {
                if let Some(allowed) = ALLOWED.iter().find(|(file, allowed_id, _)| *file == rel && *allowed_id == id) {
                    used.insert((allowed.0, allowed.1));
                    continue;
                }
                offences.push(format!("{rel}:{line} 按 agent 身份分支了（\"{id}\"）"));
            }
        }
        assert!(
            offences.is_empty(),
            "宿主按 agent 身份分支——该能力应走 AgentPlugin 的能力槽或 catalog 的声明：\n  {}",
            offences.join("\n  ")
        );
        // 白名单里的写法已经不在代码里了：删掉对应条目，别让它替以后的回潮放行。
        let stale: Vec<_> = ALLOWED.iter().filter(|(file, id, _)| !used.contains(&(*file, *id))).collect();
        assert!(stale.is_empty(), "白名单条目已失效，删掉：{stale:?}");
        assert!(ALLOWED.iter().all(|(_, _, reason)| reason.chars().count() > 10), "白名单每条都要写理由");
    }

    /// 守卫自检：规则失灵会让守卫空转，比没有守卫更危险（它让人以为已经防住了）。
    #[test]
    fn identity_guard_sees_through_test_code_and_macros() {
        let source = r#"
            fn a(p: &str) -> bool { p == "claude" }
            fn b(p: &str) -> bool { matches!(p, "kimi" | "x") }
            #[cfg(test)]
            mod tests { fn t() { let s = "{"; let _ = "codex"; } }
            fn c(p: &str) -> bool { p != "opencode" }
            #[cfg(all(test, windows))]
            fn d() -> &'static str { "antigravity" }
            #[cfg(not(test))]
            fn e() -> &'static str { "gemini" }
            // "codex" 写在注释里不算
        "#;
        let ast = syn::parse_file(source).unwrap();
        let ids = &["claude", "codex", "kimi", "antigravity", "gemini", "opencode"];
        let mut finder = AgentIdLiterals { ids, hits: Vec::new() };
        syn::visit::Visit::visit_file(&mut finder, &ast);
        let found: Vec<&str> = finder.hits.iter().map(|(_, id)| *id).collect();
        // 测试模块里的 "{" 不会让其后的 "opencode" 逃掉（旧的数括号做法正是栽在这里）。
        assert_eq!(found, ["claude", "kimi", "opencode", "gemini"]);
    }

    fn parse_source(path: &std::path::Path) -> syn::File {
        let source = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("读不了 {}：{e}", path.display()));
        syn::parse_file(&source).unwrap_or_else(|e| panic!("解析不了 {}：{e}", path.display()))
    }

    /// 顺着 `mod x;` 收集参与非测试编译的源文件。测试专用的模块（`#[cfg(test)] mod tests;`、
    /// 真机探针）整个不进来。
    fn collect_production_files(file: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        out.push(file.to_path_buf());
        let ast = parse_source(file);
        let parent = file.parent().unwrap();
        let stem = file.file_stem().unwrap().to_string_lossy();
        // lib.rs / main.rs / mod.rs 的子模块与自己同目录；foo.rs 的子模块在 foo/ 下。
        let children = if matches!(stem.as_ref(), "lib" | "main" | "mod") { parent.to_path_buf() } else { parent.join(&*stem) };
        collect_mod_files(&ast.items, parent, &children, out);
    }

    fn collect_mod_files(
        items: &[syn::Item],
        file_dir: &std::path::Path,
        children: &std::path::Path,
        out: &mut Vec<std::path::PathBuf>,
    ) {
        for item in items {
            let syn::Item::Mod(module) = item else { continue };
            if is_test_only(&module.attrs) {
                continue;
            }
            let name = module.ident.to_string();
            if let Some((_, inline)) = &module.content {
                collect_mod_files(inline, file_dir, &children.join(&name), out);
                continue;
            }
            let explicit = module.attrs.iter().find_map(|attr| match &attr.meta {
                syn::Meta::NameValue(nv) if nv.path.is_ident("path") => match &nv.value {
                    syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) => Some(file_dir.join(s.value())),
                    _ => None,
                },
                _ => None,
            });
            let path = explicit.unwrap_or_else(|| {
                let flat = children.join(format!("{name}.rs"));
                if flat.exists() { flat } else { children.join(&name).join("mod.rs") }
            });
            assert!(path.exists(), "找不到模块 {name} 的源文件（{}）", path.display());
            collect_production_files(&path, out);
        }
    }

    /// `#[test]`，或 cfg 条件**必然**要求 test（`test`、`all(.., test, ..)`）。`any(test, ..)`、
    /// `not(test)` 在正式构建里也可能成立，按生产代码扫。
    fn is_test_only(attrs: &[syn::Attribute]) -> bool {
        fn requires_test(meta: &syn::Meta) -> bool {
            match meta {
                syn::Meta::Path(path) => path.is_ident("test"),
                syn::Meta::List(list) if list.path.is_ident("all") => list
                    .parse_args_with(syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated)
                    .is_ok_and(|nested| nested.iter().any(requires_test)),
                _ => false,
            }
        }
        attrs.iter().any(|attr| {
            attr.path().is_ident("test")
                || (attr.path().is_ident("cfg") && attr.parse_args::<syn::Meta>().is_ok_and(|m| requires_test(&m)))
        })
    }

    /// 找值恰为 agent id 的字符串字面量，跳过测试专用的条目。宏参数（`matches!`、`format!`）syn 不展开，
    /// 这里逐个 token 看。
    struct AgentIdLiterals<'a> {
        ids: &'a [&'static str],
        hits: Vec<(usize, &'static str)>,
    }

    impl AgentIdLiterals<'_> {
        fn check(&mut self, value: &str, span: proc_macro2::Span) {
            if let Some(id) = self.ids.iter().find(|id| **id == value) {
                self.hits.push((span.start().line, id));
            }
        }

        fn scan_tokens(&mut self, tokens: proc_macro2::TokenStream) {
            for token in tokens {
                match token {
                    proc_macro2::TokenTree::Group(group) => self.scan_tokens(group.stream()),
                    proc_macro2::TokenTree::Literal(lit) => {
                        if let Ok(s) = syn::parse_str::<syn::LitStr>(&lit.to_string()) {
                            self.check(&s.value(), lit.span());
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    impl<'ast> syn::visit::Visit<'ast> for AgentIdLiterals<'_> {
        fn visit_item(&mut self, item: &'ast syn::Item) {
            let attrs = match item {
                syn::Item::Const(i) => &i.attrs,
                syn::Item::Enum(i) => &i.attrs,
                syn::Item::Fn(i) => &i.attrs,
                syn::Item::Impl(i) => &i.attrs,
                syn::Item::Macro(i) => &i.attrs,
                syn::Item::Mod(i) => &i.attrs,
                syn::Item::Static(i) => &i.attrs,
                syn::Item::Struct(i) => &i.attrs,
                syn::Item::Trait(i) => &i.attrs,
                syn::Item::Type(i) => &i.attrs,
                syn::Item::Use(i) => &i.attrs,
                _ => return syn::visit::visit_item(self, item),
            };
            if !is_test_only(attrs) {
                syn::visit::visit_item(self, item);
            }
        }

        fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
            if !is_test_only(&f.attrs) {
                syn::visit::visit_impl_item_fn(self, f);
            }
        }

        fn visit_stmt(&mut self, stmt: &'ast syn::Stmt) {
            let attrs = match stmt {
                syn::Stmt::Local(l) => &l.attrs,
                syn::Stmt::Macro(m) => &m.attrs,
                _ => return syn::visit::visit_stmt(self, stmt),
            };
            if !is_test_only(attrs) {
                syn::visit::visit_stmt(self, stmt);
            }
        }

        fn visit_attribute(&mut self, _: &'ast syn::Attribute) {
            // 属性（doc 注释、serde rename、cfg）不是分支。
        }

        fn visit_lit_str(&mut self, s: &'ast syn::LitStr) {
            self.check(&s.value(), s.span());
        }

        fn visit_macro(&mut self, m: &'ast syn::Macro) {
            self.scan_tokens(m.tokens.clone());
        }
    }

    /// DLL 搜索路径收紧必须在 `run()` 的**最前面**（任何 LoadLibrary 之前）——托管 PTY
    /// 的 portable-pty 用相对名 sideload `conpty.dll`，cwd 在搜索顺序里（理由详见
    /// `harden_dll_search_path` 的文档）。删掉或往后挪这一行会静默恢复劫持面：没有任何
    /// 功能会因此失败，所以只能靠这条断言守住。
    #[test]
    fn dll_search_path_is_hardened_before_anything_loads() {
        let source = include_str!("lib.rs");
        let body = source
            .split_once("pub fn run() {")
            .expect("run() 必须存在")
            .1;
        let harden = body
            .find("harden_dll_search_path()")
            .expect("run() 必须调用 harden_dll_search_path()");
        // 允许它前面只有 macOS 的 bundle 迁移（那段在任何 DLL 加载之前 return/no-op）。
        let migrate_data = body
            .find("migrate_legacy_data()")
            .expect("migrate_legacy_data");
        assert!(
            harden < migrate_data,
            "DLL 搜索路径收紧必须早于任何会加载 DLL 的初始化"
        );
    }

    #[test]
    fn waiting_page_skips_disconnected_sql_batches_without_ending_early() {
        let path = std::env::temp_dir().join(format!(
            "meowo-filter-page-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let store = meowo_store::Store::open(&path).unwrap();
        let project = store.upsert_project_by_root("/p", "p", 1).unwrap();

        // waiting 按最旧优先：先放 120 条断开候选，确保超过后端单批 100 条。
        for i in 0..120 {
            let (sid, _) = store
                .start_session(project, &format!("dead-{i}"), 10 + i)
                .unwrap();
            store
                .on_user_prompt(sid, &format!("dead {i}"), 10 + i)
                .unwrap();
            store.set_session_pid(sid, 10_000 + i, 10 + i).unwrap();
            store
                .set_session_status(sid, meowo_store::SessionStatus::Waiting, 10 + i)
                .unwrap();
        }
        let mut alive = std::collections::HashSet::new();
        for i in 0..2 {
            let (sid, _) = store
                .start_session(project, &format!("alive-{i}"), 1_000 + i)
                .unwrap();
            store
                .on_user_prompt(sid, &format!("alive {i}"), 1_000 + i)
                .unwrap();
            let pid = 20_000 + i;
            store.set_session_pid(sid, pid, 1_000 + i).unwrap();
            store
                .set_session_status(sid, meowo_store::SessionStatus::Waiting, 1_000 + i)
                .unwrap();
            alive.insert(pid);
        }
        drop(store);

        let cache = std::sync::Mutex::new(meowo_agent::TranscriptCache::new());
        let pty_none = std::collections::HashSet::new();
        let no_runtimes = SessionRuntimeIndex::new();
        let no_approvals = std::collections::HashSet::new();
        let no_screens = std::collections::HashMap::new();
        let page = live_sessions_blocking(
            &path,
            &cache,
            LiveContext {
                alive: &alive,
                pty_live: &pty_none,
                runtimes: &no_runtimes,
                approvals: &no_approvals,
                screen_states: &no_screens,
            },
            "waiting",
            None,
            None,
            PageReq {
                before_last_event_at: None,
                before_id: None,
                limit: 2,
                order: meowo_store::ListOrder::Activity,
                hide_external: false,
            },
        )
        .unwrap();
        assert_eq!(page.items.len(), 2);
        assert!(page.items.iter().all(|l| l.connected));
        assert!(page
            .items
            .iter()
            .all(|l| l.inner.session.cc_session_id.starts_with("alive-")));

        drop(cache);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    /// 目录已删除的会话：进行中与已完成都标 cwd_missing（此前只标已完成，进行中的点进去只有
    /// 一个注定失败的「恢复会话」），进程还连着的不标；原项目读库里记下的那一笔。
    #[test]
    fn missing_cwd_is_flagged_on_both_tabs_with_recorded_origin() {
        let base = std::env::temp_dir().join(format!(
            "meowo-gone-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let origin = base.join("repo");
        std::fs::create_dir_all(origin.join(".git")).unwrap();
        let gone = base.join("repo-wt-gone").to_string_lossy().into_owned();
        std::fs::create_dir_all(base.join("somewhere-else")).unwrap();
        let elsewhere = base.join("somewhere-else/x").to_string_lossy().into_owned();
        let path = base.join("board.db");
        let store = meowo_store::Store::open(&path).unwrap();
        let project = store.upsert_project_by_root("/p", "p", 1).unwrap();
        let make = |key: &str, cwd: &str, at: i64| {
            let (sid, _) = store.start_session(project, key, at).unwrap();
            store.on_user_prompt(sid, key, at).unwrap();
            store.set_session_cwd(sid, cwd, at).unwrap();
            store.end_session(sid, at).unwrap();
            sid
        };
        let ongoing = make("ongoing", &elsewhere, 10);
        let done = make("done", &gone, 20);
        let live = make("live", &elsewhere, 30);
        let fine = make("fine", &origin.to_string_lossy(), 40);
        store.set_session_archived(done, true, 21).unwrap();
        store.set_session_archived(fine, true, 41).unwrap();
        store
            .set_session_origin_root(ongoing, &origin.to_string_lossy())
            .unwrap();
        // 「live」的进程还活着：目录没了也不标（它就在那里跑）。
        store.set_session_pid(live, 31_337, 30).unwrap();
        store
            .set_session_status(live, meowo_store::SessionStatus::Waiting, 30)
            .unwrap();
        drop(store);

        let cache = std::sync::Mutex::new(meowo_agent::TranscriptCache::new());
        let alive: std::collections::HashSet<_> = [31_337].into_iter().collect();
        let pty_none = std::collections::HashSet::new();
        let no_runtimes = SessionRuntimeIndex::new();
        let no_approvals = std::collections::HashSet::new();
        let no_screens = std::collections::HashMap::new();
        let page = |tab: &str| {
            live_sessions_blocking(
                &path,
                &cache,
                LiveContext {
                    alive: &alive,
                    pty_live: &pty_none,
                    runtimes: &no_runtimes,
                    approvals: &no_approvals,
                    screen_states: &no_screens,
                },
                tab,
                None,
                None,
                PageReq {
                    before_last_event_at: None,
                    before_id: None,
                    limit: 20,
                    order: meowo_store::ListOrder::Activity,
                    hide_external: false,
                },
            )
            .unwrap()
            .items
        };
        let norm = |p: &std::path::Path| p.to_string_lossy().replace('\\', "/");
        let ongoing_items = page("all");
        let find = |items: &[crate::session_query::LiveItem], id: i64| {
            items
                .iter()
                .find(|item| item.inner.session.id == id)
                .map(|item| (item.cwd_missing, item.origin_root.clone()))
        };
        assert_eq!(
            find(&ongoing_items, ongoing),
            Some((true, Some(norm(&origin)))),
            "进行中的会话目录没了也要标，原项目取库里记下的"
        );
        assert_eq!(find(&ongoing_items, live).map(|v| v.0), Some(false), "进程还连着不标");
        let done_items = page("archived");
        assert_eq!(
            find(&done_items, done),
            Some((true, Some(norm(&origin)))),
            "没记过原项目：按 <仓库名>-<用途> 的同级命名猜出 repo"
        );
        assert_eq!(find(&done_items, fine).map(|v| v.0), Some(false));

        drop(cache);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// 代次是「取消登录」的整个机制：watch 线程每轮比对自己出生时的代次，不等就静默退出。
    ///
    /// 两个场景都靠它：用户点取消（代次 +1，旧线程停下且不 emit，收尾 emit 归取消方）；
    /// 用户连点两次登录（第二次把第一个线程也淘汰掉，避免两个 login-done 打架）。
    ///
    /// 用不同 agent 隔离——`LOGIN_EPOCH` 是全局静态，同一 agent 会在测试间串。
    #[test]
    fn login_epoch_invalidates_older_watchers_per_agent() {
        let kimi = meowo_agent::id::KIMI;
        let codex = meowo_agent::id::CODEX;

        // 一个 watch 线程出生时拿到的代次。
        let first = bump_login_epoch(kimi);
        assert_eq!(login_epoch(kimi), first, "刚出生的线程应认得自己这一代");

        // 用户点了取消（或又点了一次登录）：代次前进，老线程下一轮就会看到不等而退出。
        let second = bump_login_epoch(kimi);
        assert!(second > first);
        assert_ne!(login_epoch(kimi), first, "老线程必须发现自己已被取代");
        assert_eq!(login_epoch(kimi), second, "新线程仍然有效");

        // 按 agent 分开：登 kimi 不该把 codex 的等待线程掀掉（两者本就允许并发）。
        let codex_epoch = bump_login_epoch(codex);
        bump_login_epoch(kimi);
        assert_eq!(login_epoch(codex), codex_epoch, "kimi 的登录不该影响 codex");
    }

    /// `bump` 严格递增，且每次 bump 后当前代次就等于它的返回值。
    ///
    /// 不断言「没碰过的 agent 代次为 0」——`LOGIN_EPOCH` 是进程内全局静态，测试并行跑，
    /// 那样的断言会取决于哪个测试先摸了 claude。这里只测不依赖初值的性质。
    #[test]
    fn bump_login_epoch_is_strictly_increasing() {
        let claude = meowo_agent::id::CLAUDE;
        let a = bump_login_epoch(claude);
        let b = bump_login_epoch(claude);
        let c = bump_login_epoch(claude);
        assert!(a < b && b < c, "代次必须严格递增：{a} {b} {c}");
        assert_eq!(login_epoch(claude), c);
    }

    /// 拉起 agent 的 env **必须**带上账号隔离变量，否则多账号完全不生效。
    ///
    /// 回归：`new_session` 曾直接调 `proxy::launch_env`（只有代理变量），于是设置页明明切到了另一个
    /// 账号，新开的会话却仍跑在默认账号上——没有任何报错，用户只能靠 `/status` 里的邮箱才发现。
    /// 新建会话是切换账号后**最先走的一条路**，漏了它等于整个功能没做。
    ///
    /// 这条钉的是 `launch_env_for_profile` 的产出。它**抓不到「有人再次绕过它」**——那只能靠
    /// `proxy::launch_env` 上那段警告和 review。
    #[test]
    fn launch_env_carries_profile_isolation_vars() {
        use crate::terminal::launch_env_for_profile;

        let env = launch_env_for_profile(Some("claude"), Some("work"));
        let keys: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
        assert!(
            keys.contains(&"CLAUDE_CONFIG_DIR"),
            "漏了隔离变量 → 切了账号也不生效，实得 {keys:?}"
        );
        // 会话据此绑定到该账号（reporter 继承这个变量后写进 sessions.profile）。
        assert!(
            keys.contains(&"MEOWO_PROFILE"),
            "会话将无从绑定账号，实得 {keys:?}"
        );

        // opencode 必须拿到**两个**目录变量：只隔离配置目录的话，凭据仍然共用——
        // 账号看起来切了、其实没切，这是最坏的一种失败。
        let env = launch_env_for_profile(Some("opencode"), Some("work"));
        let keys: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
        assert!(keys.contains(&"OPENCODE_CONFIG_DIR"), "实得 {keys:?}");
        assert!(
            keys.contains(&"XDG_DATA_HOME"),
            "凭据所在的数据目录没隔离，实得 {keys:?}"
        );

        // antigravity 不支持多账号（数据目录不可被环境变量覆盖）→ 一个隔离变量都不该注入。
        // 只注入 MEOWO_PROFILE 而不隔离目录，会把一个跑在**默认账号**上的会话记成 profile 的。
        let env = launch_env_for_profile(Some("antigravity"), Some("work"));
        let keys: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
        assert!(
            !keys.contains(&"MEOWO_PROFILE"),
            "antigravity 不支持多账号，实得 {keys:?}"
        );
    }

    /// `resume_argv_for` 只被 macOS 的 focus_session 调用，Windows 上没有调用者——光「能编译」
    /// 不足以防它腐化（dead_code 允许了它）。这里在所有平台实际调它一次，锁住行为：
    /// 已知 agent 给出 `[exe, --resume, id]`，未知/缺 session_id 给空 argv（只聚焦、不 resume）。
    #[test]
    fn resume_argv_for_dispatches_by_provider_and_degrades_safely() {
        let argv = resume_argv_for(Some("claude"), Some("SID"));
        assert_eq!(
            &argv[argv.len() - 2..],
            ["--resume".to_string(), "SID".to_string()]
        );
        assert!(argv[0].to_ascii_lowercase().contains("claude"));

        let kimi = resume_argv_for(Some("kimi"), Some("SID"));
        assert_eq!(
            &kimi[kimi.len() - 2..],
            ["-r".to_string(), "SID".to_string()]
        );

        // 后接入的两家，各自的 resume 子命令都得对上。
        let agy = resume_argv_for(Some("antigravity"), Some("SID"));
        assert_eq!(
            &agy[agy.len() - 2..],
            ["--conversation".to_string(), "SID".to_string()]
        );
        // 退役的 gemini 与未知 agent 同样处理：库里的旧会话不会被拿别家的参数拉起。
        assert!(resume_argv_for(Some("gemini"), Some("SID")).is_empty());
        let opencode = resume_argv_for(Some("opencode"), Some("SID"));
        assert_eq!(
            &opencode[opencode.len() - 2..],
            ["--session".to_string(), "SID".to_string()]
        );

        // 未知 agent → 空 argv：绝不拿 claude 的参数去拉起别的 CLI。反例必须选一个永远不会被
        // 注册的串（这里曾写过 "gemini"，它后来真成了一个 agent，2026-11 又退役了）。
        assert!(resume_argv_for(Some("not-an-agent"), Some("SID")).is_empty());
        // 没有 session_id 就无从 resume。
        assert!(resume_argv_for(Some("claude"), None).is_empty());
        // provider 缺省 → 默认 agent（老会话没写过 provider 列）。
        assert!(!resume_argv_for(None, Some("SID")).is_empty());
    }
    use crate::settings::Settings;
    use crate::snap::{clamp_xy_to_work, intersection_area, Rect};

    const WORK1: Rect = Rect {
        x: 0,
        y: 0,
        w: 2556,
        h: 1179,
    };

    #[cfg(target_os = "windows")]
    #[test]
    fn tray_tooltip_text_localizes_and_orders_waiting_first() {
        use crate::window::tray_tooltip_text;
        // 入参顺序：(lang, running, waiting)。待交互更紧急，排在运行中之前。
        assert_eq!(tray_tooltip_text("zh", 0, 0), "Meowo");
        assert_eq!(
            tray_tooltip_text("zh", 2, 3),
            "Meowo · 3 个待交互 · 2 个运行中"
        );
        assert_eq!(tray_tooltip_text("zh", 2, 0), "Meowo · 2 个运行中");
        assert_eq!(tray_tooltip_text("en", 0, 2), "Meowo · 2 waiting");
        assert_eq!(
            tray_tooltip_text("en", 1, 1),
            "Meowo · 1 waiting · 1 running"
        );
    }

    #[test]
    fn shell_join_quotes_spaced_paths_for_powershell_and_cmd() {
        let to_vec = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // 无空格（claude）：原样拼接，两种 shell 一致。
        let plain = to_vec(&["claude", "--resume", "ID"]);
        assert_eq!(shell_join_for_windows(&plain, true), "claude --resume ID");
        assert_eq!(shell_join_for_windows(&plain, false), "claude --resume ID");
        // 可执行绝对路径含空格（kimi）：PowerShell 用单引号字面量 + & 调用运算符（双引号内 $/` 会被
        // 插值展开，单引号内一切按字面），cmd 用双引号。
        let spaced = to_vec(&[
            r"C:\Users\First Last\.kimi-code\bin\kimi.exe",
            "-r",
            "session_x",
        ]);
        assert_eq!(
            shell_join_for_windows(&spaced, true),
            r"& 'C:\Users\First Last\.kimi-code\bin\kimi.exe' -r session_x"
        );
        assert_eq!(
            shell_join_for_windows(&spaced, false),
            r#""C:\Users\First Last\.kimi-code\bin\kimi.exe" -r session_x"#
        );
        // node 包装（codex）：命令名无空格、脚本路径参数有空格 → 只 quote 参数，PowerShell 不需要 &。
        let node = to_vec(&[
            "node",
            r"C:\Users\First Last\AppData\Roaming\npm\codex.js",
            "resume",
            "ID",
        ]);
        assert_eq!(
            shell_join_for_windows(&node, true),
            r"node 'C:\Users\First Last\AppData\Roaming\npm\codex.js' resume ID"
        );
        // 用户名含 $（合法字符）：无空格也要单引号包裹，否则 PowerShell 变量插值把路径吞掉。
        let dollar = to_vec(&[r"C:\Users\a$b\.kimi-code\bin\kimi.exe", "-r", "id"]);
        assert_eq!(
            shell_join_for_windows(&dollar, true),
            r"& 'C:\Users\a$b\.kimi-code\bin\kimi.exe' -r id"
        );
        // 路径含单引号（如 O'Brien）：内嵌单引号翻倍。
        let apos = to_vec(&[r"C:\Users\O'Brien\kimi.exe", "-r", "id"]);
        assert_eq!(
            shell_join_for_windows(&apos, true),
            r"& 'C:\Users\O''Brien\kimi.exe' -r id"
        );
        // PowerShell 元字符与 JSON 双引号即便没有空格也必须进入单引号字面量。
        let metachar = to_vec(&[r"C:\Users\A&B\kimi.exe", r#"model=\"x\";calc"#]);
        assert_eq!(
            shell_join_for_windows(&metachar, true),
            r#"& 'C:\Users\A&B\kimi.exe' 'model=\"x\";calc'"#
        );
    }

    #[test]
    fn path_has_exe_scans_path_dirs_without_spawning() {
        let dir = std::env::temp_dir().join("meowo-test-path-has-exe");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("wt.exe"), b"stub").unwrap();
        // 单目录命中 / 未命中
        let single = std::env::join_paths([dir.clone()]).unwrap();
        assert!(path_has_exe(&single, "wt.exe"));
        assert!(!path_has_exe(&single, "definitely-absent.exe"));
        // 多目录：前面的目录不存在也不影响后面命中
        let multi =
            std::env::join_paths([std::env::temp_dir().join("meowo-no-such-dir"), dir.clone()])
                .unwrap();
        assert!(path_has_exe(&multi, "wt.exe"));
        // 空 PATH → 找不到
        assert!(!path_has_exe(std::ffi::OsStr::new(""), "wt.exe"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 断开的会话既不「运行中」也不「待交互」——进程都没了，催用户去交互毫无意义。
    /// 这是列表过滤与角标计数**共用**的唯一判定，改坏了两处一起错。
    #[test]
    fn tab_class_excludes_disconnected_sessions() {
        // 连着：三类各归其位。
        assert_eq!(
            tab_class(true, "running", None, None, || false),
            Some("running")
        );
        assert_eq!(
            tab_class(true, "waiting", None, None, || false),
            Some("waiting")
        );
        // pending_review 压过 status：正在等用户批准，不算「自主运行中」。
        assert_eq!(
            tab_class(true, "running", Some("approval"), None, || false),
            Some("waiting")
        );

        // 断开：一律不进这两个 tab，只作为历史留在「全部」里。
        // 尤其是这条——DB 里残留的 pending_review 曾让断开的会话挂在「待交互」里催人，
        // 点进去却只是个死掉的历史会话（兼容旧数据库中的 pending_review 残留）。
        assert_eq!(
            tab_class(false, "running", Some("approval"), None, || false),
            None
        );
        assert_eq!(tab_class(false, "waiting", None, None, || false), None);
        assert_eq!(tab_class(false, "running", None, None, || false), None);

        // 已结束/其它状态：本就不属于这两类。
        assert_eq!(tab_class(true, "ended", None, None, || false), None);
    }

    /// tab 归属与卡片状态环同源：屏幕检测（实时）压过 DB status（hook 驱动、滞后）。
    /// 原始症状（实拍反馈）：status=running 而屏幕已 idle 的会话顶着黄环（等你）
    /// 待在「运行中」tab 里——环说等你、tab 说在跑，用户以为状态坏了。
    #[test]
    fn tab_class_lets_screen_state_override_db_status() {
        // 屏幕说了算：idle/blocked → 待交互，working → 运行中，无论 DB status 停在哪。
        assert_eq!(
            tab_class(true, "running", None, Some("idle"), || false),
            Some("waiting")
        );
        assert_eq!(
            tab_class(true, "running", None, Some("blocked"), || false),
            Some("waiting")
        );
        assert_eq!(
            tab_class(true, "waiting", None, Some("working"), || false),
            Some("running")
        );
        // 审批（校正后仍在压着的）最优先——那是事实源，屏幕规则可能漏报 blocked。
        assert_eq!(
            tab_class(true, "running", Some("approval"), Some("working"), || false),
            Some("waiting")
        );
        // 屏幕状态对 ended 也生效前提是 connected；ended + 屏幕 working 属于恢复窗口，
        // 由 PTY 存活判 connected，这里归运行中，与卡片绿环一致。
        assert_eq!(
            tab_class(true, "ended", None, Some("working"), || false),
            Some("running")
        );
        // 断开永远优先于一切。
        assert_eq!(
            tab_class(false, "running", None, Some("idle"), || false),
            None
        );
    }

    /// 已 ended 的会话不被**留在屏幕上的最后一屏**抬进「待交互」。
    /// 实拍：一个只活了 19 秒、一句话没说的空会话结束后 PTY 没回收，connected 靠 PTY
    /// 存活兜底成 true，屏幕规则对着残留画面回退 idle，于是它顶着黄环在等待区躺了 12
    /// 分钟。恢复窗口期（DB 还挂旧 ended、PTY 里已经在跑）由上面那条 working 用例守着，
    /// 两者的分界就是「有没有可见证据」。
    #[test]
    fn tab_class_ended_session_is_not_revived_by_a_stale_idle_screen() {
        assert_eq!(tab_class(true, "ended", None, Some("idle"), || false), None);
        // 后台子任务的兜底也救不回它：会话都结束了，没有「还在干活」这回事。
        assert_eq!(tab_class(true, "ended", None, Some("idle"), || true), None);
        // 但真压着的审批仍要人处理——那是事实源，不是屏幕的推断。
        assert_eq!(
            tab_class(true, "ended", Some("approval"), Some("idle"), || false),
            Some("waiting")
        );
        // 恢复窗口期不受影响：有可见证据的 working/blocked 照旧生效。
        assert_eq!(
            tab_class(true, "ended", None, Some("working"), || false),
            Some("running")
        );
        assert_eq!(
            tab_class(true, "ended", None, Some("blocked"), || false),
            Some("waiting")
        );
    }

    /// 主回合停了(DB waiting / 屏幕 idle)但后台子任务还在跑 → 归「运行中」,不催人。
    /// 实拍反馈:委派了后台审查 agent 的会话在等待区躺了半小时,其实一直在干活。
    /// 但真要人的信号(审批/屏幕 blocked)不被后台忙碌掩盖——批准不点,后台跑完也白等。
    #[test]
    fn tab_class_busy_subagents_keep_session_running() {
        assert_eq!(
            tab_class(true, "waiting", None, None, || true),
            Some("running")
        );
        assert_eq!(
            tab_class(true, "running", None, Some("idle"), || true),
            Some("running")
        );
        // 审批与屏幕 blocked 仍是待交互——那是用户必须处理的。
        assert_eq!(
            tab_class(true, "waiting", Some("approval"), None, || true),
            Some("waiting")
        );
        assert_eq!(
            tab_class(true, "running", None, Some("blocked"), || true),
            Some("waiting")
        );
        // 断开的会话谈不上后台忙碌(子任务与主进程同生共死)。
        assert_eq!(tab_class(false, "waiting", None, None, || true), None);
    }

    #[test]
    fn agent_pids_snapshot_rejects_non_agent_processes() {
        // 当前测试进程存在但不叫 claude → 不算连接（pid 复用防护）；
        // 非法 pid 天然不在集合里。这是存活轮询与看板连接判定共用的事实源。
        let pids = crate::proc::agent_pids_snapshot();
        assert!(!pids.contains(&(std::process::id() as i64)));
        assert!(!pids.contains(&0));
        assert!(!pids.contains(&-1));
    }

    #[test]
    fn session_connected_logic() {
        let now = 1_000_000i64;
        // 结束 + 实证存活(进程表命中/托管 PTY 活跃)→ 连接:恢复会话的窗口期 DB 还挂着
        // 旧 'ended' 而 PTY 已在跑,不让位就会「已结束」徽标配「结束会话」按钮同框。
        assert!(session_connected("ended", Some(123), true, now, now));
        // 结束 + 无实证存活 → 断开,事件宽限**不适用**:刚结束的会话天然在宽限期内,
        // 套用宽限会让所有 ended 会话诈尸 120 秒。
        assert!(!session_connected("ended", Some(123), false, now, now));
        // 活着的 agent 进程 → 连接（与时间无关）。
        assert!(session_connected("running", Some(123), true, 0, now));
        // pid 已认领但此刻没校验成存活 + 刚活动过 → 连接（新建会话：SessionStart 已 set_session_pid，
        // 但 app 进程快照尚未收录该 pid；不该因 pid 非空就丢掉宽限而瞬间判断开沉底）。
        assert!(session_connected(
            "running",
            Some(123),
            false,
            now - 1_000,
            now
        ));
        // pid 已认领但已死/被复用 + 早已不活动 → 断开（pid 复用僵尸会话，靠「近期无活动」兜底）。
        assert!(!session_connected(
            "running",
            Some(123),
            false,
            now - RESUME_GRACE_MS - 1,
            now
        ));
        // pid 未知 + 在 resume 宽限期内 → 连接（刚 resume，等 codex 首个 hook）。
        assert!(session_connected("running", None, false, now - 1_000, now));
        assert!(session_connected("waiting", None, false, now - 1_000, now));
        // pid 未知 + 超出宽限期 → 断开（终端没起来/被关的僵尸会话，不再假连接）。
        assert!(!session_connected(
            "running",
            None,
            false,
            now - RESUME_GRACE_MS - 1,
            now
        ));
    }

    #[test]
    fn intersection_area_overlap_and_disjoint() {
        let win = Rect {
            x: 100,
            y: 100,
            w: 400,
            h: 300,
        };
        assert_eq!(intersection_area(win, WORK1), 400 * 300); // 完全在内
                                                              // 完全在屏外（第二屏被拔掉的旧坐标）
        let off = Rect {
            x: 3000,
            y: 200,
            w: 400,
            h: 300,
        };
        assert_eq!(intersection_area(off, WORK1), 0);
        // 部分相交
        let partial = Rect {
            x: 2400,
            y: 0,
            w: 400,
            h: 300,
        };
        assert_eq!(intersection_area(partial, WORK1), (2556 - 2400) * 300);
    }

    #[test]
    fn clamp_brings_offscreen_window_fully_in() {
        // 在屏右外 → 钳到右边界内（x = 2556 - 400）
        let off = Rect {
            x: 3000,
            y: 200,
            w: 400,
            h: 300,
        };
        assert_eq!(clamp_xy_to_work(off, WORK1), (2556 - 400, 200));
        // 负坐标（屏左上外）→ 钳到原点
        let neg = Rect {
            x: -50,
            y: -30,
            w: 400,
            h: 300,
        };
        assert_eq!(clamp_xy_to_work(neg, WORK1), (0, 0));
        // 已在屏内 → 不动
        let inside = Rect {
            x: 100,
            y: 100,
            w: 400,
            h: 300,
        };
        assert_eq!(clamp_xy_to_work(inside, WORK1), (100, 100));
    }

    #[test]
    fn clamp_window_larger_than_work_aligns_origin() {
        let big = Rect {
            x: 500,
            y: 500,
            w: 3000,
            h: 2000,
        };
        assert_eq!(clamp_xy_to_work(big, WORK1), (0, 0));
    }

    #[test]
    fn strip_jsonc_keeps_strings_and_drops_comments() {
        let src = r#"{
          // 行注释
          "defaultProfile": "{guid}", /* 块注释 */
          "url": "https://example.com/a//b",
          "name": "含 // 的中文 \" 引号"
        }"#;
        let v: serde_json::Value = serde_json::from_str(&strip_jsonc_comments(src)).unwrap();
        assert_eq!(v["defaultProfile"], "{guid}");
        assert_eq!(v["url"], "https://example.com/a//b"); // 字符串里的 // 不能被当注释删掉
        assert_eq!(v["name"], "含 // 的中文 \" 引号"); // 多字节 UTF-8 与转义引号保留
    }

    #[test]
    fn wt_default_profile_resolves_guid_to_name() {
        // GUID 大小写不敏感匹配到 name。
        let v = serde_json::json!({
            "defaultProfile": "{574E775E-4F2A-5B96-AC1E-A2962A402336}",
            "profiles": { "list": [
                {"guid": "{0caa0dad-35be-5f56-a8ff-afceeeaa6101}", "name": "命令提示符"},
                {"guid": "{574e775e-4f2a-5b96-ac1e-a2962a402336}", "name": "PowerShell"}
            ]}
        });
        assert_eq!(parse_wt_default_profile(&v).as_deref(), Some("PowerShell"));
        // defaultProfile 直接是名字。
        let named = serde_json::json!({"defaultProfile": "Ubuntu"});
        assert_eq!(parse_wt_default_profile(&named).as_deref(), Some("Ubuntu"));
        // 老格式 profiles 为数组。
        let legacy = serde_json::json!({
            "defaultProfile": "{abc}", "profiles": [{"guid": "{abc}", "name": "Legacy"}]
        });
        assert_eq!(parse_wt_default_profile(&legacy).as_deref(), Some("Legacy"));
        // 无匹配 / 缺字段 → None。
        assert!(parse_wt_default_profile(
            &serde_json::json!({"defaultProfile": "{zzz}", "profiles": {"list": []}})
        )
        .is_none());
        assert!(parse_wt_default_profile(&serde_json::json!({})).is_none());
    }

    #[test]
    fn safe_id_accepts_uuid_and_kimi() {
        // claude 的 UUID 与 kimi 的 session_<uuid> 都应通过（focus/resume/rename/note 共用此校验）。
        assert!(is_safe_id("a1b2c3d4-e5f6-7890-abcd-ef1234567890"));
        assert!(is_safe_id("00000000-0000-0000-0000-000000000000"));
        assert!(is_safe_id("session_a1b2c3d4-e5f6-7890-abcd-ef1234567890"));
    }

    #[test]
    fn safe_id_rejects_injection_and_malformed() {
        // 含 shell/wt 元字符、空格、路径分隔符/点 → 拒绝（命令注入 + 路径穿越防护）。
        assert!(!is_safe_id("'; calc; '")); // 注入尝试
        assert!(!is_safe_id("abc --resume x; calc"));
        assert!(!is_safe_id("a1b2c3d4-e5f6-7890-abcd-ef1234567890 ")); // 尾空格
        assert!(!is_safe_id("../../etc/passwd")); // 路径穿越
        assert!(!is_safe_id("a/b")); // 路径分隔符
        assert!(!is_safe_id("a.b")); // 点（穿越/扩展名）
        assert!(!is_safe_id("")); // 空
        assert!(!is_safe_id(&"a".repeat(129))); // 超长 >128
    }

    #[test]
    fn tab_title_strips_spinner_prefix() {
        // claude 写入的标题：状态符号 + 空格 + 任务标题。前缀符号会随状态变化。
        assert_eq!(
            normalize_tab_title("⠐ 修复贴纸窗口跳转"),
            "修复贴纸窗口跳转"
        ); // braille spinner
        assert_eq!(
            normalize_tab_title("✳ 修复贴纸窗口跳转"),
            "修复贴纸窗口跳转"
        ); // 空闲 ✳
        assert_eq!(
            normalize_tab_title("⠙ Allow editing titles"),
            "Allow editing titles"
        );
        // 无前缀也应原样（仅去首尾空白）。
        assert_eq!(normalize_tab_title("  纯标题  "), "纯标题");
        // 尾部截断省略号应去掉。
        assert_eq!(normalize_tab_title("✳ 修复贴纸窗口…"), "修复贴纸窗口");
    }

    #[test]
    fn tab_match_exact_after_normalize() {
        // 不论前缀是 spinner 还是 ✳，剥离后都应精确命中(=2)，这是修「时好时坏」的关键。
        assert_eq!(tab_match_score("⠐ 修复贴纸窗口跳转", "修复贴纸窗口跳转"), 2);
        assert_eq!(tab_match_score("✳ 修复贴纸窗口跳转", "修复贴纸窗口跳转"), 2);
        assert_eq!(tab_match_score("修复贴纸窗口跳转", "修复贴纸窗口跳转"), 2);
    }

    #[test]
    fn tab_match_contains_is_weaker() {
        // 标签页标题含会话标题但不完全相等（如 claude 追加了后缀）→ 弱匹配。
        assert_eq!(
            tab_match_score("⠐ 修复贴纸窗口跳转 - done", "修复贴纸窗口跳转"),
            1
        );
        // 长标题被 claude 截断：tab 标题是 want 的前缀 → 双向包含命中(=1)。
        assert_eq!(
            tab_match_score(
                "✳ 修复贴纸连接中会话窗口…",
                "修复贴纸连接中会话窗口跳转问题"
            ),
            1
        );
    }

    #[test]
    fn tab_match_no_match() {
        assert_eq!(tab_match_score("npm run build", "修复贴纸窗口跳转"), 0);
    }

    #[test]
    fn tab_match_empty_or_unnamed_never_matches() {
        // 空标题/未命名占位不参与匹配，避免误命中任意标签页。
        assert_eq!(tab_match_score("⠐ 任意标题", ""), 0);
        assert_eq!(tab_match_score("⠐ 任意标题", "  "), 0);
        assert_eq!(tab_match_score("⠐ (未命名会话)", "(未命名会话)"), 0);
    }

    #[test]
    fn should_notify_only_on_new_error() {
        assert!(!should_notify(None, None)); // 无错 → 不弹
        assert!(should_notify(None, Some("a"))); // 新错 → 弹
        assert!(!should_notify(Some("a"), Some("a"))); // 同一错误 → 不弹
        assert!(should_notify(Some("a"), Some("b"))); // 换了新错误 → 弹
        assert!(!should_notify(Some("a"), None)); // 错误消失 → 不弹（由清除处理）
    }

    /// 待审批通知的指纹与让位（原测 pending_fingerprint；改测 attention，规则逐条保留）。
    #[test]
    fn pending_fingerprint_rules() {
        let fp = |a: Option<Attention<'static>>| a.map(Attention::fingerprint);
        // errored 优先 → 不发待审批(让位错误)。
        assert_eq!(
            attention(Some("e"), Some("approval"), None, "running", false),
            Some(Attention::Error("e"))
        );
        // pending 为 Some 且未出错 → 指纹即 kind 本身(不掺 last_event_at,
        // 同一条审批挂着期间时间戳跳动不会重复弹,见 Attention 文档)。
        assert_eq!(
            fp(attention(None, Some("question"), None, "running", false)),
            Some("question")
        );
        // 无 pending → 不发待审批。
        assert_eq!(attention(None, None, None, "running", false), None);
        // kind 变化 = 新审批 → 新指纹。
        assert_ne!(
            fp(attention(None, Some("approval"), None, "running", false)),
            fp(attention(None, Some("question"), None, "running", false))
        );
    }

    /// 待交互通知的指纹与让位（原测 waiting_fingerprint；改测 attention，规则逐条保留）。
    #[test]
    fn waiting_fingerprint_rules() {
        // 错误优先:不发等待。
        assert_eq!(
            attention(Some("e"), None, None, "waiting", false),
            Some(Attention::Error("e"))
        );
        // pending 优先:不发等待(让位 pending)。
        assert_eq!(
            attention(None, Some("approval"), None, "waiting", false),
            Some(Attention::Pending("approval"))
        );
        // 纯 waiting:指纹恒为 "waiting"(不掺时间戳,同一次等待只弹一次;
        // status 离开 waiting 后条目被清,下一回合重新通知)。
        assert_eq!(
            attention(None, None, None, "waiting", false).map(Attention::fingerprint),
            Some("waiting")
        );
        // 非 waiting 状态:不发。
        assert_eq!(attention(None, None, None, "running", false), None);
        // 后台子任务还在跑：主回合停了也不是「等你」，不发。
        assert_eq!(attention(None, None, None, "waiting", true), None);
    }

    #[test]
    fn settings_defaults_notifications_on() {
        // 空文件 / 老文件缺字段 → 默认开启（向后兼容）
        let empty: Settings = serde_json::from_str("{}").unwrap();
        assert!(empty.notifications_enabled);
        // archive_hide_days 已下线；老文件残留该字段应被容忍而非报错。
        let legacy: Settings = serde_json::from_str(r#"{"archive_hide_days":7}"#).unwrap();
        assert!(legacy.notifications_enabled);
        // 显式关闭可被尊重
        let off: Settings = serde_json::from_str(r#"{"notifications_enabled":false}"#).unwrap();
        assert!(!off.notifications_enabled);
        // 整文件缺失/解析失败时用 Default，也应为 ON
        assert!(Settings::default().notifications_enabled);
    }

    #[test]
    fn settings_appearance_defaults_and_back_compat() {
        // 老文件缺外观字段 → 用缺省（dark / 100 / 112），不报错。
        let legacy: Settings = serde_json::from_str(r#"{"archive_hide_days":7}"#).unwrap();
        assert_eq!(legacy.theme, "dark");
        assert_eq!(legacy.opacity, 100);
        assert_eq!(legacy.ui_scale, 112);
        // 显式外观值被尊重。
        let custom: Settings =
            serde_json::from_str(r#"{"theme":"light","opacity":80,"ui_scale":124}"#).unwrap();
        assert_eq!(custom.theme, "light");
        assert_eq!(custom.opacity, 80);
        assert_eq!(custom.ui_scale, 124);
        // Default 与缺省函数一致。
        let d = Settings::default();
        assert_eq!(d.theme, "dark");
        assert_eq!(d.opacity, 100);
        assert_eq!(d.ui_scale, 112);
    }
}

#[cfg(test)]
mod new_session_tests {
    use crate::terminal::validate_new_session_cwd;

    #[test]
    fn validate_cwd_rejects_empty_and_missing() {
        assert!(validate_new_session_cwd("").is_err());
        assert!(validate_new_session_cwd("   ").is_err());
        assert!(validate_new_session_cwd("C:/definitely/not/a/real/dir/xyz123").is_err());
    }

    #[test]
    fn validate_cwd_accepts_existing_dir() {
        let tmp = std::env::temp_dir();
        let got = validate_new_session_cwd(tmp.to_str().unwrap()).unwrap();
        assert_eq!(got, tmp.to_str().unwrap().trim());
    }

    /// 资源管理器的「复制为路径」带成对引号。它能从新建面板、远程桥、中途附加目录
    /// 任一入口进来,后端这一关剥掉,免得下游把引号当成路径的一部分(7T-4)。
    #[test]
    fn validate_cwd_strips_paired_quotes() {
        let tmp = std::env::temp_dir();
        let raw = tmp.to_str().unwrap().trim().to_string();
        assert_eq!(
            validate_new_session_cwd(&format!("\"{raw}\"")).unwrap(),
            raw
        );
        assert_eq!(
            validate_new_session_cwd(&format!("  \"{raw}\"  ")).unwrap(),
            raw
        );
        assert_eq!(validate_new_session_cwd(&format!("'{raw}'")).unwrap(), raw);
        // 单边引号不剥:Unix 上它是合法文件名字符,剥掉会造出一个不存在的路径。
        assert!(validate_new_session_cwd(&format!("\"{raw}")).is_err());
    }
}

#[cfg(test)]
mod hooks_check_tests {
    use crate::install::{hooks_status_at, HooksStatus};

    // kimi / codex 的 SessionStart 判定已迁入 meowo_agent::config（KimiToml / CodexJson），
    // 测试随之搬到该 crate（见 has_reporter_only_counts_session_start）。

    /// claude 的接线规格（取自插件层的变体表，与真实接线同源）。
    fn claude_spec() -> &'static meowo_agent::config::HookSpec {
        meowo_agent::by_id("claude")
            .expect("claude 应已注册")
            .variants()[0]
            .hooks
    }

    #[test]
    fn hookless_agents_report_none_not_missing() {
        // 不接 hook 的 agent（grok、基础档的 copilot）不该被报成「尚未接入」：「修复连接」修不了它。
        for id in ["grok", "copilot"] {
            assert!(
                matches!(crate::install::check_provider_hooks_blocking(id), HooksStatus::None),
                "{id}"
            );
        }
    }

    #[test]
    fn claude_hooks_status_three_way() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("meowo-claude-hooks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let status = |p: &std::path::Path| hooks_status_at(p, claude_spec(), "claude");

        let _ = std::fs::remove_file(&path);
        assert!(matches!(status(&path), HooksStatus::Missing));

        // Installed：command 用 ClaudeJson 认可的「带引号 meowo-reporter 路径、无参数」格式。
        let installed = r#"{"hooks":{"SessionStart":[{"matcher":"*","hooks":[{"type":"command","command":"\"C:/x/meowo-reporter.exe\""}]}]}}"#;
        std::fs::File::create(&path)
            .unwrap()
            .write_all(installed.as_bytes())
            .unwrap();
        assert!(matches!(status(&path), HooksStatus::Installed));

        let foreign =
            r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"node other.js"}]}]}}"#;
        std::fs::File::create(&path)
            .unwrap()
            .write_all(foreign.as_bytes())
            .unwrap();
        assert!(matches!(status(&path), HooksStatus::Missing));

        // 损坏 JSON → Unknown（核心不变量：不误报 Missing）
        std::fs::File::create(&path)
            .unwrap()
            .write_all(b"{not json")
            .unwrap();
        assert!(matches!(status(&path), HooksStatus::Unknown));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 「损坏 → Unknown」对三家一致：kimi 的 TOML 与 codex 的 JSON 同样不许误报 Missing。
    #[test]
    fn corrupt_config_is_unknown_for_every_agent() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("meowo-corrupt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for id in ["claude", "codex", "kimi"] {
            let spec = meowo_agent::by_id(id).unwrap().variants()[0].hooks;
            let path = dir.join(format!("{id}-{}", spec.config_rel.replace('/', "_")));
            // 对 TOML 与 JSON 都是非法文本。
            std::fs::File::create(&path)
                .unwrap()
                .write_all(b"{not parseable [[[")
                .unwrap();
            assert!(
                matches!(hooks_status_at(&path, spec, id), HooksStatus::Unknown),
                "{id} 损坏配置应为 Unknown"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

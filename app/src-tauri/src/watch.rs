//! 看板刷新合流 + DB 文件监听 + 会话存活轮询 + 去重桌面通知。从 lib.rs 抽出。
//! 这里是「后台线程层」：所有向前端 board-changed / 通知的推送都收敛在此。

use crate::proc::agent_pids_snapshot;
use crate::session_query::RESUME_GRACE_MS;
use crate::settings::{load_settings, notify_kind_enabled, tr, ui_lang};
#[cfg(target_os = "windows")]
use crate::terminal::focus_session_terminal;
#[cfg(target_os = "windows")]
use crate::window::update_tray_tooltip;
use crate::{agent_transcript, now_ms};
use meowo_store::Store;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager};

/// board-changed 的全局合流窗口。发出一次后的这段时间内，新来的事件不再各自 emit，
/// 只在窗口末尾补发一次（携带最后一个 reason）。
pub(crate) const BOARD_COALESCE: Duration = Duration::from_millis(300);

/// 合流线程的入口。setup 里 spawn_board_notifier 装填；未装填时 emit_board_changed 退化为直接 emit。
pub(crate) static BOARD_TX: OnceLock<std::sync::mpsc::Sender<&'static str>> = OnceLock::new();

/// 通知前端看板已变更。全部 emit 点都走这里，不要再直接 app.emit("board-changed", ..)。
///
/// 此前各源各自为政：命令处理器写完库立刻裸发，db-watcher 1s 后又为同一次写入回声一次，
/// liveness 每 5s 还可能插一脚——一个归档动作能打出 2~3 次全量刷新，而前端每次刷新是
/// counts + 一整页（页大小随用户滚动增长）+ 折叠条两查询。合流器给出全局上限：
/// 至多每 BOARD_COALESCE 一次 emit，同时保持孤立事件（绝大多数用户操作）零延迟送达。
///
/// reason 只用于调试与日志，前端当前忽略 payload。
pub(crate) fn emit_board_changed(app: &tauri::AppHandle, reason: &'static str) {
    match BOARD_TX.get() {
        Some(tx) => {
            let _ = tx.send(reason);
        }
        // 合流线程尚未启动（setup 之前）或装填失败：宁可多发，不可不发。
        None => {
            let _ = app.emit("board-changed", reason);
        }
    }
}

/// 启动 board-changed 合流线程：前沿立即发，之后每个 BOARD_COALESCE 窗口至多补发一次。
pub(crate) fn spawn_board_notifier(app: tauri::AppHandle) {
    let (tx, rx) = channel::<&'static str>();
    if BOARD_TX.set(tx).is_err() {
        return; // 已启动过
    }
    std::thread::spawn(move || {
        coalesce_loop(rx, |reason| {
            let _ = app.emit("board-changed", reason);
        });
    });
}

/// 合流循环本体，与 tauri 解耦（emit 为闭包）以便单测；生产侧由 spawn_board_notifier 驱动。
/// 语义：leading+trailing——孤立事件零延迟送达；窗口内多次触发合并为窗口末尾的一次，
/// 且排队中的旧事件被最新事件取代（pending 只记最后一个 reason，前端忽略 payload、只重拉最新状态）。
fn coalesce_loop(rx: std::sync::mpsc::Receiver<&'static str>, mut emit: impl FnMut(&'static str)) {
    loop {
        // 空闲：阻塞等第一个事件。发送端存活于 static，recv 出错只可能是进程收尾。
        let Ok(mut reason) = rx.recv() else { return };
        loop {
            emit(reason);
            // 冷却窗口：收集期间到达的事件，只记最后一个 reason。
            let mut pending: Option<&'static str> = None;
            let deadline = Instant::now() + BOARD_COALESCE;
            loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                match rx.recv_timeout(remaining) {
                    Ok(r) => pending = Some(r),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            // 窗口内有积压 → 立刻补发并重新冷却（故持续高频写库时输出恒定为 1/窗口）；
            // 没有积压 → 回到外层阻塞等待，下一个孤立事件仍是前沿即时送达。
            match pending {
                Some(r) => reason = r,
                None => break,
            }
        }
    }
}

/// watch 建立失败/监听死亡后的重建间隔。
pub(crate) const WATCH_RETRY: Duration = Duration::from_secs(5);

/// 监听 board.db 所在目录变更，去抖后向前端发 "board-changed"。
/// watch 建立失败（全新安装时 ~/.meowo 由 ccsetup/liveness 等并发线程创建，watcher 可能抢先执行
/// 而目录尚不存在）或监听中途死亡（目录被删、notify 后端出错）都不放弃：先确保目录存在、失败 5s 后
/// 重建——否则首启一次失败会让 DB 变更监听在整个进程生命周期内静默失效，前端无轮询兜底、看板冻结。
/// 重建成功后无条件补发一次：监听死亡到重建完成的间隙里，最后一次变更可能没有任何事件送达。
pub(crate) fn spawn_db_watcher(app: tauri::AppHandle, db_path: PathBuf) {
    let watch_dir = db_path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    // 只关心 db 本体及其 -wal/-journal 伴生文件（写入落这里）；同目录的 settings.json、
    // usage-cache.json 不触发刷新。-shm 刻意排除：它是 WAL 共享内存索引，纯读也会更新其读标记
    // 触碰 mtime，正是 app 自身读库触发 watcher、进而自持刷新的源头（见 run_db_watch_loop）。
    let db_name = db_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "board.db".to_string());
    std::thread::spawn(move || {
        // 首轮建立不算重建：启动路径自带首轮数据加载，无需补发。
        let mut rebuilt = false;
        loop {
            let _ = std::fs::create_dir_all(&watch_dir);
            let (tx, rx) = channel();
            let mut watcher: RecommendedWatcher = match notify::recommended_watcher(tx) {
                Ok(w) => w,
                Err(_) => {
                    std::thread::sleep(WATCH_RETRY);
                    continue;
                }
            };
            if watcher
                .watch(&watch_dir, RecursiveMode::NonRecursive)
                .is_err()
            {
                std::thread::sleep(WATCH_RETRY);
                continue;
            }
            if rebuilt {
                // 重建成功：从上一轮监听死亡那一刻起事件就丢了，死亡到本次重建之间（含固定 5s
                // 睡眠）的最后一次变更可能没有任何事件送达，间隙内的写入要等下一次变更才被
                // 发现，看板定格在旧数据。无条件补发一次让前端重拉。
                emit_board_changed(&app, "watch-rebuild");
            }
            rebuilt = true;
            run_db_watch_loop(&app, &rx, &db_path, &db_name);
            // 返回即监听已死（通道断开或错误事件）→ 稍后重建 watcher。
            std::thread::sleep(WATCH_RETRY);
        }
    });
}

/// db watcher 的事件循环：trailing debounce（收到相关事件后 drain 到 1s 静默再 emit——SQLite 提交
/// 是 db/-wal/-shm 多个事件的爆发，前沿触发会丢掉尾部事件），但设 2s 总上限：statusline/hook 以
/// ~300ms 节奏持续写库、多会话事件流相位交错时可能永无静默间隙，无上限会让 board-changed 饥饿、
/// 贴纸冻结在旧数据，恰恰是多会话高活跃期最需要刷新的时候。
/// 注意这层 debounce 与 emit_board_changed 的全局合流是两回事：这里压的是「一次提交的多文件事件」，
/// 那里压的是「多个源对同一次变更的重复通知」。
/// 返回即表示监听已死（通道断开或收到 notify 错误事件，如目录被删），由调用方重建。
pub(crate) fn run_db_watch_loop(
    app: &tauri::AppHandle,
    rx: &std::sync::mpsc::Receiver<Result<notify::Event, notify::Error>>,
    db_path: &std::path::Path,
    db_name: &str,
) {
    // 持久只读连接：PRAGMA data_version 跨调用比较须用同一连接才有意义。开不出来（库暂不可用）
    // 则 vconn=None → 下面回退为「有相关文件事件即 emit」的旧行为，宁可多刷也不让看板冻结。
    let vconn = Store::open(db_path).ok();
    // 起始基线刻意留空（不预读 data_version）：本函数在 watcher 重建时会被重跑，若此刻预读当前版本，
    // 会把「上一轮退出到本次基线读取之间那次提交」当成已知基线，其排队事件到达时 data_version 等于
    // 基线 → 被误判无变更而丢掉那次刷新。留 None 则首个相关事件必发一次（版本必 != None），既补上
    // 重建间隙的写入、又只多一次无害刷新；此后正常门控，不影响掐断自持循环。
    let mut last_version: Option<i64> = None;
    // e2e 构建：记下各表指纹，每次发事件时把变化的表写进 reason，查「空闲时谁在写库」。
    #[cfg(feature = "e2e")]
    let mut last_fp: Vec<(String, String)> = vconn
        .as_ref()
        .and_then(|s| s.debug_table_fingerprint().ok())
        .unwrap_or_default();
    let is_board = |res: &Result<notify::Event, notify::Error>| -> bool {
        let Ok(ev) = res else { return false };
        ev.paths.iter().any(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                n.strip_prefix(db_name)
                    // -shm（WAL 共享内存索引）排除：纯读也会触碰它，是自持刷新循环的源头。
                    .is_some_and(|rest| {
                        rest.is_empty() || (rest.starts_with('-') && rest != "-shm")
                    })
            })
        })
    };
    let debounce = Duration::from_millis(1000);
    let max_wait = Duration::from_millis(2000);
    loop {
        let Ok(first) = rx.recv() else { return }; // watcher 关闭/内部线程死亡 → 重建
        if first.is_err() {
            return; // notify 错误事件（目录被删等）→ 重建
        }
        let mut relevant = is_board(&first);
        let mut broken = false;
        let deadline = std::time::Instant::now() + max_wait;
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                break; // 事件持续不断也到点先 emit 一次，防饥饿
            }
            match rx.recv_timeout(debounce.min(remaining)) {
                Ok(ev) => {
                    if ev.is_err() {
                        broken = true;
                        break;
                    }
                    relevant = relevant || is_board(&ev);
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    broken = true;
                    break;
                }
            }
        }
        if relevant {
            // 只有 data_version 变了（别的连接真的提交过写入）才通知前端刷新；app 自己读库触碰
            // 文件、WAL checkpoint 等「没有逻辑变更」的空事件一律忽略——这才是掐断
            // read→watcher→refresh→read 自持循环、消除空闲期贴纸抖动的根治点。
            // 无持久连接或读版本失败时保守 emit（回退旧行为），不让看板冻结。
            let changed = match vconn.as_ref().and_then(|s| s.data_version().ok()) {
                Some(cur) => {
                    let c = last_version != Some(cur);
                    last_version = Some(cur);
                    c
                }
                None => true,
            };
            if changed {
                #[cfg(feature = "e2e")]
                {
                    let fp = vconn
                        .as_ref()
                        .and_then(|s| s.debug_table_fingerprint().ok())
                        .unwrap_or_default();
                    let diff: Vec<String> = fp
                        .iter()
                        .filter(|(t, v)| {
                            last_fp.iter().find(|(lt, _)| lt == t).map(|(_, lv)| lv) != Some(v)
                        })
                        .map(|(t, v)| format!("{t}={v}"))
                        .collect();
                    last_fp = fp;
                    // reason 是 &'static str：e2e 构建里泄漏这几十字节换取可读的诊断，生产构建不编译这段。
                    let reason: &'static str =
                        Box::leak(format!("db-watcher [{}]", diff.join(" ")).into_boxed_str());
                    emit_board_changed(app, reason);
                }
                #[cfg(not(feature = "e2e"))]
                emit_board_changed(app, "db-watcher");
            }
        }
        if broken {
            return;
        }
    }
}

// ── transcript 文件监听（C-14：对话页事件驱动刷新）──────────────────────────

/// 对话页 transcript 推送事件名，负载是 [`meowo_protocol::ipc::ChatTranscriptEvent`]。
pub(crate) const CHAT_TRANSCRIPT_EVENT: &str = "chat-transcript";

/// 监听集合的重扫间隔：live 会话生灭后至迟这么久跟上（新会话 transcript 的首写也靠
/// 重扫落入监听；间隙内的内容仍由对话页兜底轮询拿到）。对齐 liveness 的 5s。
const TRANSCRIPT_RESCAN: Duration = Duration::from_secs(5);
/// 事件去抖：agent 流式写盘是字节雨，trailing 静默 300ms 收一批；持续高频写入时
/// 1s 总上限防事件饥饿（与 run_db_watch_loop 同一套论证）。
const TRANSCRIPT_DEBOUNCE: Duration = Duration::from_millis(300);
const TRANSCRIPT_MAX_WAIT: Duration = Duration::from_millis(1000);

/// 当前应监听的 transcript 文件集合：目录 → (文件名 → 会话 id)。按目录聚合是因为
/// notify 以目录为监听单位；同目录的多个会话文件共享一次 watch。
fn desired_transcript_watches(
    store: &Store,
) -> std::collections::HashMap<PathBuf, std::collections::HashMap<String, i64>> {
    let mut desired: std::collections::HashMap<PathBuf, std::collections::HashMap<String, i64>> =
        std::collections::HashMap::new();
    for row in store
        .live_sessions(Some("all"), None, None, None, 1000)
        .unwrap_or_default()
    {
        // 已结束的会话 transcript 不再写入；恢复会把 status 顶回 running，下轮重扫接管。
        if row.session.status == "ended" {
            continue;
        }
        let Some(spec) = crate::agent_transcript(&row.provider).filter(|spec| spec.supports_chat())
        else {
            continue;
        };
        // 内容归对话日志管、定位就是数据库导出的会话（OpenCode、Antigravity 对话会话）：不为它导出。
        if spec.locates_by_export() && crate::session_query::journal_owns(&row.session.cc_session_id) {
            continue;
        }
        let Some(path) =
            spec.resolve_transcript_path(None, row.cwd.as_deref(), &row.session.cc_session_id)
        else {
            continue;
        };
        let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str()))
        else {
            continue;
        };
        desired
            .entry(dir.to_path_buf())
            .or_default()
            .insert(name.to_string(), row.session.id);
    }
    desired
}

/// 监听集合的增量 diff：返回（要卸载的目录，要新挂的目录）。纯函数，便于单测；
/// 存活目录的文件映射由调用方整体替换（同目录内的文件增删不需要 re-watch）。
fn plan_watch_diff(
    current: &std::collections::HashMap<PathBuf, std::collections::HashMap<String, i64>>,
    desired: &std::collections::HashMap<PathBuf, std::collections::HashMap<String, i64>>,
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let unwatch = current
        .keys()
        .filter(|dir| !desired.contains_key(*dir))
        .cloned()
        .collect();
    let watch = desired
        .keys()
        .filter(|dir| !current.contains_key(*dir))
        .cloned()
        .collect();
    (unwatch, watch)
}

/// 把一条 notify 事件映射到受影响的会话 id。纯函数，便于单测。
fn collect_transcript_hits(
    ev: &notify::Event,
    watched: &std::collections::HashMap<PathBuf, std::collections::HashMap<String, i64>>,
    out: &mut HashSet<i64>,
) {
    for path in &ev.paths {
        let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str()))
        else {
            continue;
        };
        if let Some(sid) = watched.get(dir).and_then(|files| files.get(name)) {
            out.insert(*sid);
        }
    }
}

/// 监听所有 live 会话的 transcript 文件，写入时按会话直发 [`CHAT_TRANSCRIPT_EVENT`]
/// （绕过 board 合流：负载按会话区分、消费方只有对话窗，不需要 board-changed 那层
/// 合并）。这是 C-14 的真·push——外部终端会话没有 pty-output，这条是它的实时通道；
/// 对话页的定时轮询自此降级为最终兜底。
///
/// 生命周期纪律与 db watcher 相同：watcher 建立失败/中途死亡都不放弃，稍后重建；
/// 重建间隙漏掉的写入由对话页兜底轮询补回，无需补发。监听集合每 [`TRANSCRIPT_RESCAN`]
/// 随 live 会话重算一次。
pub(crate) fn spawn_transcript_watcher(app: tauri::AppHandle, db_path: PathBuf) {
    std::thread::spawn(move || {
        let mut watched: std::collections::HashMap<
            PathBuf,
            std::collections::HashMap<String, i64>,
        > = std::collections::HashMap::new();
        let mut watcher: Option<RecommendedWatcher> = None;
        let mut rx: Option<std::sync::mpsc::Receiver<Result<notify::Event, notify::Error>>> = None;
        loop {
            if watcher.is_none() {
                let (tx, new_rx) = channel();
                match notify::recommended_watcher(tx) {
                    Ok(w) => {
                        watcher = Some(w);
                        rx = Some(new_rx);
                        watched.clear(); // 旧 watcher 的监听随它一起死了，下面全量重挂
                    }
                    Err(_) => {
                        std::thread::sleep(WATCH_RETRY);
                        continue;
                    }
                }
            }
            // 重算目标集合并增量 apply（watcher 此刻必然 Some，上面刚保证）。
            if let Ok(store) = Store::open(&db_path) {
                let desired = desired_transcript_watches(&store);
                if let Some(w) = watcher.as_mut() {
                    let (to_unwatch, to_watch) = plan_watch_diff(&watched, &desired);
                    for dir in &to_unwatch {
                        let _ = w.unwatch(dir);
                        watched.remove(dir);
                    }
                    for dir in &to_watch {
                        // 挂不上的目录不记入 watched：下轮重扫自动重试。
                        if w.watch(dir, RecursiveMode::NonRecursive).is_ok() {
                            watched
                                .insert(dir.clone(), desired.get(dir).cloned().unwrap_or_default());
                        }
                    }
                    // 存活目录的文件映射整体替换（同目录内文件增删不需要 re-watch）。
                    for (dir, files) in &desired {
                        if watched.contains_key(dir) {
                            watched.insert(dir.clone(), files.clone());
                        }
                    }
                }
            }
            // 收事件直到下一个重扫点。false = 监听已死（通道断开/错误事件）→ 重建。
            let deadline = Instant::now() + TRANSCRIPT_RESCAN;
            let alive = match rx.as_ref() {
                Some(rx) => pump_transcript_events(&app, rx, &watched, deadline),
                None => {
                    std::thread::sleep(TRANSCRIPT_RESCAN);
                    true
                }
            };
            if !alive {
                watcher = None;
                rx = None;
                std::thread::sleep(WATCH_RETRY);
            }
        }
    });
}

/// transcript watcher 的事件泵：收事件到 deadline（重扫点）。相关事件按会话去抖
/// （trailing 静默 / 总上限，论证同 db watcher）后逐会话直发。返回 false = 监听已死。
fn pump_transcript_events(
    app: &tauri::AppHandle,
    rx: &std::sync::mpsc::Receiver<Result<notify::Event, notify::Error>>,
    watched: &std::collections::HashMap<PathBuf, std::collections::HashMap<String, i64>>,
    deadline: Instant,
) -> bool {
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return true;
        }
        let first = match rx.recv_timeout(remaining) {
            Ok(first) => first,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return true,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return false,
        };
        let Ok(first) = first else { return false }; // notify 错误事件（目录被删等）→ 重建
        let mut sids: HashSet<i64> = HashSet::new();
        collect_transcript_hits(&first, watched, &mut sids);
        // trailing 去抖：静默 TRANSCRIPT_DEBOUNCE 收一批，TRANSCRIPT_MAX_WAIT 封顶防饥饿。
        let cap = Instant::now() + TRANSCRIPT_MAX_WAIT;
        let mut broken = false;
        loop {
            let remaining = cap.min(deadline).saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            match rx.recv_timeout(TRANSCRIPT_DEBOUNCE.min(remaining)) {
                Ok(Ok(ev)) => collect_transcript_hits(&ev, watched, &mut sids),
                Ok(Err(_)) => {
                    broken = true;
                    break;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    broken = true;
                    break;
                }
            }
        }
        for sid in sids {
            let _ = app.emit(
                CHAT_TRANSCRIPT_EVENT,
                meowo_protocol::ipc::ChatTranscriptEvent { session_id: sid },
            );
        }
        if broken {
            return false;
        }
    }
}

/// 轮询一次：把「记录了 pid、但该进程已死」的 live 会话收尾为 ended（self-heal），
/// 并返回仍存活的 session id（升序）与本轮收尾的数量。
///
/// 终端被关/被 /clear 打断时 SessionEnd 往往不触发，会话状态会永远卡在 running/waiting；
/// 进程都没了就该收尾。pid 为空的不动（可能是刚启动还没抓到 pid，宁可不臆测）。
/// `agent_pids` 是一次 [`agent_pids_snapshot`] 的结果——调用方整轮共享同一份快照，
/// 避免逐 pid 各扫一遍进程表。
pub(crate) fn reap_and_alive_ids(
    store: &Store,
    agent_pids: &HashSet<i64>,
    now_ms: i64,
) -> (Vec<i64>, usize) {
    const PID_REAP_GRACE_MS: i64 = 10_000;
    let mut alive: Vec<i64> = Vec::new();
    let mut reaped = 0usize;
    for (id, pid, last_event_at) in store.live_session_liveness().unwrap_or_default() {
        match pid {
            Some(p) if p > 0 => {
                if agent_pids.contains(&p) {
                    alive.push(id);
                // 进程快照先于 DB 查询生成；刚启动的进程可能已由 hook 写入 DB、却尚未出现在该快照。
                // 给新事件一个短宽限，下一轮快照即可确认。真正退出的进程最多晚 10s 收尾。
                } else if now_ms.saturating_sub(last_event_at) < PID_REAP_GRACE_MS {
                    alive.push(id);
                } else if store
                    .end_session_if_pid(id, p, last_event_at, now_ms)
                    .unwrap_or(false)
                {
                    reaped += 1; // 进程已死 / pid 被复用 → 收尾
                }
            }
            _ => {} // pid 未知：不臆测，留给 SessionEnd / 同进程新会话驱逐处理
        }
    }
    alive.sort_unstable();
    (alive, reaped)
}

/// 是否应为「当前错误指纹」弹通知：仅当当前有错误且指纹与上次通知过的不同。
/// 同一错误不反复弹；错误消失（cur=None）不弹（清除条目交给调用方）。纯函数，便于单测。
pub(crate) fn should_notify(prev: Option<&str>, cur: Option<&str>) -> bool {
    match cur {
        None => false,
        Some(c) => prev != Some(c),
    }
}

/// 一条会话此刻需要用户关注什么——通知让位阶梯的**唯一**定义。每种关注自带去重指纹：
///
/// - `Error(fp)`：transcript 里的错误，指纹即 TranscriptError.fingerprint（同一错误不反复弹）。
/// - `Pending(kind)`：hook 报的待审批/待回答（存活校正后的 pending_review），指纹即 kind 本身。
/// - `Blocked`：屏幕检测确认 agent 在屏幕上挂着审批/提问 UI 等人——补 hook 的盲区：bash 权限
///   弹窗、AskUserQuestion 之外的 TUI 提问、登录/授权提示等常常没有对应 hook 事件，卡片能靠
///   屏幕检测翻琥珀，通知却一直哑着。指纹恒为 "blocked"。
/// - `Waiting`：回合结束、等你回复（status == waiting），指纹恒为 "waiting"。
///
/// 指纹一律**不掺 last_event_at**：同一次审批/阻塞/等待期间，任何事件时间戳的跳动（迟到的
/// 活动尾巴、跨 provider 接替等）都会让掺了时间戳的指纹漂移，同一件事反复弹。同一件事只发一条，
/// 离开该状态后条目被清掉（见 [`Notified::step`]），下次再进入才重新通知。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Attention<'a> {
    Error(&'a str),
    Pending(&'a str),
    Blocked,
    Waiting,
}

impl<'a> Attention<'a> {
    pub(crate) fn kind(self) -> NotifyKind {
        match self {
            Attention::Error(_) => NotifyKind::Error,
            Attention::Pending(_) => NotifyKind::Pending,
            Attention::Blocked => NotifyKind::Blocked,
            Attention::Waiting => NotifyKind::Waiting,
        }
    }

    /// 去重指纹（规则见类型文档）。
    pub(crate) fn fingerprint(self) -> &'a str {
        match self {
            Attention::Error(fp) | Attention::Pending(fp) => fp,
            Attention::Blocked => "blocked",
            Attention::Waiting => "waiting",
        }
    }
}

/// 「需要关注什么」的单点裁判：让位阶梯 **错误 > 待审批 > 屏幕阻塞 > 等待** 只在这里出现一次，
/// 一次最多一种关注（多条同时成立时只发最高的那条，不重复打扰）。纯函数，便于单测。
///
/// 「等待」让位给屏幕阻塞，与看板 tab_class 一致（屏幕 blocked 优先于 DB 的 waiting）：回合以
/// StopFailure 结束（status=waiting）、屏幕随后挂出登录/授权提示时，原先会同时弹「屏幕阻塞」
/// 和「等待你回复」两条。
///
/// 「等待」同样让位给屏幕确认 working，与看板 tab_class 一致（屏幕 working 优先于 DB 的 waiting）：
/// 库里的 status 靠 hook 事件驱动、天然滞后，用户刚敲回车、agent 已在跑时库里可能还是 waiting；
/// 屏幕确认在跑就不是在等你，看板和托盘都算运行中，通知不能再弹「等待你回复」。
///
/// - `confirmed_screen`：broker 确认的屏幕状态（LiveView::screen，回退结论已剔除）。
/// - `background_busy`：主回合停了但后台子任务还在跑——此时不是「等你」，不发「等待」
///   (原料为 TranscriptInfo::busy_subagents)。后台跑完后 CLI 自动续跑的那一回合结束时才发，
///   一次任务只提醒一次(对照 Kimi:后台工作只在原地留痕,不打断)。
///
/// **有意与看板不同的一格**：只剩后台命令(busy_shells)在跑时，看板 tab_class 算运行中，这里
/// 仍发「等待」。后台命令可能是开着不关的 dev server，压住就再也等不到这条提醒（#263 定的
/// 规则：后台命令计入「后台还在干活」只管显示与 tab 归属，「回合完成」提醒仍只看子代理）。
/// 送进 [`attention`] 的屏幕状态：后台命令在跑时，屏幕「在跑」不作数，按没有屏幕结论处理。
///
/// claude 在只剩后台 shell 时经 OSC 7501 一直自报 working（rules/claude.json 的 notes），只有
/// 屏幕上画出「N shells still running」收尾行才改判 idle；收尾行没画或暂时消失时，屏幕 working
/// 说的是后台命令，不是主回合。拿它压住「等待」，开着 dev server 的会话就再也收不到提醒——
/// 正是 #263 要避免的。阻塞照常认（后台命令不会画授权提示）。
pub(crate) fn screen_for_attention(confirmed_screen: Option<&str>, shells_busy: bool) -> Option<&str> {
    confirmed_screen.filter(|state| !(shells_busy && *state == "working"))
}

pub(crate) fn attention<'a>(
    error_fp: Option<&'a str>,
    pending_review: Option<&'a str>,
    confirmed_screen: Option<&str>,
    status: &str,
    background_busy: bool,
) -> Option<Attention<'a>> {
    if let Some(fp) = error_fp {
        return Some(Attention::Error(fp));
    }
    if let Some(kind) = pending_review {
        return Some(Attention::Pending(kind));
    }
    match confirmed_screen {
        Some("blocked") => return Some(Attention::Blocked),
        Some("working") => return None,
        _ => {}
    }
    (status == "waiting" && !background_busy).then_some(Attention::Waiting)
}

/// 通知循环的四张去重表（cc_session_id → 上次通知过的指纹），按 [`NotifyKind`] 分槽。
#[derive(Default)]
pub(crate) struct Notified {
    tables: [std::collections::HashMap<String, String>; 4],
}

impl Notified {
    const KINDS: [NotifyKind; 4] = [
        NotifyKind::Error,
        NotifyKind::Pending,
        NotifyKind::Blocked,
        NotifyKind::Waiting,
    ];

    fn slot(kind: NotifyKind) -> usize {
        match kind {
            NotifyKind::Error => 0,
            NotifyKind::Pending => 1,
            NotifyKind::Blocked => 2,
            NotifyKind::Waiting => 3,
        }
    }

    #[cfg(test)]
    fn recorded(&self, kind: NotifyKind, sid: &str) -> Option<&str> {
        self.tables[Self::slot(kind)].get(sid).map(String::as_str)
    }

    /// 一条会话一轮的去重推进，返回本轮该不该发（发什么由 `hit` 决定）。
    ///
    /// 命中的种类走 [`should_notify`]（指纹与上次不同才发）；其余三种清掉条目——离开该状态，
    /// 下次再进入时 prev 为空，照常重新通知。种类差异挂在种类上：
    /// - 首轮（`seeded = false`）只播种不发；错误/等待首轮写指纹（旧闻不炸），待审批/屏幕阻塞
    ///   首轮**不写**（[`NotifyKind::seeds_on_first_round`]）。
    /// - 前台看过的回复也要记录，否则切走后同一轮会再次触发通知和未读点。
    #[cfg(test)]
    pub(crate) fn step(
        &mut self,
        sid: &str,
        hit: Option<Attention<'_>>,
        viewing: bool,
        seeded: bool,
    ) -> bool {
        self.step_with(sid, hit, false, viewing, seeded)
    }

    /// 同 [`Notified::step`]，多一个 `waiting_underneath`：屏幕结论压住的底下是否仍在等你
    /// （status=waiting 且后台不忙）。屏幕阻塞或屏幕确认 working（`hit` 为空）只是让等待
    /// **暂时不发**，不是离开等待：
    /// - 等待条目保留——之前已提醒过的那次等待，屏幕回到空闲后不再重复弹（屏幕在 working 与
    ///   idle 之间来回跳时不会反复提醒）。经 UserPromptSubmit 开的新回合，hook 会把 status 改成
    ///   running，底下不再是等待，条目照常清掉。不经这个 hook 的续跑回合（后台任务回来自动续跑、
    ///   kimi 排队消息）status 一直是 waiting，分不清「屏幕来回跳」和「新回合」，回合结束不再
    ///   补提醒——与改动前「屏幕在跑也一直挂着等待」时一样，不更差；
    /// - 首轮也给等待播种——启动时已是「等待 + 阻塞」的会话，阻塞解除后不补发旧闻。
    ///
    /// 阻塞与等待落在同一轮、等待从没发过时，阻塞解除后仍会补一条「等待你回复」。
    pub(crate) fn step_with(
        &mut self,
        sid: &str,
        hit: Option<Attention<'_>>,
        waiting_underneath: bool,
        viewing: bool,
        seeded: bool,
    ) -> bool {
        let hit_kind = hit.map(Attention::kind);
        let hold_waiting = waiting_underneath && matches!(hit_kind, Some(NotifyKind::Blocked) | None);
        for kind in Self::KINDS {
            if Some(kind) != hit_kind && !(hold_waiting && kind == NotifyKind::Waiting) {
                self.tables[Self::slot(kind)].remove(sid);
            }
        }
        if hold_waiting && !seeded {
            self.tables[Self::slot(NotifyKind::Waiting)]
                .insert(sid.to_string(), Attention::Waiting.fingerprint().to_string());
        }
        let Some(hit) = hit else {
            return false;
        };
        let kind = hit.kind();
        let table = &mut self.tables[Self::slot(kind)];
        let fp = hit.fingerprint();
        let suppressed = suppressed_by_viewing(kind, viewing);
        let fired = seeded && should_notify(table.get(sid).map(String::as_str), Some(fp)) && !suppressed;
        if seeded || kind.seeds_on_first_round() {
            table.insert(sid.to_string(), fp.to_string());
        }
        fired
    }

    /// 通知点击整清了已投递 toast（见 RESET_DECISION_RENOTIFY）：决策类指纹重置，仍在等待
    /// 审批/阻塞的会话下一轮按 prev=None 补发入口。
    fn reset_decisions(&mut self) {
        for kind in Self::KINDS.into_iter().filter(|kind| decision_toast(*kind)) {
            self.tables[Self::slot(kind)].clear();
        }
    }

    /// 清掉本轮彻底消失的会话的残留条目，防止表无限增长。
    fn retain_present(&mut self, present: &HashSet<String>) {
        for table in &mut self.tables {
            table.retain(|sid, _| present.contains(sid));
        }
    }
}

/// 用户此刻是否正盯着这个会话：对话窗**聚焦**，且它正停在该会话上。
/// 两个条件缺一不可——窗口开着但在后台（被别的应用挡住/最小化）时用户看不见，
/// 那正是通知存在的意义。纯函数，便于单测。
pub(crate) fn is_viewing_session(
    chat_focused: bool,
    viewed: &std::collections::HashSet<i64>,
    session_id: i64,
) -> bool {
    chat_focused && viewed.contains(&session_id)
}

/// 通知是否该被「正在看」抑制。**非对称**（herdr 同款纪律）：
///
/// - 「等待你回复」这类**完成信号**在用户正看着时抑制——他就在屏幕前，弹窗只是噪音；
/// - 错误 / 待审批 / 屏幕阻塞这类**要人做决定**的通知**永不抑制**：抑制它等于把
///   需要决策的事悄悄藏起来，而用户可能正看着别的窗口区域、或只是让它开着没在读。
///
/// 判据取通知种类而不是「有没有 pending」，让每个调用点的意图显式可读。
/// 「等待你回复」的正文：agent 以问句收尾时（store 的 set_last_ai_text 会把那句存下来）
/// 在标题下面带上它，不点开就知道它停下来在问什么。普通收尾只写标题，跟以前一样。
pub(crate) fn waiting_body(title: &str, last_ai_text: Option<&str>) -> String {
    match last_ai_text.map(str::trim) {
        Some(text) if text.ends_with('?') || text.ends_with('？') => format!("{title}\n{text}"),
        _ => title.to_string(),
    }
}

/// 「跑完」提醒带上 agent 最后一句话的开头：只看「等待输入 · 项目名」得点进去才知道它做完了什么。
/// 取第一行非空文本、去掉行首的 Markdown 标记（标题 #、列表 - * 等），过长截断。
fn island_preview(last_ai_text: Option<&str>) -> Option<String> {
    const MAX_CHARS: usize = 80;
    let line = last_ai_text?
        .lines()
        .map(|l| strip_emphasis(strip_line_marker(l.trim()).trim()))
        // 只有符号没有字的行（分隔线 `---`、空标题 `##`、孤零零的 `**`）跳过，取下一行。
        .find(|l| l.chars().any(char::is_alphanumeric))?;
    let line = line.as_str();
    if line.chars().count() <= MAX_CHARS {
        Some(line.to_string())
    } else {
        Some(line.chars().take(MAX_CHARS).collect::<String>() + "…")
    }
}

/// 剥掉 Markdown 行首的标题 / 引用 / 列表 / 任务框标记。只认「标记 + 空白」：此前把行首所有
/// `#-*>` 一并剥掉，「**改好了**」剩下「改好了**」、「-1 个失败」丢了负号（审查发现）。
fn strip_line_marker(line: &str) -> &str {
    let mut rest = line;
    loop {
        let trimmed = rest.trim_start();
        let spaced = |s: &str| s.starts_with([' ', '\t']);
        let after = trimmed
            .strip_prefix('>')
            .or_else(|| {
                let hashes = trimmed.len() - trimmed.trim_start_matches('#').len();
                (hashes > 0 && hashes <= 6 && spaced(&trimmed[hashes..]))
                    .then(|| &trimmed[hashes..])
            })
            .or_else(|| {
                ['-', '*', '+']
                    .iter()
                    .find_map(|m| trimmed.strip_prefix(*m).filter(|r| spaced(r)))
            })
            .or_else(|| {
                ["[ ]", "[x]", "[X]"]
                    .iter()
                    .find_map(|m| trimmed.strip_prefix(m).filter(|r| spaced(r)))
            });
        match after {
            Some(next) => rest = next,
            None => return trimmed,
        }
    }
}

/// 去掉成对的加粗记号 `**字**`（中间不含 `*`、不贴空白），岛上只显示文字。只认成对的：
/// `n**2`、`__init__.py` 这类正文里的符号原样保留（做空复现：一律替换会把它们删坏）。
fn strip_emphasis(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(start) = rest.find("**") {
        let inner_from = start + 2;
        let close = rest[inner_from..].find("**").map(|i| inner_from + i);
        match close {
            Some(end)
                if end > inner_from
                    && !rest[inner_from..end].contains('*')
                    && !rest[inner_from..end].starts_with(char::is_whitespace)
                    && !rest[inner_from..end].ends_with(char::is_whitespace) =>
            {
                out.push_str(&rest[..start]);
                out.push_str(&rest[inner_from..end]);
                rest = &rest[end + 2..];
            }
            _ => {
                out.push_str(&rest[..inner_from]);
                rest = &rest[inner_from..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// 灵动岛提醒：只发主窗口。发不出去（窗口未建/已关）静默，系统通知与推送照常。
pub(crate) fn emit_island_alert(
    app: &tauri::AppHandle,
    session_id: i64,
    kind: &str,
    title: &str,
    project: &str,
    detail: Option<String>,
) {
    let _ = app.emit_to(
        "main",
        "island-alert",
        meowo_protocol::ipc::IslandAlertEvent {
            session_id,
            kind: kind.to_string(),
            title: title.to_string(),
            project: project.to_string(),
            detail,
        },
    );
}

pub(crate) fn suppressed_by_viewing(kind: NotifyKind, viewing: bool) -> bool {
    viewing && matches!(kind, NotifyKind::Waiting)
}

/// 通知种类（[`Attention::kind`]）。种类之间的行为差异（被看着时是否抑制、首轮是否播种、
/// 是否决策版）都挂在种类上，通知循环只按种类查，不再四段各写一遍。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum NotifyKind {
    /// 会话出错。
    Error,
    /// hook 报的待审批/待回答（pending_review）。
    Pending,
    /// 屏幕检测到的阻塞（agent 在终端里等人）。
    Blocked,
    /// 回合结束、等你回复。
    Waiting,
}

impl NotifyKind {
    /// 启动首轮（seeded = false）是否把当下的指纹写进去重表（写了 = 当下这件事不再弹）。
    ///
    /// 错误/等待：播种——重启前就有的旧错误、旧等待不在启动时一次性炸出来。
    /// 待审批/屏幕阻塞：**不播种**——这两类指纹不随时间推进，首轮播种即永久静音，而
    /// 「agent 停着等决定」无论新旧都该提醒，留到下一轮（5s 后）按 prev=None 正常触发。
    pub(crate) fn seeds_on_first_round(self) -> bool {
        matches!(self, NotifyKind::Error | NotifyKind::Waiting)
    }
}

/// 审批类通知（待审批/屏幕阻塞）是否要「决策版」：toast 用 Long 时长（~25s，默认 5s 一闪而过，
/// 用户去倒杯水回来就只剩通知中心里一条无按钮条目）+「打开会话」按钮，手机推送加急，通知点击
/// 整清后补发（RESET_DECISION_RENOTIFY）。与 suppressed_by_viewing 的非对称同一论证：这两类是
/// 要人做决定的，做完之前入口不该消失。纯函数，便于单测。toast 的时长/按钮仅 Windows 实现消费
/// （mac-notification-sys 不支持）。
pub(crate) fn decision_toast(kind: NotifyKind) -> bool {
    matches!(kind, NotifyKind::Pending | NotifyKind::Blocked)
}

/// 通知点击会把本应用已投递的 toast 整清（winrt 不支持按 tag 单条移除，macOS 侧
/// removeAllDeliveredNotifications 同样整清），连坐抹掉其它仍挂审批/阻塞会话的入口；
/// 而它们的指纹已写进待审批/屏幕阻塞的去重表，状态不变就不会再弹——入口
/// 永久丢失。点击侧置位，liveness 下一轮消费：清掉决策类去重指纹，仍在等待的会话
/// 按 prev=None 自然补发一条（已解决的走指纹 None 分支自清，不会误弹）。
/// 不做成跨线程共享 map：liveness 线程是 map 的唯一写者，一个 AtomicBool 单次交接足够。
static RESET_DECISION_RENOTIFY: AtomicBool = AtomicBool::new(false);

/// 会话级「未读」（对照 Kimi：回合结束时用户没在看才标未读，打开即清）。只存内存：
/// 它是「这次开着 Meowo 期间错过了什么」，重启后从头算即可，不值一次库迁移。
/// 标记点 = 「等待你回复」那次转换（与通知同一判据，不论通知开关）；清除点 = 用户正在看。
static UNREAD: std::sync::Mutex<std::collections::BTreeSet<i64>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

pub(crate) fn is_unread(session_id: i64) -> bool {
    UNREAD
        .lock()
        .map(|set| set.contains(&session_id))
        .unwrap_or(false)
}

#[tauri::command]
pub(crate) fn mark_session_read(app: tauri::AppHandle, session_id: i64) {
    if UNREAD.lock().is_ok_and(|mut set| set.remove(&session_id)) {
        emit_board_changed(&app, "session-read");
    }
}

fn set_unread(session_id: i64, unread: bool) {
    if let Ok(mut set) = UNREAD.lock() {
        if unread {
            set.insert(session_id);
        } else {
            set.remove(&session_id);
        }
    }
}

/// 外部会话（判据见 session_query::is_external_session）本轮是否不打扰：系统通知、灵动岛、
/// Bark、未读标记、任务栏闪烁、托盘计数全部跳过。设置「外部终端的会话也提醒」打开即恢复旧行为。
///
/// 跳过时**不碰去重指纹**（不写也不清，调用方仍把它记进 present）：托管会话在认领前、
/// 就地重启的几秒里会短暂判成外部，那时写指纹 = 这期间冒出的待交互/审批永久静音，清指纹 =
/// 回到托管后把旧事重弹一遍。不碰的话最坏多弹一条，不会漏（宁可多弹，不可漏掉需关注）。
/// 代价：一直在外部跑的会话被接管、或打开这个开关时，它当下的状态会补弹一次——那正是
/// 「恢复提醒」的那一刻，可接受。
pub(crate) fn quiet_external(external: bool, notify_external_sessions: bool) -> bool {
    external && !notify_external_sessions
}

/// 用户正看着的会话一律清未读，不论它是否还在运行。原先只在扫运行中会话的循环里清，
/// 结束的会话被提前 continue 跳过：会话关了、点进去看过，侧栏蓝点照亮（2026-11-11 实拍）。
fn clear_viewed_unread(chat_focused: bool, viewed: &std::collections::HashSet<i64>) {
    if !chat_focused {
        return;
    }
    for id in viewed {
        set_unread(*id, false);
    }
}

/// 会话结束即清未读：未读是「有新回复等你看」的提醒，会话关了就不再提醒（同一实拍）。
fn clear_unread_on_end(ended: impl IntoIterator<Item = i64>) {
    for id in ended {
        set_unread(id, false);
    }
}

/// 上一轮还活着、这一轮没了的会话里，哪些是真结束了：库里已是 ended，且不在本 GUI 托管的
/// PTY 里（就地重启中、存活检测抖一下的不算）。关面板与清未读共用这一个判据——清未读曾经
/// 只看「掉出 alive」，重启/抖动也会把蓝点误清掉（做空审查 2026-11-11 指出）。
fn truly_ended(
    last: &[i64],
    alive: &[i64],
    pty_live: &std::collections::HashSet<i64>,
    is_ended_in_db: impl Fn(i64) -> bool,
) -> Vec<i64> {
    last.iter()
        .copied()
        .filter(|id| !alive.contains(id) && !pty_live.contains(id) && is_ended_in_db(*id))
        .collect()
}

/// 见 RESET_DECISION_RENOTIFY。仅 Windows/macOS 的通知点击路径调用。
#[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
pub(crate) fn request_decision_renotify() {
    RESET_DECISION_RENOTIFY.store(true, Ordering::Relaxed);
}

/// Windows 托盘 tooltip 文案带本地化字符串：切语言后计数不变时下面的 last_tray 缓存
/// 不会重发，旧语言一直挂到下次计数变化。apply_language 置位，liveness 下一轮强制重发。
#[cfg(target_os = "windows")]
static TRAY_TOOLTIP_DIRTY: AtomicBool = AtomicBool::new(false);

/// 见 TRAY_TOOLTIP_DIRTY。
#[cfg(target_os = "windows")]
pub(crate) fn mark_tray_tooltip_dirty() {
    TRAY_TOOLTIP_DIRTY.store(true, Ordering::Relaxed);
}

/// 弹一条「点击即跳到该会话」的桌面通知。落点按会话归属分流：GUI 托管会话（PTY 由 Meowo
/// 持有，进程组里没有可聚焦的外部终端窗口）→ 打开/聚焦对话窗口并切到该会话；外部终端
/// 会话 → 原来的 focus_session_terminal（它自己 spawn 干净线程做 UIA，不阻塞主线程）。
/// 构建+show 放主线程：winrt toast 的 show() 需在 COM STA 上调用，Tauri 主线程即 STA；
/// on_activated 回调由 OS 经 COM 激活机制投递（与消息泵无关），show() 后 Rust 端 Toast
/// 可安全释放（OS 持有通知引用）。app 仅 Windows。
#[cfg(target_os = "windows")]
// 参数数量超限（11 个）是现有设计需要；重构签名风险大，暂以 allow 豁免。
#[allow(clippy::too_many_arguments)]
pub(crate) fn show_session_notification(
    app: &tauri::AppHandle,
    title: String,
    body: String,
    session_id: i64,
    pid: i64,
    focus_title: String,
    focus_cwd: Option<String>,
    focus_token: Option<String>,
    title_based: bool,
    kind: NotifyKind,
    lang: String,
    sound: bool,
) {
    use tauri_winrt_notification::{Duration as ToastDuration, Toast};
    // 安装版用 bundle identifier（解析到开始菜单快捷方式 → 显示 Meowo+图标 + 点击可激活）；
    // dev 下 AUMID 未注册，退回 PowerShell 的 AUMID 仅保证 toast 能弹出；此时 on_activated 回调
    // 根本不会触发（OS 把激活事件投递给 PowerShell 进程而非本进程），点击跳转只在安装版生效。
    let app_id = if tauri::is_dev() {
        Toast::POWERSHELL_APP_ID.to_string()
    } else {
        app.config().identifier.clone()
    };
    let activate_app_id = app_id.clone();
    let click_app = app.clone();
    let _ = app.run_on_main_thread(move || {
        let mut toast = Toast::new(&app_id).title(&title).text1(&body);
        // 设置里关了「通知提示音」：只静音，通知照弹（None = <audio silent="true"/>）。
        if !sound {
            toast = toast.sound(None);
        }
        // 审批类（待审批/屏幕阻塞）：Long 时长 + 「打开会话」按钮——要人做决定的通知
        // 默认 5s 一闪而过，通知中心里的残留条目又没有入口。按钮与点正文的激活参数
        // 都汇入同一个 on_activated 回调，落点逻辑无需区分。
        if decision_toast(kind) {
            toast = toast
                .duration(ToastDuration::Long)
                .add_button(crate::settings::tr(&lang, "notify.open"), "open-session");
        }
        let _ = toast
            .on_activated(move |_| {
                // 点击后 toast 不会自动从"通知中心"消失（Windows 设计如此），主动清掉本应用
                // 的历史通知。回调线程由 OS 经 COM 投递、已初始化 WinRT，可直接调 History。
                clear_delivered_toasts(&activate_app_id);
                // 整清连坐抹掉其它仍挂审批/阻塞会话的决策版 toast：重置去重指纹，
                // 下一轮 liveness 给仍在等待的会话补发入口（见 RESET_DECISION_RENOTIFY）。
                request_decision_renotify();
                // 托管会话的 PTY 归 Meowo，进程组里没有可见终端窗口，focus_session_terminal
                // 必然落空——点击应该打开对话窗口并落在该会话上（点击是明确意图，切会话正合适）。
                if click_app
                    .state::<crate::AppState>()
                    .ptys
                    .is_managed(session_id)
                {
                    // 2026-11-20 起没有轻量模式（leader 决定），对话窗恒为合法落点，
                    // 原「对话关闭 → 镜像进外部终端」分支删除。
                    crate::window::open_chat_window_detached(click_app.clone(), session_id);
                    return Ok(());
                }
                let title = focus_title.clone();
                let cwd = focus_cwd.clone();
                let token = focus_token.clone();
                let fallback_app = click_app.clone();
                std::thread::spawn(move || {
                    let result = focus_session_terminal(pid, Some(title), cwd, token, title_based);
                    // 定位失败不能静默丢弃返回值：用户点了通知却毫无反应，只会以为通知坏了。
                    // 窗口级聚焦成功（HostFocused）算达成目的；其余分类（不支持的终端/标签
                    // 没找到/无权限/进程已结束）一律回退打开对话窗并落在该会话——它对任何
                    // 会话都存在，进程已结束时还能看到历史与恢复入口。
                    if !matches!(
                        result,
                        crate::terminal::FocusSessionResult::Focused
                            | crate::terminal::FocusSessionResult::HostFocused
                    ) {
                        crate::window::open_chat_window_detached(fallback_app, session_id);
                    }
                });
                Ok(())
            })
            .show();
    });
}

/// 不属于任何会话的系统通知（如后台自动清理了 worktree）：只有标题和正文，点了不跳转。
/// Windows 构建与显示放主线程（同 [`show_session_notification`]）；macOS 借用会话通知的投递，
/// 会话 id 给 0，点击时落空、回退打开对话窗。
pub(crate) fn show_app_notification(app: &tauri::AppHandle, title: String, body: String, sound: bool) {
    #[cfg(target_os = "windows")]
    {
        use tauri_winrt_notification::Toast;
        let app_id = if tauri::is_dev() {
            Toast::POWERSHELL_APP_ID.to_string()
        } else {
            app.config().identifier.clone()
        };
        let _ = app.run_on_main_thread(move || {
            let mut toast = Toast::new(&app_id).title(&title).text1(&body);
            if !sound {
                toast = toast.sound(None);
            }
            let _ = toast.show();
        });
    }
    #[cfg(target_os = "macos")]
    {
        let _ = app;
        crate::macos::notify::post(crate::macos::notify::NotifyJob { title, body, session_id: 0, pid: 0, sound });
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (app, title, body, sound);
    }
}

/// agent 主动提醒（MCP 工具 notify_user，chat_files.rs）：灵动岛 + Bark + 系统通知，三路各自由调用方决定发不发
/// （与上面 liveness 循环同一套：灵动岛与 Bark 只看「正在看」，系统通知另外过按种类的开关）。
/// 需要本人介入时用决策版 toast（长驻 + 打开会话按钮）与 Bark 加急，同待审批。
pub(crate) fn show_agent_notification(
    app: &tauri::AppHandle,
    settings: &crate::settings::Settings,
    session_id: i64,
    level: meowo_agent::images::NotifyLevel,
    message: &str,
    toast: bool,
) -> crate::push::PushOutcome {
    let lang = ui_lang(settings);
    let header = Store::open(crate::db_path())
        .ok()
        .and_then(|store| store.session_header(session_id).ok());
    let cwd = header.as_ref().and_then(|h| h.cwd.clone());
    let project = cwd
        .as_deref()
        .and_then(|dir| std::path::Path::new(dir).file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Meowo".to_string());
    let display_title = header
        .as_ref()
        .and_then(|h| h.title.clone())
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| project.clone());
    let pid = header.as_ref().and_then(|h| h.pid).unwrap_or(0);
    let (kind, toggle) = crate::chat_files::notify_route(level);
    let label = crate::settings::status_word(lang, "notify", level.as_str());
    let title = format!("{project} · {label}");
    emit_island_alert(
        app,
        session_id,
        toggle,
        &display_title,
        &project,
        Some(message.to_string()),
    );
    let pushed = crate::push::push_session(
        settings,
        crate::push::PushMessage {
            title: title.clone(),
            body: message.to_string(),
            session_id,
            urgent: decision_toast(kind),
        },
    );
    if toast {
        show_session_notification(
            app,
            title,
            message.to_string(),
            session_id,
            pid,
            display_title,
            cwd,
            None,
            false,
            kind,
            lang.to_string(),
            settings.notification_sound,
        );
    }
    pushed
}

/// 从"通知中心"移除本应用（按 AUMID）所有已投递的 toast。tauri-winrt-notification 不暴露单条
/// 移除/tag，故只能整体清空——对"会话等待/出错"这类瞬时提醒正合适。失败静默（非安装版 AUMID
/// 未注册时会 Err）。
#[cfg(target_os = "windows")]
fn clear_delivered_toasts(app_id: &str) {
    use windows::core::HSTRING;
    use windows::UI::Notifications::ToastNotificationManager;
    if let Ok(history) = ToastNotificationManager::History() {
        let _ = history.ClearWithId(&HSTRING::from(app_id));
    }
}

/// 启动清场（lib.rs setup 调用）：toast 的 on_activated 是 show 时注册的进程内闭包，
/// 进程退出后通知中心里残留的 Meowo toast 全部变死链接（点了毫无反应）。单实例插件
/// 保证走到启动即旧进程已死，此刻残留的每条都是死的——整清掉，保证用户看到的通知
/// 都可点。仍在等待审批/阻塞的会话无需在这里显式补发：liveness 首轮对决策类指纹
/// 不播种（见 spawn_liveness_watch 文档），第二轮会自然重弹可点的新 toast。
///
/// 为什么不走「点击拉起新进程」：tauri-winrt-notification 0.7 生成的 toast XML 没有
/// launch 属性、也不支持注册跨进程 COM activator——后者要 shortcut 的
/// ToastActivatorCLSID + 进程外 COM 服务器，属打包形态（MSIX/sparse package）变更，
/// 超出代码侧能修的范围。
/// dev 构建跳过：dev 借用 PowerShell 的 AUMID 弹 toast，清场会误伤 PowerShell 自己
/// 的通知历史。
#[cfg(target_os = "windows")]
pub(crate) fn clear_dead_toasts_at_startup(app: &tauri::AppHandle) {
    if tauri::is_dev() {
        return;
    }
    clear_delivered_toasts(&app.config().identifier);
}

#[cfg(target_os = "macos")]
// 参数数量超限（11 个）是现有设计需要；重构签名风险大，暂以 allow 豁免。
#[allow(clippy::too_many_arguments)]
pub(crate) fn show_session_notification(
    _app: &tauri::AppHandle,
    title: String,
    body: String,
    session_id: i64,
    pid: i64,
    _focus_title: String, // macOS 按 pid->tty 定位终端，标题用不上
    _focus_cwd: Option<String>,
    _focus_token: Option<String>,
    _title_based: bool,
    // macOS 通知（macos/notify.rs，UNUserNotificationCenter）只投递标题+正文、无时长/按钮，
    // 决策版 toast 仅 Windows（macOS 点击跳转已有）。
    _kind: NotifyKind,
    _lang: String,
    sound: bool,
) {
    crate::macos::notify::post(crate::macos::notify::NotifyJob {
        title,
        body,
        session_id,
        pid,
        sound,
    });
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
// 参数数量超限（11 个）是现有设计需要；重构签名风险大，暂以 allow 豁免。
#[allow(clippy::too_many_arguments)]
pub(crate) fn show_session_notification(
    _app: &tauri::AppHandle,
    _title: String,
    _body: String,
    _session_id: i64,
    _pid: i64,
    _focus_title: String,
    _focus_cwd: Option<String>,
    _focus_token: Option<String>,
    _title_based: bool,
    _kind: NotifyKind,
    _lang: String,
    _sound: bool,
) {
}

/// 有新的需关注事件且用户不在看任何 Meowo 窗口时,请求任务栏注意力(Informational:
/// 高亮驻留、不无限闪烁)。目标是 chat 窗口——主贴纸 skipTaskbar,闪它是无效操作;
/// chat 窗口不存在(用户只用贴纸+外部终端)时跳过,toast 已覆盖那条路径。
#[cfg(target_os = "windows")]
fn flash_chat_window_if_unfocused(app: &tauri::AppHandle) {
    use tauri::Manager;
    let any_focused = app
        .windows()
        .values()
        .any(|w| w.is_focused().unwrap_or(false));
    if any_focused {
        return;
    }
    if let Some(w) = app.get_window("chat") {
        let _ = w.request_user_attention(Some(tauri::UserAttentionType::Informational));
    }
}

fn reconcile_transcript_completion(
    store: &Store,
    session: &mut meowo_store::LiveSession,
    info: &meowo_agent::TranscriptInfo,
) -> Result<bool, meowo_store::StoreError> {
    let Some(completed_at) = info.completed_at else {
        return Ok(false);
    };
    if session.session.status != "running"
        || !store.reconcile_completed_turn(
            session.session.id,
            session.session.last_event_at,
            completed_at,
            info.preview.as_deref(),
        )?
    {
        return Ok(false);
    }
    session.session = store.get_session(session.session.id)?;
    session.pending_review = None;
    session.current_activity = None;
    if let Some(preview) = &info.preview {
        session.last_ai_text = Some(preview.clone());
    }
    Ok(true)
}

/// 通知循环对一条会话的实时视图——与看板、角标、对话页同一个 [`crate::session_query::live_view`]，
/// 只是原料取自本轮的快照（进程表、托管 PTY、broker 审批、屏幕）。纯函数，便于单测。
///
/// 准入 = `connected`：看板显示在线的会话才扫通知。此前准入只认进程表
/// （`status == "ended" || pid 不在 agent 快照` 就跳过），不认托管 PTY、也没有事件宽限：
/// hook 迟迟不认领 pid 的托管会话（codex）、不记 pid 的基础档托管会话、pid 不在 agent 进程
/// 白名单里的会话，看板上明明在线，四类通知却全静默（P2-15）。
pub(crate) fn notify_view<'a>(
    s: &'a meowo_store::LiveSession,
    alive: &HashSet<i64>,
    pty_live: &HashSet<i64>,
    approvals: &HashSet<i64>,
    screen_states: &std::collections::HashMap<i64, crate::pty::ScreenSight>,
    now: i64,
) -> crate::session_query::LiveView<'a> {
    crate::session_query::live_view(
        crate::session_query::SessionFacts {
            provider: &s.provider,
            status: &s.session.status,
            pid: s.pid,
            last_event_at: s.session.last_event_at,
            pending_review: s.pending_review.as_deref(),
        },
        crate::session_query::LiveFacts {
            alive,
            pty_live: pty_live.contains(&s.session.id),
            broker_holds_approval: approvals.contains(&s.session.id),
            screen: screen_states.get(&s.session.id).copied(),
        },
        now,
    )
}

/// 托盘（Windows 悬浮提示 / macOS 菜单栏徽章）对一条在线会话的归类："waiting" = 需关注，
/// "running" = 运行中，None = 不计。与看板同一裁判 [`crate::session_query::tab_class`]（后台在跑
/// 算运行中、屏幕确认 working 算运行中、屏幕只认确认的 blocked），另加一条：出错恒计入需关注——
/// 看板用错误徽标单独标它，托盘没有别的地方提示。纯函数，便于单测。
///
/// 此前托盘自成一套：status=waiting / 有 pending / 屏幕原始 blocked 就算需关注，不看后台在跑、
/// 不看屏幕确认 working——委派了后台子代理的会话看板算运行中，托盘却数成需关注（P2-15）。
pub(crate) fn tray_class(
    errored: bool,
    connected: bool,
    status: &str,
    pending_review: Option<&str>,
    confirmed_screen: Option<&str>,
    background_busy: bool,
) -> Option<&'static str> {
    if errored && connected {
        return Some("waiting");
    }
    crate::session_query::tab_class(
        connected,
        status,
        pending_review,
        confirmed_screen,
        || background_busy,
    )
}

/// 一条关注通知要落到哪条会话、带什么上下文（四种关注共用）。
struct NotifyTarget<'a> {
    session_id: i64,
    /// 未认领时为 0（点击走对话窗兜底）。
    pid: i64,
    project: &'a str,
    /// 通知正文用，也作点击聚焦时匹配 WT 标签页的标题。
    display_title: &'a str,
    cwd: Option<&'a str>,
    tab_token: Option<&'a str>,
    title_based: bool,
    last_ai_text: Option<&'a str>,
    /// 出错时的错误摘要（Attention::Error 的正文与灵动岛详情）。
    error_label: Option<&'a str>,
}

/// 关注种类的文案与开关键：(灵动岛种类 = 按种类通知开关的键, 标题 i18n key)。
/// 待审批按 pending_review 的 kind 细分；gate 的灵动岛/开关归「提问」。纯函数，便于单测。
pub(crate) fn attention_keys(att: Attention<'_>) -> (&'static str, &'static str) {
    match att {
        Attention::Error(_) => ("error", "notify.error"),
        Attention::Pending("question") => ("question", "notify.pending.question"),
        Attention::Pending("plan") => ("plan", "notify.pending.plan"),
        Attention::Pending("gate") => ("question", "notify.pending.gate"),
        Attention::Pending(_) => ("approval", "notify.pending.approval"),
        Attention::Blocked => ("blocked", "notify.blocked"),
        Attention::Waiting => ("waiting", "notify.waiting"),
    }
}

/// 发一条关注通知：灵动岛 + 手机推送（Bark）+ 系统通知（按种类开关门控）。四种关注共用这一份，
/// 种类差异只在 [`attention_keys`] / [`decision_toast`] / 下面两处 match 里。
fn deliver_attention(
    app: &tauri::AppHandle,
    settings: &crate::settings::Settings,
    lang: &str,
    att: Attention<'_>,
    target: &NotifyTarget<'_>,
) {
    let kind = att.kind();
    let (toggle, title_key) = attention_keys(att);
    // 标题带项目名：多会话并行时通知中心里堆着一排相同的状态标题，必须逐条点开正文才分得清是谁在叫。
    let title = format!("{} · {}", target.project, tr(lang, title_key));
    let body = match att {
        Attention::Error(_) => format!(
            "{} · {}",
            target.display_title,
            target.error_label.unwrap_or_default()
        ),
        Attention::Waiting => waiting_body(target.display_title, target.last_ai_text),
        Attention::Pending(_) | Attention::Blocked => target.display_title.to_string(),
    };
    let detail = match att {
        Attention::Error(_) => target.error_label.map(str::to_string),
        Attention::Waiting => {
            // 「等待你回复」那次转换即标未读（与通知同一判据，不论通知开关）。
            set_unread(target.session_id, true);
            // 排着只含终端项的切换（Kimi「计划：开」等，要对话页停在这个会话上才执行）：
            // 这条提醒改说「打开这个会话后切换到「X」」，不另弹一条（任务
            // 20261114-tui-model-switch 第七轮 R3）。
            crate::session_settings::terminal_reminder(target.session_id, lang)
                .or_else(|| island_preview(target.last_ai_text))
        }
        Attention::Pending(_) | Attention::Blocked => None,
    };
    emit_island_alert(
        app,
        target.session_id,
        toggle,
        target.display_title,
        target.project,
        detail,
    );
    crate::push::push_session(
        settings,
        crate::push::PushMessage {
            title: title.clone(),
            body: body.clone(),
            session_id: target.session_id,
            urgent: decision_toast(kind),
        },
    );
    if notify_kind_enabled(settings, toggle) {
        show_session_notification(
            app,
            title,
            body,
            target.session_id,
            target.pid,
            target.display_title.to_string(),
            target.cwd.map(str::to_string),
            target.tab_token.map(str::to_string),
            target.title_based,
            kind,
            lang.to_string(),
            settings.notification_sound,
        );
    }
}

/// 周期轮询：收尾进程已死或主回合已正式完成的卡住会话；状态变化时发 board-changed。
/// 同时对「连接中」会话做去重桌面通知：出错（优先）或进入待交互时各弹一次。
/// 通知开关（总开关 + 按种类，见 notify_kind_enabled）只门控是否 .show()，去重 map 始终更新，
/// 故中途打开开关不会把积压的旧错误/待交互一次性炸出来。启动首扫**分类播种**：
/// 错误/待交互播种不弹（旧闻不炸）；待审批/屏幕阻塞**不播种**——这两类指纹不随时间
/// 推进，首轮播种即永久静音，而「agent 停着等决定」无论新旧都该提醒，留到第二轮触发。
pub(crate) fn spawn_liveness_watch(
    app: tauri::AppHandle,
    db_path: PathBuf,
    tx_cache: Arc<Mutex<meowo_agent::TranscriptCache>>,
) {
    std::thread::spawn(move || {
        let mut last: Vec<i64> = Vec::new();
        // 四种关注各一张去重表（cc_session_id -> 上次通知过的指纹），推进规则见 Notified::step。
        let mut notified = Notified::default();
        let mut seeded = false;
        // 托盘状态摘要只在 (运行,待交互) 变化时刷新，避免每轮无谓重画/重设提示。
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        let mut last_tray: Option<(usize, usize)> = None;
        loop {
            if let Ok(store) = Store::open(&db_path) {
                // 每轮一份 agent 进程快照（Windows 走 Toolhelp，1-3ms），reap 与下面的
                // 逐会话判活共享；此前这里是 sysinfo 全进程刷新（30-120ms，每 5 秒一次）。
                let agent_pids = agent_pids_snapshot();
                // 阈值与 session_connected 的 RESUME_GRACE_MS 对齐：pid 未知的会话「已连接」显示
                // 在此窗口后回落断开，DB 的 status 也应同时收尾，否则会话会长期卡在错误的 tab 里
                // （见 RESUME_GRACE_MS 文档：kimi 卸载后 resume「终端起来但命令失败」即命中此路径）。
                // 托管 PTY 的会话作排除集传入：codex 这类 hook 迟迟不认领 pid 的会话正被本 GUI
                // 托管着（进程必活），只按 `pid IS NULL` 判孤儿会把它误收尾。这里只借用「托管 PTY
                // 活跃即存活」这一半；收尾（end_orphaned_idle / reap_and_alive_ids）有意用比看板更窄
                // 的口径（只收确证的孤儿），下面的通知准入则与看板同一个 live_view（见 notify_view）。
                // try_state：本线程可能早于 AppState 注册，拿不到就按空集处理（等同旧行为）。
                let mut pty_live = app
                    .try_state::<crate::AppState>()
                    .map(|state| state.ptys.active_session_ids())
                    .unwrap_or_default();
                pty_live.extend(crate::acp::active_session_ids());
                let orphaned = store
                    .end_orphaned_idle(RESUME_GRACE_MS, now_ms(), &pty_live)
                    .unwrap_or(0);
                let (alive, reaped) = reap_and_alive_ids(&store, &agent_pids, now_ms());
                // 会话结束 → 面板里它开的终端和浏览器一起关（用户要求）。托管 PTY 的退出在
                // pty.rs 的 finalize_exit 里已经处理；这里兜住其余结束路径（进程死了由本轮
                // 收尾、外部终端里跑的会话等）：上一轮还活着、这一轮没了、库里已是 ended、
                // 也没被本 GUI 托管着（就地重启中的不算）。
                let ended_now = truly_ended(&last, &alive, &pty_live, |id| {
                    store
                        .get_session(id)
                        .is_ok_and(|session| session.status == "ended")
                });
                for id in &ended_now {
                    crate::browser_agent::close_session_panels(&app, *id);
                }
                clear_unread_on_end(ended_now);
                if alive != last || reaped > 0 || orphaned > 0 {
                    emit_board_changed(&app, "liveness");
                    last = alive;
                }

                // 通知开关 + 语言：每轮读一次（文件读极廉价；设置改动 5s 内生效）。系统通知按种类
                // 判定（notify_kind_enabled = 总开关 && 该种类勾着，二期 #6），种类与灵动岛同一套。
                let settings = load_settings();
                let lang = ui_lang(&settings);
                // 本轮是否有新的需关注事件(与 toast 同一套指纹判定,但不受通知开关门控):
                // 循环末尾据此请求一次任务栏注意力。
                let mut attention_fired = false;

                // 错误 + 待交互通知：仅扫连接中的会话（活跃，数量少）。同时统计菜单栏状态摘要。
                let mut present: HashSet<String> = HashSet::new();
                let (mut tray_running, mut tray_waiting) = (0usize, 0usize);
                // 「待批准」的存活校正快照(经 notify_view → session_query::live_view)。托盘摘要与
                // 待审批通知都读 pending_review,不校正的话:权限早已放行、agent 正跑着长工具,
                // 托盘却一直亮「需关注」——那一位要等 PostToolUse 才清。
                // try_state:本线程可能早于 AppState 注册,拿不到就退回不校正(等同旧行为)。
                let approvals = app
                    .try_state::<crate::AppState>()
                    .map(|state| state.ptys.pending_approval_session_ids())
                    .unwrap_or_default();
                // 托管会话的屏幕检测状态（见 pty.rs ScreenProbe）：hook 覆盖不到的阻塞
                // （bash 权限弹窗等）只能靠它发通知。取不到 AppState 就退回空表 = 不发。
                let screen_states = app
                    .try_state::<crate::AppState>()
                    .map(|state| state.ptys.status_screen_states())
                    .unwrap_or_default();
                // 「用户正在看」的两个分量：对话窗聚焦 + 它停在哪些会话上。
                // 取不到窗口/状态时按「没在看」处理——宁可多弹一条，不可漏掉需关注。
                let chat_focused = app
                    .get_window("chat")
                    .and_then(|window| window.is_focused().ok())
                    .unwrap_or(false);
                let viewed = app
                    .try_state::<crate::AppState>()
                    .map(|state| state.ptys.viewed_session_ids())
                    .unwrap_or_default();
                clear_viewed_unread(chat_focused, &viewed);
                // 通知点击整清了已投递 toast（见 RESET_DECISION_RENOTIFY）：决策类指纹
                // 重置后再扫，仍在等待审批/阻塞的会话本轮按 prev=None 补发入口。
                if RESET_DECISION_RENOTIFY.swap(false, Ordering::Relaxed) {
                    notified.reset_decisions();
                }
                // 外部会话判定的库内原料（「Meowo 拉起」标记），每轮取一次；读失败按空集。
                let launched_ids = store.launched_by_meowo_live_ids().unwrap_or_default();
                for mut s in store
                    .live_sessions(Some("all"), None, None, None, 1000)
                    .unwrap_or_default()
                {
                    // 准入与看板同一裁判（见 notify_view）：看板显示在线的会话才扫，托管 PTY
                    // 活着、pid 尚未认领或不在进程快照里的会话也在内。
                    let view = notify_view(
                        &s,
                        &agent_pids,
                        &pty_live,
                        &approvals,
                        &screen_states,
                        now_ms(),
                    );
                    if !view.connected {
                        continue;
                    }
                    let crate::session_query::LiveView {
                        connected,
                        screen: confirmed_screen,
                        ..
                    } = view;
                    s.pending_review = view.pending_review.map(str::to_string);
                    let sid = s.session.cc_session_id.clone();
                    present.insert(sid.clone()); // 标记本轮已扫描；retain 只清理本轮彻底消失的会话

                    let mut info = agent_transcript(&s.provider)
                        .filter(|spec| spec.supports_analysis())
                        .filter(|spec| !(spec.locates_by_export() && crate::session_query::journal_owns(&sid)))
                        .and_then(|spec| {
                            // 与侧栏/对话窗的分析（session_query::analyze_transcript）走同一个定位入口：
                            // 同一份文件、同一份缓存，出错通知与侧栏状态点不会各读各的。轮询版对
                            // codex / opencode 还带节流（定位要走目录树、要开库导出）。
                            spec.resolve_transcript_path_polled(s.cwd.as_deref(), &sid)
                                .and_then(|p| p.to_str().map(str::to_string))
                                .map(|path| {
                                    // 锁外 IO 版：大文件首读不阻塞 get_live_sessions（见 analyze_shared）。
                                    meowo_agent::TranscriptCache::analyze_shared(
                                        &tx_cache, spec, &path,
                                    )
                                })
                        })
                        .unwrap_or_default();
                    crate::bg_inventory::settle(&mut info, &sid);
                    // 对话界面里 agent 自己开的回合（后台任务完成后自发续跑）没有 prompt 返回可等，
                    // 只能凭 transcript 的回合结束收尾（失败结束的也收）；不看库里状态，库里早已是等待时
                    // 对话页照样卡在「工作中」。
                    crate::acp::settle_agent_turn(&app, s.session.id, &info);
                    if reconcile_transcript_completion(&store, &mut s, &info).unwrap_or(false) {
                        emit_board_changed(&app, "transcript-completed");
                    }
                    // 外部会话不打扰（见 quiet_external）。排在 transcript 收尾校正之后：
                    // 那是改库里的状态，不是打扰，外部会话同样要。外部判定与看板同一组原料
                    // （pid 只看进程表，见 is_external_session）。走到这里的会话都已准入（connected），
                    // 外部判定的「存活」一律按真：靠 120 秒宽限准入、pid 还不在进程表里的会话，只要不归
                    // 本进程托管 / 对话界面 / Meowo 拉起，就该算外部——否则 dev 看安装版托管的会话会
                    // 在宽限期里双份提醒，关了「外部终端的会话也提醒」的外部会话也会被打扰。
                    // dev 与安装版共库：dev 看安装版托管的会话会判成外部、不再提醒——安装版
                    // 自己会提醒，这样正好不出双份。
                    let external = crate::session_query::is_external_session(
                        true,
                        pty_live.contains(&s.session.id),
                        crate::acp::is_active(s.session.id),
                        launched_ids.contains(&s.session.id),
                    );
                    if quiet_external(external, settings.notify_external_sessions) {
                        continue;
                    }
                    // 后台还有活儿在跑（子任务或后台命令）：托盘与看板 tab_class 同一原料。
                    crate::acp::adapter::background_counts(s.session.id)
                        .merge(&mut info.busy_shells, &mut info.busy_subagents);
                    let background_busy = info.background_busy();
                    let meowo_agent::TranscriptInfo {
                        mut title,
                        error,
                        busy_subagents,
                        busy_shells,
                        ..
                    } = info;
                    if !crate::agent_resolves_transcript_title(&s.provider) {
                        title = None;
                    }
                    // 会话标题：通知正文用，也作点击聚焦时匹配 WT 标签页的标题。transcript 标题优先，否则 DB 标题。
                    let display_title = title
                        .filter(|t| !t.trim().is_empty())
                        .unwrap_or_else(|| s.task_title.clone());
                    // 在线不等于 pid 已认领（托管 PTY / 事件宽限）：未认领时传 0，点击走对话窗兜底。
                    let pid = s.pid.unwrap_or(0);
                    // 该 agent 是否把任务标题写进 WT 标签：决定通知点击是按标题切标签还是窗口级定位。
                    let title_based = meowo_agent::resolve(Some(&s.provider))
                        .is_some_and(|a| a.sets_terminal_tab_title());
                    // 仅对确实由 reporter 写 token 的 agent 使用 sid8；其它 agent 盲匹配会有误命中风险。
                    let tab_token = meowo_agent::resolve(Some(&s.provider))
                        .filter(|a| a.writes_tab_token())
                        .map(|_| meowo_reporter::tabtitle::short_sid(&s.session.cc_session_id))
                        .filter(|t| !t.is_empty());

                    // 菜单栏摘要计数与看板同一裁判（tray_class → tab_class）：需关注(●) = 出错或
                    // 看板归「待交互」，运行中(○) = 看板归「运行中」；在线空闲不计入。
                    match tray_class(
                        error.is_some(),
                        connected,
                        &s.session.status,
                        s.pending_review.as_deref(),
                        confirmed_screen,
                        background_busy,
                    ) {
                        Some("waiting") => tray_waiting += 1,
                        Some("running") => tray_running += 1,
                        _ => {}
                    }

                    // 本轮该会话是否正被用户注视（对话窗聚焦且停在它上面）。四类通知
                    // 都过同一个 suppressed_by_viewing 判定（在 Notified::step 里）：种类不同
                    // 结论不同（只有「等待你回复」会被抑制），将来加新通知种类时必须显式表态。
                    let viewing = is_viewing_session(chat_focused, &viewed, s.session.id);
                    if viewing {
                        set_unread(s.session.id, false);
                    }

                    // 需要关注什么：让位阶梯只在 attention 里（错误 > 待审批 > 屏幕阻塞 > 等待），
                    // 一次最多一种；去重表按结果统一推进。
                    let hit = attention(
                        error.as_ref().map(|e| e.fingerprint.as_str()),
                        s.pending_review.as_deref(),
                        screen_for_attention(confirmed_screen, busy_shells > 0),
                        &s.session.status,
                        busy_subagents > 0,
                    );
                    // 通知开关只门控 toast（在 deliver_attention 里），去重表始终推进：中途打开
                    // 开关不会把积压的旧事一次性炸出来。被「正在看」抑制的不发，任务栏注意力
                    // 随之跳过：闪一个已在前台的窗口毫无意义。
                    // step 无论命中与否都要跑：没命中的种类要清条目。
                    // 「底下仍在等」：不看屏幕，只看库里的 status 与子代理。屏幕阻塞或屏幕确认 working
                    // 压住等待时，step_with 据此保留等待条目，屏幕回到空闲不重复提醒。
                    let waiting_underneath =
                        attention(None, None, None, &s.session.status, busy_subagents > 0)
                            == Some(Attention::Waiting);
                    let fired = notified.step_with(&sid, hit, waiting_underneath, viewing, seeded);
                    if let Some(att) = hit.filter(|_| fired) {
                        attention_fired = true;
                        deliver_attention(
                            &app,
                            &settings,
                            lang,
                            att,
                            &NotifyTarget {
                                session_id: s.session.id,
                                pid,
                                project: &s.project_name,
                                display_title: &display_title,
                                cwd: s.cwd.as_deref(),
                                tab_token: tab_token.as_deref(),
                                title_based,
                                last_ai_text: s.last_ai_text.as_deref(),
                                error_label: error.as_ref().map(|e| e.label.as_str()),
                            },
                        );
                    }
                }
                // 清掉本轮彻底消失（已结束/超出 1000 条上限，见上方 live_sessions 查询）的残留条目，防止 map 无限增长。
                // 边缘情况：会话彻底消失后又带着完全相同的未解决错误/待交互重新出现，会再弹一次——可接受。
                notified.retain_present(&present);
                seeded = true;

                // 任务栏注意力:本轮有任何新的需关注事件就闪一次(每轮最多一次)。toast 会自己
                // 消失,任务栏高亮驻留到用户点开——这是「应用在后台时无感知」的补位信号。
                // 仅 Windows:macOS 已有菜单栏徽章承担同一职责,dock 弹跳过于喧闹。
                #[cfg(target_os = "windows")]
                if attention_fired && settings.attention_flash_enabled {
                    flash_chat_window_if_unfocused(&app);
                }
                #[cfg(not(target_os = "windows"))]
                let _ = attention_fired;

                // macOS：把连接中会话的状态摘要画成菜单栏彩色徽章（一眼可见，弥补无吸边缩略条）。
                #[cfg(target_os = "macos")]
                if last_tray != Some((tray_running, tray_waiting)) {
                    crate::macos::menubar::update_tray_status(&app, tray_running, tray_waiting);
                    last_tray = Some((tray_running, tray_waiting));
                }
                // Windows：把摘要写到托盘悬浮提示，鼠标移到托盘一眼可见，不必打开窗口。
                // 图标本身不做角标——数字徽章/圆点两轮迭代都被实拍否掉，回到发布版原样。
                #[cfg(target_os = "windows")]
                {
                    // 切语言后 apply_language 置位 dirty：tooltip 含本地化文案，
                    // 计数不变也得强制重发一次（见 TRAY_TOOLTIP_DIRTY）。
                    let dirty = TRAY_TOOLTIP_DIRTY.swap(false, Ordering::Relaxed);
                    if dirty || last_tray != Some((tray_running, tray_waiting)) {
                        update_tray_tooltip(&app, tray_running, tray_waiting, lang);
                        last_tray = Some((tray_running, tray_waiting));
                    }
                }
                #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                let _ = (tray_running, tray_waiting);
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    });
}

/// 首次启动：~/.meowo/imported.json 不存在时，后台导入近 7 天历史会话并写标记文件。
/// 出错仅静默（下次启动重试），绝不阻塞窗口创建。
pub(crate) fn spawn_first_import(app: tauri::AppHandle, db_path: PathBuf) {
    std::thread::spawn(move || {
        let Some(dir) = db_path.parent().map(|p| p.to_path_buf()) else {
            return;
        };
        let marker = dir.join("imported.json");
        if marker.exists() {
            return; // 已导入过，跳过
        }
        let store = match Store::open(&db_path) {
            Ok(s) => s,
            Err(_) => return,
        };
        let now = now_ms();
        if let Ok(count) = meowo_reporter::import::import_recent(
            &store,
            now,
            meowo_reporter::import::ImportOpts::default(),
        ) {
            let body = format!("{{\"imported\":{count},\"at\":{now}}}");
            let _ = std::fs::write(&marker, body);
            if count > 0 {
                emit_board_changed(&app, "first-import");
            }
        }
    });
}

/// 首启历史导入的一次性提示（S-12）：导入结果存在、条数 > 0、且尚未提示过时返回条数，
/// 并落 `import-noticed.json` 标记——只提示一次。noticed 标记写失败也照常返回：
/// 最坏是下次启动多提示一次，比「该提示却没提示」好。
pub(crate) fn take_first_import_notice(dir: &Path) -> Option<u32> {
    let noticed = dir.join("import-noticed.json");
    if noticed.exists() {
        return None;
    }
    let body = std::fs::read_to_string(dir.join("imported.json")).ok()?;
    let count = serde_json::from_str::<serde_json::Value>(&body)
        .ok()?
        .get("imported")?
        .as_u64()?;
    if count == 0 {
        return None;
    }
    let _ = std::fs::write(&noticed, &body);
    Some(count as u32)
}

#[cfg(test)]
mod attention_tests {
    use super::{attention, attention_keys, screen_for_attention, tray_class, Attention, NotifyKind, Notified};
    use crate::session_query::tab_class;

    const ERRORS: [Option<&str>; 2] = [None, Some("err-fp")];
    const PENDINGS: [Option<&str>; 5] = [None, Some("approval"), Some("question"), Some("plan"), Some("gate")];
    const SCREENS: [Option<&str>; 4] = [None, Some("working"), Some("blocked"), Some("idle")];
    const STATUSES: [&str; 3] = ["running", "waiting", "idle"];

    /// N1：让位阶梯只在 attention 里。全组合（错误×待审批×屏幕×status×后台）逐一断言：
    /// 一次最多一种关注，且是成立者中优先级最高的那个（错误 > 待审批 > 屏幕阻塞 > 等待）。
    #[test]
    fn attention_ladder_full_combination_table() {
        let mut seen = 0;
        for error in ERRORS {
            for pending in PENDINGS {
                for screen in SCREENS {
                    for status in STATUSES {
                        for busy in [false, true] {
                            seen += 1;
                            let got = attention(error, pending, screen, status, busy);
                            // 各档「此刻成立」的判据，按优先级排好；结果必须是第一个成立的。
                            let holds = [
                                error.map(Attention::Error),
                                pending.map(Attention::Pending),
                                (screen == Some("blocked")).then_some(Attention::Blocked),
                                (status == "waiting" && !busy && screen != Some("working"))
                                    .then_some(Attention::Waiting),
                            ];
                            let want = holds.into_iter().flatten().next();
                            let case = format!("{error:?} {pending:?} {screen:?} {status} busy={busy}");
                            assert_eq!(got, want, "{case}");
                            // 指纹与种类一一对应、恒非空。
                            if let Some(att) = got {
                                assert!(!att.fingerprint().is_empty(), "{case}");
                            }
                            // 屏幕阻塞时永远不发「等待你回复」（与看板 tab_class 的 blocked 优先一致）。
                            if screen == Some("blocked") {
                                assert_ne!(got, Some(Attention::Waiting), "{case}");
                            }
                            // 屏幕确认 working 时也永远不发「等待你回复」（看板 tab_class 算运行中）。
                            if screen == Some("working") {
                                assert_ne!(got, Some(Attention::Waiting), "{case}");
                            }
                            // 发「等待」的每一格，看板都归「待交互」（busy 是子代理在跑，tab_class 的
                            // 后台原料至少包含它）。反过来不成立：只剩后台命令时看板算运行中而这里仍发
                            // 等待，见 shell_only_background_still_notifies_waiting。
                            if got == Some(Attention::Waiting) {
                                assert_eq!(tab_class(true, status, pending, screen, || busy), Some("waiting"), "{case}");
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(seen, 2 * 5 * 4 * 3 * 2);
    }

    /// 钉住 P2-15 的缺陷一：回合以 StopFailure 结束（status=waiting）、屏幕随后挂出登录/授权提示，
    /// 原先「屏幕阻塞」和「等待你回复」同轮各弹一条；现在只发 Blocked。
    #[test]
    fn blocked_screen_outranks_waiting_status() {
        assert_eq!(
            attention(None, None, Some("blocked"), "waiting", false),
            Some(Attention::Blocked)
        );
        let mut notified = Notified::default();
        // 第二轮起（seeded）：只有 Blocked 发、只有 Blocked 记指纹。
        assert!(notified.step("s", attention(None, None, Some("blocked"), "waiting", false), false, true));
        assert_eq!(notified.recorded(NotifyKind::Blocked, "s"), Some("blocked"));
        assert_eq!(notified.recorded(NotifyKind::Waiting, "s"), None);
        // 同一次阻塞不重复弹。
        assert!(!notified.step("s", attention(None, None, Some("blocked"), "waiting", false), false, true));
        // 阻塞解除、仍在等你：这才发「等待你回复」，阻塞条目清掉（下次再阻塞重新通知）。
        assert!(notified.step("s", attention(None, None, Some("idle"), "waiting", false), false, true));
        assert_eq!(notified.recorded(NotifyKind::Blocked, "s"), None);
    }

    /// 阻塞只是暂时压住等待：阻塞前已提醒过的那次等待，阻塞解除后不再弹；启动时已是
    /// 「等待 + 阻塞」的会话首轮给等待播种，阻塞解除后不补旧闻。
    #[test]
    fn blocked_holds_the_waiting_record_underneath() {
        let blocked = || attention(None, None, Some("blocked"), "waiting", false);
        let idle = || attention(None, None, Some("idle"), "waiting", false);
        // 等待 → 阻塞 → 解除：只弹等待、阻塞两条。
        let mut notified = Notified::default();
        assert!(notified.step_with("s", idle(), true, false, true));
        assert!(notified.step_with("s", blocked(), true, false, true));
        assert_eq!(notified.recorded(NotifyKind::Waiting, "s"), Some("waiting"));
        assert!(!notified.step_with("s", idle(), true, false, true), "同一次等待不重复弹");
        // 首轮就是「等待 + 阻塞」：首轮不发、给等待播种；之后阻塞照常发，解除后不补等待。
        let mut notified = Notified::default();
        assert!(!notified.step_with("s", blocked(), true, false, false));
        assert_eq!(notified.recorded(NotifyKind::Waiting, "s"), Some("waiting"));
        assert!(notified.step_with("s", blocked(), true, false, true));
        assert!(!notified.step_with("s", idle(), true, false, true));
        // 阻塞底下不在等（status=running）：等待条目照常清掉。
        let mut notified = Notified::default();
        assert!(notified.step_with("s", idle(), true, false, true));
        assert!(notified.step_with("s", blocked(), false, false, true));
        assert_eq!(notified.recorded(NotifyKind::Waiting, "s"), None);
    }

    /// 屏幕确认 working 压住的等待同样只是暂停：屏幕在 working 与 idle 之间来回跳，同一次等待
    /// 只提醒一次；status 变成 running（新回合）后条目清掉，回合结束照常再提醒。
    #[test]
    fn working_screen_holds_the_waiting_record_underneath() {
        let working = || attention(None, None, Some("working"), "waiting", false);
        let idle = || attention(None, None, Some("idle"), "waiting", false);
        assert_eq!(working(), None);
        let mut notified = Notified::default();
        assert!(notified.step_with("s", idle(), true, false, true));
        assert!(!notified.step_with("s", working(), true, false, true));
        assert_eq!(notified.recorded(NotifyKind::Waiting, "s"), Some("waiting"));
        assert!(!notified.step_with("s", idle(), true, false, true), "屏幕来回跳不重复弹");
        // 新回合：status=running，底下不在等，条目清掉；回合结束再提醒。
        let running = attention(None, None, Some("working"), "running", false);
        assert!(!notified.step_with("s", running, false, false, true));
        assert_eq!(notified.recorded(NotifyKind::Waiting, "s"), None);
        assert!(notified.step_with("s", idle(), true, false, true));
    }

    /// 首轮播种挂在种类上：错误/等待首轮写指纹不发（旧闻不炸），待审批/屏幕阻塞首轮不写，
    /// 第二轮按 prev=None 照常发。
    #[test]
    fn first_round_seeding_is_per_kind() {
        for (hit, seeds) in [
            (Attention::Error("e"), true),
            (Attention::Waiting, true),
            (Attention::Pending("approval"), false),
            (Attention::Blocked, false),
        ] {
            assert_eq!(hit.kind().seeds_on_first_round(), seeds, "{hit:?}");
            let mut notified = Notified::default();
            assert!(!notified.step("s", Some(hit), false, false), "首轮从不发：{hit:?}");
            assert_eq!(notified.recorded(hit.kind(), "s").is_some(), seeds, "{hit:?}");
            // 第二轮：播种过的不发，没播种的发。
            assert_eq!(notified.step("s", Some(hit), false, true), !seeds, "{hit:?}");
            // 之后同一件事都不再发。
            assert!(!notified.step("s", Some(hit), false, true), "{hit:?}");
        }
    }

    #[test]
    fn viewed_completion_stays_read_until_next_turn() {
        let mut notified = Notified::default();
        assert!(!notified.step("s", Some(Attention::Waiting), true, true));
        assert!(!notified.step("s", Some(Attention::Waiting), false, true));
        assert!(!notified.step("s", None, false, true));
        assert!(notified.step("s", Some(Attention::Waiting), false, true));
        for hit in [Attention::Error("e"), Attention::Pending("approval"), Attention::Blocked] {
            let mut notified = Notified::default();
            assert!(notified.step("s", Some(hit), true, true), "{hit:?}");
        }
    }

    /// 去重表按结果统一推进：命中种类之外的条目清掉，没有关注就全清；换了指纹（新错误、
    /// 新的审批种类）重新发；通知点击整清只重置决策类。
    #[test]
    fn step_clears_other_kinds_and_reset_only_touches_decisions() {
        let mut notified = Notified::default();
        assert!(notified.step("s", Some(Attention::Error("e1")), false, true));
        assert!(notified.step("s", Some(Attention::Error("e2")), false, true), "新错误");
        assert!(notified.step("s", Some(Attention::Pending("approval")), false, true));
        assert_eq!(notified.recorded(NotifyKind::Error, "s"), None, "错误消失即清");
        assert!(notified.step("s", Some(Attention::Pending("question")), false, true), "新的审批种类");
        assert!(!notified.step("s", None, false, true));
        assert_eq!(notified.recorded(NotifyKind::Pending, "s"), None);

        let mut notified = Notified::default();
        notified.step("a", Some(Attention::Error("e")), false, true);
        notified.step("b", Some(Attention::Pending("approval")), false, true);
        notified.step("c", Some(Attention::Blocked), false, true);
        notified.step("d", Some(Attention::Waiting), false, true);
        notified.reset_decisions();
        assert_eq!(notified.recorded(NotifyKind::Error, "a"), Some("e"));
        assert_eq!(notified.recorded(NotifyKind::Pending, "b"), None);
        assert_eq!(notified.recorded(NotifyKind::Blocked, "c"), None);
        assert_eq!(notified.recorded(NotifyKind::Waiting, "d"), Some("waiting"));
        // 仍在等待审批/阻塞的会话下一轮按 prev=None 补发入口。
        assert!(notified.step("b", Some(Attention::Pending("approval")), false, true));
        let present: std::collections::HashSet<String> = ["a".to_string()].into_iter().collect();
        notified.retain_present(&present);
        assert_eq!(notified.recorded(NotifyKind::Waiting, "d"), None);
        assert_eq!(notified.recorded(NotifyKind::Error, "a"), Some("e"));
    }

    /// 文案 key 与按种类开关的键挂在关注种类上（与收敛前四段里的写法逐一对应）。
    #[test]
    fn attention_keys_match_previous_copy() {
        assert_eq!(attention_keys(Attention::Error("e")), ("error", "notify.error"));
        assert_eq!(attention_keys(Attention::Pending("question")), ("question", "notify.pending.question"));
        assert_eq!(attention_keys(Attention::Pending("plan")), ("plan", "notify.pending.plan"));
        assert_eq!(attention_keys(Attention::Pending("gate")), ("question", "notify.pending.gate"));
        assert_eq!(attention_keys(Attention::Pending("approval")), ("approval", "notify.pending.approval"));
        assert_eq!(attention_keys(Attention::Blocked), ("blocked", "notify.blocked"));
        assert_eq!(attention_keys(Attention::Waiting), ("waiting", "notify.waiting"));
    }

    /// N2：托盘与看板同一裁判。没出错时托盘归类逐组合等于 tab_class；出错恒计入需关注。
    #[test]
    fn tray_matches_board_tab_class() {
        for connected in [true, false] {
            for pending in PENDINGS {
                for screen in SCREENS {
                    for status in ["running", "waiting", "idle", "ended"] {
                        for busy in [false, true] {
                            let case = format!("{connected} {pending:?} {screen:?} {status} busy={busy}");
                            assert_eq!(
                                tray_class(false, connected, status, pending, screen, busy),
                                tab_class(connected, status, pending, screen, || busy),
                                "{case}"
                            );
                            let errored = tray_class(true, connected, status, pending, screen, busy);
                            assert_eq!(errored, connected.then_some("waiting"), "{case}");
                        }
                    }
                }
            }
        }
    }

    /// 原先托盘与看板打架的两种情形：后台还在跑、屏幕确认 working。看板算运行中，托盘原先
    /// 数成需关注（status=waiting 就算）。
    #[test]
    fn tray_counts_background_and_confirmed_working_as_running() {
        // 主回合停了（waiting）但后台子代理在跑。
        assert_eq!(tray_class(false, true, "waiting", None, None, true), Some("running"));
        assert_eq!(tray_class(false, true, "waiting", None, Some("idle"), true), Some("running"));
        // DB 还是 waiting，屏幕已确认在跑（用户刚敲了回车）。
        assert_eq!(tray_class(false, true, "waiting", None, Some("working"), false), Some("running"));
        // 真在等你的仍计入需关注。
        assert_eq!(tray_class(false, true, "waiting", None, None, false), Some("waiting"));
        assert_eq!(tray_class(false, true, "running", None, Some("blocked"), true), Some("waiting"));
        // 出错恒计入需关注，后台再忙也一样。
        assert_eq!(tray_class(true, true, "running", None, Some("working"), true), Some("waiting"));
    }

    /// 钉住：DB 还是 waiting、屏幕已确认 working（用户刚敲了回车，hook 还没把状态改回 running）。
    /// 看板与托盘都算运行中，通知原先仍弹「等待你回复」；现在不发，也不算「阻塞底下仍在等」。
    #[test]
    fn confirmed_working_screen_suppresses_waiting() {
        assert_eq!(attention(None, None, Some("working"), "waiting", false), None);
        assert_eq!(tab_class(true, "waiting", None, Some("working"), || false), Some("running"));
        assert_eq!(tray_class(false, true, "waiting", None, Some("working"), false), Some("running"));
        // 优先级不变：错误、待审批照样压过屏幕 working。
        assert_eq!(attention(Some("e"), None, Some("working"), "waiting", false), Some(Attention::Error("e")));
        assert_eq!(
            attention(None, Some("approval"), Some("working"), "waiting", false),
            Some(Attention::Pending("approval"))
        );
        // 去重表在这一格的行为（保留等待记录）见 working_screen_holds_the_waiting_record_underneath。
    }

    /// 有意保留的差异（#263 定的规则）：只剩后台命令（busy_shells）在跑、没有子代理时，看板与托盘
    /// 算运行中，通知仍发「等待你回复」——后台命令可能是开着不关的 dev server，压住就再也等不到提醒。
    /// 通知循环给 attention 传的是 busy_subagents > 0，给看板/托盘传的是 background_busy()（含命令）。
    #[test]
    fn shell_only_background_still_notifies_waiting() {
        let (busy_subagents, background_busy) = (0u32, true);
        assert_eq!(
            attention(None, None, None, "waiting", busy_subagents > 0),
            Some(Attention::Waiting)
        );
        assert_eq!(tab_class(true, "waiting", None, None, || background_busy), Some("running"));
        assert_eq!(tray_class(false, true, "waiting", None, None, background_busy), Some("running"));
        // claude 只剩后台 shell 时自报 working：屏幕 working 不作数，照样提醒等待。
        let screen = screen_for_attention(Some("working"), true);
        assert_eq!(screen, None);
        assert_eq!(attention(None, None, screen, "waiting", busy_subagents > 0), Some(Attention::Waiting));
        // 没有后台命令时屏幕 working 照常压住等待；阻塞不受后台命令影响。
        assert_eq!(screen_for_attention(Some("working"), false), Some("working"));
        assert_eq!(screen_for_attention(Some("blocked"), true), Some("blocked"));
        assert_eq!(screen_for_attention(Some("idle"), true), Some("idle"));
    }
}

#[cfg(test)]
mod notify_admission_tests {
    use super::notify_view;
    use std::collections::{HashMap, HashSet};

    const NOW: i64 = 1_800_000_000_000;

    fn session(status: &str, pid: Option<i64>, last_event_at: i64) -> meowo_store::LiveSession {
        let store = meowo_store::Store::open_in_memory().unwrap();
        let project = store.upsert_project_by_root("/p", "p", 1).unwrap();
        store.start_session(project, "admission", 1).unwrap();
        let mut s = store.live_sessions(Some("all"), None, None, None, 10).unwrap().remove(0);
        s.session.status = status.to_string();
        s.pid = pid;
        s.session.last_event_at = last_event_at;
        s
    }

    fn admitted(s: &meowo_store::LiveSession, alive: &[i64], pty_live: &[i64]) -> bool {
        let alive: HashSet<i64> = alive.iter().copied().collect();
        let pty_live: HashSet<i64> = pty_live.iter().copied().collect();
        notify_view(s, &alive, &pty_live, &HashSet::new(), &HashMap::new(), NOW).connected
    }

    /// 通知循环准入与看板同一裁判（live_view 的 connected）。原先只认进程表：托管 PTY 活着、
    /// pid 未认领或不在 agent 快照里的会话看板显示在线，四类通知却全静默（P2-15）。
    #[test]
    fn managed_pty_alive_is_admitted_even_without_a_snapshot_pid() {
        let stale = NOW - crate::session_query::RESUME_GRACE_MS - 1;
        // pid 未认领（codex 迟迟不认领 / 基础档不记 pid），事件早已过宽限：只有托管 PTY 作证。
        let unclaimed = session("waiting", None, stale);
        assert!(admitted(&unclaimed, &[], &[unclaimed.session.id]));
        // pid 已认领但不在进程快照（不在 agent 进程白名单里）。
        let off_list = session("running", Some(4242), stale);
        assert!(admitted(&off_list, &[], &[off_list.session.id]));
        // 没有托管 PTY 作证就按看板规则：宽限过了即不在线。
        assert!(!admitted(&unclaimed, &[], &[]));
        assert!(!admitted(&off_list, &[], &[]));
        // 进程表命中照旧准入。
        assert!(admitted(&off_list, &[4242], &[]));
    }

    #[test]
    fn ended_session_without_live_evidence_is_not_admitted() {
        // ended 只让位于实证存活；刚结束的会话天然在事件宽限内，宽限不适用。
        let ended = session("ended", Some(4242), NOW);
        assert!(!admitted(&ended, &[], &[]));
        // 恢复窗口：库里还挂着旧 ended，托管 PTY 已在跑 → 与看板一样算在线。
        assert!(admitted(&ended, &[], &[ended.session.id]));
    }
}

#[cfg(test)]
mod completion_reconciliation_tests {
    use super::*;

    fn running(store: &Store, at: i64) -> meowo_store::LiveSession {
        let project = store.upsert_project_by_root("/p", "p", at).unwrap();
        let (sid, _) = store.start_session(project, "kimi-completion", at).unwrap();
        store.set_current_activity(sid, "NotifyUser", at).unwrap();
        store.live_sessions(Some("all"), None, None, None, 10).unwrap().remove(0)
    }

    #[test]
    fn missing_stop_is_recovered_from_wire_without_settling_the_next_turn() {
        let store = Store::open_in_memory().unwrap();
        let mut session = running(&store, 1794802674814);
        let spec = agent_transcript("kimi").unwrap();
        let mut parser = spec.new_parser();
        parser.fold_line(r#"{"type":"turn.ended","agentId":"main","turnId":4,"reason":"completed","time":1794802683220}"#);
        assert!(reconcile_transcript_completion(&store, &mut session, &parser.to_info()).unwrap());
        assert_eq!(session.session.status, "waiting");
        assert_eq!(session.current_activity, None);
        assert!(!reconcile_transcript_completion(&store, &mut session, &parser.to_info()).unwrap());
        store.touch_session_turn_open(session.session.id, 1794802684000).unwrap();
        session.session = store.get_session(session.session.id).unwrap();
        assert!(!reconcile_transcript_completion(&store, &mut session, &parser.to_info()).unwrap());
        parser.fold_line(r#"{"type":"turn.prompt","agentId":"main","time":1794802684001}"#);
        assert!(!reconcile_transcript_completion(&store, &mut session, &parser.to_info()).unwrap());
        assert_eq!(session.session.status, "running");
    }

    #[test]
    #[ignore = "只读回放指定的本机 Kimi wire，状态写入内存隔离库"]
    fn replay_local_completed_kimi_session() {
        let path = std::env::var("MEOWO_PROBE_KIMI_WIRE").expect("MEOWO_PROBE_KIMI_WIRE");
        let spec = agent_transcript("kimi").unwrap();
        let info = meowo_agent::TranscriptCache::default().analyze(spec, &path);
        let completed_at = info.completed_at.expect("主回合必须已正式完成");
        let store = Store::open_in_memory().unwrap();
        let mut session = running(&store, completed_at - 1);
        assert!(reconcile_transcript_completion(&store, &mut session, &info).unwrap());
        assert_eq!(store.get_session(session.session.id).unwrap().status, "waiting");
        assert_eq!(session.current_activity, None);
    }
}

#[cfg(test)]
mod first_import_notice_tests {
    use super::take_first_import_notice;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("meowo-import-notice-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 有导入结果 → 恰好提示一次（取走后落 noticed 标记，再取为 None）。
    #[test]
    fn notice_is_returned_exactly_once() {
        let dir = temp_dir("once");
        std::fs::write(dir.join("imported.json"), r#"{"imported":3,"at":1}"#).unwrap();
        assert_eq!(take_first_import_notice(&dir), Some(3));
        assert_eq!(take_first_import_notice(&dir), None, "第二次必须不再提示");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 导入 0 条 / 没有导入结果文件 → 不提示（没什么好说的）。
    #[test]
    fn zero_or_missing_import_is_silent() {
        let dir = temp_dir("zero");
        assert_eq!(take_first_import_notice(&dir), None);
        std::fs::write(dir.join("imported.json"), r#"{"imported":0,"at":1}"#).unwrap();
        assert_eq!(take_first_import_notice(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod unread_tests {
    use super::{clear_unread_on_end, clear_viewed_unread, is_unread, set_unread, truly_ended};
    use std::collections::HashSet;

    // UNREAD 是进程级静态集合，测试之间共享：每个用例用自己专属的会话 id，互不干扰。

    /// 用户点进会话看过就清，哪怕会话已结束（实拍：会话关了、点进去看过，侧栏蓝点仍在）。
    /// 旧逻辑只在扫「运行中」会话的循环里清，结束的会话被 continue 跳过，永远清不掉。
    #[test]
    fn viewing_clears_unread_even_for_ended_session() {
        set_unread(900_001, true);
        clear_viewed_unread(true, &HashSet::from([900_001]));
        assert!(!is_unread(900_001));
    }

    /// 对话窗不在前台时不算看过（与通知抑制同一判据）。
    #[test]
    fn unfocused_window_does_not_clear() {
        set_unread(900_002, true);
        clear_viewed_unread(false, &HashSet::from([900_002]));
        assert!(is_unread(900_002));
        set_unread(900_002, false);
    }

    /// 只有真结束的才算：掉出 alive 但还在托管 PTY 里（就地重启）、或库里还没 ended（存活检测抖动）的不算。
    #[test]
    fn restart_or_flicker_is_not_an_end() {
        let pty_live = HashSet::from([2]);
        let ended_in_db = |id: i64| id != 3;
        // 1 真结束；2 就地重启（PTY 还在）；3 库里没 ended（抖动）；4 仍活着。
        assert_eq!(
            truly_ended(&[1, 2, 3, 4], &[4], &pty_live, ended_in_db),
            vec![1]
        );
    }

    /// 会话结束时清：关掉的会话不再用蓝点提醒「有新回复」。
    #[test]
    fn ending_clears_unread() {
        set_unread(900_003, true);
        set_unread(900_004, true);
        clear_unread_on_end([900_003]);
        assert!(!is_unread(900_003));
        assert!(is_unread(900_004), "只清结束的那条");
        set_unread(900_004, false);
    }
}

#[cfg(test)]
mod decision_toast_tests {
    use super::{decision_toast, quiet_external, NotifyKind};

    /// 仅审批类（待审批/屏幕阻塞）用决策版 toast（Long 时长 + 「打开会话」按钮）；
    /// 错误/等待维持默认短时长——错误有卡片红态常驻，等待是完成信号不需要决策入口。
    #[test]
    fn external_sessions_are_quiet_unless_opted_in() {
        assert!(quiet_external(true, false), "默认：外部会话不打扰");
        assert!(!quiet_external(true, true), "打开「外部终端的会话也提醒」恢复旧行为");
        assert!(!quiet_external(false, false), "Meowo 自己的会话照常提醒");
        assert!(!quiet_external(false, true));
    }

    #[test]
    fn only_approval_kinds_get_decision_toast() {
        assert!(decision_toast(NotifyKind::Pending));
        assert!(decision_toast(NotifyKind::Blocked));
        assert!(!decision_toast(NotifyKind::Error));
        assert!(!decision_toast(NotifyKind::Waiting));
    }
}

#[cfg(test)]
mod transcript_watch_tests {
    use super::{collect_transcript_hits, plan_watch_diff};
    use std::collections::{HashMap, HashSet};
    use std::path::PathBuf;

    fn watched(entries: &[(&str, &str, i64)]) -> HashMap<PathBuf, HashMap<String, i64>> {
        let mut map: HashMap<PathBuf, HashMap<String, i64>> = HashMap::new();
        for (dir, name, sid) in entries {
            map.entry(PathBuf::from(dir))
                .or_default()
                .insert(name.to_string(), *sid);
        }
        map
    }

    /// diff 只产出目录级增删：消失的目录卸载、新来的目录挂上，存活目录不在其中
    /// （它的文件映射由调用方整体替换，无需 re-watch）。
    #[test]
    fn watch_diff_is_dir_level_add_and_remove_only() {
        let current = watched(&[("/a", "s1.jsonl", 1), ("/b", "s2.jsonl", 2)]);
        let desired = watched(&[("/b", "s2.jsonl", 2), ("/c", "s3.jsonl", 3)]);
        let (unwatch, watch) = plan_watch_diff(&current, &desired);
        assert_eq!(unwatch, vec![PathBuf::from("/a")]);
        assert_eq!(watch, vec![PathBuf::from("/c")]);
    }

    /// 同目录文件映射变化（会话生灭但目录不变）不产生目录级 diff。
    #[test]
    fn same_dir_file_changes_need_no_rewatch() {
        let current = watched(&[("/a", "s1.jsonl", 1)]);
        let desired = watched(&[("/a", "s2.jsonl", 2)]);
        let (unwatch, watch) = plan_watch_diff(&current, &desired);
        assert!(unwatch.is_empty() && watch.is_empty());
    }

    /// 事件按（目录, 文件名）精确映射到会话：无关文件、同目录其他文件、
    /// 无父目录的路径都不命中；一条事件可命中多个会话文件。
    #[test]
    fn event_maps_to_exact_session_files() {
        let watched = watched(&[("/a", "s1.jsonl", 1), ("/a", "s2.jsonl", 2)]);
        let ev = notify::Event::new(notify::event::EventKind::Modify(
            notify::event::ModifyKind::Data(notify::event::DataChange::Content),
        ))
        .add_path(PathBuf::from("/a/s1.jsonl"))
        .add_path(PathBuf::from("/a/s2.jsonl"))
        .add_path(PathBuf::from("/a/other.jsonl"))
        .add_path(PathBuf::from("/elsewhere/s1.jsonl"));
        let mut out: HashSet<i64> = HashSet::new();
        collect_transcript_hits(&ev, &watched, &mut out);
        assert_eq!(out, [1, 2].into_iter().collect());
    }
}

#[cfg(test)]
mod waiting_body_tests {
    use super::waiting_body;

    #[test]
    fn appends_the_closing_question_only() {
        assert_eq!(
            waiting_body("修解析器", Some("…要我把测试也补上吗？")),
            "修解析器\n…要我把测试也补上吗？"
        );
        assert_eq!(
            waiting_body("修解析器", Some("Shall I continue? ")),
            "修解析器\nShall I continue?"
        );
        assert_eq!(waiting_body("修解析器", Some("已经全部改完。")), "修解析器");
        assert_eq!(waiting_body("修解析器", None), "修解析器");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn screen_notifications_require_confirmed_evidence() {
        let unknown = crate::pty::ScreenSight {
            state: "idle",
            fallback: true,
            retry: None,
            source: crate::detect::ScreenSource::Fallback,
            blocked_kind: None,
        };
        let blocked = crate::pty::ScreenSight {
            state: "blocked",
            fallback: false,
            retry: None,
            source: crate::detect::ScreenSource::Rules,
            blocked_kind: None,
        };
        // 屏幕只采信确凿结论（回退 idle 是「什么都没认出来」），阻塞通知同此。
        assert_eq!(
            super::attention(None, None, unknown.confirmed_state(), "running", false),
            None
        );
        assert_eq!(
            super::attention(None, None, blocked.confirmed_state(), "running", false),
            Some(super::Attention::Blocked)
        );
    }
    use super::{coalesce_loop, BOARD_COALESCE};
    use std::sync::mpsc::{Receiver, RecvTimeoutError};
    use std::time::{Duration, Instant};

    /// 驱动一个合流线程：输入端交测试塞事件，emit 出的 reason 经另一通道回收集合。
    fn spawn_collector() -> (
        std::sync::mpsc::Sender<&'static str>,
        Receiver<&'static str>,
        std::thread::JoinHandle<()>,
    ) {
        let (tx, rx) = std::sync::mpsc::channel::<&'static str>();
        let (out_tx, out_rx) = std::sync::mpsc::channel::<&'static str>();
        let handle = std::thread::spawn(move || {
            coalesce_loop(rx, move |r| {
                let _ = out_tx.send(r);
            })
        });
        (tx, out_rx, handle)
    }

    fn recv_within(rx: &Receiver<&'static str>, timeout: Duration) -> Option<&'static str> {
        rx.recv_timeout(timeout).ok()
    }

    fn leaked_reason(i: usize) -> &'static str {
        Box::leak(format!("r{i}").into_boxed_str())
    }

    /// 爆发连发 → 恰好两次 emit：前沿立即出第一个，其余合并为窗口末尾的一次且携带最后的 reason
    /// （「最新状态取代排队中的旧事件」，而不是补发窗口内第一个）。
    #[test]
    fn burst_coalesces_to_leading_plus_single_trailing_with_last_reason() {
        let (tx, out, _h) = spawn_collector();
        let t0 = Instant::now();
        for r in ["a", "b", "c", "d"] {
            tx.send(r).unwrap();
        }
        assert_eq!(recv_within(&out, Duration::from_secs(2)), Some("a"));
        assert!(t0.elapsed() < BOARD_COALESCE, "前沿必须零延迟送达");
        assert_eq!(recv_within(&out, Duration::from_secs(2)), Some("d"));
        // 窗口关闭后没有第三次 emit。
        assert_eq!(
            recv_within(&out, BOARD_COALESCE * 3),
            None,
            "窗口内事件已并入 trailing，不得再各自补发"
        );
    }

    /// 静默超过一个窗口后，下一个孤立事件仍是前沿即时送达——合流不把低频操作拖进 trailing 延迟，
    /// 「操作后立即可见」的体感不被破坏。
    #[test]
    fn isolated_event_after_idle_emits_immediately_again() {
        let (tx, out, _h) = spawn_collector();
        tx.send("one").unwrap();
        assert_eq!(recv_within(&out, Duration::from_secs(2)), Some("one"));
        std::thread::sleep(BOARD_COALESCE + Duration::from_millis(200));
        let t0 = Instant::now();
        tx.send("two").unwrap();
        assert_eq!(recv_within(&out, Duration::from_secs(2)), Some("two"));
        assert!(t0.elapsed() < BOARD_COALESCE, "孤立事件必须走前沿");
        assert_eq!(recv_within(&out, BOARD_COALESCE * 3), None);
    }

    /// 持续高频输入（间隔远小于窗口、总时长跨多个窗口）→ 输出被钳在每窗口约一次，
    /// 且最后一次 emit 收敛到最新事件。这正是 statusline/hook 高频写库时前端不被刷爆的保证。
    #[test]
    fn sustained_stream_is_capped_and_converges_to_latest() {
        let (tx, out, _h) = spawn_collector();
        const N: usize = 30;
        let last_expected = leaked_reason(N - 1);
        let sender = std::thread::spawn(move || {
            let t0 = Instant::now();
            for i in 0..N {
                if tx.send(leaked_reason(i)).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            t0.elapsed()
        });
        let mut emits: Vec<&'static str> = Vec::new();
        // 收敛即退，死线只防「永不收敛」挂死，取值放极宽：慢 CI 上 sleep(30ms) 实际可拖到
        // 百余毫秒，按名义时长（30*30ms+余量）设死线曾在 macOS runner 稳定超时——
        // 发送方还没发完就到点，收不到最末事件的 trailing。
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            match out.recv_timeout(Duration::from_millis(200)) {
                Ok(r) => emits.push(r),
                Err(RecvTimeoutError::Timeout) => {
                    if sender.is_finished() && emits.last() == Some(&last_expected) {
                        break;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        let send_elapsed = sender.join().unwrap();
        assert_eq!(emits.first(), Some(&"r0"), "首个事件必须前沿送达");
        assert_eq!(
            emits.last().copied(),
            Some(last_expected),
            "trailing 必须收敛到最新事件: {emits:?}"
        );
        // 钳频上界按**实际**发送时长折算窗口数（名义 900ms ≈ 3 窗口，慢机上可拉长数倍）：
        // 按名义算会把「合流器正常、机器慢」误判成刷爆。leading + 每窗口至多一次 trailing。
        let windows = send_elapsed.as_millis() as usize / BOARD_COALESCE.as_millis() as usize + 2;
        assert!(
            emits.len() >= 2 && emits.len() <= windows + 2,
            "持续流须被钳在每窗口约一次: {} 次 emit > 窗口数 {windows}",
            emits.len()
        );
    }

    /// 发送端断开（进程收尾）→ 合流线程退出，不空转。已入队的事件仍先补发完。
    #[test]
    fn loop_exits_after_sender_disconnect() {
        let (tx, out, h) = spawn_collector();
        tx.send("last").unwrap();
        drop(tx);
        h.join().expect("发送端断开后合流线程应退出");
        // 断开前已入队的事件不丢：leading 或 trailing 必送达过。
        assert_eq!(recv_within(&out, Duration::from_millis(0)), Some("last"));
    }

    #[test]
    fn island_preview_takes_first_meaningful_line() {
        use super::island_preview;
        assert_eq!(island_preview(None), None);
        assert_eq!(
            island_preview(Some(
                "  

"
            )),
            None
        );
        assert_eq!(
            island_preview(Some(
                "
## 改好了
- 测试全过"
            ))
            .as_deref(),
            Some("改好了")
        );
        assert_eq!(island_preview(Some("- 第一条")).as_deref(), Some("第一条"));
        assert_eq!(
            island_preview(Some("**改好了**，测试全过")).as_deref(),
            Some("改好了，测试全过")
        );
        assert_eq!(
            island_preview(Some("-1 个失败")).as_deref(),
            Some("-1 个失败")
        );
        assert_eq!(island_preview(Some("> ## 结论")).as_deref(), Some("结论"));
        assert_eq!(
            island_preview(Some("#3 号问题修好了")).as_deref(),
            Some("#3 号问题修好了")
        );
        assert_eq!(
            island_preview(Some("改了 __init__.py 和 n**2")).as_deref(),
            Some("改了 __init__.py 和 n**2")
        );
        assert_eq!(
            island_preview(Some("---\n**\n## \n真正的第一句")).as_deref(),
            Some("真正的第一句")
        );
        assert_eq!(
            island_preview(Some("- [x] 测试全过")).as_deref(),
            Some("测试全过")
        );
        assert_eq!(island_preview(Some("-\t列表项")).as_deref(), Some("列表项"));
        let long = "字".repeat(100);
        let cut = island_preview(Some(&long)).unwrap();
        assert_eq!(cut.chars().count(), 81);
        assert!(cut.ends_with('…'));
    }
}

//! 对话日志宿主：对话模式的适配器把内容交到这里，这里合并、写库、推送给界面。
//!
//! - 条目改动先进内存，60 毫秒合并一次再写库并推送（流式文本不至于每个字写一次库），
//!   取自 Orca 的 agent-session-delta-coalescer（MIT）。回合起止这类用 [`put_now`] 立即写。
//! - 推送事件 `chat-journal`，载荷是 [`JournalBatch`]：改动过条目的完整当前状态。界面记下
//!   游标，发现 `from` 和手里的游标对不上就调 `chat_journal_since` 补齐。
//! - 日志库是单独的文件（见 meowo_store::journal），和主库 board.db 放在同一个目录。

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use meowo_protocol::journal::{JournalBatch, JournalBody, JournalItem, SubagentLocator};
use meowo_store::{JournalRow, JournalStore, JournalWrite};
use tauri::Emitter;

pub(crate) const EVENT: &str = "chat-journal";
const COALESCE: Duration = Duration::from_millis(60);

struct Pending {
    turn_id: Option<String>,
    body: JournalBody,
    at: i64,
}

#[derive(Default)]
struct Host {
    store: Option<JournalStore>,
    app: Option<tauri::AppHandle>,
    /// 每条会话待写的条目，按第一次出现的顺序；同一条目多次改动只留最后一次。
    pending: HashMap<i64, Vec<(String, Pending)>>,
    /// 每条会话此刻在跑的回合（最近写进来的 running 回合行）。审批、提问这类由宿主另写的条目
    /// 据此记进它发生的那个回合，时间线才能把它排在回合里（7.6 新时间线实拍：没带回合的请求落到回合外）。
    open_turns: HashMap<i64, String>,
}

static HOST: OnceLock<Mutex<Host>> = OnceLock::new();
static SCHEDULED: AtomicBool = AtomicBool::new(false);

fn host() -> &'static Mutex<Host> {
    HOST.get_or_init(|| Mutex::new(Host::default()))
}

pub(crate) fn journal_path() -> std::path::PathBuf {
    crate::db_path().with_file_name("chat-journal.db")
}

impl Host {
    fn store(&mut self) -> Result<&JournalStore, String> {
        if self.store.is_none() {
            self.store = Some(JournalStore::open(journal_path()).map_err(|e| e.to_string())?);
        }
        Ok(self.store.as_ref().expect("刚打开"))
    }

    fn queue(&mut self, sid: i64, item_id: String, turn_id: Option<String>, mut body: JournalBody) {
        crate::mcp_receipts::upgrade_journal_body(sid, &mut body);
        if let JournalBody::ToolCall { tool_kind: kind @ (ToolKind::Run | ToolKind::Agent), state, background, .. } = &body {
            crate::acp::adapter::track_background(sid, &item_id, *kind, *background && *state == JournalToolState::Running);
        }
        if let JournalBody::Turn { turn_id: id, state, .. } = &body {
            if *state == meowo_protocol::journal::JournalTurnState::Running {
                self.open_turns.insert(sid, id.clone());
            } else if self.open_turns.get(&sid) == Some(id) {
                self.open_turns.remove(&sid);
            }
        }
        let entry = Pending { turn_id, body, at: crate::now_ms() };
        let list = self.pending.entry(sid).or_default();
        match list.iter_mut().find(|(id, _)| *id == item_id) {
            Some((_, slot)) => {
                // 更新不带回合时沿用之前的回合。
                let turn_id = entry.turn_id.or_else(|| slot.turn_id.take());
                *slot = Pending { turn_id, ..entry };
            }
            None => list.push((item_id, entry)),
        }
    }

    /// 把一条会话待写的条目写库，返回要推送的批次（没有待写的返回 None）。
    fn flush_session(&mut self, sid: i64) -> Result<Option<JournalBatch>, String> {
        let Some(list) = self.pending.remove(&sid) else { return Ok(None) };
        if list.is_empty() {
            return Ok(None);
        }
        let writes: Vec<JournalWrite> = list
            .iter()
            .filter_map(|(item_id, p)| {
                let body = serde_json::to_string(&p.body).ok()?;
                Some(JournalWrite { item_id: item_id.clone(), kind: kind_of(&p.body).to_string(), turn_id: p.turn_id.clone(), body, at: p.at })
            })
            .collect();
        let written = self.store().and_then(|store| {
            let from = store.cursor(sid).map_err(|e| e.to_string())?;
            let rows = store.write(sid, &writes).map_err(|e| e.to_string())?;
            Ok((from, rows))
        });
        let (from, rows) = match written {
            Ok(done) => done,
            Err(e) => {
                // 写库失败：放回队列（排在之后的改动前面），下一次合并再写，不丢已经结束的条目。
                let later = self.pending.remove(&sid).unwrap_or_default();
                let mut back = list;
                for (id, p) in later {
                    match back.iter_mut().find(|(existing, _)| *existing == id) {
                        Some((_, slot)) => *slot = p,
                        None => back.push((id, p)),
                    }
                }
                self.pending.insert(sid, back);
                return Err(e);
            }
        };
        let cursor = rows.last().map(|r| r.seq).unwrap_or(from);
        Ok(Some(JournalBatch { session_id: sid, cursor, from, items: rows.iter().filter_map(to_item).collect(), turns: Vec::new(), reset: false, has_more: false }))
    }

    fn flush_all(&mut self) -> Vec<JournalBatch> {
        let sids: Vec<i64> = self.pending.keys().copied().collect();
        sids.into_iter()
            .filter_map(|sid| match self.flush_session(sid) {
                Ok(batch) => batch,
                Err(e) => {
                    eprintln!("[journal] 写入会话 {sid} 失败：{e}");
                    None
                }
            })
            .collect()
    }
}

fn kind_of(body: &JournalBody) -> &'static str {
    match body {
        JournalBody::Message { .. } => "message",
        JournalBody::ToolCall { .. } => "tool_call",
        JournalBody::Diff { .. } => "diff",
        JournalBody::Status { .. } => "status",
        JournalBody::Turn { .. } => "turn",
        JournalBody::Request { .. } => "request",
    }
}

/// 前端会当图加载的文字（工具输出、用户的话）里，只保留指向 Meowo 可信图片根的引用行，其余改写成
/// 普通文字（见 `meowo_agent::images::neutralize_untrusted_refs`）。终端会话在解析 transcript 时做这一步，
/// 对话模式的条目不走那条路，在这里统一做：所有条目都从这里读出（推给前端的和历史接口），
/// 已经写进库的旧条目也一并生效。
fn sanitize_image_refs(body: &mut JournalBody) {
    use meowo_protocol::journal::JournalRole;
    match body {
        JournalBody::ToolCall { output: Some(text), .. } | JournalBody::Message { role: JournalRole::User, text, .. } => {
            meowo_agent::images::neutralize_untrusted_refs(text);
        }
        _ => {}
    }
}

/// 旧版 OpenCode 仅保存了原始参数。读取时恢复详情，不改库里的记录。
fn fill_legacy_opencode_tool(item_id: &str, body: &mut JournalBody) {
    if !item_id.starts_with("oc:tool:") { return; }
    let JournalBody::ToolCall { name, input: Some(input), detail: detail @ None, tool_kind, .. } = body else {
        return;
    };
    let Ok(args) = serde_json::from_str(input) else { return };
    let (kind, parsed) = meowo_agent::plugins::opencode::native_tool(name, &args);
    if parsed.is_some() {
        *tool_kind = kind;
        *detail = parsed;
    }
}

fn to_item(row: &JournalRow) -> Option<JournalItem> {
    // 读不懂的条目（更新版本写的新种类）跳过，不让整批失败；记一行，免得缺条目没人知道。
    let mut body = match serde_json::from_str(&row.body) {
        Ok(body) => body,
        Err(e) => {
            eprintln!("[journal] 条目 {} 读不懂，跳过：{e}", row.item_id);
            return None;
        }
    };
    sanitize_image_refs(&mut body);
    fill_legacy_subagent(&row.item_id, &mut body);
    fill_legacy_opencode_tool(&row.item_id, &mut body);
    Some(JournalItem {
        id: row.item_id.clone(),
        ord: row.ord,
        seq: row.seq,
        turn_id: row.turn_id.clone(),
        created_at: row.created_at,
        updated_at: row.updated_at,
        body,
    })
}

/// 导入条目的 id 前缀：后面是 CLI 会话文件里的原始 id。
const IMPORT_PREFIX: &str = "import:";

/// 记子任务定位之前写进库的派子代理工具卡：补出定位，宿主和界面照样只读定位字段。
/// 导入条目按本模块的 id 格式认；适配器写的条目交给各家日志转换器认（[`crate::acp::legacy_subagent_locator`]）。
fn fill_legacy_subagent(item_id: &str, body: &mut JournalBody) {
    crate::acp::fill_legacy_subagent(item_id, body);
    let JournalBody::ToolCall { tool_kind: ToolKind::Agent, input, subagent: subagent @ None, .. } = body else { return };
    *subagent = match item_id.strip_prefix(IMPORT_PREFIX) {
        Some(raw) => Some(SubagentLocator { call_id: Some(raw.to_string()), threads: Vec::new() }),
        None => crate::acp::legacy_subagent_locator(item_id, input.as_deref()),
    };
}

/// 已缓存的 Tauri AppHandle（首次读写日志后即有；供不带 AppHandle 的命令异步补齐后台委派结局）。
pub(crate) fn app_handle() -> Option<tauri::AppHandle> {
    host().lock().ok()?.app.clone()
}

fn emit(app: &tauri::AppHandle, batches: Vec<JournalBatch>) {
    for batch in batches {
        let _ = app.emit(EVENT, &batch);
    }
}

/// 写一条（新增或按 id 更新），合并到下一个 60 毫秒窗口再写库推送。
pub(crate) fn put(app: &tauri::AppHandle, sid: i64, item_id: impl Into<String>, turn_id: Option<&str>, body: JournalBody) {
    {
        let Ok(mut h) = host().lock() else { return };
        if h.app.is_none() {
            h.app = Some(app.clone());
        }
        h.queue(sid, item_id.into(), turn_id.map(str::to_string), body);
    }
    schedule_flush();
}

fn schedule_flush() {
    if !SCHEDULED.swap(true, Ordering::AcqRel) {
        std::thread::spawn(|| {
            std::thread::sleep(COALESCE);
            SCHEDULED.store(false, Ordering::Release);
            flush();
        });
    }
}

/// 写一条并立即写库推送（连同这条会话之前待写的）。
pub(crate) fn put_now(app: &tauri::AppHandle, sid: i64, item_id: impl Into<String>, turn_id: Option<&str>, body: JournalBody) {
    let batch = {
        let Ok(mut h) = host().lock() else { return };
        if h.app.is_none() {
            h.app = Some(app.clone());
        }
        h.queue(sid, item_id.into(), turn_id.map(str::to_string), body);
        h.flush_session(sid)
    };
    match batch {
        Ok(Some(batch)) => emit(app, vec![batch]),
        Ok(None) => {}
        Err(e) => eprintln!("[journal] 写入会话 {sid} 失败：{e}"),
    }
}

/// 会话此刻在跑的回合 id（没有在跑的回合返回 None）。
pub(crate) fn open_turn(sid: i64) -> Option<String> {
    host().lock().ok().and_then(|h| h.open_turns.get(&sid).cloned())
}

/// 把所有待写的条目写库并推送。
/// 适配器换算出的一批条目写进日志：回合起止立即写库推送，其余合并 60 毫秒。
pub(crate) fn write_outs(app: &tauri::AppHandle, sid: i64, outs: Vec<crate::acp::codex_journal::Out>) {
    for o in outs {
        if o.now {
            put_now(app, sid, o.id, o.turn_id.as_deref(), o.body);
        } else {
            put(app, sid, o.id, o.turn_id.as_deref(), o.body);
        }
    }
}

pub(crate) fn flush() {
    let (app, batches) = {
        let Ok(mut h) = host().lock() else { return };
        let batches = h.flush_all();
        (h.app.clone(), batches)
    };
    if let Some(app) = app {
        emit(&app, batches);
    }
}

/// 当前游标（先把待写的写进去）。
pub(crate) fn cursor(sid: i64) -> Result<i64, String> {
    flush();
    let Ok(mut h) = host().lock() else { return Err("日志库被锁住".into()) };
    h.store()?.cursor(sid).map_err(|e| e.to_string())
}

/// 全部条目（按显示顺序），先把待写的写进去。
pub(crate) fn snapshot(sid: i64) -> Result<JournalBatch, String> {
    flush();
    let Ok(mut h) = host().lock() else { return Err("日志库被锁住".into()) };
    let store = h.store()?;
    let cursor = store.cursor(sid).map_err(|e| e.to_string())?;
    let rows = store.all(sid).map_err(|e| e.to_string())?;
    drop(h);
    let mut items: Vec<_> = rows.iter().filter_map(to_item).collect();
    crate::delegation::handover::recover(sid, &mut items);
    Ok(JournalBatch { session_id: sid, cursor, from: 0, items, turns: Vec::new(), reset: true, has_more: false })
}

/// 长会话首开只取尾部这么多条，往上翻每次再取这么多（取自 Orca 的分页读取；条数同终端会话首读的
/// FIRST_PAGE_ITEMS）。3000 条的会话整份读要 2.1 秒、JS 堆 56MB（6.14 基线）。
pub(crate) const PAGE_ITEMS: usize = 200;

/// 分页窗口内条目的回合行（`kind == "turn"`）被裁在更早一页时，把这些回合行补在 `turns` 里：
/// 长回合超过 200 条时，用户消息与回合行都不在尾部页，前端拿不到回合状态与开始时刻，
/// 每次切回会话都会退回本地 `Date.now()` 从 0 重新计时，运行条、子任务和回合尾卡也一起判错（2026-12-17）。
fn missing_turns(
    store: &JournalStore,
    sid: i64,
    items: &[JournalItem],
    has_more: bool,
    include_running: bool,
) -> Result<Vec<JournalItem>, String> {
    if !has_more {
        return Ok(Vec::new());
    }
    let Some(min_ord) = items.first().map(|item| item.ord) else {
        return Ok(Vec::new());
    };
    let present: std::collections::HashSet<&str> = items
        .iter()
        .filter_map(|item| match &item.body {
            JournalBody::Turn { turn_id, .. } => Some(turn_id.as_str()),
            _ => None,
        })
        .collect();
    let wanted: std::collections::HashSet<&str> = items
        .iter()
        .filter_map(|item| item.turn_id.as_deref())
        .filter(|tid| !present.contains(tid))
        .collect();
    if wanted.is_empty() && !include_running {
        return Ok(Vec::new());
    }
    let rows = store.turns_before(sid, min_ord).map_err(|e| e.to_string())?;
    let mut context: Vec<_> = rows
        .iter()
        .filter_map(to_item)
        .filter(|item| match &item.body {
            JournalBody::Turn { turn_id, state, .. } => {
                wanted.contains(turn_id.as_str())
                    || (include_running
                        && *state == meowo_protocol::journal::JournalTurnState::Running
                        && !present.contains(turn_id.as_str()))
            }
            _ => false,
        })
        .collect();
    // turns 是不参与分页下沿计算的上下文。跨回合后台任务可能比窗口里最早一条还早，
    // 切回会话时仍要在停靠栏显示。只按宿主记着的主键取，拒绝已结束或陈旧的状态。
    if include_running {
        for id in crate::acp::adapter::background_ids(sid) {
            let Ok(row) = store.row(sid, &id) else { continue };
            if row.ord >= min_ord {
                continue;
            }
            let Some(item) = to_item(&row) else { continue };
            if matches!(item.body, JournalBody::ToolCall { state: JournalToolState::Running, background: true, .. }) {
                context.push(item);
            }
        }
    }
    Ok(context)
}

fn page_in(store: &JournalStore, sid: i64, before: Option<i64>, limit: usize) -> Result<JournalBatch, String> {
    let cursor = store.cursor(sid).map_err(|e| e.to_string())?;
    let (rows, has_more) = store.page(sid, before, limit).map_err(|e| e.to_string())?;
    let items: Vec<JournalItem> = rows.iter().filter_map(to_item).collect();
    let turns = missing_turns(store, sid, &items, has_more, before.is_none())?;
    Ok(JournalBatch { session_id: sid, cursor, from: 0, items, turns, reset: before.is_none(), has_more })
}

/// 分页快照：`before` 为 None 是尾部一页（reset，界面以它为准）；否则是显示顺序在 `before` 之前的一页
/// （不 reset，界面前插）。`has_more` 说明前面还有没有。
pub(crate) fn page(sid: i64, before: Option<i64>) -> Result<JournalBatch, String> {
    flush();
    let Ok(mut h) = host().lock() else { return Err("日志库被锁住".into()) };
    let store = h.store()?;
    let mut batch = page_in(store, sid, before, PAGE_ITEMS)?;
    drop(h);
    crate::delegation::handover::recover(sid, &mut batch.items);
    Ok(batch)
}

/// 从 `floor`（含）起的整份（界面已往上翻到这里，整份重发时不把翻出来的旧内容丢掉）。
pub(crate) fn from_ord(sid: i64, floor: i64) -> Result<JournalBatch, String> {
    flush();
    let Ok(mut h) = host().lock() else { return Err("日志库被锁住".into()) };
    let store = h.store()?;
    let cursor = store.cursor(sid).map_err(|e| e.to_string())?;
    let (rows, has_more) = store.from_ord(sid, floor).map_err(|e| e.to_string())?;
    let mut items: Vec<JournalItem> = rows.iter().filter_map(to_item).collect();
    let turns = missing_turns(store, sid, &items, has_more, true)?;
    drop(h);
    crate::delegation::handover::recover(sid, &mut items);
    Ok(JournalBatch { session_id: sid, cursor, from: 0, items, turns, reset: true, has_more })
}

/// 用户说的第一句；日志里没有（老会话没导入过）就是 None。
pub(crate) fn first_user_text(sid: i64) -> Option<String> {
    flush();
    let mut h = host().lock().ok()?;
    h.store().ok()?.first_user_text(sid).ok().flatten()
}

/// 游标之后改动过的条目。
pub(crate) fn since(sid: i64, cursor: i64) -> Result<JournalBatch, String> {
    flush();
    let Ok(mut h) = host().lock() else { return Err("日志库被锁住".into()) };
    let store = h.store()?;
    let now = store.cursor(sid).map_err(|e| e.to_string())?;
    let rows = store.since(sid, cursor).map_err(|e| e.to_string())?;
    drop(h);
    let mut items: Vec<_> = rows.iter().filter_map(to_item).collect();
    crate::delegation::handover::recover(sid, &mut items);
    Ok(JournalBatch { session_id: sid, cursor: now, from: cursor, items, turns: Vec::new(), reset: false, has_more: false })
}

/// 这条会话的日志是否已经定了来源：从 CLI 会话文件导入过，或是对话模式新开的（[`mark_native`]）。
pub(crate) fn imported(sid: i64) -> bool {
    let Ok(mut h) = host().lock() else { return false };
    h.store().and_then(|s| s.imported(sid).map_err(|e| e.to_string())).unwrap_or(false)
}

/// 对话模式新开的会话：内容从第一条起就由适配器写，永远不从 CLI 会话文件导入。
pub(crate) fn mark_native(sid: i64) {
    let Ok(mut h) = host().lock() else { return };
    let result = h.store().and_then(|s| s.mark_imported(sid, "native", crate::now_ms()).map_err(|e| e.to_string()));
    if let Err(e) = result {
        eprintln!("[journal] 标记会话 {sid} 失败：{e}");
    }
}

/// 从 CLI 的会话文件导入（只导一次）：`items` 按显示顺序。已导入过就什么都不做。
/// 导入前已经有适配器写的新回合（旧会话第一次发消息时会话文件一时读不到）：只导比最早那条
/// 新条目更早的内容，排在它们前面，不重复。
pub(crate) fn import_once(sid: i64, source: &str, items: Vec<ImportRow>) -> Result<bool, String> {
    let Ok(mut h) = host().lock() else { return Err("日志库被锁住".into()) };
    let store = h.store()?;
    if store.imported(sid).map_err(|e| e.to_string())? {
        return Ok(false);
    }
    let live = store.all(sid).map_err(|e| e.to_string())?;
    let earliest = live.iter().map(|r| r.created_at).min();
    let writes: Vec<JournalWrite> = items
        .into_iter()
        .filter(|(_, _, _, at)| earliest.is_none_or(|first| *at < first))
        .filter_map(|(item_id, turn_id, body, at)| {
            Some(JournalWrite { item_id, kind: kind_of(&body).to_string(), turn_id, body: serde_json::to_string(&body).ok()?, at })
        })
        .collect();
    // 会话文件和日志都还是空的（刚建、还没发过）：先不标导入，等有内容再导；
    // 日志里已有新条目时照常标记，免得每次轮询都重读会话文件。
    if writes.is_empty() && live.is_empty() {
        return Ok(false);
    }
    if live.is_empty() {
        store.write(sid, &writes).map_err(|e| e.to_string())?;
    } else {
        store.write_before(sid, &writes).map_err(|e| e.to_string())?;
    }
    store.mark_imported(sid, source, crate::now_ms()).map_err(|e| e.to_string())?;
    Ok(true)
}

/// 桌面对话页取日志：`before` 为空是首开的尾部一页，否则是往上翻的前一页（见 [`page`]）。
#[tauri::command]
pub(crate) async fn chat_journal_snapshot(app: tauri::AppHandle, session_id: i64, before: Option<i64>) -> Result<JournalBatch, String> {
    let batch = tauri::async_runtime::spawn_blocking(move || page(session_id, before)).await.map_err(|e| e.to_string())?;
    // 首开时顺带补回重启后才到的后台子任务结局：在后台读会话文件，改动照常推送，不拖慢首屏。
    if before.is_none() {
        tauri::async_runtime::spawn_blocking(move || crate::chat::reconcile_delegations(&app, session_id));
    }
    batch
}

#[tauri::command]
pub(crate) async fn chat_journal_since(session_id: i64, cursor: i64) -> Result<JournalBatch, String> {
    tauri::async_runtime::spawn_blocking(move || since(session_id, cursor)).await.map_err(|e| e.to_string())?
}

/// Meowo 被强退、崩溃后启动时调用：把 Agent 进程已不在的会话里还标着运行中的条目收成终态。
/// 停止和进程退出的收尾都在内存里的组装器上做，强退时来不及；不补的话回合一直显示在跑，
/// 排队卡也以为任务没结束，标题写成「在当前任务结束后发送」（6.11 强退实测，jcrash.cjs）。
/// `alive` 判断会话的 Agent 进程是否还活着：dev 与安装版共用数据目录，另一个实例正在跑的回合不能动。
/// 返回因为「进程还活着」跳过的会话，交给 `settle_orphan` 稍后再看。
pub(crate) fn settle_after_crash(alive: impl Fn(i64) -> bool) -> Vec<i64> {
    let Ok(mut h) = host().lock() else { return Vec::new() };
    let store = match h.store() {
        Ok(store) => store,
        Err(e) => {
            eprintln!("[journal] 启动收尾打不开日志库：{e}");
            return Vec::new();
        }
    };
    let rows = match store.running() {
        Ok(rows) => rows,
        Err(e) => {
            eprintln!("[journal] 启动收尾读不出运行中条目：{e}");
            return Vec::new();
        }
    };
    let (writes, kept) = settle_writes(rows, alive);
    for (sid, list) in writes {
        if let Err(e) = store.write(sid, &list) {
            eprintln!("[journal] 启动收尾写入会话 {sid} 失败：{e}");
        }
    }
    kept
}

/// 启动时因为进程还活着而没收的会话，确认它已经不归任何实例管、这一回合也停了之后补收尾，并推给前端。
/// 2026-12-04 实拍：安装新版时 Meowo 重启，Claude 进程没跟着退出、把回合跑完了；新实例没接上它，
/// 收不到回合结束，对话页一直显示「工作中」，侧栏却已经不亮（hook 记了停）。返回是否写了东西。
pub(crate) fn settle_orphan(app: &tauri::AppHandle, sid: i64) -> bool {
    let batch = {
        let Ok(mut h) = host().lock() else { return false };
        // 本实例的组装器手上还有这个会话没写完的条目：说明已经接上了，不动。
        if h.pending.contains_key(&sid) || h.open_turns.contains_key(&sid) {
            return false;
        }
        let Ok(store) = h.store() else { return false };
        let Ok(rows) = store.running() else { return false };
        let rows: Vec<_> = rows.into_iter().filter(|(s, _)| *s == sid).collect();
        let (writes, _) = settle_writes(rows, |_| false);
        let Some(list) = writes.get(&sid) else { return false };
        let Ok(from) = store.cursor(sid) else { return false };
        let rows = match store.write(sid, list) {
            Ok(rows) => rows,
            Err(e) => {
                eprintln!("[journal] 收尾失联会话 {sid} 失败：{e}");
                return false;
            }
        };
        let cursor = rows.last().map(|r| r.seq).unwrap_or(from);
        JournalBatch { session_id: sid, cursor, from, items: rows.iter().filter_map(to_item).collect(), turns: Vec::new(), reset: false, has_more: false }
    };
    emit(app, vec![batch]);
    true
}

/// 运行中的条目按会话换算成收尾写入；`keep(sid)` 为真的会话不动，原样列在第二个返回值里。
fn settle_writes(rows: Vec<(i64, JournalRow)>, keep: impl Fn(i64) -> bool) -> (BTreeMap<i64, Vec<JournalWrite>>, Vec<i64>) {
    let mut live: HashMap<i64, bool> = HashMap::new();
    // turn 行本身的 updated_at 停在开跑时刻；强退收尾时取同回合在途条目的最新时刻，避免页脚时间倒退到开跑点。
    let mut turn_last_at: HashMap<(i64, String), i64> = HashMap::new();
    for (sid, row) in &rows {
        if let Some(turn_id) = &row.turn_id {
            turn_last_at
                .entry((*sid, turn_id.clone()))
                .and_modify(|at| *at = (*at).max(row.updated_at))
                .or_insert(row.updated_at);
        }
    }
    let mut writes: BTreeMap<i64, Vec<JournalWrite>> = BTreeMap::new();
    for (sid, row) in rows {
        if *live.entry(sid).or_insert_with(|| keep(sid)) {
            continue;
        }
        let Ok(body) = serde_json::from_str::<JournalBody>(&row.body) else { continue };
        let settled_at = row
            .turn_id
            .as_ref()
            .and_then(|turn_id| turn_last_at.get(&(sid, turn_id.clone())).copied())
            .map_or(row.updated_at, |last| last.max(row.updated_at));
        let is_turn = matches!(body, JournalBody::Turn { .. });
        let at = if is_turn { settled_at } else { row.updated_at };
        let Some(settled) = settle_stale(body, at) else { continue };
        let list = writes.entry(sid).or_default();
        // 和停止一样留一行「已中断」，用户看得出这一回合是被打断的，不是正常结束。
        if let JournalBody::Turn { turn_id, .. } = &settled {
            let divider = JournalBody::Status { text: String::new(), label: None, presentation: "interrupted".into() };
            if let Ok(body) = serde_json::to_string(&divider) {
                list.push(JournalWrite { item_id: format!("interrupted:{turn_id}"), kind: "status".into(), turn_id: row.turn_id.clone(), body, at });
            }
        }
        let Ok(body) = serde_json::to_string(&settled) else { continue };
        list.push(JournalWrite { item_id: row.item_id, kind: row.kind, turn_id: row.turn_id, body, at });
    }
    let mut kept: Vec<i64> = live.into_iter().filter_map(|(sid, keep)| keep.then_some(sid)).collect();
    kept.sort_unstable();
    (writes, kept)
}

/// 后台子任务的结局（CLI 会话文件里的完成通知换算出来的）：终态和结论原文。
pub(crate) struct DelegationEnd {
    pub state: JournalToolState,
    pub text: String,
}

pub(crate) struct PendingDelegation {
    pub item_id: String,
    pub seq: i64,
    pub locator: SubagentLocator,
    pub running: bool,
}

/// 回查期间同一条目可能已被新回执改写。只给原条目的原版本补结局。
pub(crate) type RecoveredDelegations = HashMap<String, (i64, DelegationEnd)>;

/// 记成「已中断」或仍在后台运行中的子任务委派。
/// - Meowo 重启时后台子任务会被收成已中断，但 Agent 进程没退出，子任务照常跑完并把通知写进会话文件；
/// - Antigravity 的 `invoke_subagent` 异步启动后在日志里标成 `Running + background`，结局同样落在会话库里。
///
/// 两种情况都交给 `chat::reconcile_delegations` 补齐结局。
pub(crate) fn pending_delegations(sid: i64) -> Vec<PendingDelegation> {
    let rows = {
        let Ok(mut h) = host().lock() else { return Vec::new() };
        let Ok(store) = h.store() else { return Vec::new() };
        let Ok(rows) = store.all(sid) else { return Vec::new() };
        rows
    };
    rows.into_iter().filter_map(|row| {
        let (locator, body) = stranded(&row)?;
        let running = matches!(body, JournalBody::ToolCall { state: JournalToolState::Running, .. });
        Some(PendingDelegation { item_id: row.item_id, seq: row.seq, locator, running })
    }).collect()
}

/// 与展开详情使用同一份定位。旧 Codex 日志只有子线程编号，不能要求必须有调用编号。
fn stranded(row: &JournalRow) -> Option<(SubagentLocator, JournalBody)> {
    if row.kind != "tool_call" {
        return None;
    }
    let mut body: JournalBody = serde_json::from_str(&row.body).ok()?;
    fill_legacy_subagent(&row.item_id, &mut body);
    let JournalBody::ToolCall { tool_kind: ToolKind::Agent, state, background, subagent: Some(loc), .. } = &body else {
        return None;
    };
    let pending = *state == JournalToolState::Interrupted || (*state == JournalToolState::Running && *background);
    if !pending {
        return None;
    }
    if loc.call_id.as_deref().is_none_or(str::is_empty) && loc.threads.is_empty() {
        return None;
    }
    Some((loc.clone(), body))
}

/// 找到结局的已中断委派改成终态，结论换成通知里的原文。
pub(crate) fn settle_delegations(app: &tauri::AppHandle, sid: i64, ends: &RecoveredDelegations) {
    {
        let Ok(mut h) = host().lock() else { return };
        let Ok(store) = h.store() else { return };
        let Ok(rows) = store.all(sid) else { return };
        if h.app.is_none() {
            h.app = Some(app.clone());
        }
        for (item_id, turn_id, body) in delegation_writes(&rows, ends) {
            // 60ms 合并窗口里已有主链回执时，不能用较早的侧车结果覆盖它。
            if !h.pending.get(&sid).is_some_and(|items| items.iter().any(|(id, _)| *id == item_id)) {
                h.queue(sid, item_id, turn_id, body);
            }
        }
    }
    schedule_flush();
}

fn delegation_writes(rows: &[JournalRow], ends: &RecoveredDelegations) -> Vec<(String, Option<String>, JournalBody)> {
    let mut out = Vec::new();
    for row in rows {
        let Some((seq, end)) = ends.get(&row.item_id) else { continue };
        if *seq != row.seq { continue; }
        let Some((_, mut body)) = stranded(row) else { continue };
        if let JournalBody::ToolCall { state, output, background, .. } = &mut body {
            if *state == end.state { continue; }
            *state = end.state;
            *background = false;
            if !end.text.is_empty() {
                *output = Some(end.text.clone());
            }
        }
        out.push((row.item_id.clone(), row.turn_id.clone(), body));
    }
    out
}

/// 强退前没收尾的一条改成终态：回合、工具、改动记为已中断（时间取它最后一次更新），流式消息记为写完。
/// 已经是终态的返回 None。
fn settle_stale(mut body: JournalBody, at: i64) -> Option<JournalBody> {
    use meowo_protocol::journal::JournalTurnState;
    match &mut body {
        JournalBody::ToolCall { state, .. } | JournalBody::Diff { state, .. } if *state == JournalToolState::Running => {
            *state = JournalToolState::Interrupted;
        }
        JournalBody::Message { state, .. } if *state == Some(JournalItemState::Running) => {
            *state = Some(JournalItemState::Completed);
        }
        JournalBody::Turn { state, completed_at, .. } if *state == JournalTurnState::Running => {
            *state = JournalTurnState::Interrupted;
            *completed_at = Some(at);
        }
        // 等人作答的卡：进程已经不在，卡不会再有人接，记成已撤回（不再弹出）。
        JournalBody::Request { state, .. } if *state == meowo_protocol::journal::JournalRequestState::Pending => {
            *state = meowo_protocol::journal::JournalRequestState::Cancelled;
        }
        _ => return None,
    }
    Some(body)
}

// ─── 和旧的 ChatItem 互转 ───────────────────────────────────────────────────
// 导入旧会话时 ChatItem → 日志；历史接口（手机页、旧时间线）读日志时 日志 → ChatItem。

use meowo_protocol::ipc::{ChatItem, ToolDetail, ToolKind};
use meowo_protocol::journal::{JournalItemState, JournalRole, JournalToolState};

/// 一条要导入的条目：(条目 id, 回合 id, 内容, 时间毫秒)。
pub(crate) type ImportRow = (String, Option<String>, JournalBody, i64);

/// `2026-11-04T07:12:03.123Z` 之类 → 毫秒。只认 UTC 的 `YYYY-MM-DDTHH:MM:SS` 前缀，读不懂返回 None。
fn stamp_ms(ts: &str) -> Option<i64> {
    let b = ts.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[10] != b'T' {
        return None;
    }
    let n = |r: std::ops::Range<usize>| ts.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let (hh, mm, ss) = (n(11..13)?, n(14..16)?, n(17..19)?);
    // Howard Hinnant 的 days_from_civil。
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 86_400) + hh * 3_600 + mm * 60 + ss) * 1_000)
}

fn ms_stamp(ms: i64) -> String {
    crate::diaglog::utc_stamp(std::time::UNIX_EPOCH + Duration::from_millis(ms.max(0) as u64))
}

/// 旧会话（CLI 会话文件解析出的 ChatItem）→ 日志条目，按原顺序。工具调用和它的结果合成一条。
pub(crate) fn from_chat_items(items: &[ChatItem], fallback_at: i64) -> Vec<ImportRow> {
    let mut out: Vec<ImportRow> = Vec::new();
    let mut tools: HashMap<String, usize> = HashMap::new();
    let at = |ts: &Option<String>| ts.as_deref().and_then(stamp_ms).unwrap_or(fallback_at);
    let message = |role, text: &String| JournalBody::Message { role, text: text.clone(), state: None };
    // 流式片段拼成的那一行：(行下标, 角色)。Kimi 的回复在会话文件里只有 content.part 片段、没有定稿
    // （2026-12-02 读 wire.jsonl 确认），跳过片段就整段丢了；相邻片段拼成一条，同 reducer 的合并规则。
    let mut open_delta: Option<(usize, JournalRole)> = None;
    for item in items {
        let delta = match item {
            ChatItem::AssistantDelta { id, timestamp, text } => Some((JournalRole::Assistant, id, timestamp, text)),
            ChatItem::ReasoningDelta { id, timestamp, text } => Some((JournalRole::Reasoning, id, timestamp, text)),
            _ => None,
        };
        if let Some((role, id, timestamp, text)) = delta {
            match open_delta {
                Some((i, r)) if r == role => {
                    if let JournalBody::Message { text: acc, .. } = &mut out[i].2 {
                        acc.push_str(text);
                    }
                }
                _ => {
                    open_delta = Some((out.len(), role));
                    out.push((format!("import:{id}"), None, message(role, text), at(timestamp)));
                }
            }
            continue;
        }
        // 片段后面紧跟同角色的定稿：定稿替换拼起来的那行，不重复。
        let finished = match item {
            ChatItem::AssistantText { text, .. } => Some((JournalRole::Assistant, text)),
            ChatItem::Reasoning { text, .. } => Some((JournalRole::Reasoning, text)),
            _ => None,
        };
        if let (Some((i, r)), Some((role, text))) = (open_delta.take(), finished) {
            if r == role {
                out[i].2 = message(role, text);
                continue;
            }
        }
        match item {
            ChatItem::UserText { id, timestamp, text, turn_id, .. } => {
                out.push((format!("import:{id}"), turn_id.clone(), message(JournalRole::User, text), at(timestamp)))
            }
            ChatItem::AssistantText { id, timestamp, text } => {
                out.push((format!("import:{id}"), None, message(JournalRole::Assistant, text), at(timestamp)))
            }
            ChatItem::Reasoning { id, timestamp, text } => {
                out.push((format!("import:{id}"), None, message(JournalRole::Reasoning, text), at(timestamp)))
            }
            ChatItem::TurnError { id, timestamp, label, text } => out.push((
                format!("import:{id}"),
                None,
                JournalBody::Status { text: text.clone(), label: Some(label.clone()), presentation: "error".into() },
                at(timestamp),
            )),
            ChatItem::ToolUse { id, timestamp, name, kind, summary, detail, .. } => {
                tools.insert(id.clone(), out.len());
                out.push((
                    format!("{IMPORT_PREFIX}{id}"),
                    None,
                    JournalBody::ToolCall {
                        name: name.clone(),
                        tool_kind: *kind,
                        detail: detail.clone(),
                        title: summary.clone(),
                        input: None,
                        output: None,
                        // 历史里没有结果的调用不会再跑完，按已结束显示。
                        state: JournalToolState::Completed,
                        exit_code: None,
                        background: false,
                        // 条目 id 加了导入前缀：记下原始 id，展开子任务时按它在会话文件里认委派。
                        subagent: (*kind == ToolKind::Agent).then(|| SubagentLocator { call_id: Some(id.clone()), threads: Vec::new() }),
                    },
                    at(timestamp),
                ));
            }
            ChatItem::ToolResult { tool_use_id, text, is_error, exit_code, interrupted, subagent, .. } => {
                let Some(&i) = tool_use_id.as_ref().and_then(|t| tools.get(t)) else { continue };
                if let JournalBody::ToolCall { output, state, exit_code: code, .. } = &mut out[i].2 {
                    *output = Some(text.clone()).filter(|t| !t.is_empty());
                    // 一次性导入没有旧进程的订阅。仅有启动回执时沿用失联任务的中断语义，
                    // 后面同一调用若还有结局回执，仍由它定稿。
                    *state = if *interrupted || subagent.as_ref().is_some_and(|o| o.interrupted) {
                        JournalToolState::Interrupted
                    } else if *is_error || subagent.as_ref().is_some_and(|o| o.failed > 0) {
                        JournalToolState::Failed
                    } else if subagent.as_ref().is_some_and(|o| o.running > 0) {
                        JournalToolState::Interrupted
                    } else {
                        JournalToolState::Completed
                    };
                    *code = exit_code.map(i64::from);
                }
            }
            ChatItem::Meta { id, timestamp, kind, .. } => {
                let presentation = match kind.as_str() {
                    "compact" => "compaction",
                    "interrupted" | "delegated" | "reassigned" | "delegationFailed" | "delegationUnconfirmed" => kind.as_str(),
                    _ => continue,
                };
                out.push((
                    format!("import:{id}"),
                    None,
                    JournalBody::Status { text: String::new(), label: None, presentation: presentation.into() },
                    at(timestamp),
                ));
            }
            ChatItem::AssistantDelta { .. } | ChatItem::ReasoningDelta { .. } | ChatItem::PromptQueued { .. } => {}
        }
    }
    out
}

/// 一次工具调用在旧时间线里是两条：调用（ToolUse）和结果（ToolResult，跑完才有）。
fn tool_items(
    out: &mut Vec<ChatItem>,
    item: &JournalItem,
    use_: (String, ToolKind, String, Option<ToolDetail>),
    result: Option<(String, JournalToolState, Option<i64>, bool)>,
) {
    tool_items_with_plan(out, item, use_, result, None);
}

fn tool_items_with_plan(
    out: &mut Vec<ChatItem>,
    item: &JournalItem,
    use_: (String, ToolKind, String, Option<ToolDetail>),
    result: Option<(String, JournalToolState, Option<i64>, bool)>,
    plan: Option<String>,
) {
    let timestamp = Some(ms_stamp(item.created_at));
    let (name, kind, summary, detail) = use_;
    let delegation = kind == ToolKind::Agent;
    out.push(ChatItem::ToolUse {
        id: item.id.clone(),
        timestamp: timestamp.clone(),
        name,
        kind,
        summary,
        subagent: None,
        detail,
        plan,
    });
    // 后台子代理在跑时已经有启动回执（同前端 journal.ts、journalSteps.ts）：照样给回执，由 mark_delegation 记成在跑。
    if let Some((text, state, exit_code, _)) = result.filter(|(text, state, _, bg)| {
        *state != JournalToolState::Running || (delegation && (*bg || !text.is_empty()))
    }) {
        out.push(ChatItem::ToolResult {
            id: format!("{}:result", item.id),
            // 回执的时间是条目最后一次更新（跑完那一刻）：和调用同一时刻的话耗时恒为 0，工具行不显示耗时。
            timestamp: Some(ms_stamp(item.updated_at)),
            tool_use_id: Some(item.id.clone()),
            text,
            is_error: state == JournalToolState::Failed,
            subagent: None,
            patch: None,
            exit_code: exit_code.and_then(|c| i32::try_from(c).ok()),
            count: None,
            interrupted: state == JournalToolState::Interrupted,
        });
    }
}

/// 派子代理的工具卡画成子任务块：调用上挂任务描述，回执上挂结局（同前端 journal.ts 的 delegation）。
/// `count` 是派出的子任务数（子任务定位里的子会话数，见 [`SubagentLocator::count`]）。
fn mark_delegation(items: &mut [ChatItem], title: &str, count: u32, state: JournalToolState) {
    for chat in items {
        match chat {
            ChatItem::ToolUse { subagent, .. } => {
                *subagent = Some(meowo_protocol::ipc::SubagentRef { description: title.to_string(), agent_type: None, count });
            }
            ChatItem::ToolResult { subagent, .. } => {
                let (completed, failed) = match state {
                    JournalToolState::Completed => (count, 0),
                    JournalToolState::Failed => (0, count),
                    _ => (0, 0),
                };
                *subagent = Some(meowo_protocol::ipc::SubagentOutcome {
                    running: if state == JournalToolState::Running { count } else { 0 },
                    completed,
                    failed,
                    background_running: false,
                    task_id: None,
                    interrupted: state == JournalToolState::Interrupted,
                });
            }
            _ => {}
        }
    }
}

/// 还在后台跑的命令：启动回执照样给，回执上记一个在跑的后台任务——和终端会话解析后台命令启动回执的形状一样
/// （meowo-agent claude 插件的 detect_result），停靠栏的「后台命令」和工具行据此认出它还在跑。
/// 同前端 journal.ts、journalSteps.ts。
fn background_receipt(item: &JournalItem, text: &str) -> ChatItem {
    ChatItem::ToolResult {
        id: format!("{}:result", item.id),
        timestamp: Some(ms_stamp(item.updated_at)),
        tool_use_id: Some(item.id.clone()),
        text: text.to_string(),
        is_error: false,
        subagent: Some(meowo_protocol::ipc::SubagentOutcome {
            running: 1,
            completed: 0,
            failed: 0,
            background_running: false,
            task_id: None,
            interrupted: false,
        }),
        patch: None,
        exit_code: None,
        count: None,
        interrupted: false,
    }
}

/// 计划卡标题：正文第一行非空文字，去掉 Markdown 标题井号，过长截断。
fn plan_title(text: &str) -> String {
    let line = text.lines().map(|l| l.trim().trim_start_matches('#').trim()).find(|l| !l.is_empty()).unwrap_or("");
    line.chars().take(80).collect()
}

/// 重试分隔行的 kind：`retry:` + JSON（label 可空、text 是最近一次原因）。前端 journal.ts 同样编码。
pub(crate) fn retry_kind(label: Option<&str>, text: &str) -> String {
    format!("retry:{}", serde_json::json!({ "label": label, "text": text }))
}

/// 日志 → ChatItem（历史接口用：手机页和还没换掉的旧时间线）。回合条目不出现在时间线里。
pub(crate) fn to_chat_items(items: &[JournalItem]) -> Vec<ChatItem> {
    let mut out = Vec::new();
    for item in items {
        let id = item.id.clone();
        let timestamp = Some(ms_stamp(item.created_at));
        match &item.body {
            JournalBody::Message { text, .. } if text.trim().is_empty() => {}
            JournalBody::Message { role: JournalRole::User, text, .. } => out.push(ChatItem::UserText {
                id,
                timestamp,
                text: text.clone(),
                interjected: false,
                turn_id: item.turn_id.clone(),
                to_agent: None,
            }),
            // 正文进行中也给定稿类型：前端的 reducer 会把相邻的增量并进上一条正文，两条回复会粘成一条。
            JournalBody::Message { role: JournalRole::Assistant, text, .. } => {
                out.push(ChatItem::AssistantText { id, timestamp, text: text.clone() })
            }
            JournalBody::Message { role: JournalRole::Reasoning, text, state } => out.push(match state {
                Some(JournalItemState::Running) => ChatItem::ReasoningDelta { id, timestamp, text: text.clone() },
                _ => ChatItem::Reasoning { id, timestamp, text: text.clone() },
            }),
            JournalBody::ToolCall { name, tool_kind, detail, title, output, state, exit_code, background, subagent, .. } => {
                let from = out.len();
                tool_items(
                    &mut out,
                    item,
                    // 修好之前写进库的 ACP 编辑详情是整份文件全文（一次 1.6MB），读出时剥成改动段。
                    (name.clone(), *tool_kind, title.clone(), detail.clone().map(crate::acp::acp_journal::slim_detail)),
                    Some((output.clone().unwrap_or_default(), *state, *exit_code, *background)),
                );
                if *tool_kind == ToolKind::Agent {
                    mark_delegation(&mut out[from..], title, subagent.as_ref().map_or(1, SubagentLocator::count), *state);
                } else if *background && *state == JournalToolState::Running {
                    out.push(background_receipt(item, output.as_deref().unwrap_or_default()));
                }
            }
            JournalBody::Diff { files, state } => {
                // 只新建文件的是「写入」，其余是「编辑」（与终端会话的 apply_patch 解析一致）。
                let kind = if !files.is_empty() && files.iter().all(|f| f.op == "add") { ToolKind::Write } else { ToolKind::Edit };
                let summary = files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>().join(", ");
                let detail = (!files.is_empty()).then(|| ToolDetail::Patch { files: files.clone() });
                tool_items(&mut out, item, ("apply_patch".into(), kind, summary, detail), Some((String::new(), *state, None, false)));
            }
            JournalBody::Status { presentation, text, label } => match presentation.as_str() {
                "compaction" => out.push(ChatItem::Meta { id, timestamp, kind: "compact".into(), compaction: None }),
                "interrupted" | "delegated" | "reassigned" | "delegationFailed" | "delegationUnconfirmed" =>
                    out.push(ChatItem::Meta { id, timestamp, kind: presentation.clone(), compaction: None }),
                "error" => out.push(ChatItem::TurnError { id, timestamp, label: label.clone().unwrap_or_default(), text: text.clone() }),
                // 计划：做成带计划正文的工具卡，底栏「计划」面板和 Claude/Kimi 的计划走同一个入口（latestPlan）。
                "plan" => tool_items_with_plan(
                    &mut out,
                    item,
                    ("update_plan".into(), ToolKind::Other, plan_title(text), None),
                    Some((String::new(), JournalToolState::Completed, None, false)),
                    Some(text.clone()),
                ),
                // 正在重试：分隔行，meta 只有 kind 一个字段，标签和原因编进去（同 handoff: 前缀的做法）。
                "retry" => out.push(ChatItem::Meta { id, timestamp, kind: retry_kind(label.as_deref(), text), compaction: None }),
                "clear" => out.push(ChatItem::Meta { id, timestamp, kind: "context-cleared".into(), compaction: None }),
                // notice 和读不懂的 presentation：按普通提示行显示（契约 JournalBody 注释的约定），同前端 noticeKind。
                _ => {
                    let shown = if text.is_empty() { label.clone().unwrap_or_default() } else { text.clone() };
                    if !shown.is_empty() {
                        out.push(ChatItem::Meta { id, timestamp, kind: format!("notice:{shown}"), compaction: None });
                    }
                }
            },
            // 答过、撤回的审批和提问：一行记录（重开会话也在）。等待中的卡由审批表弹出，这里不重复画。
            JournalBody::Request { state, .. } if *state != meowo_protocol::journal::JournalRequestState::Pending => {
                out.push(ChatItem::Meta { id, timestamp, kind: request_kind(&item.body), compaction: None });
            }
            JournalBody::Turn { .. } | JournalBody::Request { .. } => {}
        }
    }
    out
}

/// 审批/提问记录行的 kind：`request:` 加条目原文（同 retry: 的编码，meta 只有 kind 一个字段）。
pub(crate) fn request_kind(body: &JournalBody) -> String {
    format!("request:{}", serde_json::to_string(body).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_commands_follow_item_identity_and_host_lifetime() {
        use crate::acp::adapter::{background_counts, bind, unbind, Kind};
        let busy_shells = |id| background_counts(id).shells;
        use JournalToolState::{Completed, Failed, Interrupted, Running};
        let sid = -94539;
        let mut host = Host::default();
        let mut put = |id: &str, tool_kind, state, background| {
            host.queue(sid, id.into(), None, JournalBody::ToolCall {
                name: "shell".into(), tool_kind, detail: None, title: "cmd".into(), input: None,
                output: None, state, exit_code: None, background, subagent: None,
            });
        };
        bind(sid, Kind::Codex);
        put("fg", ToolKind::Run, Running, false);
        put("agent", ToolKind::Agent, Running, true);
        assert_eq!(busy_shells(sid), 0);
        for id in ["a", "a", "b", "c", "d"] {
            put(id, ToolKind::Run, Running, true);
        }
        assert_eq!(busy_shells(sid), 4);
        assert_eq!(busy_shells(sid - 1), 0);
        for (id, state) in [("a", Completed), ("b", Failed), ("c", Interrupted)] {
            put(id, ToolKind::Run, state, false);
        }
        unbind(sid, Kind::Claude);
        assert_eq!(busy_shells(sid), 1);
        unbind(sid, Kind::Codex);
        put("late", ToolKind::Run, Running, true);
        assert_eq!(busy_shells(sid), 0);
        bind(sid, Kind::Codex);
        assert_eq!(busy_shells(sid), 0);
        unbind(sid, Kind::Codex);
        bind(sid, Kind::KimiKap);
        put("agent", ToolKind::Agent, Running, true);
        put("agent", ToolKind::Agent, Running, true);
        let counts = background_counts(sid);
        assert!(counts.busy());
        assert_eq!((counts.subagents, counts.shells), (1, 0));
        put("agent", ToolKind::Agent, Completed, false);
        assert!(!background_counts(sid).busy());
        unbind(sid, Kind::KimiKap);
    }

    /// 对话模式写进库的工具输出带着 CLI 另存截图的路径（2026-12-08 kimi-cu 截图实测，已写进库的旧条目
    /// 也是这样）：读出时这一行改成普通文字，前端不会拿它去加载；指向 Meowo 图片目录的引用行原样保留。
    #[test]
    fn untrusted_image_refs_are_neutralized_when_read() {
        let ours = meowo_agent::images::images_root().unwrap().join("tool").join("a.png");
        let output = format!(
            "{{\"pid\": 1}}\n[Image: source: C:\\Users\\me\\.claude\\projects\\C--repo\\s1\\tool-results\\mcp-kimi-cu-blob-1-a.png]\n[Image: source: {}]",
            ours.display()
        );
        let body = JournalBody::ToolCall {
            name: "mcp__kimi-cu__get_app_state".into(),
            tool_kind: ToolKind::Other,
            detail: None,
            title: String::new(),
            input: None,
            output: Some(output),
            state: JournalToolState::Completed,
            exit_code: None,
            background: false,
            subagent: None,
        };
        let row = JournalRow {
            item_id: "tool:1".into(),
            ord: 1,
            seq: 1,
            kind: "tool_call".into(),
            turn_id: None,
            body: serde_json::to_string(&body).unwrap(),
            created_at: 0,
            updated_at: 0,
        };
        let JournalBody::ToolCall { output: Some(text), .. } = to_item(&row).unwrap().body else { panic!() };
        assert!(text.contains("[Image source: C:\\Users\\me\\.claude\\projects"), "{text}");
        assert!(!text.contains("[Image: source: C:\\Users\\me"), "{text}");
        assert!(text.ends_with(&format!("[Image: source: {}]", ours.display())), "{text}");
    }

    #[test]
    fn host_tracks_the_running_turn_per_session() {
        use meowo_protocol::journal::JournalTurnState;
        let turn = |id: &str, state| JournalBody::Turn { turn_id: id.into(), state, started_at: Some(1), completed_at: None };
        let mut h = Host::default();
        h.queue(1, "turn:t1".into(), Some("t1".into()), turn("t1", JournalTurnState::Running));
        h.queue(2, "turn:x".into(), Some("x".into()), turn("x", JournalTurnState::Running));
        assert_eq!(h.open_turns.get(&1).map(String::as_str), Some("t1"));
        // 旧回合的收尾晚到，不清掉新回合。
        h.queue(1, "turn:t2".into(), Some("t2".into()), turn("t2", JournalTurnState::Running));
        h.queue(1, "turn:t1".into(), Some("t1".into()), turn("t1", JournalTurnState::Completed));
        assert_eq!(h.open_turns.get(&1).map(String::as_str), Some("t2"));
        h.queue(1, "turn:t2".into(), Some("t2".into()), turn("t2", JournalTurnState::Interrupted));
        assert_eq!(h.open_turns.get(&1), None);
        assert_eq!(h.open_turns.get(&2).map(String::as_str), Some("x"));
    }

    #[test]
    fn settle_writes_skips_kept_sessions_and_reports_them() {
        use meowo_protocol::journal::JournalTurnState;
        let row = |id: &str, body: &JournalBody| JournalRow {
            item_id: id.into(), ord: 0, seq: 0, kind: kind_of(body).into(), turn_id: Some("t".into()),
            body: serde_json::to_string(body).unwrap(), created_at: 1, updated_at: 5,
        };
        let turn = JournalBody::Turn { turn_id: "t".into(), state: JournalTurnState::Running, started_at: Some(1), completed_at: None };
        let rows = vec![(1, row("turn:t", &turn)), (2, row("turn:t", &turn)), (2, row("turn:t", &turn))];
        let (writes, kept) = settle_writes(rows, |sid| sid == 2);
        assert_eq!(kept, vec![2]);
        assert!(!writes.contains_key(&2));
        let ids: Vec<&str> = writes[&1].iter().map(|w| w.item_id.as_str()).collect();
        assert_eq!(ids, vec!["interrupted:t", "turn:t"]);
    }

    #[test]
    fn settle_writes_uses_latest_turn_activity_timestamp() {
        use meowo_protocol::journal::JournalTurnState;
        let row = |id: &str, body: &JournalBody, updated_at: i64| JournalRow {
            item_id: id.into(), ord: 0, seq: 0, kind: kind_of(body).into(), turn_id: Some("t".into()),
            body: serde_json::to_string(body).unwrap(), created_at: 1, updated_at,
        };
        let turn = JournalBody::Turn { turn_id: "t".into(), state: JournalTurnState::Running, started_at: Some(1), completed_at: None };
        let tool = JournalBody::ToolCall {
            name: "shell".into(), tool_kind: ToolKind::Run, detail: None, title: "git status".into(),
            input: None, output: None, state: JournalToolState::Running, exit_code: None,
            background: false, subagent: None,
        };
        let (writes, _) = settle_writes(vec![(1, row("turn:t", &turn, 5)), (1, row("tool:1", &tool, 20))], |_| false);
        let list = &writes[&1];
        let interrupted = list.iter().find(|w| w.item_id == "interrupted:t").unwrap();
        assert_eq!(interrupted.at, 20);
        let settled_turn = list.iter().find(|w| w.item_id == "turn:t").unwrap();
        let parsed: JournalBody = serde_json::from_str(&settled_turn.body).unwrap();
        assert!(matches!(parsed, JournalBody::Turn { state: JournalTurnState::Interrupted, completed_at: Some(20), .. }));
    }

    #[test]
    fn interrupted_delegation_can_have_only_a_thread_id() {
        let row = |threads: Vec<String>| JournalRow {
            item_id: "codex:t:subagent-child".into(), ord: 1, seq: 5, kind: "tool_call".into(),
            turn_id: Some("t".into()), created_at: 1, updated_at: 5,
            body: serde_json::to_string(&JournalBody::ToolCall {
                name: "spawn_agent".into(), tool_kind: ToolKind::Agent, detail: None,
                title: "核对".into(), input: None, output: None, state: JournalToolState::Interrupted,
                exit_code: None, background: false, subagent: Some(SubagentLocator { call_id: None, threads }),
            }).unwrap(),
        };
        assert!(stranded(&row(vec!["child".into()])).is_some());
        assert!(stranded(&row(vec![])).is_none());
    }

    #[test]
    fn stranded_delegation_takes_the_found_end() {
        let row = |id: &str, body: &JournalBody| JournalRow {
            item_id: id.into(), ord: 0, seq: 0, kind: kind_of(body).into(), turn_id: Some("t".into()),
            body: serde_json::to_string(body).unwrap(), created_at: 1, updated_at: 5,
        };
        let agent = |state: JournalToolState, call: &str| JournalBody::ToolCall {
            name: "Agent".into(), tool_kind: ToolKind::Agent, detail: None, title: "拆分地图".into(), input: None,
            output: Some("Async agent launched successfully.".into()), state, exit_code: None, background: true,
            subagent: Some(SubagentLocator { call_id: Some(call.into()), threads: Vec::new() }),
        };
        let rows = vec![
            row("claude:tool:a", &agent(JournalToolState::Interrupted, "a")),
            row("claude:tool:b", &agent(JournalToolState::Completed, "b")),
            row("claude:tool:c", &agent(JournalToolState::Interrupted, "c")),
        ];
        let ends: RecoveredDelegations = [
            ("claude:tool:a".to_string(), (0, DelegationEnd { state: JournalToolState::Completed, text: "完成".into() })),
            ("claude:tool:b".to_string(), (0, DelegationEnd { state: JournalToolState::Failed, text: "不该动".into() })),
            ("claude:tool:c".to_string(), (1, DelegationEnd { state: JournalToolState::Completed, text: "版本已变".into() })),
        ]
        .into();
        let writes = delegation_writes(&rows, &ends);
        assert_eq!(writes.len(), 1, "只改已中断且找到结局的：{writes:?}");
        let (id, turn, body) = &writes[0];
        assert_eq!((id.as_str(), turn.as_deref()), ("claude:tool:a", Some("t")));
        let JournalBody::ToolCall { state, output, background, .. } = body else { panic!() };
        assert_eq!((*state, output.as_deref(), *background), (JournalToolState::Completed, Some("完成"), false));
    }

    #[test]
    fn stale_running_items_settle_as_interrupted() {
        use meowo_protocol::journal::JournalTurnState;
        let turn = JournalBody::Turn { turn_id: "t1".into(), state: JournalTurnState::Running, started_at: Some(1), completed_at: None };
        assert_eq!(
            settle_stale(turn, 9),
            Some(JournalBody::Turn { turn_id: "t1".into(), state: JournalTurnState::Interrupted, started_at: Some(1), completed_at: Some(9) })
        );
        let msg = JournalBody::Message { role: JournalRole::Assistant, text: "半句".into(), state: Some(JournalItemState::Running) };
        assert!(matches!(settle_stale(msg, 9), Some(JournalBody::Message { state: Some(JournalItemState::Completed), .. })));
        let done = JournalBody::Turn { turn_id: "t0".into(), state: JournalTurnState::Completed, started_at: None, completed_at: Some(2) };
        assert_eq!(settle_stale(done, 9), None);
        use meowo_protocol::journal::{JournalRequestKind, JournalRequestState};
        let card = |state| JournalBody::Request {
            request_id: "r1".into(), request_kind: JournalRequestKind::Approval, tool_name: "Bash".into(), title: "rm".into(),
            input: "{}".into(), subject: None, plan: None, state, answer: None,
        };
        assert_eq!(settle_stale(card(JournalRequestState::Pending), 9), Some(card(JournalRequestState::Cancelled)));
        assert_eq!(settle_stale(card(JournalRequestState::Resolved), 9), None);
        // 时间线：等待的不画（审批表弹卡），答过的一行记录。
        let item = |state| JournalItem { id: "request:r1".into(), ord: 1, seq: 1, turn_id: None, created_at: 5, updated_at: 5, body: card(state) };
        assert!(to_chat_items(&[item(JournalRequestState::Pending)]).is_empty());
        match &to_chat_items(&[item(JournalRequestState::Cancelled)])[..] {
            [ChatItem::Meta { kind, .. }] => assert!(kind.starts_with("request:{") && kind.contains("\"state\":\"cancelled\"")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn stamp_round_trips() {
        let ms = stamp_ms("2026-11-04T07:12:03.123Z").unwrap();
        assert_eq!(ms_stamp(ms), "2026-11-04T07:12:03Z");
        assert_eq!(stamp_ms("昨天"), None);
    }

    /// 清空、普通提示和读不懂的 presentation 不丢（redteam-10 F2：契约注释写「按普通提示显示」，以前直接丢）。
    #[test]
    fn clear_notice_and_unknown_status_reach_the_timeline() {
        let item = |id: &str, body: JournalBody| JournalItem { id: id.into(), ord: 1, seq: 1, created_at: 0, updated_at: 0, turn_id: None, body };
        let status = |text: &str, label: Option<&str>, presentation: &str| JournalBody::Status { text: text.into(), label: label.map(Into::into), presentation: presentation.into() };
        let kinds: Vec<String> = to_chat_items(&[
            item("c", status("", None, "clear")),
            item("n", status("已切到只读", None, "notice")),
            item("u", status("", Some("新来的提示"), "someday")),
            item("e", status("", None, "someday")),
        ])
        .into_iter()
        .map(|i| match i { ChatItem::Meta { kind, .. } => kind, other => panic!("{other:?}") })
        .collect();
        assert_eq!(kinds, ["context-cleared", "notice:已切到只读", "notice:新来的提示"]);
    }

    #[test]
    fn delegation_handover_and_user_interrupt_survive_history_conversion() {
        for kind in ["delegated", "reassigned", "delegationFailed", "delegationUnconfirmed", "interrupted"] {
            let status = JournalItem {
                id: "status".into(), ord: 2, seq: 3, created_at: 1, updated_at: 2, turn_id: Some("t".into()),
                body: JournalBody::Status { text: String::new(), label: None, presentation: kind.into() },
            };
            let items = to_chat_items(&[status]);
            assert!(matches!(items.as_slice(), [ChatItem::Meta { kind: shown, .. }] if shown == kind), "{kind}: {items:?}");
        }
    }

    #[test]
    fn plan_and_retry_reach_the_timeline() {
        let item = |id: &str, body: JournalBody| JournalItem { id: id.into(), ord: 1, seq: 1, created_at: 0, updated_at: 0, turn_id: None, body };
        let out = to_chat_items(&[
            item("p", JournalBody::Status { text: "## 改登录页\n1. 拆表单".into(), label: None, presentation: "plan".into() }),
            item("r", JournalBody::Status { text: "Backend down".into(), label: Some("2".into()), presentation: "retry".into() }),
        ]);
        assert!(matches!(&out[0], ChatItem::ToolUse { summary, plan: Some(p), .. } if summary == "改登录页" && p.starts_with("## 改登录页")));
        assert!(matches!(&out[2], ChatItem::Meta { kind, .. } if kind == r#"retry:{"label":"2","text":"Backend down"}"#));
    }

    /// 两端同一规则：前端 journal.test.ts 的同名用例。
    #[test]
    fn delegations_become_subagent_blocks() {
        let item = |id: &str, state, threads: &[&str]| JournalItem {
            id: id.into(), ord: 1, seq: 1, created_at: 0, updated_at: 0, turn_id: None,
            body: JournalBody::ToolCall {
                name: "spawn_agent".into(), tool_kind: ToolKind::Agent, detail: None, title: "查一下".into(),
                input: None, output: None, state, exit_code: None, background: false,
                subagent: (!threads.is_empty()).then(|| SubagentLocator { call_id: None, threads: threads.iter().map(|t| t.to_string()).collect() }),
            },
        };
        let out = to_chat_items(&[item("a", JournalToolState::Completed, &["t1", "t2"])]);
        assert!(matches!(&out[0], ChatItem::ToolUse { subagent: Some(s), .. } if s.description == "查一下" && s.count == 2));
        assert!(matches!(&out[1], ChatItem::ToolResult { subagent: Some(o), .. } if o.completed == 2 && !o.interrupted));
        let out = to_chat_items(&[item("b", JournalToolState::Interrupted, &[])]);
        assert!(matches!(&out[1], ChatItem::ToolResult { subagent: Some(o), .. } if o.completed == 0 && o.interrupted));
        assert_eq!(to_chat_items(&[item("c", JournalToolState::Running, &[])]).len(), 1);
        // 后台子代理：在跑但已有启动回执，回执上记成在跑（同前端 journalSteps.test.ts）。
        let mut bg = item("d", JournalToolState::Running, &[]);
        if let JournalBody::ToolCall { output, .. } = &mut bg.body {
            *output = Some("Async agent launched successfully.".into());
        }
        let out = to_chat_items(&[bg]);
        assert!(matches!(&out[1], ChatItem::ToolResult { subagent: Some(o), .. } if o.running == 1 && o.completed == 0 && !o.interrupted));
    }

    #[test]
    fn parity_old_opencode_tools_recover_only_from_their_own_input() {
        let read = |id: &str, input: &str| {
            let body = JournalBody::ToolCall {
                name: "write".into(), tool_kind: ToolKind::Edit, detail: None, title: "a.txt".into(),
                input: Some(input.into()), output: None, state: JournalToolState::Completed, exit_code: None,
                background: false, subagent: None,
            };
            to_item(&JournalRow {
                item_id: id.into(), ord: 0, seq: 0, kind: kind_of(&body).into(), turn_id: Some("t".into()),
                body: serde_json::to_string(&body).unwrap(), created_at: 1, updated_at: 5,
            }).unwrap().body
        };
        let input = r#"{"filePath":"a.txt","content":"hi"}"#;
        assert!(matches!(read("oc:tool:t", input), JournalBody::ToolCall { tool_kind: ToolKind::Write, detail: Some(_), .. }));
        assert!(matches!(read("other:t", input), JournalBody::ToolCall { tool_kind: ToolKind::Edit, detail: None, .. }));
        assert!(matches!(read("oc:tool:t", "{bad"), JournalBody::ToolCall { detail: None, .. }));
    }

    /// 记子任务定位之前写进库的派子代理工具卡：读出时补上定位。导入条目按导入前缀认，
    /// 适配器写的交给各家日志转换器认（Claude 的条目 id、Codex input 里的子线程 id）。已有定位的不动。
    #[test]
    fn legacy_delegations_get_a_locator_when_read() {
        let body = |input: Option<&str>| JournalBody::ToolCall {
            name: "Agent".into(), tool_kind: ToolKind::Agent, detail: None, title: "查".into(),
            input: input.map(str::to_string), output: None, state: JournalToolState::Completed, exit_code: None, background: false, subagent: None,
        };
        let located = |id: &str, input: Option<&str>| {
            let mut b = body(input);
            fill_legacy_subagent(id, &mut b);
            match b { JournalBody::ToolCall { subagent, .. } => subagent, _ => unreachable!() }
        };
        assert_eq!(located("import:toolu_1", None).and_then(|l| l.call_id), Some("toolu_1".into()));
        assert_eq!(located("claude:tool:toolu_2", Some("{}")).and_then(|l| l.call_id), Some("toolu_2".into()));
        assert_eq!(located("codex:w", Some(r#"{"receiverThreadIds":["th1"]}"#)).map(|l| l.threads), Some(vec!["th1".to_string()]));
        assert_eq!(located("acp:tool:x", None), None);
        let mut kept = JournalBody::ToolCall {
            name: "Agent".into(), tool_kind: ToolKind::Agent, detail: None, title: "查".into(), input: None, output: None,
            state: JournalToolState::Completed, exit_code: None, background: false,
            subagent: Some(SubagentLocator { call_id: Some("own".into()), threads: Vec::new() }),
        };
        fill_legacy_subagent("claude:tool:other", &mut kept);
        assert!(matches!(kept, JournalBody::ToolCall { subagent: Some(l), .. } if l.call_id.as_deref() == Some("own")));
    }

    /// 后台命令在跑：给启动回执，回执上记一个在跑的后台任务；跑完（background 撤掉、state 定稿）就是普通回执。
    /// Codex 那种在跑时输出一段段流进来的命令不带 background，仍然没有回执。同前端 journal.test.ts。
    #[test]
    fn background_command_gets_running_receipt() {
        let item = |state, background: bool| JournalItem {
            id: "claude:tool:t1".into(), ord: 1, seq: 1, created_at: 0, updated_at: 0, turn_id: None,
            body: JournalBody::ToolCall {
                name: "Bash".into(), tool_kind: ToolKind::Run, detail: None, title: "sleep 180".into(), input: None,
                output: Some("Command running in background with ID: b1.".into()), state, exit_code: None, background,
                subagent: None,
            },
        };
        let out = to_chat_items(&[item(JournalToolState::Running, true)]);
        assert_eq!(out.len(), 2);
        assert!(matches!(&out[1], ChatItem::ToolResult { subagent: Some(o), interrupted: false, is_error: false, .. } if o.running == 1));
        let history = from_chat_items(&out, 0);
        assert!(matches!(history[0].2, JournalBody::ToolCall {
            state: JournalToolState::Interrupted, background: false, ..
        }), "旧进程的后台启动回执不能算成功或挂到新进程上");
        let mut finished = out;
        finished.push(to_chat_items(&[item(JournalToolState::Completed, false)]).remove(1));
        assert!(matches!(from_chat_items(&finished, 0)[0].2, JournalBody::ToolCall {
            state: JournalToolState::Completed, background: false, ..
        }));
        assert_eq!(to_chat_items(&[item(JournalToolState::Running, false)]).len(), 1, "流式输出中的命令不算后台");
        let out = to_chat_items(&[item(JournalToolState::Completed, false)]);
        assert!(matches!(&out[1], ChatItem::ToolResult { subagent: None, interrupted: false, .. }));
    }

    #[test]
    fn import_joins_stream_deltas() {
        let d = |id: &str, text: &str| ChatItem::AssistantDelta { id: id.into(), timestamp: None, text: text.into() };
        let items = vec![
            ChatItem::UserText { id: "u".into(), timestamp: None, text: "q".into(), interjected: false, turn_id: None, to_agent: None },
            d("a1", "PELI"),
            d("a2", "CAN"),
            ChatItem::UserText { id: "u2".into(), timestamp: None, text: "q2".into(), interjected: false, turn_id: None, to_agent: None },
            d("b1", "par"),
            ChatItem::AssistantText { id: "b".into(), timestamp: None, text: "partial done".into() },
        ];
        let rows = from_chat_items(&items, 0);
        let texts: Vec<&str> = rows
            .iter()
            .filter_map(|r| match &r.2 {
                JournalBody::Message { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, ["q", "PELICAN", "q2", "partial done"]);
    }

    #[test]
    fn import_pairs_tool_results_and_reads_back() {
        let items = vec![
            ChatItem::UserText { id: "u".into(), timestamp: Some("2026-12-01T00:00:00Z".into()), text: "跑一下".into(), interjected: false, turn_id: Some("t".into()), to_agent: None },
            ChatItem::ToolUse { id: "c".into(), timestamp: None, name: "shell".into(), kind: ToolKind::Run, summary: "ls".into(), subagent: None, detail: Some(ToolDetail::Command { command: "ls".into(), description: None }), plan: None },
            ChatItem::ToolResult { id: "r".into(), timestamp: None, tool_use_id: Some("c".into()), text: "a".into(), is_error: true, subagent: None, patch: None, exit_code: Some(1), count: None, interrupted: false },
            ChatItem::AssistantText { id: "a".into(), timestamp: None, text: "好了".into() },
        ];
        let rows = from_chat_items(&items, 5);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].3, stamp_ms("2026-12-01T00:00:00Z").unwrap());
        assert!(matches!(&rows[1].2, JournalBody::ToolCall { state: JournalToolState::Failed, exit_code: Some(1), output: Some(o), .. } if o == "a"));
        let journal: Vec<JournalItem> = rows
            .into_iter()
            .enumerate()
            .map(|(i, (id, turn_id, body, at))| JournalItem { id, ord: i as i64, seq: i as i64, turn_id, created_at: at, updated_at: at, body })
            .collect();
        let back = to_chat_items(&journal);
        assert!(matches!(&back[0], ChatItem::UserText { text, .. } if text == "跑一下"));
        assert!(matches!(&back[1], ChatItem::ToolUse { kind: ToolKind::Run, detail: Some(ToolDetail::Command { .. }), .. }));
        assert!(matches!(&back[2], ChatItem::ToolResult { is_error: true, exit_code: Some(1), .. }));
        assert!(matches!(&back[3], ChatItem::AssistantText { text, .. } if text == "好了"));
    }

    /// 长回合超过一页时，首屏尾部页的 `items` 里不含回合行，`turns` 必须补回该回合的回合行，
    /// 并且 `items` 的起始 `ord` 保持分页下沿不变（不把回合行混进 items 破坏向上翻页）。
    #[test]
    fn live_background_is_pinned_across_long_pages_without_moving_the_floor() {
        use crate::acp::adapter::{bind, unbind, Kind};
        for (sid, kind) in [(-4021, Kind::Codex), (-4022, Kind::KimiKap)] {
            bind(sid, kind);
            let mut host = Host { store: Some(JournalStore::open_in_memory().unwrap()), ..Host::default() };
            let command = |state, background| JournalBody::ToolCall {
                name: "shell".into(), tool_kind: ToolKind::Run, detail: None, title: "cmd".into(),
                input: None, output: None, state, exit_code: None, background, subagent: None,
            };
            host.queue(sid, "long".into(), Some("previous".into()), command(JournalToolState::Running, true));
            for i in 0..=PAGE_ITEMS {
                host.queue(sid, format!("n{i}"), Some("next".into()), command(JournalToolState::Completed, false));
            }
            host.flush_session(sid).unwrap();
            let store = host.store().unwrap();
            let first = page_in(store, sid, None, PAGE_ITEMS).unwrap();
            assert_eq!(first.items.len(), PAGE_ITEMS);
            assert_eq!(first.items[0].id, "n1");
            assert_eq!(first.turns.iter().filter(|t| t.id == "long").count(), 1);
            let earlier = page_in(store, sid, Some(first.items[0].ord), PAGE_ITEMS).unwrap();
            assert_eq!(earlier.items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["long", "n0"]);
            assert!(earlier.turns.is_empty());
            host.queue(sid, "long".into(), None, command(JournalToolState::Failed, false));
            host.flush_session(sid).unwrap();
            assert!(page_in(host.store().unwrap(), sid, None, PAGE_ITEMS).unwrap().turns.is_empty());
            unbind(sid, kind);
        }
    }

    #[test]
    fn page_carries_cropped_turn_rows_without_shifting_floor() {
        use meowo_protocol::journal::JournalTurnState;
        let store = JournalStore::open_in_memory().unwrap();
        let write = |id: &str, turn: &str, body: JournalBody, at: i64| JournalWrite {
            item_id: id.into(),
            kind: kind_of(&body).into(),
            turn_id: Some(turn.into()),
            body: serde_json::to_string(&body).unwrap(),
            at,
        };
        store
            .write(
                7,
                &[
                    write("turn:t0", "t0", JournalBody::Turn { turn_id: "t0".into(), state: JournalTurnState::Completed, started_at: Some(100), completed_at: Some(200) }, 100),
                    write("u0", "t0", JournalBody::Message { role: JournalRole::User, text: "旧".into(), state: Some(JournalItemState::Completed) }, 101),
                    write("turn:t1", "t1", JournalBody::Turn { turn_id: "t1".into(), state: JournalTurnState::Running, started_at: Some(1000), completed_at: None }, 1000),
                    write("u1", "t1", JournalBody::Message { role: JournalRole::User, text: "继续".into(), state: Some(JournalItemState::Completed) }, 1001),
                    write("a1", "t1", JournalBody::Message { role: JournalRole::Assistant, text: "第一步".into(), state: Some(JournalItemState::Completed) }, 2000),
                    write("a2", "t1", JournalBody::Message { role: JournalRole::Assistant, text: "第二步".into(), state: Some(JournalItemState::Completed) }, 3000),
                ],
            )
            .unwrap();
        let batch = page_in(&store, 7, None, 2).unwrap();
        assert!(batch.has_more);
        assert_eq!(batch.items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["a1", "a2"]);
        assert_eq!(batch.turns.len(), 1);
        assert_eq!(batch.turns[0].id, "turn:t1");
        assert!(matches!(batch.turns[0].body, JournalBody::Turn { state: JournalTurnState::Running, started_at: Some(1000), .. }));
    }
}

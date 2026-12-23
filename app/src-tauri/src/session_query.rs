//! 活跃会话查询服务与 Tauri 适配层。

use crate::workspace::workspace_key;
use meowo_agent::SessionRuntime;
use meowo_protocol::delegation::DelegationSessionKind;
use meowo_store::LiveSession;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tauri::State;

/// 罩住单次看板刷新内 counts+list 等多条查询（共享同一次采样）与远程模式的 650ms
/// 轮询:此前 300ms 意味着单开对话窗时每一轮都击穿缓存,Windows 上每轮付一次
/// 30-120ms 的全进程扫描(proc.rs 注释实测)。桌面端历史轮询已降为 2s 兜底
/// (C-14 事件驱动),冷采样频率减半以上,无需再把 TTL 对齐它。
/// 存活展示容忍 ~1s 的陈旧(RESUME_GRACE 是 120s 量级)。
const PROCESS_SNAPSHOT_TTL_MS: i64 = 900;

/// 一次界面刷新里，计数和列表查询共用同一次进程表观察。
#[derive(Default)]
pub(crate) struct ProcessSnapshotCache {
    slot: Mutex<Option<(i64, Arc<std::collections::HashSet<i64>>)>>,
}

impl ProcessSnapshotCache {
    pub(crate) fn snapshot(&self) -> Arc<std::collections::HashSet<i64>> {
        self.snapshot_with(super::now_ms(), super::proc::agent_pids_snapshot)
    }

    fn snapshot_with(
        &self,
        now: i64,
        sample: impl FnOnce() -> std::collections::HashSet<i64>,
    ) -> Arc<std::collections::HashSet<i64>> {
        let mut slot = self.slot.lock().unwrap_or_else(|error| error.into_inner());
        if let Some((sampled_at, pids)) = slot.as_ref() {
            if now.saturating_sub(*sampled_at) < PROCESS_SNAPSHOT_TTL_MS {
                return pids.clone();
            }
        }
        let pids = Arc::new(sample());
        *slot = Some((now, pids.clone()));
        pids
    }
}

/// agent 自建后台会话的索引失效周期。比进程表快照(900ms)宽松:一个会话的**出身**在它整个
/// 生命里不会变,只在新会话出现时才需要重扫,而每次扫描是几个几百字节的 json。
const RUNTIME_SNAPSHOT_TTL_MS: i64 = 3_000;

/// `provider → (session id → 运行形态)`。分两层是为了让热路径按 `&str` 查，不必为每行
/// 会话克隆出一个元组 key。
pub(crate) type SessionRuntimeIndex =
    std::collections::HashMap<&'static str, std::collections::HashMap<String, SessionRuntime>>;

/// agent 自建后台会话的索引缓存。与 [`ProcessSnapshotCache`] 同理:一次界面刷新里
/// 计数与列表两条查询共享同一次扫描。
#[derive(Default)]
pub(crate) struct SessionRuntimeCache {
    slot: Mutex<Option<(i64, Arc<SessionRuntimeIndex>)>>,
}

impl SessionRuntimeCache {
    pub(crate) fn snapshot(&self) -> Arc<SessionRuntimeIndex> {
        self.snapshot_with(super::now_ms(), collect_session_runtimes)
    }

    fn snapshot_with(
        &self,
        now: i64,
        sample: impl FnOnce() -> SessionRuntimeIndex,
    ) -> Arc<SessionRuntimeIndex> {
        let mut slot = self.slot.lock().unwrap_or_else(|error| error.into_inner());
        if let Some((sampled_at, index)) = slot.as_ref() {
            if now.saturating_sub(*sampled_at) < RUNTIME_SNAPSHOT_TTL_MS {
                return index.clone();
            }
        }
        let index = Arc::new(sample());
        *slot = Some((now, index.clone()));
        index
    }
}

/// 扫一遍所有声明了 runtime 能力的 agent。目前只有 claude(FleetView 的后台会话);
/// 没声明的 agent 连一个空 map 都不进索引,查表恒为 miss = 一视同仁。
fn collect_session_runtimes() -> SessionRuntimeIndex {
    meowo_agent::all()
        .iter()
        .filter_map(|plugin| Some((plugin.id().as_str(), plugin.runtime()?.session_runtimes())))
        .collect()
}

/// 该会话是否由 agent 自己的后台守护进程托管(claude FleetView 的 `kind: "bg"`)。
/// 查不到 = 普通会话:索引只是**额外**信息源,缺了它不该改变任何既有判断。
pub(crate) fn is_background(
    index: &SessionRuntimeIndex,
    provider: &str,
    cc_session_id: &str,
) -> bool {
    index
        .get(provider)
        .and_then(|sessions| sessions.get(cc_session_id))
        .is_some_and(|runtime| runtime.background)
}

/// 这个会话该不该从看板上拿掉。
///
/// **后台会话一律拿掉**：它们是 agent 自己在会话中途派生的，用户没开过、看不懂凭空多出的
/// 卡片，而且几乎操作不了——键盘输入无效（worker 不消费 stdin），发消息守护进程虽收下但
/// 手动模式下不执行（取证见 `bgpty.rs` 的模块文档）。给它一张和普通会话一样的卡，等于
/// 承诺了一堆做不到的事。
///
/// 源会话卡上也**不留痕**（不标「+N 后台作业」之类的数）：用户既处理不了这些作业，一个
/// 数字除了让人困惑并无用处。代价是后台作业在 meowo 里彻底不可见——这是明确的取舍：宁可
/// 少显示，也不要一屏点开全是死胡同的卡片。要处理它们请回派出它们的终端。
pub(crate) fn hidden_background(
    index: &SessionRuntimeIndex,
    provider: &str,
    cc_session_id: &str,
) -> bool {
    // 眼下就是 is_background 本身。留一个独立名字是因为两者问的是**不同的问题**——
    // 「它是不是后台会话」与「它该不该从看板上消失」——把后者写成前者的别名，将来要放宽
    // 隐藏规则（比如只藏查得到源的那些）时改一处即可，不会让列表和角标各改各的。
    is_background(index, provider, cc_session_id)
}

/// 该会话的运行形态全貌。查不到 = 普通会话,取默认值(全 false / None)——索引只是**额外**
/// 信息源,缺了它不该改变任何既有判断。
fn runtime_of(
    index: &SessionRuntimeIndex,
    provider: &str,
    cc_session_id: &str,
) -> meowo_agent::SessionRuntime {
    index
        .get(provider)
        .and_then(|sessions| sessions.get(cc_session_id))
        .cloned()
        .unwrap_or_default()
}

/// 列表类读口要不要藏外部会话（设置「显示外部会话」关着 = 藏）。每次请求现读设置：
/// settings.json 只有几 KB，与列表查询本身相比可以忽略；缓存的话手机端改了设置要另行失效。
pub(crate) fn list_hides_external() -> bool {
    !crate::settings::load_settings().show_external_sessions
}

/// 工作空间清单（会话用过的目录，最近活跃的在前）。默认去掉「从列表里移除」过、之后再没用过的
/// （见 hide_workspace）；会话管理页要能按它们筛会话，传 include_hidden。
#[tauri::command]
pub(crate) async fn recent_cwds(
    state: State<'_, super::AppState>,
    limit: usize,
    include_hidden: Option<bool>,
) -> Result<Vec<String>, String> {
    let db_path = state.db_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let settings = crate::settings::load_settings();
        let store = super::open_store(&db_path)?.hiding_external(!settings.show_external_sessions);
        let virtual_rows: Vec<(String, i64)> = crate::workspace::list_in(&crate::workspace::root())
            .into_iter()
            .map(|ws| (ws.hub, ws.created_at))
            .collect();
        if include_hidden.unwrap_or(false) {
            let rows = store.recent_cwds(limit).map_err(|error| error.to_string())?;
            let rows = rows.into_iter().map(|cwd| (cwd, i64::MAX)).collect();
            return Ok(with_virtual(rows, virtual_rows).into_iter().map(|(cwd, _)| cwd).take(limit).collect());
        }
        let hidden = settings.hidden_workspaces;
        let rows = store
            .recent_cwds_with_last(limit.saturating_add(hidden.len()))
            .map_err(|error| error.to_string())?;
        let rows = with_virtual(rows, virtual_rows);
        Ok(with_pinned_first(
            &settings.pinned_workspaces,
            visible_workspaces(rows, &hidden, limit),
            limit,
        ))
    })
    .await
    .map_err(|error| error.to_string())?
}

/// 并入虚拟工作区（任务 20261205-virtual-workspace）：没开过会话的也要出现在工作区列表和新建页（验收 1），
/// 按建立时刻和会话活跃时刻一起排；已经有会话的中枢目录取两者中较晚的。纯函数便于单测。
fn with_virtual(rows: Vec<(String, i64)>, virtual_rows: Vec<(String, i64)>) -> Vec<(String, i64)> {
    let mut out = rows;
    for (hub, created) in virtual_rows {
        let key = workspace_key(&hub);
        match out.iter_mut().find(|(cwd, _)| workspace_key(cwd) == key) {
            Some(row) => row.1 = row.1.max(created),
            None => out.push((hub, created)),
        }
    }
    out.sort_by_key(|row| std::cmp::Reverse(row.1));
    out
}

/// 固定的工作区排在最前（按固定的先后），久不用、不在最近清单里的也照样列出；其余按最近活跃接在后面，
/// 同一目录（斜杠、大小写不同）只出现一次。固定的都列出，总数超过 limit 时只截后面那段。纯函数便于单测。
fn with_pinned_first(pinned: &[String], recent: Vec<String>, limit: usize) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<String> = Vec::new();
    for cwd in pinned {
        if !cwd.trim().is_empty() && seen.insert(workspace_key(cwd)) {
            out.push(cwd.clone());
        }
    }
    let room = limit.saturating_sub(out.len());
    out.extend(recent.into_iter().filter(|cwd| seen.insert(workspace_key(cwd))).take(room));
    out
}

/// 固定 / 取消固定一个常用工作区（侧栏工作区菜单）。固定的同时取消「从列表中移除」：
/// 用户明确要常用它。固定上限 50 个，防手机端往设置里无限写。
#[tauri::command]
pub(crate) async fn pin_workspace(app: tauri::AppHandle, cwd: String, pinned: bool) -> Result<(), String> {
    let key = workspace_key(&cwd);
    if key.is_empty() {
        return Err("目录为空".into());
    }
    // 经 patch_settings 写：写完广播 settings-changed，桌面与手机的侧栏立刻标上 / 摘掉图钉。
    crate::settings::patch_settings(app, move |settings| {
        set_workspace_pinned(&mut settings.pinned_workspaces, &cwd, pinned);
        if pinned {
            settings.hidden_workspaces.remove(&key);
        }
    })
    .await
}

const PINNED_MAX: usize = 50;

fn set_workspace_pinned(list: &mut Vec<String>, cwd: &str, pin: bool) {
    let key = workspace_key(cwd);
    list.retain(|entry| workspace_key(entry) != key);
    if pin && list.len() < PINNED_MAX {
        list.push(cwd.trim().to_string());
    }
}

/// 去掉移除之后再没用过的目录：最近一次活跃不晚于移除时刻就不显示。纯函数便于单测。
fn visible_workspaces(
    rows: Vec<(String, i64)>,
    hidden: &std::collections::BTreeMap<String, i64>,
    limit: usize,
) -> Vec<String> {
    rows.into_iter()
        .filter(|(cwd, last)| {
            hidden
                .get(&workspace_key(cwd))
                .is_none_or(|hidden_at| last > hidden_at)
        })
        .map(|(cwd, _)| cwd)
        .take(limit)
        .collect()
}

/// 从工作区列表里移除一个目录（只是不显示，磁盘上的目录和其中的会话都不动）。
/// `restore = true` 撤销移除：侧栏移除后给 5 秒撤销条（UI 调研 shell #15，误点没法立刻找回）。
#[tauri::command]
pub(crate) async fn hide_workspace(cwd: String, restore: Option<bool>) -> Result<(), String> {
    let key = workspace_key(&cwd);
    if key.is_empty() {
        return Err("目录为空".into());
    }
    let restore = restore.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || {
        crate::settings::update_settings(|settings| {
            // 从列表中移除一个固定的工作区：一并取消固定（不然它照样排在最前，移除等于没做）。
            if !restore {
                settings.pinned_workspaces.retain(|entry| workspace_key(entry) != key);
            }
            set_workspace_hidden(&mut settings.hidden_workspaces, key, !restore);
            Ok(())
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

fn set_workspace_hidden(
    hidden: &mut std::collections::BTreeMap<String, i64>,
    key: String,
    hide: bool,
) {
    if hide {
        hidden.insert(key, crate::now_ms());
    } else {
        hidden.remove(&key);
    }
}

#[cfg(test)]
#[path = "session_query_restore_tests.rs"]
mod restore_workspace_tests;

#[cfg(test)]
mod hidden_workspace_tests {
    use super::*;

    #[test]
    fn virtual_workspaces_join_the_list_without_sessions_and_keep_latest_time() {
        let rows = vec![("C:/repo".to_string(), 300), (r"C:\M\ws\a-1".to_string(), 100)];
        let virtual_rows = vec![("C:/m/ws/a-1".to_string(), 50), ("C:/m/ws/b-2".to_string(), 200)];
        assert_eq!(
            with_virtual(rows, virtual_rows),
            vec![
                ("C:/repo".to_string(), 300),
                ("C:/m/ws/b-2".to_string(), 200),
                (r"C:\M\ws\a-1".to_string(), 100),
            ],
            "没开过会话的 b 也在；a 已有会话不重复，按较晚时刻排"
        );
    }

    #[test]
    fn pinned_workspaces_come_first_even_when_not_recent() {
        let pinned = vec![r"D:\Old\Tool".to_string(), "C:/Work/App".to_string()];
        let recent = vec![r"C:\work\app\".to_string(), "C:/Work/Web".to_string(), "C:/Work/Api".to_string()];
        // 固定的按固定先后排前；最近清单里同一目录（斜杠、大小写不同）不再重复；limit 只截后面那段。
        assert_eq!(
            with_pinned_first(&pinned, recent.clone(), 3),
            vec![r"D:\Old\Tool", "C:/Work/App", "C:/Work/Web"]
        );
        assert_eq!(with_pinned_first(&[], recent.clone(), 2), vec![r"C:\work\app\", "C:/Work/Web"]);
        // 固定的比 limit 还多：固定的都列出。
        assert_eq!(with_pinned_first(&pinned, recent, 1).len(), 2);
    }

    #[test]
    fn pinning_is_deduped_and_unpinning_removes_every_spelling() {
        let mut list = Vec::new();
        set_workspace_pinned(&mut list, "C:/Work/App", true);
        set_workspace_pinned(&mut list, r"c:\work\app\", true);
        assert_eq!(list, vec![r"c:\work\app\"]);
        set_workspace_pinned(&mut list, "D:/Other", true);
        set_workspace_pinned(&mut list, "C:/WORK/APP", false);
        assert_eq!(list, vec!["D:/Other"]);
    }

    #[test]
    fn hidden_workspace_stays_hidden_until_used_again() {
        let mut hidden = std::collections::BTreeMap::new();
        hidden.insert(workspace_key("C:\\Work\\Old\\"), 100);
        let rows = vec![
            ("C:/work/old".to_string(), 90),
            ("C:/work/new".to_string(), 80),
        ];
        // 移除之后没再用过：不显示；大小写、斜杠方向、尾斜杠不同也认得。
        assert_eq!(
            visible_workspaces(rows, &hidden, 10),
            vec!["C:/work/new".to_string()]
        );
        // 之后又在这个目录开了会话：回来。
        let rows = vec![
            ("C:/work/old".to_string(), 150),
            ("C:/work/new".to_string(), 80),
        ];
        assert_eq!(
            visible_workspaces(rows, &hidden, 10),
            vec!["C:/work/old".to_string(), "C:/work/new".to_string()]
        );
        // 过滤后再按 limit 截。
        assert_eq!(
            visible_workspaces(
                vec![("a".into(), 1), ("b".into(), 2)],
                &Default::default(),
                1
            ),
            vec!["a".to_string()]
        );
    }

    /// 包 5：worktree 会话在侧栏归到原项目下，但「隐藏工作区」仍按会话自己的 cwd 记。
    /// 隐藏 worktree 那一行不能把主仓库一起藏掉，反过来也一样。
    #[test]
    fn hiding_a_worktree_workspace_keeps_the_main_checkout() {
        let mut hidden = std::collections::BTreeMap::new();
        hidden.insert(workspace_key("C:/w/app-feat"), 100);
        let rows = vec![
            ("C:/w/app-feat".to_string(), 90),
            ("C:/w/app".to_string(), 80),
        ];
        assert_eq!(
            visible_workspaces(rows.clone(), &hidden, 10),
            vec!["C:/w/app".to_string()]
        );
        let mut hidden = std::collections::BTreeMap::new();
        hidden.insert(workspace_key("C:/w/app"), 100);
        assert_eq!(
            visible_workspaces(rows, &hidden, 10),
            vec!["C:/w/app-feat".to_string()]
        );
    }
}

#[derive(serde::Serialize)]
pub(crate) struct LiveItem {
    #[serde(flatten)]
    pub(crate) inner: LiveSession,
    pub(crate) connected: bool,
    /// 本 GUI 进程正托管该会话的 PTY。门控卡片菜单「结束会话」的可见性——外部终端里
    /// 跑的会话杀不了（要先走接管），与对话窗 ChatHistoryDto.pty_managed 同口径。
    pty_managed: bool,
    /// 「结束会话」入口口径：pty_managed 或进程仍存活（孤儿兜底，见 session_endable）。
    /// 由 live_sessions_blocking 在 enrich 之后按同一份存活快照填充（与 screen_state
    /// 同手法）；enrich 构造时先置 pty_managed，外库卡恒 false。
    endable: bool,
    /// 由 agent 自己的后台守护进程托管（claude FleetView 的后台会话）。这类卡片是 agent
    /// 在会话中途自行派生的，用户没开过它，界面必须标注出来，并收起接管/结束——那两条
    /// 路对它注定失败（supervisor 会把被杀的进程按 respawnFlags 拉回来）。
    background: bool,
    /// 外部会话（判据见 [`is_external_session`]）。前端据此把它收进侧栏底部分组、
    /// 不上灵动岛；由 live_sessions_blocking 与 endable 同处填充，外库卡恒 false。
    external: bool,
    errored: bool,
    error_label: Option<String>,
    error_raw: Option<String>,
    preview: Option<String>,
    /// 所属账号的展示名（None = 默认账号，前端不显示徽章）。由 profile id 经 settings 解析；
    /// profile 已被删除（查不到）时回退 id 本身——宁可显示原始 id 也不丢归属信息。
    profile_name: Option<String>,
    /// 托管会话的屏幕检测状态（"working"|"idle"|"blocked"），来自 PTY broker 的终端仿真
    /// （见 pty.rs 的 ScreenProbe）。None = 非托管会话 / 无规则集 / 启动宽限内。
    /// 由 live_sessions_blocking 在裁定 tab 归属（tab_class）的同一处填充——DTO 里的
    /// 屏幕状态与该卡的 tab 归属出自同一份快照，enrich 不经手；外库卡恒 None。
    screen_state: Option<&'static str>,
    /// screen_state 是否来自无规则命中的回退（detect.rs FALLBACK_RULE_ID）：回退 idle
    /// 是「什么都没认出来」而非「确认空闲」，前端据此把角标从自信的「等你」降级为
    /// 中性点（T-15）。活动态与 tab 归属必须忽略这种未知屏幕，回落可靠的运行记录。
    screen_assumed: bool,
    /// 屏幕上正挂着的自动重试（detect::retry_note）：侧栏把「卡在网络/接口上」与正常干活
    /// 分开说（用户实拍 2026-11-18：TUI 红字「Waiting for API response · will retry in …」，
    /// 侧栏、对话页却只是普通的运行中）。与 screen_state 同一份快照填充；外库卡恒 None。
    screen_retry: Option<crate::detect::ScreenRetry>,
    /// 还在跑的后台子任务数，含定时唤醒（transcript 分析，见 TranscriptInfo::busy_subagents）。
    /// 前端卡片状态环与 tab 分组按它把「主回合停了但后台在干活」的会话画成运行中——
    /// 必须与后端 tab_class 的 background_busy 同口径，否则环色与所在 tab 打架。
    busy_subagents: u32,
    /// 还在跑的后台命令数（TranscriptInfo::busy_shells）。没有子任务、只剩它时前端画「后台运行」
    /// （运行色的静态点，不呼吸）；tab 归属仍是「运行中」，与 tab_class 的 background_busy 一致。
    busy_shells: u32,
    /// 回合结束时用户没在看它（见 watch::is_unread）；打开该会话即清。
    unread: bool,
    /// 来自**另一个实例的库**（dev 构建只读聚合安装版 `~/.meowo/board.db` 的会话，
    /// 见 [`foreign_live_items`]）。前端据此标注来源并收起全部操作入口——这些会话的
    /// PTY/审批/收尾都归安装版，本实例只有观察权。id 已加 [`FOREIGN_ID_OFFSET`] 防撞：
    /// 即使某个操作入口漏禁，本库也无此行，落空成 no-op 而不是改错会话。
    foreign: bool,
    /// 会话工作目录已经不在磁盘上（worktree 被清理、目录被手动删掉），且进程不在。前端据此在
    /// 卡片上标「目录已删除 · 只能查看」，打开后只读回看历史、输入区换成说明与「新开会话」——
    /// 恢复注定失败（agent 按目录找会话记录，换个目录续不上），不给这个按钮。
    /// 已完成与进行中一视同仁：进行中的会话目录没了同样续不上，不标的话点进去只看到「恢复会话」
    /// 按钮和一句看不懂的启动失败。连着的会话不标（见 enrich）。每行一次 stat，与 origin_root 的读盘同量级。
    pub(crate) cwd_missing: bool,
    /// 会话开在 linked worktree 里时，主检出的根目录（包 5）。前端分组键 = `origin_root ?? cwd`，
    /// worktree 会话因此归到原项目下。主检出、非 git 目录为 None（见 wtnew::origin）。
    /// 目录已删（cwd_missing）时换成推出来的原项目（库里记过的、或按路径形状猜的，必须仍在磁盘上），
    /// 前端的「在原项目新开会话」与分组都用它；推不出为 None。
    /// 「隐藏工作区」仍按会话自己的 cwd，不受它影响。
    pub(crate) origin_root: Option<String>,
}

/// profile id → 展示名。查不到（profile 已删）回退 id 本身。纯函数便于单测。
fn resolve_profile_name(settings: &super::settings::Settings, provider: &str, id: &str) -> String {
    settings
        .profiles
        .get(provider)
        .and_then(|list| list.iter().find(|p| p.id == id))
        .map(|p| p.name.clone())
        .unwrap_or_else(|| id.to_string())
}

/// 翻页游标：**SQL 扫描位置**（排序前）。响应里的 items 会做 connected-first 排序，
/// 末项不再是本页时间上最旧的一条——拿末项当游标会重复/漏页（旧版 loadMore 的坑）。
/// 调用方翻下一页必须回传这里给出的 cursor，而不是自己从 items 推。
/// 对调用方是不透明的：按创建时间分页时 `last_event_at` 装的是 started_at（字段名沿用，
/// 换名会让手机上没刷新的旧页面翻不了页）。
#[derive(serde::Serialize, Clone, Copy)]
pub(crate) struct PageCursor {
    pub(crate) last_event_at: i64,
    pub(crate) id: i64,
}

#[derive(serde::Serialize)]
pub(crate) struct LiveSessionsPage {
    pub(crate) items: Vec<LiveItem>,
    /// 当前页父会话的 confirmed children。单独字段保证 child 不进入普通分页 items、
    /// 不占 LIMIT 或游标，同时让侧栏拿到完整卡片后按 delegation links 缩进渲染。
    pub(crate) child_items: Vec<LiveItem>,
    /// None = 已扫到底，没有下一页。Some 也可能恰好是最后一行——下一页会拿到空 items + None。
    pub(crate) next_cursor: Option<PageCursor>,
}

/// 会话管理页的一页（对照 Kimi Code 的会话管理）：这一页的会话 + 当前条件下的总数。
#[derive(serde::Serialize)]
pub(crate) struct SessionAdminPage {
    pub(crate) items: Vec<AdminItem>,
    pub(crate) total: i64,
}

/// 会话管理页的一行：会话本身 + 目录已删标记（与侧栏 `LiveItem.cwd_missing` 同一判定）。
/// 管理页据此把「恢复进行中」置灰、批量恢复时跳过——放回去也续不上，后端同样会拒绝。
/// 只对已完成的行判：进行中的行标记完成不受目录影响，也就不必为它们 stat。
#[derive(serde::Serialize)]
pub(crate) struct AdminItem {
    #[serde(flatten)]
    pub(crate) inner: LiveSession,
    pub(crate) cwd_missing: bool,
}

/// 会话管理页的单页上限：页长选项最大 100，「选中当前条件下的全部」按 200 一页拉。
const ADMIN_PAGE_MAX: usize = 200;

/// 会话管理页查询。`status`："open" 进行中 / "done" 已完成 / 其余为全部；`updated_before_days`：
/// 只要 N 天以前更新过的（批量清理旧会话用）；`page` 从 0 起。标题与侧栏同一套解析（claude 的
/// 名字要从 transcript 里补），两边不会叫出两个名字。
#[tauri::command]
pub(crate) async fn get_session_admin_page(
    state: State<'_, super::AppState>,
    workspaces: Vec<String>,
    status: Option<String>,
    updated_before_days: Option<u32>,
    page: usize,
    page_size: usize,
) -> Result<SessionAdminPage, String> {
    let db_path = state.db_path.clone();
    let tx_cache = state.tx_cache.clone();
    let runtimes = state.session_runtimes.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let limit = page_size.clamp(1, ADMIN_PAGE_MAX);
        // 后台会话与侧栏 / 角标同口径整个不列（见 hidden_background）：管理页曾漏了这条，
        // 查出一批侧栏里找不到的「进行中」（用户实拍）。在 SQL 里排除，分页与总数才对得上。
        let exclude_cc_ids: Vec<String> = runtimes
            .snapshot()
            .values()
            .flat_map(|sessions| sessions.iter())
            .filter(|(_, runtime)| runtime.background)
            .map(|(id, _)| id.clone())
            .collect();
        let query = meowo_store::AdminQuery {
            cwds: workspaces,
            archived: match status.as_deref() {
                Some("open") => Some(false),
                Some("done") => Some(true),
                _ => None,
            },
            updated_before: updated_before_days
                .map(|days| super::now_ms() - i64::from(days) * 86_400_000),
            exclude_cc_ids,
            offset: page.saturating_mul(limit),
            limit,
        };
        let store = super::open_store(&db_path)?.hiding_external(list_hides_external());
        let (mut items, total) = store
            .session_admin_page(&query)
            .map_err(|e| e.to_string())?;
        for session in &mut items {
            if !super::agent_resolves_transcript_title(&session.provider) {
                continue;
            }
            let info = analyze_transcript(
                &tx_cache,
                &session.provider,
                session.cwd.as_deref(),
                &session.session.cc_session_id,
            );
            if let Some(title) = info.and_then(|info| info.title) {
                session.task_title = title;
            }
        }
        let items = items
            .into_iter()
            .map(|inner| AdminItem {
                cwd_missing: inner.archived && cwd_is_missing(inner.cwd.as_deref()),
                inner,
            })
            .collect();
        Ok(SessionAdminPage { items, total })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn get_live_sessions_counts(
    app: tauri::AppHandle,
) -> Result<meowo_store::query::LiveSessionCounts, String> {
    // 进程表采样在 spawn_blocking 里做:冷采样 Windows 上要 30-120ms,不能挂在
    // async-runtime 线程上(且采样持缓存互斥锁,并发命令会排队其后)。
    tauri::async_runtime::spawn_blocking(move || live_counts_now(&app, list_hides_external()))
        .await
        .map_err(|e| e.to_string())?
}

/// 角标统计的同步本体：命令（看板 / 手机）与「运行时防止休眠」的巡检线程（power.rs）共用，
/// 「有没有会话在跑」只有这一个口径。会阻塞（进程表采样 + 读库），只能在后台线程调用。
///
/// `hide_external`：与列表同一口径不数外部会话（看板 / 手机角标传 [`list_hides_external`]）。
/// 防休眠传 false：外部终端里跑着的会话也算「有会话在跑」，与显示开关无关。
pub(crate) fn live_counts_now(
    app: &tauri::AppHandle,
    hide_external: bool,
) -> Result<meowo_store::query::LiveSessionCounts, String> {
    use tauri::Manager;
    let state = app.state::<super::AppState>();
    // 托管 PTY 活跃 = 进程必在(meowo 自己 spawn 的),hook 未认领 pid / 事件宽限过期时兜底。
    let pty_live = state.ptys.active_session_ids();
    // 审批存活与屏幕状态:tab 归属(tab_class)的另外两样原料,必须与列表同一来源采样,
    // 否则「黄环(等你)卡在运行中 tab」「计数与列表打架」两类症状都会回来。
    let approvals = state.ptys.pending_approval_session_ids();
    let screen_states = state.ptys.status_screen_states();
    // 启动中的 pending 会话(负 id 占位卡)也计入角标:列表首页能看到的卡,数字必须
    // 数得到,否则「运行中 N」与列表又打架。它们按运行中计(PTY 已起、屏幕检测尚未
    // 接管),total 同步 +N(与列表口径:占位卡进「全部」与「运行中」两个 tab)。
    let pendings = state.ptys.pending_launches().len() as i64;
    let alive = state.process_snapshots.snapshot();
    let runtimes = state.session_runtimes.snapshot();
    let store = super::open_store(&state.db_path)?.hiding_external(hide_external);
    let mut counts = counts_for_store(
        &store,
        &state.tx_cache,
        &alive,
        &pty_live,
        &runtimes,
        &approvals,
        &screen_states,
        &|id| crate::acp::adapter::background_counts(id).busy(),
        &|_| true,
    )?;
    // 外库(安装版)会话也计入角标——列表并入了外库卡(get_live_sessions_page 的
    // include_foreign),数字必须与列表同视野,否则出现「待交互 0 但列表挂着一排
    // 待交互卡」的打架现场(实拍反馈)。险闸与失败降级同 foreign_live_items:
    // 聚合不上就只数本库,宁可少数不报错。
    if let Some(foreign) = foreign_counts(&state.db_path, &state.tx_cache, &alive, &runtimes, hide_external) {
        counts.total += foreign.total;
        counts.running += foreign.running;
        counts.waiting += foreign.waiting;
        counts.archived += foreign.archived;
    }
    counts.total += pendings;
    counts.running += pendings;
    Ok(counts)
}

/// 单个库的角标统计(总数/运行中/待交互/归档)。本库与外库共用同一口径——外库把
/// `pty_live`/`approvals`/`screen_states` 传空(那些是本实例 broker 的事实,对外库
/// 会话无意义;审批校正按 broker 为空处理,与 foreign_live_items 同口径),其余判定
/// (进程表、fleet 后台隐藏)观察的是全局事实,两库通用。
#[allow(clippy::too_many_arguments)]
fn counts_for_store(
    store: &meowo_store::Store,
    tx_cache: &Mutex<meowo_agent::TranscriptCache>,
    alive: &std::collections::HashSet<i64>,
    pty_live: &std::collections::HashSet<i64>,
    runtimes: &SessionRuntimeIndex,
    approvals: &std::collections::HashSet<i64>,
    screen_states: &std::collections::HashMap<i64, super::pty::ScreenSight>,
    // 外库可能有同号会话，只能读本实例自己托管的后台任务。
    live_background: &dyn Fn(i64) -> bool,
    // 只数哪些会话（running / waiting 两项；total / archived 不受它影响）。
    keep: &dyn Fn(i64) -> bool,
) -> Result<meowo_store::query::LiveSessionCounts, String> {
    let (mut total, mut archived) = store.live_sessions_totals().map_err(|e| e.to_string())?;
    // 列表把后台会话整个藏了（见 hidden_background），总数也得同口径扣掉。不能只在
    // 下面的候选循环里扣：候选集只含「未归档 + 未结束 + running/waiting」，而一条**已
    // 结束**但有标题的后台会话照样计进 total、列表里却永远看不到——那正是「角标数出
    // 一条用户找不到的会话」。所以按 id 直接向 DB 问一次，用与 totals 逐字相同的口径。
    let hidden: Vec<String> = runtimes
        .values()
        .flat_map(|sessions| sessions.iter())
        .filter(|(_, runtime)| runtime.background)
        .map(|(id, _)| id.clone())
        .collect();
    if !hidden.is_empty() {
        let (n, a) = store.live_totals_for(&hidden).map_err(|e| e.to_string())?;
        total -= n;
        archived -= a;
    }
    let candidates = store.live_count_candidates().map_err(|e| e.to_string())?;
    let now = super::now_ms();
    let (mut running, mut waiting) = (0i64, 0i64);
    for candidate in candidates {
        if !keep(candidate.id) {
            continue;
        }
        // 后台会话列表里看不到（enrich 无条件丢弃），running/waiting 也不能数——
        // 否则用户会对着一个找不到对应卡片的数字发懵。total 已在上面按同一口径扣过。
        if hidden_background(
            runtimes,
            candidate.provider.as_deref().unwrap_or_default(),
            &candidate.cc_session_id,
        ) {
            continue;
        }
        // 分类原料与列表(live_sessions_blocking)**逐样对齐**:都经 live_view 出在线判定、
        // 审批存活校正后的 pending_review 与确认后的屏幕状态。tab 归属不再由 SQL 谓词决定
        // (SQL 只出候选并集),两端唯一的裁判是 tab_class——原料一致,数字与列表就不可能打架。
        // provider 的空值回退也要跟 store 的 LiveSession 同步(NULL/空串按默认 agent),
        // 否则同一条会话列表侧做了审批校正、这里没做,又是一处口径分叉。
        let provider = candidate
            .provider
            .as_deref()
            .filter(|p| !p.trim().is_empty())
            .unwrap_or(meowo_store::DEFAULT_PROVIDER);
        let view = live_view(
            SessionFacts {
                provider,
                status: &candidate.status,
                pid: candidate.pid,
                last_event_at: candidate.last_event_at,
                pending_review: candidate.pending_review.as_deref(),
            },
            LiveFacts {
                alive,
                pty_live: pty_live.contains(&candidate.id),
                broker_holds_approval: approvals.contains(&candidate.id),
                screen: screen_states.get(&candidate.id).copied(),
            },
            now,
        );
        match view.tab_class(&candidate.status, || {
            live_background(candidate.id) || background_busy(
                tx_cache,
                provider,
                candidate.cwd.as_deref(),
                &candidate.cc_session_id,
            )
        }) {
            Some("waiting") => waiting += 1,
            Some("running") => running += 1,
            _ => {}
        }
    }
    Ok(meowo_store::query::LiveSessionCounts {
        total,
        running,
        waiting,
        archived,
    })
}

/// Meowo 自己托管、此刻正在运行的会话数（退出确认用：退出只会杀托管的 PTY，外部终端里
/// 跑的不受影响，所以只数托管的）。「运行中」与看板角标同一口径（tab_class），等你回答 /
/// 审批的不算：那些停着等人，退出后恢复会话不丢进度。启动中的占位会话算运行中。
pub(crate) fn managed_running_now(app: &tauri::AppHandle) -> Result<i64, String> {
    use tauri::Manager;
    let state = app.state::<super::AppState>();
    let mut pty_live = state.ptys.active_session_ids();
    pty_live.extend(crate::acp::active_session_ids());
    let approvals = state.ptys.pending_approval_session_ids();
    let screen_states = state.ptys.status_screen_states();
    let pendings = state.ptys.pending_launches().len() as i64;
    let alive = state.process_snapshots.snapshot();
    let runtimes = state.session_runtimes.snapshot();
    let store = super::open_store(&state.db_path)?;
    let counts = counts_for_store(
        &store,
        &state.tx_cache,
        &alive,
        &pty_live,
        &runtimes,
        &approvals,
        &screen_states,
        &|id| crate::acp::adapter::background_counts(id).busy(),
        &|id| pty_live.contains(&id),
    )?;
    Ok(counts.running + pendings)
}

/// 外库的角标贡献。打开/险闸/查询任何一步失败都返回 None(只数本库)。
fn foreign_counts(
    own_db: &Path,
    tx_cache: &Mutex<meowo_agent::TranscriptCache>,
    alive: &std::collections::HashSet<i64>,
    runtimes: &SessionRuntimeIndex,
    hide_external: bool,
) -> Option<meowo_store::query::LiveSessionCounts> {
    let path = foreign_db_path(own_db)?;
    let store = meowo_store::Store::open_readonly(&path).ok()?.hiding_external(hide_external);
    if store.user_version().ok()? != meowo_store::Store::CURRENT_USER_VERSION {
        return None;
    }
    let empty = std::collections::HashSet::new();
    let no_screens = std::collections::HashMap::new();
    counts_for_store(
        &store,
        tx_cache,
        alive,
        &empty,
        runtimes,
        &empty,
        &no_screens,
        &|_| false,
        &|_| true,
    )
    .ok()
}

#[tauri::command]
// 参数形状即前端 invoke 的调用契约(Tauri 按 camelCase 逐名匹配),合并成 struct 会
// 破坏旧前端兼容;第 8 个参数为外库聚合开关,与 terminal.rs 的同款豁免一个理由。
#[allow(clippy::too_many_arguments)]
pub(crate) async fn get_live_sessions_page(
    state: State<'_, super::AppState>,
    filter: String,
    search: Option<String>,
    cwd: Option<String>,
    before_last_event_at: Option<i64>,
    before_id: Option<i64>,
    limit: usize,
    // 是否附带外库(安装版)会话。只有贴纸看板传 true——对话侧栏/归档页按 id 加载
    // 会话详情,外库卡点开必然落空,不如从源头不给。None 当 false(旧前端兼容)。
    include_foreign: Option<bool>,
    // 是否附带「正在启动」占位卡(pending PTY:已起 PTY、CLI 还没写库的新会话,负 id)。
    // 同样只有贴纸看板传 true——占位卡不可点、没有会话详情,其它消费方给了也是死路。
    include_pending: Option<bool>,
    // 排序:"manual" = 手动排序(对话侧栏默认,没拖过等于创建时间倒序);"created" = 按创建
    // 时间倒序(旧手机页仍会传);其余/缺省 = 按最近活跃。
    order: Option<String>,
    // true = 不管设置「显示外部会话」，外部会话照样给。只有灵动岛折叠条传：它归
    // 「外部终端的会话也提醒」管（前端自己按 external 过滤），不该被列表的显示开关连带藏掉。
    include_external: Option<bool>,
) -> Result<LiveSessionsPage, String> {
    let order = match order.as_deref() {
        Some("manual") => meowo_store::ListOrder::Manual,
        Some("created") => meowo_store::ListOrder::Created,
        _ => meowo_store::ListOrder::Activity,
    };
    let db_path = state.db_path.clone();
    let tx_cache = state.tx_cache.clone();
    // 采样进 spawn_blocking,理由同 get_live_sessions_counts。
    let snapshots = state.process_snapshots.clone();
    let runtimes = state.session_runtimes.clone();
    let pty_live = state.ptys.active_session_ids();
    let approvals = state.ptys.pending_approval_session_ids();
    let screen_states = state.ptys.status_screen_states();
    let pendings = state.ptys.pending_launches();
    let filter = normalize_filter(filter);
    tauri::async_runtime::spawn_blocking(move || {
        let alive = snapshots.snapshot();
        let runtimes = runtimes.snapshot();
        let hide_external = !include_external.unwrap_or(false) && list_hides_external();
        let mut page = live_sessions_blocking(
            &db_path,
            &tx_cache,
            LiveContext {
                alive: &alive,
                pty_live: &pty_live,
                runtimes: &runtimes,
                approvals: &approvals,
                screen_states: &screen_states,
            },
            &filter,
            search.as_deref(),
            cwd.as_deref(),
            PageReq {
                before_last_event_at,
                before_id,
                limit,
                order,
                hide_external,
            },
        )?;
        // 「正在启动」占位卡只进首页(无游标):占位不属于 SQL 扫描,翻页游标语义不变。
        // 插到页首——它们 connected 且最新,stable sort(外库合并处)会保持其在连接组最前。
        if include_pending.unwrap_or(false) && before_id.is_none() && before_last_event_at.is_none()
        {
            let placeholders =
                pending_placeholder_items(&pendings, &filter, search.as_deref(), cwd.as_deref());
            if !placeholders.is_empty() {
                page.items.splice(0..0, placeholders);
            }
        }
        // 外库聚合只做首页(无游标):外库不参与翻页,一次全并入;后续页的游标语义
        // 始终属于本库。稳定排序把外库卡排到各 connected 组的尾部——观察性信息不与
        // 本库的活动卡抢位置。外库卡的屏幕状态恒 None(本地 broker 不托管它们),
        // tab 归属由 foreign_live_items 按同一 tab_class 裁定。
        if include_foreign.unwrap_or(false) && before_id.is_none() && before_last_event_at.is_none()
        {
            let foreign = foreign_live_items(
                &db_path,
                &tx_cache,
                &alive,
                &runtimes,
                &filter,
                search.as_deref(),
                cwd.as_deref(),
                hide_external,
            );
            if !foreign.is_empty() {
                page.items.extend(foreign);
                page.items
                    .sort_by_key(|item| std::cmp::Reverse(item.connected));
            }
        }
        Ok(page)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn normalize_filter(filter: String) -> String {
    if ["all", "running", "waiting", "archived"].contains(&filter.as_str()) {
        filter
    } else {
        "all".into()
    }
}

// ---------------------------------------------------------------------------
// 「正在启动」占位卡（pending PTY 合成，负 id）
// ---------------------------------------------------------------------------

/// 目录筛选的归一 key：与 store 的 cwd 谓词同口径（反斜杠→斜杠、去尾斜杠、
/// NOCASE 只管 ASCII，这里 to_lowercase 略宽但对 CJK 路径无影响）。
fn cwd_key(dir: &str) -> String {
    dir.replace('\\', "/").trim_end_matches('/').to_lowercase()
}

/// 记过工作目录、而这个目录**确实被删掉了**。没记录 cwd 的老会话不算「已删除」。
///
/// 「确实」是为了不误锁：判定会把对话页锁成只读、拒绝放回进行中，网络盘断开、U 盘或加密卷
/// 没挂载时目录只是暂时够不着，不能当成删了（复核指出：此前 `!is_dir()` 把任何 IO 错误都算缺失）。
/// 见 [`dir_state`]。
pub(crate) fn cwd_is_missing(cwd: Option<&str>) -> bool {
    cwd.map(str::trim)
        .filter(|c| !c.is_empty())
        .is_some_and(|c| dir_state(Path::new(c)) == DirState::Gone)
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum DirState {
    /// 目录在。
    Present,
    /// 目录确实没了：上一级目录与盘符根 / UNC 共享根都够得着，查目录本身得到 NotFound
    /// （或那里现在是个文件）。
    Gone,
    /// 暂时判断不了：根不在（网络盘断开、卷没挂载）、上一级也没了、或权限等其他 IO 错误。
    /// 当作目录还在处理：不锁对话页、不拒绝恢复，真恢复时由启动前的检查给出原因。
    Unavailable,
}

pub(crate) fn dir_state(dir: &Path) -> DirState {
    match std::fs::metadata(dir) {
        Ok(meta) if meta.is_dir() => DirState::Present,
        Ok(_) => DirState::Gone,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            // 上一级在、根也在，才说明「卷是好的，只是这个目录被删了」。整条上级链都没了的
            // （整个项目树被删、或挂载点本身消失）宁可算暂时不可用，不误锁。
            let parent_ok = dir.parent().is_some_and(|p| p.is_dir());
            if parent_ok && path_root(dir).is_some_and(|root| root.is_dir()) {
                DirState::Gone
            } else {
                DirState::Unavailable
            }
        }
        Err(_) => DirState::Unavailable,
    }
}

/// 路径的根：Windows 上是盘符根（`C:\`）或 UNC 共享根（`\\server\share\`），Unix 上是 `/`。
/// 相对路径没有根，返回 None（按暂时不可用算）。
fn path_root(dir: &Path) -> Option<std::path::PathBuf> {
    use std::path::Component;
    let mut root = std::path::PathBuf::new();
    for part in dir.components() {
        match part {
            Component::Prefix(_) | Component::RootDir => root.push(part.as_os_str()),
            _ => break,
        }
    }
    root.has_root().then_some(root)
}

/// 工作目录的末段名（卡片上的仓库名）。两种斜杠都认。
fn cwd_basename(cwd: &str) -> &str {
    cwd.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(cwd)
}

/// 把 pending PTY（已起 PTY、CLI 尚未写库的启动中会话）整形成看板占位卡（负 id）。
///
/// 只进「全部/运行中」两个 tab：占位会话连通且按运行中计（PTY 已起、屏幕检测尚未接管），
/// 与 get_live_sessions_counts 的 +N 同口径——数字与列表不打架。过滤口径向真实会话看齐：
/// 目录筛选按斜杠归一的精确比较（store 的 cwd 谓词），搜索按 cwd/目录名子串
/// （SQL 对真实会话的 s.cwd / p.name LIKE）。占位卡没有标题/往来正文可搜。
fn pending_placeholder_items(
    pendings: &[(i64, super::pty::PendingLaunch)],
    filter: &str,
    search: Option<&str>,
    cwd: Option<&str>,
) -> Vec<LiveItem> {
    if !matches!(filter, "all" | "running") {
        return Vec::new();
    }
    let search = search
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);
    let cwd_filter = cwd.map(str::trim).filter(|s| !s.is_empty()).map(cwd_key);
    pendings
        .iter()
        .filter_map(|(temp_id, info)| {
            if let Some(want) = &cwd_filter {
                match &info.cwd {
                    Some(dir) if cwd_key(dir) == *want => {}
                    _ => return None,
                }
            }
            if let Some(q) = &search {
                let dir = info.cwd.as_deref().unwrap_or_default().to_lowercase();
                let name = cwd_basename(&dir);
                if !dir.contains(q.as_str()) && !name.contains(q.as_str()) {
                    return None;
                }
            }
            Some(pending_placeholder_item(*temp_id, info))
        })
        .collect()
}

/// 单张占位卡：负 id 即「这是占位」的全部契约——前端凭它走纯展示分支（不可点、无菜单），
/// 并在同 provider+cwd 的真实会话出现时撤卡对账。connected=true / status=running：
/// PTY 已起进程必在，tab 归属（前端 match / cardTone 与后端 counts）据此都落在运行中。
fn pending_placeholder_item(temp_id: i64, info: &super::pty::PendingLaunch) -> LiveItem {
    let cwd = info.cwd.clone();
    let project_name = info
        .cwd
        .as_deref()
        .map(cwd_basename)
        .unwrap_or_default()
        .to_string();
    LiveItem {
        inner: LiveSession {
            session: meowo_store::Session {
                id: temp_id,
                project_id: 0,
                cc_session_id: String::new(),
                status: "running".into(),
                started_at: info.started_at,
                last_event_at: info.started_at,
                ended_at: None,
            },
            project_name,
            // 标题留空：前端占位分支不读它（i18n 文案由前端给），不给后端造伪标题。
            task_title: String::new(),
            current_activity: None,
            column: "doing".into(),
            todo_done: 0,
            todo_total: 0,
            todos: Vec::new(),
            pid: None,
            archived: false,
            archived_at: None,
            cwd,
            context_pct: None,
            context_window: None,
            model: None,
            pending_review: None,
            last_ai_text: None,
            last_user_text: None,
            provider: info.provider.clone(),
            profile: None,
            predecessor_id: None,
            manual_key: info.started_at.saturating_mul(1024),
        },
        connected: true,
        pty_managed: true,
        // 占位卡的 PTY 刚由本进程拉起，结束入口恒开放（与 pty_managed 同真）。
        endable: true,
        background: false,
        external: false,
        errored: false,
        error_label: None,
        error_raw: None,
        preview: None,
        profile_name: None,
        screen_state: None,
        screen_assumed: false,
        screen_retry: None,
        busy_subagents: 0,
        busy_shells: 0,
        unread: false,
        foreign: false,
        cwd_missing: false,
        origin_root: info
            .cwd
            .as_deref()
            .and_then(crate::wtnew::origin::origin_root_cached),
    }
}

/// 存活判定的唯一 OR:进程表命中,或该会话的托管 PTY 活跃(meowo 自己 spawn 的进程必在)。
/// 对话窗(chat.rs)、看板计数、会话列表三条通道共用——此前三处手抄,措辞已开始分叉。
pub(crate) fn process_alive(
    pid: Option<i64>,
    alive: &std::collections::HashSet<i64>,
    pty_live: bool,
) -> bool {
    pid.is_some_and(|p| p > 0 && alive.contains(&p)) || pty_live
}

/// 「结束会话」入口的门控口径：本实例托管 PTY，或会话进程仍活着（ConPTY kill 静默无效、
/// broker 已收掉 PTY 记录的孤儿会话——进程在却没有 PTY 可 stop，stop_managed_terminal
/// 会按 pid 杀树兜底）。后台会话（agent 守护进程托管）恒不可结束：杀了也会被 supervisor
/// 按 respawnFlags 拉回。pty_managed 语义（本实例托管 PTY）不变，这是另起的并集口径，
/// 对话窗 ChatHistoryDto.endable 与看板 LiveItem.endable 共用。
pub(crate) fn session_endable(
    pid: Option<i64>,
    alive: &std::collections::HashSet<i64>,
    pty_live: bool,
    background: bool,
) -> bool {
    !background && process_alive(pid, alive, pty_live)
}

/// 「外部会话」的唯一判据：用户在别处手起、被 Meowo 捕捉到、此刻还在跑的会话。这类会话
/// 不提醒（watch.rs）、在侧栏收进底部分组、不上灵动岛；看板 LiveItem.external、对话窗
/// ChatHistoryDto.external、5 秒巡检三处共用它，口径不得分叉。
///
/// 四个条件缺一不可，后三条各对应一种 Meowo 自己起的、却不在托管终端表里的会话
/// （2026-12-05 排查：只看托管表会把它们误判成外部，漏掉提醒）：
/// - `pid_alive`：进程表里命中会话 pid。结束了的就是普通已结束会话，不再算外部。
/// - `pty_managed`：本进程托管终端（PtyBroker::is_managed）。
/// - `chat_hosted`：对话界面会话（acp::is_active）——ACP / stream-json / app-server 宿主
///   持有子进程、没有终端；新会话默认就走这里（settings.rs agent_default_ui=chat）。
/// - `launched_by_meowo`：库里的「Meowo 拉起」标记——「打开会话落到外部终端」偏好下的恢复
///   把进程直接起在外部终端（terminal/restart.rs start_external_resume），重启后也要认得。
///
/// dev 与安装版共用 `~/.meowo`：dev 看安装版托管的会话，托管表里没有，会判成外部、不再
/// 重复提醒——这是想要的（安装版自己会提醒，两边都弹就是双份）。
pub(crate) fn is_external_session(
    pid_alive: bool,
    pty_managed: bool,
    chat_hosted: bool,
    launched_by_meowo: bool,
) -> bool {
    pid_alive && !pty_managed && !chat_hosted && !launched_by_meowo
}

/// 只看进程表的 pid 判活（不并托管终端那一路）：外部判定要的正是「托管表之外还活着」。
pub(crate) fn pid_alive(pid: Option<i64>, alive: &std::collections::HashSet<i64>) -> bool {
    pid.is_some_and(|p| p > 0 && alive.contains(&p))
}

#[cfg(test)]
mod external_session_tests {
    use super::{is_external_session, pid_alive};

    #[test]
    fn only_live_unhosted_unmarked_sessions_are_external() {
        // 用户在别处手起、Meowo 只是捕捉到：外部。
        assert!(is_external_session(true, false, false, false));
        // 已结束（pid 不在了）：普通已结束会话。
        assert!(!is_external_session(false, false, false, false));
        // Meowo 自己的三种会话都不算外部（只看托管表会把后两种误判）。
        assert!(!is_external_session(true, true, false, false), "托管终端");
        assert!(!is_external_session(true, false, true, false), "对话界面会话");
        assert!(!is_external_session(true, false, false, true), "Meowo 拉进外部终端的恢复");
    }

    #[test]
    fn pid_alive_ignores_missing_and_non_positive_pids() {
        let alive = std::collections::HashSet::from([42]);
        assert!(pid_alive(Some(42), &alive));
        assert!(!pid_alive(Some(7), &alive));
        assert!(!pid_alive(None, &alive));
        assert!(!pid_alive(Some(0), &std::collections::HashSet::from([0])));
    }
}

/// transcript 分析的唯一接线:supports_analysis 门控 + 路径解析 + 共享 mtime 缓存。
/// 侧栏/贴纸(enrich)与对话窗(errored)同源于此,「同口径」不再靠手工维持。
pub(crate) fn analyze_transcript(
    tx_cache: &Mutex<meowo_agent::TranscriptCache>,
    provider: &str,
    cwd: Option<&str>,
    cc_session_id: &str,
) -> Option<meowo_agent::transcript::TranscriptInfo> {
    let spec = super::agent_transcript(provider).filter(|spec| spec.supports_analysis())?;
    if spec.locates_by_export() && journal_owns(cc_session_id) {
        return None;
    }
    // 看板/侧栏每 ~2s 刷新都会走到这里：用轮询版定位，「查不到」有短期负缓存（见 claude 实现），
    // 免得几十个没有 transcript 的会话每次都把 projects 下所有子目录扫一遍。
    let path = spec.resolve_transcript_path_polled(cwd, cc_session_id)?;
    let path = path.to_str()?;
    let mut info = meowo_agent::TranscriptCache::analyze_shared(tx_cache, spec, path);
    // 后台计数拿 CLI 最近一次 Stop 报的在途清单对账，结局信号漏认的任务不会永挂「运行中」。
    crate::bg_inventory::settle(&mut info, cc_session_id);
    Some(info)
}

/// 从头解析一遍这条会话，按调用时刻（毫秒）给出 token 时间线，不进缓存。
/// 按账号统计时，换过号的会话要按换号时刻精确切开用量，缓存里 15 分钟一桶的时间线切不开。
pub(crate) fn exact_token_timeline(
    provider: &str,
    cwd: Option<&str>,
    cc_session_id: &str,
) -> Option<meowo_agent::TokenTimeline> {
    let spec = super::agent_transcript(provider).filter(|spec| spec.supports_analysis())?;
    if spec.locates_by_export() && journal_owns(cc_session_id) {
        return None;
    }
    let path = spec.resolve_transcript_path_polled(cwd, cc_session_id)?;
    meowo_agent::exact_token_timeline(spec, path.to_str()?)
}

/// 这条会话的内容由对话日志管（对话会话、已有日志）。只对「定位会话文件 = 数据库导出」的家
/// （OpenCode、Antigravity）问：它们的对话会话不该再为看板刷新、标题、错误徽标去导出（验收 6）。
/// 「归日志管」缓存 10 秒（看板 ~2s 一刷）；「不归」不缓存：新建的对话会话在建行到标记之间会被问到，
/// 缓存下来就会在头 10 秒里照样导出（真机 2026-12-02 见到）。
pub(crate) fn journal_owns(cc_session_id: &str) -> bool {
    use std::time::{Duration, Instant};
    type Cache = std::collections::HashMap<String, (bool, Instant)>;
    static CACHE: std::sync::OnceLock<Mutex<Cache>> = std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some((owns, at)) = cache.lock().ok().and_then(|c| c.get(cc_session_id).copied()) {
        if owns && at.elapsed() < Duration::from_secs(10) {
            return true;
        }
    }
    let owns = super::open_store(&super::db_path())
        .ok()
        .and_then(|store| store.find_session_id_pub(cc_session_id).ok().flatten())
        .is_some_and(|sid| {
            crate::journal::imported(sid)
                && crate::session_settings::stored_selections_of(sid)
                    .get(crate::terminal::CHAT_SESSION_MARKER)
                    .is_some_and(|ui| ui == "chat")
        });
    if let Ok(mut c) = cache.lock() {
        if owns {
            c.insert(cc_session_id.to_string(), (true, Instant::now()));
        } else {
            c.remove(cc_session_id);
        }
    }
    owns
}

/// 「后台还有活儿在跑」（子任务、定时唤醒或后台命令）——tab 归属与卡片状态环的共用原料
/// （[`tab_class`] 的懒参数），与 LiveItem / ChatHistoryDto 的 busy_subagents + busy_shells 同口径：
/// 前端把「只剩后台命令」画成「后台运行」，归属仍在「运行中」tab。
/// 走 [`analyze_transcript`] 的共享 mtime 缓存：文件没动就是纯内存读。
pub(crate) fn background_busy(
    tx_cache: &Mutex<meowo_agent::TranscriptCache>,
    provider: &str,
    cwd: Option<&str>,
    cc_session_id: &str,
) -> bool {
    analyze_transcript(tx_cache, provider, cwd, cc_session_id).is_some_and(|info| info.background_busy())
}

/// 只看子任务（含定时唤醒），不看后台命令：改设置要重启会话时的拦截用。后台命令可能是开着不关的
/// dev server，算进来的话这个会话就永远改不了设置。
pub(crate) fn subagents_busy(
    tx_cache: &Mutex<meowo_agent::TranscriptCache>,
    provider: &str,
    cwd: Option<&str>,
    cc_session_id: &str,
) -> bool {
    analyze_transcript(tx_cache, provider, cwd, cc_session_id)
        .is_some_and(|info| info.busy_subagents > 0)
}

/// 恢复中和刚启动的会话，在 hook 认领 PID 之前先乐观地算作在线。
pub(crate) const RESUME_GRACE_MS: i64 = 120_000;

pub(crate) fn session_connected(
    status: &str,
    _pid: Option<i64>,
    pid_alive: bool,
    last_event_at: i64,
    now: i64,
) -> bool {
    if status == "ended" {
        // ended 只让位于**实证**存活(进程表命中 / 本 GUI 托管 PTY 活跃):恢复会话的
        // 窗口期 DB 还挂着旧 'ended' 而 PTY 已在跑,不给存活兜底就会「已结束」徽标配
        // 「结束会话」按钮同框。事件宽限不适用——刚结束的会话天然在宽限期内,套用它
        // 会让所有 ended 会话诈尸 120 秒。
        return pid_alive;
    }
    pid_alive || now.saturating_sub(last_event_at) < RESUME_GRACE_MS
}

/// 「待批准」此刻是否还成立——`pending_review` 的存活校正，与 [`session_connected`] 对
/// `status` 做的事同构：DB 里那一位是 hook 落库的滞后快照，直接展示就会撒谎。
///
/// **claude 这类由 hook 决定权限的 provider**（[`permission_hook_decides`]）：真相在 broker。
/// `PermissionRequest` hook 阻塞期间请求挂在 broker 上；hook 一返回就没了——要么用户在 GUI
/// 里批了/拒了，要么没有 GUI 消费者、交还终端由用户当场处理。三种结局都意味着**没人再等**，
/// 可 DB 里的 `pending_review` 要等下一个 hook 事件（PostToolUse/Stop）才清：被放行的工具
/// 跑 20 分钟，对话页就错挂 20 分钟「Agent 请求权限」，而终端里 agent 正忙着干活。
///
/// Question/Plan 不做这个校正：那两个工具本身就是「停下来等人」，无论提问此刻挂在
/// broker 上（AskUserQuestion 的 PreToolUse 代答挂起）还是表单已落在终端里，等的期间
/// DB 标记都正是对的；代答/作答后由 reporter（settled）与 resolve 命令当场清位。
///
/// **其余 provider（codex/kimi/antigravity/opencode）**：审批框在屏幕上，approval 标记同样要等
/// PostToolUse 才清。屏幕**确凿** working（`screen_working`，只传 confirmed_state，不含回退）
/// 说明审批框已答、命令在跑，标记已过期：批完一条跑几分钟的构建，这期间不该挂「等审批」、
/// 也不该拦对话页发送（2026-11-13 做空复现）。屏幕真挂着审批框时是 blocked，不会走到这里。
pub(crate) fn pending_review_live<'a>(
    provider: &str,
    pending_review: Option<&'a str>,
    broker_holds_approval: bool,
    screen_working: bool,
) -> Option<&'a str> {
    match pending_review {
        Some("approval")
            if !broker_holds_approval
                && meowo_agent::by_id(provider).is_some_and(|p| p.permission_hook_decides()) =>
        {
            None
        }
        // 只校正审批不经 hook 决定的 provider：claude/codex 的真相在 broker（上一臂），broker 还压着
        // 请求时屏幕 working 不能抹掉它——claude 的标题 spinner 规则优先于审批框（detect.rs
        // braille_title_wins_as_working），并行子代理在跑时权限框也会判成 working（做空第二轮指出）。
        Some("approval")
            if screen_working
                && !meowo_agent::by_id(provider).is_some_and(|p| p.permission_hook_decides()) =>
        {
            None
        }
        other => other,
    }
}

/// 一条会话的库内原料（DB 行里与实时状态相关的那几列）。各调用点的行类型不同（LiveSession /
/// 角标候选 / 对话页 header），统一借成这个形状交给 [`live_view`]。
#[derive(Debug, Clone, Copy)]
pub(crate) struct SessionFacts<'a> {
    pub(crate) provider: &'a str,
    pub(crate) status: &'a str,
    pub(crate) pid: Option<i64>,
    pub(crate) last_event_at: i64,
    /// DB 里 hook 落库的「待批准/待回答」快照（未校正）。
    pub(crate) pending_review: Option<&'a str>,
}

/// 一条会话此刻的外部事实（DB 之外、必须现采）。外库会话没有本实例 broker 的事实：
/// `pty_live`/`broker_holds_approval` 传 false、`screen` 传 None。
#[derive(Debug, Clone, Copy)]
pub(crate) struct LiveFacts<'a> {
    /// 进程表快照（agent 进程白名单，见 proc::agent_pids_snapshot）。
    pub(crate) alive: &'a std::collections::HashSet<i64>,
    /// 本实例托管 PTY 活跃（meowo 自己 spawn 的进程必在）。
    pub(crate) pty_live: bool,
    /// broker 此刻还压着这条会话的**普通审批**（PtyBroker::pending_approval_session_ids，
    /// 排除挂起代答的提问）。
    pub(crate) broker_holds_approval: bool,
    /// broker 的屏幕检测结论（含回退）。是否采信由 [`live_view`] 统一裁（只认确凿的）。
    pub(crate) screen: Option<super::pty::ScreenSight>,
}

/// [`live_view`] 的产出：看板、角标、对话页、通知循环共用的「这条会话此刻是什么样」。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LiveView<'a> {
    /// 只看进程表的 pid 判活（外部会话判定用，见 [`is_external_session`]）。
    pub(crate) pid_alive: bool,
    /// 实证存活：进程表命中 ‖ 托管 PTY 活跃（[`process_alive`]）。
    pub(crate) alive: bool,
    /// 「在线」（[`session_connected`]）：实证存活，或非 ended 且仍在事件宽限内。
    pub(crate) connected: bool,
    /// 存活校正后的待批准（[`pending_review_live`]）。
    pub(crate) pending_review: Option<&'a str>,
    /// broker 确认的屏幕状态（回退结论已剔除）。
    pub(crate) screen: Option<&'static str>,
}

impl LiveView<'_> {
    /// 用本视图裁 tab 归属（[`tab_class`]）。`status` 由调用方给：通知循环会在算完视图后按
    /// transcript 收尾校正库里的状态，裁判要吃校正后的那个。
    pub(crate) fn tab_class(
        &self,
        status: &str,
        background_busy: impl FnOnce() -> bool,
    ) -> Option<&'static str> {
        tab_class(self.connected, status, self.pending_review, self.screen, background_busy)
    }
}

/// 会话实时视图的**唯一**入口：库内原料 + 实时事实 → 在线与否、校正后的待批准、确认后的屏幕状态。
///
/// 此前对话页（chat.rs）、角标（counts_for_store）、本库/外库列表、通知循环（watch.rs）各自把
/// [`session_connected`] / [`process_alive`] / [`pending_review_live`] 的入参手拼一遍：屏幕
/// 「确认 working」有两种写法，审批事实一处排除提问一处不排除，通知循环干脆只认进程表——
/// 看板显示在线的托管会话通知全静默（P2-15）。现在原料进这里、结论从这里出，调用点只负责采样。
pub(crate) fn live_view<'a>(row: SessionFacts<'a>, facts: LiveFacts<'_>, now: i64) -> LiveView<'a> {
    let screen = facts.screen.and_then(|sight| sight.confirmed_state());
    let alive = process_alive(row.pid, facts.alive, facts.pty_live);
    LiveView {
        pid_alive: pid_alive(row.pid, facts.alive),
        alive,
        connected: session_connected(row.status, row.pid, alive, row.last_event_at, now),
        pending_review: pending_review_live(
            row.provider,
            row.pending_review,
            facts.broker_holds_approval,
            screen == Some("working"),
        ),
        screen,
    }
}

/// 列表筛选和 tab 计数共用的唯一判定。
///
/// 阶梯与前端卡片状态环（helpers.ts 的 cardTone）**同序同源**：审批 > 屏幕检测 > DB status。
/// 曾经 tab 归属只看 DB status、卡片环优先屏幕状态——一条 status=running 而屏幕已 idle
/// 的会话就会顶着黄环（等你）待在「运行中」tab 里，用户以为状态坏了（实拍反馈）。
///
/// 入参约定：`connected` / `pending_review` / `screen_state` 一律取自 [`live_view`]（经
/// [`LiveView::tab_class`] 调用即可）——`pending_review` 是存活校正后的值，`screen_state`
/// 只含 broker 已确认的屏幕状态（无规则命中的回退与非托管均为 None）。
/// `background_busy` 是「后台还有子任务在跑」的**懒**判定（要读 transcript，只在裁到
/// 「等待中」边缘时才调用；mtime 缓存下稳态零 IO）。列表（live_sessions_blocking /
/// foreign_live_items）、角标（counts_for_store）与托盘（watch.rs）必须喂完全相同的原料——
/// 任何一端少喂一样，数字就会与列表打架。
///
/// 通知（`watch::attention`）与本裁判在 status=waiting 时同口径（屏幕 blocked 算等、屏幕确认
/// working 不算等），有两处有意不同：
/// - 只剩后台命令在跑时这里算运行中，通知仍发「等待你回复」（通知的后台原料只看子代理，屏幕
///   「在跑」也不作数——后台命令可能是开着不关的 dev server，见 `watch::screen_for_attention`）；
/// - status=running、屏幕 idle、后台不忙时这里归「待交互」（卡片环同此），通知不发：「等待你回复」
///   只认库里的回合结束，屏幕 idle 是「一条规则都没命中」的回退值，不足以打断人。
pub(crate) fn tab_class(
    connected: bool,
    status: &str,
    pending_review: Option<&str>,
    screen_state: Option<&str>,
    background_busy: impl FnOnce() -> bool,
) -> Option<&'static str> {
    if !connected {
        return None;
    }
    if pending_review.is_some() {
        return Some("waiting");
    }
    // 已 ended 的会话，屏幕上**留着的最后一屏**不能替它抢答「等你」。恢复窗口期（DB 还
    // 挂着旧 ended、PTY 里其实已经在跑）靠下面的 working/blocked 兜底仍然成立——那两档
    // 是**有可见证据**的判定；idle 不是证据，它恰恰是「一条规则都没命中」的回退值。
    // 不排除它，一个早就结束的空会话就会顶着黄环挂进「待交互」催人（实拍：19 秒的空会话
    // 在等待区躺了 12 分钟，PTY 没回收就一直算在线）。
    if status == "ended" && screen_state == Some("idle") {
        return None;
    }
    // 屏幕检测（300ms 级实时）优先于 DB status（hook 事件驱动、天然滞后）：
    // blocked = 屏幕上挂着审批/提问，是真要人，后台再忙也得等交互。
    // idle / DB waiting 只说明**主回合**停了——后台子任务还在独立干活时，把会话标成
    // 「等你」是谎报（实拍反馈：委派了后台审查 agent 的会话在等待区躺了半小时）。
    match screen_state {
        Some("working") => return Some("running"),
        Some("blocked") => return Some("waiting"),
        Some("idle") => {
            return Some(if background_busy() {
                "running"
            } else {
                "waiting"
            });
        }
        _ => {}
    }
    if status == "waiting" {
        return Some(if background_busy() {
            "running"
        } else {
            "waiting"
        });
    }
    (status == "running").then_some("running")
}

pub(crate) struct PageReq {
    pub(crate) before_last_event_at: Option<i64>,
    pub(crate) before_id: Option<i64>,
    pub(crate) limit: usize,
    /// 排序方式（对话侧栏默认手动排序），见 build_live_sessions_sql。
    pub(crate) order: meowo_store::ListOrder,
    /// 只列在 Meowo 里建的会话（设置「显示外部会话」关着）。命令入口读设置后传进来，
    /// 本函数不自己读设置：单测不该受本机 settings.json 影响。
    pub(crate) hide_external: bool,
}

/// 单页条数上限。limit 是 IPC/远程桥入参，不钳制时超大值会让 `Vec::with_capacity`
/// 做巨额分配——分配失败在 Rust 里是 allocation abort，整个进程直接被带崩。
/// 500 已远超侧栏实际页长（常态 20-60），够补页循环用又不留滥用面。
const MAX_PAGE_LIMIT: usize = 500;

/// 一次列表查询共享的**外部事实观测**：DB 之外、随时可变、必须现采的那几样。三者的采样
/// 都在同一个 spawn_blocking 里完成、生命周期一致，故打包同行——而不是各占一个参数位。
pub(crate) struct LiveContext<'a> {
    /// 进程表快照(TTL 缓存,与角标查询共享一次采样)。
    pub(crate) alive: &'a std::collections::HashSet<i64>,
    /// 托管 PTY 活跃的会话集合:hook 未认领 pid / 事件宽限过期时的存活兜底,
    /// 与对话窗口(chat.rs 的 connected)同口径,两边不再各说各话。
    pub(crate) pty_live: &'a std::collections::HashSet<i64>,
    /// agent 自建后台会话的索引(见 [`SessionRuntimeCache`])。
    pub(crate) runtimes: &'a SessionRuntimeIndex,
    /// 此刻 broker 手里还压着审批请求的会话(见 [`pending_review_live`])。DB 的
    /// `pending_review` 是滞后快照,要靠它校正,否则被放行的工具跑多久就错挂多久「待批准」。
    pub(crate) approvals: &'a std::collections::HashSet<i64>,
    /// 托管会话的实时屏幕状态（sid → [`super::pty::ScreenSight`]，见 PtyBroker::status_screen_states）。
    /// 既填进卡片 DTO，也参与 tab 归属判定（[`tab_class`]）——两者必须同一份快照，
    /// 否则又回到「黄环卡在运行中 tab」的打架现场。
    pub(crate) screen_states: &'a std::collections::HashMap<i64, super::pty::ScreenSight>,
}

pub(crate) fn live_sessions_blocking(
    db_path: &Path,
    tx_cache: &Mutex<meowo_agent::TranscriptCache>,
    live: LiveContext<'_>,
    filter: &str,
    search: Option<&str>,
    // 目录筛选(侧栏「按目录」):斜杠归一的精确匹配,与 search 的子串语义分开走,
    // 见 store 的 live_sessions_filtered 文档注释。
    cwd: Option<&str>,
    page: PageReq,
) -> Result<LiveSessionsPage, String> {
    if page.limit == 0 {
        return Ok(LiveSessionsPage {
            items: Vec::new(),
            child_items: Vec::new(),
            next_cursor: None,
        });
    }
    // 入口钳制：limit 来自 IPC/远程桥入参，with_capacity/batch_limit 都由它派生，
    // 在这里收敛一次，下游全部按钳制后的值走（上限理由见 MAX_PAGE_LIMIT）。
    let page = PageReq {
        limit: page.limit.min(MAX_PAGE_LIMIT),
        ..page
    };
    let store = super::open_store(db_path)?.hiding_external(page.hide_external);
    // 「Meowo 拉起」标记一次取全（外部判定用，见 is_external_session）。读失败按空集：
    // 宁可把这类会话误收进外部分组，也不让整页列表报错。
    let launched_ids = store.launched_by_meowo_live_ids().unwrap_or_default();
    let now = super::now_ms();
    // waiting|running 时 SQL 给的是候选并集（见 store 的谓词注释），真正的 tab 归属
    // 在下面按 tab_class 裁定——屏幕状态与审批校正只有这一层看得见。
    let class_filtered = matches!(filter, "waiting" | "running");
    // 每批都比 limit 多取：enrich 之后还要丢弃 ping / 空会话（以及 waiting|running 下
    // 归属不符/未连接的候选），按 limit 取批会让一页严重缩水——侧栏没有「加载更多」，
    // 缩水多少就少显示多少（曾出现 60 条里只剩 11 条，用户以为会话丢了）。
    let batch_limit = page.limit.max(100);
    // 单次请求的扫描上限：补页不能变成无界全表扫描（几乎全被过滤的库——大量空壳、
    // 或 waiting|running 下大量断开——会让循环翻到表尾，每行都过一遍 enrich）。
    // 到达上限就带着扫描位置返回，调用方拿 next_cursor 继续，代价摊到多次请求。
    let scan_cap = batch_limit.saturating_mul(10);
    let mut scanned = 0usize;
    let mut cursor_ts = page.before_last_event_at;
    let mut cursor_id = page.before_id;
    let mut items: Vec<LiveItem> = Vec::with_capacity(page.limit);
    let mut child_items: Vec<LiveItem> = Vec::new();
    // Some = 页满/到达扫描上限时的续扫位置；None = 已扫到底。
    let mut next_cursor: Option<PageCursor> = None;
    // waiting tab 恒按等待时长排（store 里同样忽略 order），游标位要跟 SQL 的排序键一致。
    let order = if filter == "waiting" {
        meowo_store::ListOrder::Activity
    } else {
        page.order
    };
    let sort_key = |session: &LiveSession| match order {
        meowo_store::ListOrder::Created => session.session.started_at,
        meowo_store::ListOrder::Manual => session.manual_key,
        meowo_store::ListOrder::Activity => session.session.last_event_at,
    };
    // 普通分页 SQL 已在 store 层排除 confirmed child。这里保留同一套卡片增补逻辑，
    // 让当前页里的父会话仍能带回 child，且 child 不参与 LIMIT、扫描游标或下一页判断。
    let enrich_item = |mut session: LiveSession, apply_tab_filter: bool| -> Option<LiveItem> {
        let pty_managed = live.pty_live.contains(&session.session.id);
        let pid = session.pid;
        let screen_sight = live.screen_states.get(&session.session.id).copied();
        let screen_state = screen_sight.map(|sight| sight.state);
        let view = live_view(
            SessionFacts {
                provider: &session.provider,
                status: &session.session.status,
                pid,
                last_event_at: session.session.last_event_at,
                pending_review: session.pending_review.as_deref(),
            },
            LiveFacts {
                alive: live.alive,
                pty_live: pty_managed,
                broker_holds_approval: live.approvals.contains(&session.session.id),
                screen: screen_sight,
            },
            now,
        );
        let background = crate::acp::adapter::background_counts(session.session.id);
        let class_ok = !apply_tab_filter
            || !class_filtered
            || view.tab_class(&session.session.status, || {
                background.busy()
                    || background_busy(
                        tx_cache,
                        &session.provider,
                        session.cwd.as_deref(),
                        &session.session.cc_session_id,
                    )
            }) == Some(filter);
        if !class_ok {
            return None;
        }
        let (connected, pid_is_alive) = (view.connected, view.pid_alive);
        session.pending_review = view.pending_review.map(str::to_string);
        let runtime = runtime_of(
            live.runtimes,
            &session.provider,
            &session.session.cc_session_id,
        );
        let mut item = enrich(
            tx_cache,
            session,
            connected,
            pty_managed,
            &runtime,
            !apply_tab_filter,
        )?;
        background.merge(&mut item.busy_shells, &mut item.busy_subagents);
        item.endable = session_endable(pid, live.alive, pty_managed, item.background);
        item.external = is_external_session(
            pid_is_alive,
            pty_managed,
            crate::acp::is_active(item.inner.session.id),
            launched_ids.contains(&item.inner.session.id),
        );
        item.screen_state = screen_state;
        item.screen_assumed = screen_sight.is_some_and(|sight| sight.fallback);
        item.screen_retry = screen_sight.and_then(|sight| sight.retry);
        Some(item)
    };
    'fill: loop {
        let sessions = store
            .live_sessions_scan(
                Some(filter),
                search,
                cwd,
                cursor_ts,
                cursor_id,
                order,
                batch_limit,
            )
            .map_err(|e| e.to_string())?;
        let raw_len = sessions.len();
        let batch_tail = sessions
            .last()
            .map(|session| (sort_key(session), session.session.id));
        for session in sessions {
            scanned += 1;
            let scan_pos = PageCursor {
                last_event_at: sort_key(&session),
                id: session.session.id,
            };
            if let Some(item) = enrich_item(session, true) {
                items.push(item);
            }
            if items.len() >= page.limit || scanned >= scan_cap {
                // 游标取当前行的 SQL 位置（严格小于/大于续查，当前行不会重复出现）。
                next_cursor = Some(scan_pos);
                break 'fill;
            }
        }
        // 这一批没取满 batch_limit，说明后面没有数据了；补页到此为止。
        if raw_len < batch_limit {
            break;
        }
        let Some((timestamp, id)) = batch_tail else {
            break;
        };
        cursor_ts = Some(timestamp);
        cursor_id = Some(id);
    }
    // Child rows are attached only to parents present in this page. They are fetched
    // by id after the ordinary scan, so a child cannot consume a page slot or move
    // the ordinary cursor, while the sidebar still has the complete row to indent.
    let parent_ids: std::collections::HashSet<i64> = items
        .iter()
        .map(|item| item.inner.session.id)
        .collect();
    if !parent_ids.is_empty() {
        let child_ids: Vec<i64> = store
            .delegate_session_links()
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|link| {
                link.kind == DelegationSessionKind::DelegatedChild
                    && link.parent_id.is_some_and(|parent| parent_ids.contains(&parent))
            })
            .map(|link| link.session_id)
            .collect();
        for child in store
            .live_sessions_by_ids(&child_ids)
            .map_err(|e| e.to_string())?
        {
            if let Some(item) = enrich_item(child, false) {
                child_items.push(item);
            }
        }
    }
    // 稳定排序：已连接的顶到最前，同组内保持 SQL 的时间倒序。按创建时间 / 手动排序时不做：
    // 要的就是位置不随运行状态变（用户反馈列表顶部一直在跳），手动拖的位置更不能被挤走。
    if order == meowo_store::ListOrder::Activity {
        items.sort_by_key(|item| std::cmp::Reverse(item.connected));
    }
    // 本页有归属自定义账号的会话才读一次 settings——全默认账号（没建过 profile 的用户）
    // 不为一个恒空的字段在热路径上付一次读盘。
    if items.iter().chain(child_items.iter()).any(|item| item.inner.profile.is_some()) {
        let settings = super::settings::load_settings();
        for item in items.iter_mut().chain(child_items.iter_mut()) {
            if let Some(id) = item.inner.profile.as_deref() {
                item.profile_name = Some(resolve_profile_name(&settings, &item.inner.provider, id));
            }
        }
    }
    fill_missing_origins(&store, &mut items);
    fill_missing_origins(&store, &mut child_items);
    Ok(LiveSessionsPage { items, child_items, next_cursor })
}

/// 目录已删的卡补上原项目（见 LiveItem::origin_root）。这类卡少，逐条查一次库不成问题。
fn fill_missing_origins(store: &meowo_store::Store, items: &mut [LiveItem]) {
    for item in items.iter_mut().filter(|item| item.cwd_missing && !item.foreign) {
        let recorded = store.session_origin_root(item.inner.session.id).ok().flatten();
        item.origin_root = item
            .inner
            .cwd
            .as_deref()
            .and_then(|cwd| crate::wtnew::origin::origin_for_missing(recorded.as_deref(), cwd));
    }
}

/// 列表的丢弃规则（与 store 的 live_sessions_totals / live_count_candidates 口径对齐）：
/// 健康探测（ping），或一条既没标题、没 todo 又已经断开的空壳会话。
fn dropped_from_list(title: &str, connected: bool, todos: &[meowo_store::Todo]) -> bool {
    if title.eq_ignore_ascii_case("ping") {
        return true;
    }
    !connected && is_shell_title(title) && todos.is_empty()
}

/// 还没拿到名字的会话：没标题，或顶着占位标题。
fn is_shell_title(title: &str) -> bool {
    let title = title.trim();
    title.is_empty() || title == "(未命名会话)"
}

/// 补上 transcript 里的标题/错误/预览。返回 `None` 表示这条不该出现在列表里
/// （规则见 [`dropped_from_list`]）。
fn enrich(
    tx_cache: &Mutex<meowo_agent::TranscriptCache>,
    mut session: LiveSession,
    connected: bool,
    pty_managed: bool,
    runtime: &meowo_agent::SessionRuntime,
    preserve_delegated_child: bool,
) -> Option<LiveItem> {
    // 后台会话一律不建卡（理由见 hidden_background）。排在最前：省掉一次 transcript 读盘，
    // 这类会话的正文本来也多半没落盘。
    if runtime.background {
        return None;
    }
    // DB 数据已能定夺去留时先裁决，省掉 transcript 的文件 IO：只有会从 transcript
    // 补标题的 provider（目前 claude），未命名会话才可能被翻案；其余 provider 标题
    // 以 DB 为准，注定被丢的行不必为解析 transcript 付一次 open/read。
    let resolves_title = super::agent_resolves_transcript_title(&session.provider);
    // 去留只认 **DB 里的标题**，与 store 的 live_sessions_totals 同源。transcript 解析出的
    // 名字只管显示——曾经拿覆盖后的标题做判定，于是空壳会话靠 transcript 里一行 `ai-title`
    // 就赖着不走：store 认为它是空壳（不计数），列表却显示它，角标与列表当场打架。
    // 真实案例：claude 的 fork/resume 后台 worker 只写 ai-title / agent-name 两行元数据，
    // 一条对话都没有，卡片却顶着个名字、点开一片空白、还恢复不了。
    let db_title = session.task_title.clone();
    if !preserve_delegated_child
        && !resolves_title
        && dropped_from_list(db_title.trim(), connected, &session.todos)
    {
        return None;
    }
    let mut error_label = None;
    let mut error_raw = None;
    let mut preview = None;
    let mut busy_subagents = 0;
    let mut busy_shells = 0;
    let info = analyze_transcript(
        tx_cache,
        &session.provider,
        session.cwd.as_deref(),
        &session.session.cc_session_id,
    );
    if let Some(info) = info {
        if super::agent_resolves_transcript_title(&session.provider) {
            if let Some(title) = info.title {
                session.task_title = title;
            }
        }
        if let Some(error) = info.error {
            error_label = Some(error.label);
            error_raw = Some(error.raw);
        }
        preview = info.preview;
        busy_subagents = info.busy_subagents;
        busy_shells = info.busy_shells;
    }
    if !preserve_delegated_child && dropped_from_list(db_title.trim(), connected, &session.todos) {
        return None;
    }
    let unread = crate::watch::is_unread(session.session.id);
    // 进程还连着的不算：它就在那个目录里跑（Windows 上目录被占着也删不掉），能不能继续由它自己说了算。
    let cwd_missing = !connected && cwd_is_missing(session.cwd.as_deref());
    // 目录已删的不在这里推算：.git 文件跟着没了，现场推不出来；改由 live_sessions_blocking
    // 读库里记下的原项目、按路径形状猜（见 wtnew::origin::origin_for_missing）。
    let origin_root = if cwd_missing {
        None
    } else {
        session
            .cwd
            .as_deref()
            .and_then(crate::wtnew::origin::origin_root_cached)
    };
    Some(LiveItem {
        inner: session,
        connected,
        pty_managed,
        // 先按托管口径置位；「进程活着但 PTY 已不在」的孤儿情形由 live_sessions_blocking
        // 在拿到 enrich 结果后按同一份存活快照放宽（那里才看得见 live.alive）。
        endable: pty_managed,
        // 当前隐藏规则下**恒为 false**：上面 `runtime.background` 为真的行已经整条丢掉
        // （后台会话一律不上看板，见 hidden_background）。字段留着不是摆设——放宽隐藏规则
        // 时（比如只藏查不到源的那些）这里立刻有值可发，前端的后台会话分支（贴纸的
        // 「去 FleetView 找它」提示、结束会话入口）也就随之活过来。改隐藏规则的人请连带
        // 检查那几处：它们目前只被合成数据的测试覆盖，线上走不到。
        background: runtime.background,
        // 由 live_sessions_blocking 拿到存活快照后填（enrich 看不见 live.alive）。
        external: false,
        errored: error_label.is_some(),
        error_label,
        error_raw,
        preview,
        // 展示名在组页阶段统一解析（见 live_sessions_blocking 尾部）。
        profile_name: None,
        // 屏幕状态由 live_sessions_blocking 在 tab 归属裁定处填充（enrich 不经手）。
        screen_state: None,
        screen_assumed: false,
        screen_retry: None,
        busy_subagents,
        busy_shells,
        unread,
        // 外库标记由 foreign_live_items 在聚合时置真，本库路径恒为 false。
        foreign: false,
        cwd_missing,
        origin_root,
    })
}

// ---------------------------------------------------------------------------
// 外库只读聚合（dev 构建的监控视野补全）
// ---------------------------------------------------------------------------

/// 外库会话的 id 偏移。两个库的 id 是独立自增序列必然相撞，而前端的行缓存、
/// 事件路由、后端的 pty_live/approvals/screen_states 全按 i64 id 索引——偏移到
/// 高位段一次性避开（2^40 远超任何真实自增值，且在 JS Number 的 2^53 精度内）。
/// 副作用即防线：偏移后的 id 在本库无对应行，漏禁的操作命令落空成 no-op。
const FOREIGN_ID_OFFSET: i64 = 1 << 40;

/// 外库单次拉取上限。外库只在列表**首页**聚合、不参与翻页游标（游标语义属于本库的
/// SQL 扫描位置，双库双游标不值得为一个观察视图付出的复杂度）；活跃会话远小于此数，
/// 截断只可能发生在深归档的 all 列表里，且截的是最旧的部分。
const FOREIGN_SCAN_LIMIT: usize = 200;

/// 安装版生产库的路径（仅 debug 构建返回 Some）。dev 默认与安装版同库（~/.meowo），
/// 同库判定返回 None、聚合自动停用；仅当 `MEOWO_DB` 把本库显式指向别处（如临时
/// 测试库）时，才把生产库的会话**只读**并回看板——监控视野不随库切换变窄。
fn foreign_db_path(own: &Path) -> Option<std::path::PathBuf> {
    // 单测的库在临时目录（见 db_path），不能把用户的真实库当外库并进结果：测试会随本机数据变。
    if !cfg!(debug_assertions) || cfg!(test) {
        return None;
    }
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok()?;
    let path = std::path::PathBuf::from(home)
        .join(".meowo")
        .join("board.db");
    if !path.is_file() {
        return None;
    }
    // canonicalize 双方都成功才可比；任一失败退回字面比较——误判成同库只是少聚合，安全侧。
    let same = match (path.canonicalize(), own.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => path == own,
    };
    (!same).then_some(path)
}

/// 只读拉取外库会话并整形成外库卡。任何失败（打开失败/版本不一致/查询报错）一律
/// 返回空集：观察视图挂了不能连累本库列表整页报错。
///
/// 与本库路径的口径差异，各有理由：
/// - `pty_live`/`approvals` 恒空——那是**本实例** broker 的事实，对外库会话无意义；
///   审批校正传 false 等于以 DB 快照为准，与安装版对外部终端会话的口径一致。
/// - `alive` 进程表与 fleet 运行时索引照用——它们观察的是全局事实（进程、~/.claude），
///   与哪个库无关；后台会话的隐藏规则因此对外库同样生效。
/// - 版本险闸：外库 `user_version` 与本二进制不一致（dev 正在开发 schema 变更）就
///   整体跳过——绝不拿新 SQL 查旧库，也绝不迁移对方的库（open_readonly 已从根上锁死）。
#[allow(clippy::too_many_arguments)]
fn foreign_live_items(
    own_db: &Path,
    tx_cache: &Mutex<meowo_agent::TranscriptCache>,
    alive: &std::collections::HashSet<i64>,
    runtimes: &SessionRuntimeIndex,
    filter: &str,
    search: Option<&str>,
    cwd: Option<&str>,
    hide_external: bool,
) -> Vec<LiveItem> {
    let Some(path) = foreign_db_path(own_db) else {
        return Vec::new();
    };
    let Ok(store) = meowo_store::Store::open_readonly(&path) else {
        return Vec::new();
    };
    let store = store.hiding_external(hide_external);
    if store.user_version().ok() != Some(meowo_store::Store::CURRENT_USER_VERSION) {
        return Vec::new();
    }
    let Ok(sessions) =
        store.live_sessions_filtered(Some(filter), search, cwd, None, None, FOREIGN_SCAN_LIMIT)
    else {
        return Vec::new();
    };
    let now = super::now_ms();
    let class_filtered = matches!(filter, "waiting" | "running");
    sessions
        .into_iter()
        .filter_map(|mut session| {
            // 外库会话没有本实例 broker 的事实：托管 PTY / 审批 / 屏幕一律按「无」喂给同一个
            // live_view——审批校正因此以 DB 快照为准，与安装版对外部终端会话的口径一致。
            let view = live_view(
                SessionFacts {
                    provider: &session.provider,
                    status: &session.session.status,
                    pid: session.pid,
                    last_event_at: session.session.last_event_at,
                    pending_review: session.pending_review.as_deref(),
                },
                LiveFacts {
                    alive,
                    pty_live: false,
                    broker_holds_approval: false,
                    screen: None,
                },
                now,
            );
            // 与本库路径同一裁判（tab_class）：SQL 只出候选并集，归属在这裁。
            if class_filtered
                && view.tab_class(&session.session.status, || {
                    background_busy(
                        tx_cache,
                        &session.provider,
                        session.cwd.as_deref(),
                        &session.session.cc_session_id,
                    )
                }) != Some(filter)
            {
                return None;
            }
            let connected = view.connected;
            session.pending_review = view.pending_review.map(str::to_string);
            let runtime = runtime_of(runtimes, &session.provider, &session.session.cc_session_id);
            let mut item = enrich(tx_cache, session, connected, false, &runtime, false)?;
            item.foreign = true;
            item.inner.session.id += FOREIGN_ID_OFFSET;
            // 接续链的 id 指向外库行，本库的 get_session_lineage 解析不了；清掉，当普通卡展示。
            item.inner.predecessor_id = None;
            Some(item)
        })
        .collect()
}

#[cfg(test)]
mod dir_state_tests {
    use super::{cwd_is_missing, dir_state, DirState};

    /// 只有「卷在、上一级在、目录本身 NotFound」才算目录已删；其余一律暂时不可用，不锁对话页。
    #[test]
    fn only_a_real_not_found_on_a_reachable_volume_counts_as_deleted() {
        let base = std::env::temp_dir().join(format!("meowo-dirstate-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        assert_eq!(dir_state(&base), DirState::Present);
        let gone = base.join("wt-merged");
        assert_eq!(dir_state(&gone), DirState::Gone, "上一级在、目录 NotFound");
        assert!(cwd_is_missing(gone.to_str()));
        // 那里现在是个文件：目录同样没了。
        let file = base.join("now-a-file");
        std::fs::write(&file, "x").unwrap();
        assert_eq!(dir_state(&file), DirState::Gone);
        // 整条上级链都没了（挂载点消失、整棵树被删）：宁可算暂时不可用。
        let orphan = base.join("no-such-parent").join("child");
        assert_eq!(dir_state(&orphan), DirState::Unavailable);
        assert!(!cwd_is_missing(orphan.to_str()));
        // 相对路径、空串不判。
        assert_eq!(dir_state(std::path::Path::new("relative/x")), DirState::Unavailable);
        assert!(!cwd_is_missing(Some("  ")));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// 网络盘断开、U 盘没插：盘符根本身不在，目录只是暂时够不着。
    #[cfg(windows)]
    #[test]
    fn a_missing_drive_is_unavailable_not_deleted() {
        let letter = ('D'..='Z')
            .rev()
            .find(|l| !std::path::Path::new(&format!("{l}:\\")).exists())
            .expect("找一个没在用的盘符");
        let path = format!("{letter}:\\work\\repo-wt");
        assert_eq!(dir_state(std::path::Path::new(&path)), DirState::Unavailable);
        assert!(!cwd_is_missing(Some(&path)));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn fallback_screen_does_not_override_running_records() {
        let unknown = super::super::pty::ScreenSight {
            state: "idle",
            fallback: true,
            retry: None,
            source: crate::detect::ScreenSource::Fallback,
            blocked_kind: None,
        };
        let idle = super::super::pty::ScreenSight {
            state: "idle",
            fallback: false,
            retry: None,
            source: crate::detect::ScreenSource::Rules,
            blocked_kind: None,
        };
        assert_eq!(
            super::tab_class(true, "running", None, unknown.confirmed_state(), || false),
            Some("running")
        );
        assert_eq!(
            super::tab_class(true, "running", None, idle.confirmed_state(), || false),
            Some("waiting")
        );
        assert_eq!(
            super::tab_class(true, "waiting", None, unknown.confirmed_state(), || false),
            Some("waiting")
        );
    }
    use super::*;

    /// 托管终端自报的三档屏幕状态到侧栏分类（原在 pty 的录流测试里，拆 crate 后 tab_class 留在宿主，
    /// 录流那一半见 meowo-pty 的 claude_reported_states_reach_the_sidebar_classes /
    /// claude_background_only_work_is_a_main_turn_idle）。DB 状态故意给成回合里的 running：用户按 Esc
    /// 中断时 Claude 不触发 Stop hook，DB 会一直停在 running，自报 idle 必须把它纠正成「待交互」。
    #[test]
    fn claude_reported_states_map_to_sidebar_classes() {
        for (state, expected) in [("working", "running"), ("blocked", "waiting"), ("idle", "waiting")] {
            assert_eq!(tab_class(true, "running", None, Some(state), || false), Some(expected), "{state}");
        }
        // 主回合空闲 + 后台忙：侧栏仍是「运行中」。
        assert_eq!(tab_class(true, "running", None, Some("idle"), || true), Some("running"));
    }

    #[test]
    fn unknown_filters_degrade_to_all() {
        assert_eq!(normalize_filter("unknown".into()), "all");
        assert_eq!(normalize_filter("waiting".into()), "waiting");
    }

    /// 真实翻车：终端里 agent 正跑着一条 20 分钟的 shell 命令，对话页却挂着「Agent 请求
    /// 权限 · 待授权」。权限早被放行（GUI 里批了，或没有 GUI 消费者、用户在终端当场批的），
    /// 但 DB 的 `pending_review` 要等 PostToolUse 才清——工具跑多久就错挂多久。
    /// 对 hook 决定权限的 provider，实时真相在 broker：它空了就说明没人再等。
    #[test]
    fn a_settled_permission_request_stops_claiming_the_agent_is_waiting() {
        // claude/codex 的 PermissionRequest hook 阻塞等决策：broker 空 = 已尘埃落定。
        assert_eq!(pending_review_live("claude", Some("approval"), false, false), None);
        assert_eq!(pending_review_live("codex", Some("approval"), false, false), None);
        // hook 还压着请求 = agent 真的停在那儿等你批。
        assert_eq!(
            pending_review_live("claude", Some("approval"), true, false),
            Some("approval")
        );
        // Question/Plan 由 PreToolUse 落库、不经 broker，而那两个工具本身就是停下来等人。
        assert_eq!(
            pending_review_live("claude", Some("question"), false, false),
            Some("question")
        );
        assert_eq!(
            pending_review_live("claude", Some("plan"), false, false),
            Some("plan")
        );
        // 不接管决策的 provider（kimi 的该事件 observation-only）：待批状态只有 DB 这一个
        // 来源，broker 空不代表已处理——照旧显示，卡片提示去终端处理。未知 provider 同理。
        assert_eq!(
            pending_review_live("kimi", Some("approval"), false, false),
            Some("approval")
        );
        assert_eq!(
            pending_review_live("who-knows", Some("approval"), false, false),
            Some("approval")
        );
        assert_eq!(pending_review_live("claude", None, false, false), None);
        // 审批不经 hook 决定的 provider：屏幕确凿在跑 = 审批框已答、命令在跑，标记过期（做空复现）。
        for provider in ["kimi", "antigravity", "opencode"] {
            assert_eq!(pending_review_live(provider, Some("approval"), false, true), None, "{provider}");
            // 屏幕没确凿在跑（blocked/idle/回退）时照旧显示。
            assert_eq!(pending_review_live(provider, Some("approval"), false, false), Some("approval"), "{provider}");
            // 提问/计划不受屏幕在跑影响。
            assert_eq!(pending_review_live(provider, Some("question"), false, true), Some("question"), "{provider}");
        }
        // hook 决定权限的 provider：broker 还压着请求时，屏幕 working（标题 spinner 优先于审批框）
        // 不能抹掉真实的待批（做空第二轮复现路径：detect.rs braille_title_wins_as_working）。
        for provider in ["claude", "codex"] {
            assert_eq!(pending_review_live(provider, Some("approval"), true, true), Some("approval"), "{provider}");
        }
    }

    /// 空壳会话不能靠 transcript 里一行 `ai-title` 赖着不走：store 的计数按 **DB 标题**
    /// 判空壳（已结束 + 未命名 + 无待办），列表若按解析后的标题判，两个数字当场打架。
    /// claude 的 fork/resume 后台 worker 正是这样——只写 ai-title / agent-name 两行元数据，
    /// 一条对话都没有，卡片却顶着个名字、点开一片空白、还恢复不了。
    #[test]
    fn a_transcript_title_cannot_keep_an_empty_session_on_the_board() {
        // 已结束 + DB 未命名 + 无待办 = 空壳，无论 transcript 解析出什么名字都该丢。
        assert!(dropped_from_list("(未命名会话)", false, &[]));
        assert!(dropped_from_list("", false, &[]));
        // 还连着、或有待办、或 DB 本来就有名字 → 都不是空壳。
        assert!(!dropped_from_list("(未命名会话)", true, &[]));
        assert!(!dropped_from_list("真实标题", false, &[]));
    }

    /// 后台会话一律不上看板：用户没开过它们、也几乎操作不了（打字无效，发消息守护进程
    /// 收下但手动模式下不执行）。列表与角标必须同口径剔除，否则角标数出一条用户在列表里
    /// 找不到的会话——这条口径以前打过架。
    #[test]
    fn background_sessions_are_kept_off_the_board_entirely() {
        let index = fixture();
        assert!(hidden_background(&index, "claude", "job-a"));
        assert!(hidden_background(&index, "claude", "spare-one"));
        // 用户自己开的会话、别的 agent、查无此人：一概不剔除。
        assert!(!hidden_background(&index, "claude", "mine"));
        assert!(!hidden_background(&index, "codex", "job-a"));
        assert!(!hidden_background(&index, "claude", "nobody"));
    }

    /// 一个用户自己的会话 + 它派生的两个后台作业 + 一个预热进程。
    fn fixture() -> SessionRuntimeIndex {
        let bg = |parent: Option<&str>, spare: bool| meowo_agent::SessionRuntime {
            background: true,
            spare,
            forked_from: parent.map(str::to_string),
            ..Default::default()
        };
        let claude = [
            ("mine".to_string(), meowo_agent::SessionRuntime::default()),
            ("job-a".to_string(), bg(Some("mine"), false)),
            ("job-b".to_string(), bg(Some("mine"), false)),
            ("spare-one".to_string(), bg(None, true)),
        ]
        .into_iter()
        .collect();
        [("claude", claude)].into_iter().collect()
    }

    /// id → 展示名：命中 settings 用展示名；profile 已删（查不到）回退 id 本身——
    /// 宁可显示原始 id 也不丢归属信息；跨 agent 的同 id 不能串。
    #[test]
    fn profile_name_resolves_from_settings_with_id_fallback() {
        let mut s = super::super::settings::Settings::default();
        s.profiles.insert(
            "claude".into(),
            vec![crate::profile::Profile {
                id: "work".into(),
                name: "工作".into(),
            }],
        );
        assert_eq!(resolve_profile_name(&s, "claude", "work"), "工作");
        // profile 已删 / 别的 agent：回退 id 本身。
        assert_eq!(resolve_profile_name(&s, "claude", "gone"), "gone");
        assert_eq!(resolve_profile_name(&s, "codex", "work"), "work");
    }

    /// 侧栏没有「加载更多」，一次请求拿到多少就显示多少。空会话是在取完一批**之后**
    /// 才被 `enrich` 丢掉的，所以补页循环必须继续往下取直到凑满 limit——否则一批
    /// 空壳会话就能把整个列表压到个位数（真实案例：60 条里只剩 11 条）。
    #[test]
    fn empty_sessions_do_not_shrink_the_page() {
        let dir = std::env::temp_dir().join(format!("meowo-page-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("page.db");
        let _ = std::fs::remove_file(&db);
        let old = super::super::now_ms() - RESUME_GRACE_MS * 10; // 早于宽限期 → 一定判为未连接

        {
            let store = meowo_store::Store::open(&db).unwrap();
            let project = store
                .upsert_project_by_root("/tmp/proj", "proj", old)
                .unwrap();
            // 先塞 80 条空壳（无标题、无 todo、已结束），再塞 20 条有标题的。按时间倒序，
            // 空壳排在前面，第一批 100 条里只有 20 条能通过过滤。
            for i in 0..100 {
                let cc = format!("cc-{i:03}");
                let (sid, _) = store.start_session(project, &cc, old + i).unwrap();
                if i >= 80 {
                    store
                        .set_session_title(sid, &format!("真实会话 {i}"), old + i)
                        .unwrap();
                }
                store
                    .set_session_status(sid, meowo_store::SessionStatus::Ended, old + i)
                    .unwrap();
            }
            // 再补 60 条有标题的、更早的会话，用来验证补页确实翻到了第二批。
            for i in 0..60 {
                let cc = format!("older-{i:03}");
                let (sid, _) = store.start_session(project, &cc, old - 1000 - i).unwrap();
                store
                    .set_session_title(sid, &format!("更早会话 {i}"), old - 1000 - i)
                    .unwrap();
                store
                    .set_session_status(sid, meowo_store::SessionStatus::Ended, old - 1000 - i)
                    .unwrap();
            }
        }

        let cache = Mutex::new(meowo_agent::TranscriptCache::default());
        let alive = std::collections::HashSet::new();
        let pty_none = std::collections::HashSet::new();
        let no_runtimes = SessionRuntimeIndex::new();
        let no_approvals = std::collections::HashSet::new();
        let no_screens = std::collections::HashMap::new();
        let page = live_sessions_blocking(
            &db,
            &cache,
            LiveContext {
                alive: &alive,
                pty_live: &pty_none,
                runtimes: &no_runtimes,
                approvals: &no_approvals,
                screen_states: &no_screens,
            },
            "all",
            None,
            None,
            PageReq {
                before_last_event_at: None,
                before_id: None,
                limit: 60,
                order: meowo_store::ListOrder::Activity,
                hide_external: false,
            },
        )
        .unwrap();

        assert_eq!(page.items.len(), 60, "补页应凑满一整页，而不是被空会话压缩");
        assert!(
            page.items
                .iter()
                .all(|item| !item.inner.task_title.trim().is_empty()),
            "空壳会话不该出现在结果里",
        );
        assert!(
            page.next_cursor.is_some(),
            "库里还有第 61+ 条有效会话，next_cursor 不该是 None",
        );
        let _ = std::fs::remove_file(&db);
    }

    /// 排序会把已连接的会话顶到页首，页内末项不再是时间上最旧的一条——旧版调用方拿
    /// 末项当游标，翻页要么重复要么打转。现在后端在响应里带回**扫描位置**游标，调用方
    /// 必须回传它。这里把整个翻页过程跑完，断言既收全、也不重复。
    #[test]
    fn cursor_paging_collects_every_session() {
        let dir = std::env::temp_dir().join(format!("meowo-cursor-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("cursor.db");
        let _ = std::fs::remove_file(&db);
        let old = super::super::now_ms() - RESUME_GRACE_MS * 10;
        const TOTAL: i64 = 250;
        let mut alive = std::collections::HashSet::new();

        {
            let store = meowo_store::Store::open(&db).unwrap();
            let project = store.upsert_project_by_root("/tmp/p", "p", old).unwrap();
            for i in 0..TOTAL {
                let (sid, _) = store
                    .start_session(project, &format!("cc-{i:04}"), old + i)
                    .unwrap();
                store
                    .set_session_title(sid, &format!("会话 {i}"), old + i)
                    .unwrap();
                // 每 7 条留一个「活着」的会话散布在时间轴各处：它们会被排序顶到每页最前，
                // 正是压垮游标单调性的那批。其余标记 ended。
                if i % 7 == 0 {
                    let pid = 9000 + i;
                    store.set_session_pid(sid, pid, old + i).unwrap();
                    alive.insert(pid);
                } else {
                    store
                        .set_session_status(sid, meowo_store::SessionStatus::Ended, old + i)
                        .unwrap();
                }
            }
        }

        let cache = Mutex::new(meowo_agent::TranscriptCache::default());
        let pty_none = std::collections::HashSet::new();
        let no_runtimes = SessionRuntimeIndex::new();
        let no_approvals = std::collections::HashSet::new();
        let no_screens = std::collections::HashMap::new();
        let mut seen = std::collections::HashSet::new();
        let mut cursor: Option<(i64, i64)> = None;
        const PAGE: usize = 100;
        for _ in 0..20 {
            let page = live_sessions_blocking(
                &db,
                &cache,
                LiveContext {
                    alive: &alive,
                    pty_live: &pty_none,
                    runtimes: &no_runtimes,
                    approvals: &no_approvals,
                    screen_states: &no_screens,
                },
                "all",
                None,
                None,
                PageReq {
                    before_last_event_at: cursor.map(|c| c.0),
                    before_id: cursor.map(|c| c.1),
                    limit: PAGE,
                    order: meowo_store::ListOrder::Activity,
                    hide_external: false,
                },
            )
            .unwrap();
            for item in &page.items {
                assert!(
                    seen.insert(item.inner.session.id),
                    "游标翻页重复返回了会话 {}",
                    item.inner.session.id,
                );
            }
            let Some(next) = page.next_cursor else {
                break;
            };
            cursor = Some((next.last_event_at, next.id));
        }

        assert_eq!(seen.len(), TOTAL as usize, "游标翻页漏掉了会话");
        let _ = std::fs::remove_file(&db);
    }

    /// limit 是 IPC/远程桥入参：超大值必须先经 MAX_PAGE_LIMIT 钳制，否则
    /// `Vec::with_capacity(limit)` 的巨额分配失败会直接 abort 掉整个进程。
    /// 这里直接传 usize::MAX——未钳制的实现根本走不到断言。
    #[test]
    fn oversized_page_limit_is_clamped() {
        let dir = std::env::temp_dir().join(format!("meowo-limit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("limit.db");
        let _ = std::fs::remove_file(&db);
        let old = super::super::now_ms() - RESUME_GRACE_MS * 10;

        {
            let store = meowo_store::Store::open(&db).unwrap();
            let project = store.upsert_project_by_root("/tmp/p", "p", old).unwrap();
            for i in 0..3 {
                let (sid, _) = store
                    .start_session(project, &format!("cc-{i}"), old + i)
                    .unwrap();
                store
                    .set_session_title(sid, &format!("会话 {i}"), old + i)
                    .unwrap();
                store
                    .set_session_status(sid, meowo_store::SessionStatus::Ended, old + i)
                    .unwrap();
            }
        }

        let cache = Mutex::new(meowo_agent::TranscriptCache::default());
        let alive = std::collections::HashSet::new();
        let pty_none = std::collections::HashSet::new();
        let no_runtimes = SessionRuntimeIndex::new();
        let no_approvals = std::collections::HashSet::new();
        let no_screens = std::collections::HashMap::new();
        let page = live_sessions_blocking(
            &db,
            &cache,
            LiveContext {
                alive: &alive,
                pty_live: &pty_none,
                runtimes: &no_runtimes,
                approvals: &no_approvals,
                screen_states: &no_screens,
            },
            "all",
            None,
            None,
            PageReq {
                before_last_event_at: None,
                before_id: None,
                limit: usize::MAX,
                order: meowo_store::ListOrder::Activity,
                hide_external: false,
            },
        )
        .unwrap();
        assert_eq!(page.items.len(), 3);
        assert!(page.next_cursor.is_none());
        let _ = std::fs::remove_file(&db);
    }

    /// 「显示外部会话」关着：外部会话在 SQL 层就滤掉，大量外部会话夹在中间时第一页仍然给满
    /// Meowo 的会话（不靠前端过滤，分页不缩水）；角标 total 与列表同口径。开着时全部给。
    #[test]
    fn hide_external_filters_page_and_counts_alike() {
        let dir = std::env::temp_dir().join(format!("meowo-hide-ext-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("hide.db");
        let _ = std::fs::remove_file(&db);
        let old = super::super::now_ms() - RESUME_GRACE_MS * 10;
        {
            let store = meowo_store::Store::open(&db).unwrap();
            let project = store.upsert_project_by_root("/tmp/p", "p", old).unwrap();
            // 最新的 40 条全是外部会话，Meowo 的 3 条压在它们下面。
            for i in 0..43 {
                let (sid, _) = store
                    .start_session(project, &format!("cc-{i}"), old + i)
                    .unwrap();
                store
                    .set_session_title(sid, &format!("会话 {i}"), old + i)
                    .unwrap();
                store
                    .set_session_status(sid, meowo_store::SessionStatus::Ended, old + i)
                    .unwrap();
                if i < 3 {
                    store.mark_created_in_meowo(sid).unwrap();
                }
            }
        }
        let cache = Mutex::new(meowo_agent::TranscriptCache::default());
        let alive = std::collections::HashSet::new();
        let pty_none = std::collections::HashSet::new();
        let no_runtimes = SessionRuntimeIndex::new();
        let no_approvals = std::collections::HashSet::new();
        let no_screens = std::collections::HashMap::new();
        let page = |hide_external: bool| {
            live_sessions_blocking(
                &db,
                &cache,
                LiveContext {
                    alive: &alive,
                    pty_live: &pty_none,
                    runtimes: &no_runtimes,
                    approvals: &no_approvals,
                    screen_states: &no_screens,
                },
                "all",
                None,
                None,
                PageReq {
                    before_last_event_at: None,
                    before_id: None,
                    limit: 3,
                    order: meowo_store::ListOrder::Activity,
                    hide_external,
                },
            )
            .unwrap()
        };
        let hidden = page(true);
        let mut ids: Vec<String> = hidden
            .items
            .iter()
            .map(|item| item.inner.session.cc_session_id.clone())
            .collect();
        ids.sort();
        assert_eq!(ids, ["cc-0", "cc-1", "cc-2"]);
        let shown = page(false);
        assert_eq!(shown.items[0].inner.session.cc_session_id, "cc-42");

        let counts = |hide: bool| {
            let store = super::super::open_store(&db).unwrap().hiding_external(hide);
            counts_for_store(
                &store,
                &cache,
                &alive,
                &pty_none,
                &no_runtimes,
                &no_approvals,
                &no_screens,
                &|_| false,
                &|_| true,
            )
            .unwrap()
            .total
        };
        assert_eq!(counts(true), 3);
        assert_eq!(counts(false), 43);
        let _ = std::fs::remove_file(&db);
    }

    /// 拿本机真实 board.db 对账：tab 计数与列表实际能显示的条数差多少。totals 现已按
    /// 列表口径剔除 ping/已结束空壳，差额应接近 0；残余是「非 ended 的断开空壳」（多算）
    /// 与「transcript 补出标题的未命名会话」（少算）两类小头。
    ///   cargo test --lib counts_versus_visible -- --ignored --nocapture
    #[test]
    #[ignore = "读本机真实数据；仅供手动对账"]
    fn counts_versus_visible_rows() {
        let Some(home) = std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .ok()
        else {
            return;
        };
        let db = std::path::PathBuf::from(home)
            .join(".meowo")
            .join("board.db");
        if !db.exists() {
            eprintln!("本机没有 ~/.meowo/board.db，跳过");
            return;
        }
        // 只读打开：Store::open 会按本版本迁移用户正在用的库。下面的列表查询走 open_store，
        // 所以库的版本和本二进制不一致时整个跳过，免得顺手把它迁移了。
        let readonly = meowo_store::Store::open_readonly(&db).unwrap();
        if readonly.user_version().ok() != Some(meowo_store::Store::CURRENT_USER_VERSION) {
            eprintln!("本机库版本与本二进制不一致，跳过（不迁移用户的库）");
            return;
        }
        let (total, archived) = readonly
            .live_sessions_totals()
            .unwrap();
        let cache = Mutex::new(meowo_agent::TranscriptCache::default());
        // alive 传空集 → 全部按「未连接」判定，正是列表过滤最狠的情形（可见条数下界）。
        let alive = std::collections::HashSet::new();
        let pty_none = std::collections::HashSet::new();
        let no_runtimes = SessionRuntimeIndex::new();
        let no_approvals = std::collections::HashSet::new();
        let no_screens = std::collections::HashMap::new();
        let visible = live_sessions_blocking(
            &db,
            &cache,
            LiveContext {
                alive: &alive,
                pty_live: &pty_none,
                runtimes: &no_runtimes,
                approvals: &no_approvals,
                screen_states: &no_screens,
            },
            "all",
            None,
            None,
            PageReq {
                before_last_event_at: None,
                before_id: None,
                limit: total as usize + 100,
                order: meowo_store::ListOrder::Activity,
                hide_external: false,
            },
        )
        .unwrap()
        .items
        .len();
        // total 含归档，列表 filter="all" 不含——对账要拿 total - archived 去比。
        println!("counts.total (含归档，已剔除空壳) = {total}");
        println!("counts.archived                   = {archived}");
        println!("未归档                            = {}", total - archived);
        println!("列表实际可见                      = {visible}");
        println!(
            "差额（应接近 0）                  = {}",
            total - archived - visible as i64
        );
    }

    /// 占位卡（pending PTY）的成形与过滤口径：负 id 保留、按运行中连通计、只进
    /// 全部/运行中两个 tab；目录筛选与搜索与真实会话同口径（斜杠归一精确比 /
    /// cwd 与目录名子串），占位卡没有标题/正文可搜。
    #[test]
    fn pending_placeholders_follow_the_same_filter_rules_as_real_cards() {
        let pendings = vec![
            (
                -1,
                crate::pty::PendingLaunch {
                    provider: "codex".into(),
                    cwd: Some("C:\\work\\Proj".into()),
                    started_at: 1000,
                },
            ),
            (
                -2,
                crate::pty::PendingLaunch {
                    provider: "claude".into(),
                    cwd: Some("/home/other".into()),
                    started_at: 900,
                },
            ),
        ];
        // waiting / archived 不出占位卡（占位按运行中计，与 counts 的 +N 同口径）。
        assert!(pending_placeholder_items(&pendings, "waiting", None, None).is_empty());
        assert!(pending_placeholder_items(&pendings, "archived", None, None).is_empty());
        for filter in ["all", "running"] {
            let items = pending_placeholder_items(&pendings, filter, None, None);
            assert_eq!(items.len(), 2, "{filter} 应出全部占位卡");
            let first = &items[0];
            assert_eq!(first.inner.session.id, -1, "负 id 是占位契约，必须原样保留");
            assert!(first.connected && first.pty_managed);
            assert_eq!(first.inner.session.status, "running");
            assert_eq!(first.inner.provider, "codex");
            assert_eq!(first.inner.project_name, "Proj");
            assert_eq!(first.inner.cwd.as_deref(), Some("C:\\work\\Proj"));
            assert_eq!(first.inner.session.started_at, 1000);
        }
        // 目录筛选：斜杠归一 + 去尾斜杠 + 不分大小写的精确比较（store 的 cwd 谓词同口径）。
        let items = pending_placeholder_items(&pendings, "all", None, Some("c:/work/proj/"));
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].inner.session.id, -1);
        // 搜索：cwd / 目录名子串命中；provider 等其它字段无可搜内容。
        assert_eq!(
            pending_placeholder_items(&pendings, "all", Some("proj"), None).len(),
            1
        );
        assert!(pending_placeholder_items(&pendings, "all", Some("codex"), None).is_empty());
    }

    #[test]
    fn process_snapshot_is_reused_within_ttl_and_refreshed_afterwards() {
        let cache = ProcessSnapshotCache::default();
        let first = cache.snapshot_with(1_000, || [7].into_iter().collect());
        let reused = cache.snapshot_with(1_651, || panic!("must reuse the cached sample"));
        let refreshed = cache.snapshot_with(1_000 + PROCESS_SNAPSHOT_TTL_MS + 1, || {
            [9].into_iter().collect()
        });

        assert!(Arc::ptr_eq(&first, &reused));
        assert_eq!(*refreshed, [9].into_iter().collect());
    }

    /// 结束入口口径（session_endable）：托管 PTY 或活 pid 开放；死 pid、无 pid、后台会话
    /// 一律不收——后台的杀了会被 supervisor 拉回，开了等于骗用户。
    #[test]
    fn endable_or_managed_or_alive_but_never_background() {
        let alive: std::collections::HashSet<i64> = [42].into_iter().collect();
        // 托管 PTY（哪怕 pid 还没被 hook 认领）。
        assert!(session_endable(None, &alive, true, false));
        // 孤儿兜底：PTY 已不在 broker，进程还活着。
        assert!(session_endable(Some(42), &alive, false, false));
        // 进程死了 / 没 pid 又没 PTY：不收。
        assert!(!session_endable(Some(43), &alive, false, false));
        assert!(!session_endable(None, &alive, false, false));
        // 后台会话恒不收——即使 pid 活着（归 supervisor 管）。
        assert!(!session_endable(Some(42), &alive, false, true));
        assert!(!session_endable(None, &alive, true, true));
    }

    /// 看板卡片的 endable 落点：孤儿会话（pid 活着、PTY 不在）要能结束；死 pid 的不能。
    /// 走 live_sessions_blocking 全链路（真实 DB + 注入的存活快照），而不是只测纯谓词。
    #[test]
    fn live_items_carry_endable_for_orphan_sessions() {
        let dir = std::env::temp_dir().join(format!("meowo-endable-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("endable.db");
        let _ = std::fs::remove_file(&db);
        let old = super::super::now_ms() - RESUME_GRACE_MS * 10;
        let (orphan_sid, dead_sid) = {
            let store = meowo_store::Store::open(&db).unwrap();
            let project = store.upsert_project_by_root("/tmp/e", "e", old).unwrap();
            // 孤儿：有 pid 且 pid 在存活快照里，pty_live 为空。
            let (orphan, _) = store.start_session(project, "cc-orphan", old).unwrap();
            store.set_session_title(orphan, "孤儿会话", old).unwrap();
            store.set_session_pid(orphan, 4242, old).unwrap();
            // 死进程：有 pid 但不在快照里。
            let (dead, _) = store.start_session(project, "cc-dead", old + 1).unwrap();
            store.set_session_title(dead, "死会话", old + 1).unwrap();
            store.set_session_pid(dead, 4343, old + 1).unwrap();
            (orphan, dead)
        };

        let cache = Mutex::new(meowo_agent::TranscriptCache::default());
        let alive: std::collections::HashSet<i64> = [4242].into_iter().collect();
        let pty_none = std::collections::HashSet::new();
        let no_runtimes = SessionRuntimeIndex::new();
        let no_approvals = std::collections::HashSet::new();
        let no_screens = std::collections::HashMap::new();
        let page = live_sessions_blocking(
            &db,
            &cache,
            LiveContext {
                alive: &alive,
                pty_live: &pty_none,
                runtimes: &no_runtimes,
                approvals: &no_approvals,
                screen_states: &no_screens,
            },
            "all",
            None,
            None,
            PageReq {
                before_last_event_at: None,
                before_id: None,
                limit: 10,
                order: meowo_store::ListOrder::Activity,
                hide_external: false,
            },
        )
        .unwrap();

        let endable_of = |sid: i64| {
            page.items
                .iter()
                .find(|item| item.inner.session.id == sid)
                .map(|item| item.endable)
        };
        assert_eq!(endable_of(orphan_sid), Some(true), "孤儿会话必须可结束");
        assert_eq!(
            endable_of(dead_sid),
            Some(false),
            "死进程会话不该亮结束入口"
        );
        let _ = std::fs::remove_file(&db);
    }
}

#[cfg(test)]
mod live_view_tests {
    use super::{live_view, tab_class, LiveFacts, LiveView, SessionFacts, RESUME_GRACE_MS};
    use crate::detect::ScreenSource;
    use crate::pty::ScreenSight;
    use std::collections::HashSet;

    const NOW: i64 = 10_000_000;

    fn sight(state: &'static str, fallback: bool) -> ScreenSight {
        ScreenSight {
            state,
            fallback,
            retry: None,
            source: if fallback { ScreenSource::Fallback } else { ScreenSource::Rules },
            blocked_kind: None,
        }
    }

    struct Case {
        name: &'static str,
        provider: &'static str,
        status: &'static str,
        pid: Option<i64>,
        /// 距 NOW 多久前有过事件。
        idle_ms: i64,
        pending: Option<&'static str>,
        pty_live: bool,
        broker: bool,
        screen: Option<ScreenSight>,
        want: LiveView<'static>,
    }

    fn view(pid_alive: bool, alive: bool, connected: bool, pending: Option<&'static str>, screen: Option<&'static str>) -> LiveView<'static> {
        LiveView { pid_alive, alive, connected, pending_review: pending, screen }
    }

    /// 实时视图的表驱动单测：在线判定、待批准校正、屏幕采信三件事只出自 live_view，
    /// 每一行钉住一个原先散落在各调用点手拼入参时的规则。
    #[test]
    fn live_view_table() {
        let stale = RESUME_GRACE_MS + 1;
        let cases = [
            Case { name: "进程表命中", provider: "claude", status: "running", pid: Some(42), idle_ms: stale, pending: None, pty_live: false, broker: false, screen: None,
                want: view(true, true, true, None, None) },
            Case { name: "托管 PTY 活、pid 未认领、事件早已过宽限", provider: "codex", status: "waiting", pid: None, idle_ms: stale, pending: None, pty_live: true, broker: false, screen: None,
                want: view(false, true, true, None, None) },
            Case { name: "托管 PTY 活、pid 不在进程快照", provider: "claude", status: "running", pid: Some(7), idle_ms: stale, pending: None, pty_live: true, broker: false, screen: None,
                want: view(false, true, true, None, None) },
            Case { name: "pid 未认领、宽限内", provider: "codex", status: "running", pid: None, idle_ms: 1_000, pending: None, pty_live: false, broker: false, screen: None,
                want: view(false, false, true, None, None) },
            Case { name: "pid 未认领、宽限已过", provider: "codex", status: "running", pid: None, idle_ms: stale, pending: None, pty_live: false, broker: false, screen: None,
                want: view(false, false, false, None, None) },
            Case { name: "ended 无实证存活：宽限不适用", provider: "claude", status: "ended", pid: Some(7), idle_ms: 0, pending: None, pty_live: false, broker: false, screen: None,
                want: view(false, false, false, None, None) },
            Case { name: "ended 但托管 PTY 活（恢复窗口）", provider: "claude", status: "ended", pid: None, idle_ms: stale, pending: None, pty_live: true, broker: false, screen: Some(sight("working", false)),
                want: view(false, true, true, None, Some("working")) },
            Case { name: "hook 决权：broker 已放手 → 审批过期", provider: "claude", status: "running", pid: Some(42), idle_ms: 0, pending: Some("approval"), pty_live: true, broker: false, screen: None,
                want: view(true, true, true, None, None) },
            Case { name: "hook 决权：broker 压着 → 审批成立（屏幕 working 也不抹）", provider: "claude", status: "running", pid: Some(42), idle_ms: 0, pending: Some("approval"), pty_live: true, broker: true, screen: Some(sight("working", false)),
                want: view(true, true, true, Some("approval"), Some("working")) },
            Case { name: "非 hook 决权：屏幕确凿 working → 审批过期", provider: "kimi", status: "running", pid: Some(42), idle_ms: 0, pending: Some("approval"), pty_live: true, broker: false, screen: Some(sight("working", false)),
                want: view(true, true, true, None, Some("working")) },
            // 对话页曾写成 `screen_state == working && !screen_assumed`，别处 `confirmed_state()`：
            // 现在只有 live_view 一处，回退结论一律不采信。
            Case { name: "非 hook 决权：回退 working 不算证据", provider: "kimi", status: "running", pid: Some(42), idle_ms: 0, pending: Some("approval"), pty_live: true, broker: false, screen: Some(sight("working", true)),
                want: view(true, true, true, Some("approval"), None) },
            Case { name: "提问不受屏幕在跑影响", provider: "kimi", status: "waiting", pid: Some(42), idle_ms: 0, pending: Some("question"), pty_live: true, broker: false, screen: Some(sight("working", false)),
                want: view(true, true, true, Some("question"), Some("working")) },
            Case { name: "回退 idle 不采信", provider: "claude", status: "waiting", pid: Some(42), idle_ms: 0, pending: None, pty_live: true, broker: false, screen: Some(sight("idle", true)),
                want: view(true, true, true, None, None) },
            Case { name: "确凿 blocked 采信", provider: "claude", status: "waiting", pid: Some(42), idle_ms: 0, pending: None, pty_live: true, broker: false, screen: Some(sight("blocked", false)),
                want: view(true, true, true, None, Some("blocked")) },
        ];
        let alive: HashSet<i64> = [42].into_iter().collect();
        for case in cases {
            let got = live_view(
                SessionFacts {
                    provider: case.provider,
                    status: case.status,
                    pid: case.pid,
                    last_event_at: NOW - case.idle_ms,
                    pending_review: case.pending,
                },
                LiveFacts {
                    alive: &alive,
                    pty_live: case.pty_live,
                    broker_holds_approval: case.broker,
                    screen: case.screen,
                },
                NOW,
            );
            assert_eq!(got, case.want, "{}", case.name);
            // tab 归属只是把视图喂给 tab_class，不另取原料。
            for busy in [false, true] {
                assert_eq!(
                    got.tab_class(case.status, || busy),
                    tab_class(got.connected, case.status, got.pending_review, got.screen, || busy),
                    "{}",
                    case.name
                );
            }
        }
    }
}

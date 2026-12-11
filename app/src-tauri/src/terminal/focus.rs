//! 定位并聚焦会话所在的终端窗口与标签页（Windows UIA+Win32 / macOS AppleScript），
//! 以及把用户带到会话视图：focus_session、外部终端 attach 镜像、reveal_session、打开项目目录。
//! 从 terminal.rs 按职责拆出（只搬不改）。

use super::*;

/// 点击连接中会话后的实际定位结果。前端必须区分“会话已断开”和“进程仍在、但终端无法定位”，
/// 否则后者会表现成毫无反应，用户还会误以为重启 Meowo 能解决。
#[derive(Debug, Clone, Copy, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[allow(dead_code)] // macOS 专属失败原因在 Windows 构建中不会构造，反之亦然。
pub(crate) enum FocusSessionResult {
    Focused,
    HostFocused,
    AliveButNotFound,
    PermissionDenied,
    UnsupportedTerminal,
    ProcessEnded,
}

/// 枚举可见顶层窗口，返回第一个进程 pid 命中 targets 的窗口 HWND。
#[cfg(target_os = "windows")]
pub(crate) fn find_window_for_pids(
    targets: &HashSet<u32>,
) -> Option<windows_sys::Win32::Foundation::HWND> {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, TRUE};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, IsWindowVisible,
    };

    struct Ctx<'a> {
        targets: &'a HashSet<u32>,
        found: Option<HWND>,
    }

    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam as *mut Ctx);
        if IsWindowVisible(hwnd) == 0 {
            return TRUE;
        }
        let mut wpid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut wpid);
        if ctx.targets.contains(&wpid) {
            ctx.found = Some(hwnd);
            return 0; // FALSE：停止枚举
        }
        TRUE
    }

    let mut ctx = Ctx {
        targets,
        found: None,
    };
    unsafe {
        EnumWindows(Some(cb), &mut ctx as *mut Ctx as LPARAM);
    }
    ctx.found
}

/// 用纯 Win32 EnumWindows+GetClassNameW 收集所有可见的 Windows Terminal 顶层窗口 HWND(as isize)。
/// 替代 UIA matcher 从桌面根逐节点跨进程爬树找窗口——后者默认 depth=7、每访问一个元素一次
/// CurrentClassName RPC，几十~上百窗口累计可达数百 ms；本函数纯进程内，微秒级。
#[cfg(target_os = "windows")]
pub(crate) fn enum_wt_hwnds() -> Vec<isize> {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, TRUE};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, IsWindowVisible,
    };

    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if IsWindowVisible(hwnd) == 0 {
            return TRUE;
        }
        let mut buf = [0u16; 64];
        let len = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if len > 0 {
            let cls = String::from_utf16_lossy(&buf[..len as usize]);
            if cls == "CASCADIA_HOSTING_WINDOW_CLASS" {
                let out = &mut *(lparam as *mut Vec<isize>);
                out.push(hwnd as isize);
            }
        }
        TRUE
    }

    let mut out: Vec<isize> = Vec::new();
    unsafe {
        EnumWindows(Some(cb), &mut out as *mut Vec<isize> as LPARAM);
    }
    out
}

/// claude 会把任务标题写进 Windows Terminal 标签页，并加一个**会随状态变化**的前缀符号：
/// 运行时是 braille spinner(⠐⠂…)，空闲/待输入时是 ✳(U+2733)，可能还有其它符号。
/// 归一化：剥掉开头所有「非字母数字」字符（覆盖任意状态符号 + 空格；任务标题几乎总以
/// 字母/数字/CJK 开头），并去掉尾部空白与截断省略号(…/...)。纯函数，便于单测。
#[allow(dead_code)] // 跨平台纯函数：Windows 上 WT/WezTerm 聚焦共用，非 Windows 仅单测使用
pub(crate) fn normalize_tab_title(s: &str) -> &str {
    s.trim_start_matches(|c: char| !c.is_alphanumeric())
        .trim_end()
        .trim_end_matches(['…', '.'])
        .trim_end()
}

/// 标签页标题 `tab_name` 与会话标题 `want` 的匹配强度：2=精确(归一化后相等)，1=单向包含，0=不匹配。
/// 包含是**双向**的：兼容 claude 对长标题的截断(tab 标题是 want 的前缀)与轻微漂移。
/// `want` 为空或占位("(未命名会话)")时不参与匹配(返回 0)，避免误命中无关标签页。纯函数。
#[allow(dead_code)] // 同上：Windows 上 WT/WezTerm 聚焦共用，非 Windows 仅单测调用
pub(crate) fn tab_match_score(tab_name: &str, want: &str) -> u8 {
    let want = want.trim();
    if want.is_empty() || want == "(未命名会话)" {
        return 0;
    }
    let norm = normalize_tab_title(tab_name);
    if norm.is_empty() {
        return 0;
    }
    if norm == want {
        2
    } else if norm.contains(want) || want.contains(norm) {
        1
    } else {
        0
    }
}

/// 用 UI Automation 把对应会话的 Windows Terminal 标签页切到前台。
///
/// WT 单进程托管多标签/多窗口，按进程 PID 无法区分标签页（所有标签页同一个 HWND）。
/// 但 claude 会把任务标题写进标签页标题，故按标题精确定位标签页：枚举所有 WT 窗口的
/// TabItem，取匹配分最高的标签页，`Select` 选中后置前其窗口。命中返回 true；失败/无匹配返回 false。
///
/// 性能：仅当出现「多个同分标签页」需要消歧时，才用 `console_group_pids(root_pid)` 做一次进程扫描
/// (昂贵，要枚举系统所有进程)；常见的唯一精确匹配走纯 UIA 路径(~十几 ms)，不扫进程。
///
/// 注意：本函数必须在「干净 COM apartment 的线程」上调用（见 `focus_session` 的后台线程）。
/// `UIAutomation::new()` 会 CoInitialize 当前线程，Tauri 主线程已是 STA，复用会因 apartment 冲突失败。
#[cfg(target_os = "windows")]
pub(crate) fn focus_terminal_tab(root_pid: u32, want: &str, token: Option<&str>) -> bool {
    use uiautomation::patterns::UISelectionItemPattern;
    use uiautomation::types::{ControlType, Handle, TreeScope, UIProperty};
    use uiautomation::variants::Variant;
    use uiautomation::{UIAutomation, UIElement};

    let Ok(automation) = UIAutomation::new() else {
        return false;
    };

    // WT 顶层窗口：先用纯 Win32 EnumWindows+GetClassNameW 直接拿 HWND（进程内、微秒级），再
    // element_from_handle 只进入这几个窗口做 UIA。绕开 crate matcher 从桌面根逐节点 RPC 爬树
    // （默认 depth=7、每节点一次 CurrentClassName 跨进程调用，几十~上百窗口下可达 50-300ms）。
    // 保留 HWND 与 UIElement 配对：HWND 用于 GetWindowThreadProcessId 取窗口 pid（消歧用）与置前，
    // UIElement 用于 UIA 枚举标签页。
    let wt_windows: Vec<(isize, UIElement)> = enum_wt_hwnds()
        .into_iter()
        .filter_map(|h| {
            automation
                .element_from_handle(Handle::from(h))
                .ok()
                .map(|el| (h, el))
        })
        .collect();
    if wt_windows.is_empty() {
        return false;
    }

    // 标签页条件(TabItem)；其容器条件(TabView=ControlType::Tab)用于把搜索根收窄到标签条子树。
    let Ok(tab_cond) = automation.create_property_condition(
        UIProperty::ControlType,
        Variant::from(ControlType::TabItem as i32),
        None,
    ) else {
        return false;
    };
    let tabview_cond = automation
        .create_property_condition(
            UIProperty::ControlType,
            Variant::from(ControlType::Tab as i32),
            None,
        )
        .ok();
    // 缓存请求：让 FindAll 随元素一次性带回 Name，用 get_cached_name 读取，免每个 TabItem 一次
    // CurrentName 跨进程 RPC。
    let cache_req = automation.create_cache_request().ok();
    if let Some(ref cr) = cache_req {
        let _ = cr.add_property(UIProperty::Name);
    }

    // 取某 WT 窗口的 (TabItem, name) 列表。关键提速：先 find_first 定位 TabView 容器(ControlType::Tab，
    // 命中即停)，把 FindAll 的根从整窗收窄到标签条子树——避免对整窗 Descendants 全扫(含终端内容面板，
    // 实测每窗口 ~20ms)。容器内优先直接子(Children)，拿不到再容器 Descendants(兼容 TabItem 嵌套)；
    // 连容器都没有才退化为整窗 Descendants(异常布局兜底)。name 优先走缓存(get_cached_name)。
    let collect_tabs = |win: &UIElement| -> Vec<(UIElement, String)> {
        let find_tabitems = |root: &UIElement, scope: TreeScope| -> Vec<UIElement> {
            match &cache_req {
                Some(cr) => root
                    .find_all_build_cache(scope, &tab_cond, cr)
                    .unwrap_or_default(),
                None => root.find_all(scope, &tab_cond).unwrap_or_default(),
            }
        };
        let mut tabs: Vec<UIElement> = Vec::new();
        if let Some(tv) = tabview_cond
            .as_ref()
            .and_then(|c| win.find_first(TreeScope::Descendants, c).ok())
        {
            tabs = find_tabitems(&tv, TreeScope::Children);
            if tabs.is_empty() {
                tabs = find_tabitems(&tv, TreeScope::Descendants);
            }
        }
        if tabs.is_empty() {
            tabs = find_tabitems(win, TreeScope::Descendants);
        }
        tabs.into_iter()
            .map(|t| {
                let name = if cache_req.is_some() {
                    t.get_cached_name()
                        .or_else(|_| t.get_name())
                        .unwrap_or_default()
                } else {
                    t.get_name().unwrap_or_default()
                };
                (t, name)
            })
            .collect()
    };

    // 收集所有命中标签页：(匹配分, 窗口 HWND, 窗口 pid, 标签元素)。【不短路】——同一标题在多个窗口/标签
    // 出现时，按 console_group_pids(root_pid) 消歧到本会话所属窗口，否则会聚焦到错的同名标签。
    // want 来源因 agent 而异：claude/kimi=任务标题（kimi 另配 token 精确）、codex=cwd 末段目录名
    // (匹配 codex 自己写的 project-name 标签标题)。单个会话即精确命中；多个同名标签退窗口级。
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    let mut matches: Vec<(u8, isize, u32, UIElement)> = Vec::new();
    for (hwnd, win) in &wt_windows {
        let mut win_pid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(*hwnd as HWND, &mut win_pid);
        }
        for (tab, name) in collect_tabs(win) {
            // token(=session_id 末 8 位，meowo-reporter 写进 kimi 标签) 命中即最高优先级 3、全局唯一——
            // 压倒按标题的语义匹配，且无需进程组消歧。否则退回标题匹配(0-2，含 codex 的 project-name)。
            let score = match token {
                Some(t) if !t.is_empty() && name.contains(t) => 3,
                _ => tab_match_score(&name, want),
            };
            if score > 0 {
                matches.push((score, *hwnd, win_pid, tab));
            }
        }
    }
    let max_score = matches.iter().map(|m| m.0).max().unwrap_or(0);
    if max_score == 0 {
        return false;
    }
    // 只保留最高分候选。
    matches.retain(|m| m.0 == max_score);
    // 唯一候选直接用；多个同分时按 console_group_pids(root_pid) 选与本会话同进程组的窗口（窗口宿主
    // WindowsTerminal.exe 是本会话进程的祖先，故其 pid 落在进程组里）——修「两个同名终端点击跳错」。
    // 选出本会话所属窗口(进程组含其窗口 pid)的候选。同一窗口里多个同名标签无法区分（UIA 不暴露
    // tab→进程），此时【不猜】——返回 false 让上层走窗口级定位，避免切到错的同名标签
    // （如 codex/kimi 同在某目录、标签都显示该目录名时，点哪个都别误切到另一个）。
    let idx = if matches.len() == 1 {
        0
    } else {
        let group = console_group_pids(root_pid);
        let in_group: Vec<usize> = (0..matches.len())
            .filter(|&i| group.contains(&matches[i].2))
            .collect();
        match in_group.as_slice() {
            [i] => *i,         // 唯一属于本会话窗口的候选 → 精确命中
            _ => return false, // 0 个或多个(同窗口多同名标签) → 不猜，退回窗口级
        }
    };
    let (_, hwnd, _, tab) = &matches[idx];
    // 选中该标签页（即使其窗口当前在后台也会切换激活标签页），再置前其窗口（直接用 HWND，免再取 native handle）。
    if let Ok(p) = tab.get_pattern::<UISelectionItemPattern>() {
        let _ = p.select();
    }
    force_foreground(*hwnd as HWND);
    true
}

/// 用 AttachThreadInput 绕过 Windows 后台进程 SetForegroundWindow 限制，可靠置顶目标窗口。
#[cfg(target_os = "windows")]
pub(crate) fn force_foreground(hwnd: windows_sys::Win32::Foundation::HWND) {
    use std::ptr::null_mut;
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsIconic,
        SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
    };
    unsafe {
        let target_thread = GetWindowThreadProcessId(hwnd, null_mut());
        let fg = GetForegroundWindow();
        let fg_thread = if fg.is_null() {
            0
        } else {
            GetWindowThreadProcessId(fg, null_mut())
        };
        let cur = GetCurrentThreadId();

        if fg_thread != 0 && fg_thread != cur {
            AttachThreadInput(cur, fg_thread, 1);
        }
        if target_thread != 0 && target_thread != cur {
            AttachThreadInput(cur, target_thread, 1);
        }

        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        } else {
            ShowWindow(hwnd, SW_SHOW);
        }
        BringWindowToTop(hwnd);
        SetForegroundWindow(hwnd);

        if target_thread != 0 && target_thread != cur {
            AttachThreadInput(cur, target_thread, 0);
        }
        if fg_thread != 0 && fg_thread != cur {
            AttachThreadInput(cur, fg_thread, 0);
        }
    }
}

/// 聚焦某会话的终端。`title_based`=该 agent 是否把任务标题写进 WT 标签（claude 写→按任务标题精确切标签；
/// codex 不写→改用 cwd 末段目录名匹配它的 project-name 标签）。无论哪种，最终都能按进程组
/// 找到宿主窗口置前。
/// 必须在后台线程调用（保证干净 COM apartment + 不阻塞调用方）。返回实际定位结果；
/// focus_session 会把结果交给贴纸提示，「点击通知」回调则忽略结果。仅 Windows。
#[cfg(target_os = "windows")]
pub(crate) fn focus_session_terminal(
    pid: i64,
    title: Option<String>,
    cwd: Option<String>,
    token: Option<String>,
    title_based: bool,
) -> FocusSessionResult {
    // 匹配 WT 标签优先级：token(session_id 末 8 位，仅 kimi：meowo-reporter 写进其标签)
    // > 任务标题(claude/kimi)；codex 使用 cwd 末段目录名；最后才做窗口级兜底。
    // token 全局唯一，能区分同窗口同目录的同名标签——这是 kimi 精确聚焦的关键；codex 暂无此手段(见 agent.rs)。
    let want = if title_based {
        title
    } else {
        cwd_tab_hint(cwd.as_deref())
    };
    let want_str = want.as_deref().unwrap_or("");
    let has_token = token.as_deref().is_some_and(|t| !t.is_empty());
    if (!want_str.is_empty() || has_token)
        && focus_terminal_tab(pid as u32, want_str, token.as_deref())
    {
        return FocusSessionResult::Focused;
    }
    // 兜底：按进程组找宿主顶层窗口置前（命中正确窗口，但不保证切到具体标签）。宿主
    // WindowsTerminal.exe/conhost 是会话进程的祖先，其窗口 pid 落在进程组里 → 可靠命中正确窗口。
    let targets = console_group_pids(pid as u32);
    // WezTerm 宿主：自绘 GUI 无 UIA TabItem，上面的 WT 标签定位必然不中；组内探到
    // wezterm-gui 就走 wezterm cli 精确切 pane(内含窗口置前)，不再落通用兜底。
    match wezterm::focus_pane(&targets, want_str, token.as_deref(), cwd.as_deref()) {
        wezterm::FocusPaneResult::Focused => return FocusSessionResult::Focused,
        wezterm::FocusPaneResult::HostFocused => return FocusSessionResult::HostFocused,
        wezterm::FocusPaneResult::NotWezTerm => {}
    }
    if let Some(hwnd) = find_window_for_pids(&targets) {
        force_foreground(hwnd);
        return FocusSessionResult::HostFocused;
    }
    FocusSessionResult::UnsupportedTerminal
}

/// 从 cwd 取末段目录名，作为「不写标签标题」的 agent(codex) 的 WT 标签匹配线索——这类会话的
/// 标签默认显示当前目录名。空/根目录返回 None（退回窗口级定位）。
#[cfg(target_os = "windows")]
pub(crate) fn cwd_tab_hint(cwd: Option<&str>) -> Option<String> {
    let c = cwd?.trim_end_matches(['/', '\\']);
    std::path::Path::new(c)
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty())
}

/// 聚焦终端时的 resume 回退命令：按 provider 分发（不再硬编码 claude）。是否真的回退由
/// `focus_session_terminal` 校验进程死活后决定（进程存活时绝不 resume，防 fork 重复会话）。
/// 未知 agent、或该 agent 未声明 resume 子命令 → 空 argv：只聚焦终端，不回退 resume。
///
/// **刻意定义在 `cfg` 之外**：它只用平台无关的 agent API，目前仅 macOS 调用。若把它埋进
/// `#[cfg(target_os = "macos")]` 块里，Windows 上的编译器根本不会看它——Phase 2 改了
/// `resume_args` 的签名，正是这样一路漏到 macOS CI 才炸的。逻辑留在 cfg 外，cfg 块里只放
/// 平台专属的 API 调用。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn resume_argv_for(provider: Option<&str>, session_id: Option<&str>) -> Vec<String> {
    session_id
        .zip(meowo_agent::resolve(provider))
        .and_then(|(session_id, a)| {
            let sub = a.resume_args();
            if sub.is_empty() {
                return None;
            }
            let mut argv = crate::profile::argv_of(
                a.id(),
                crate::profile::active_id(a.id().as_str()).as_deref(),
                crate::agent_launch::session_argv(a),
            );
            argv.extend(sub.iter().map(|s| s.to_string()));
            argv.push(session_id.to_string());
            Some(argv)
        })
        .unwrap_or_default()
}

#[tauri::command]
pub(crate) async fn focus_session(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    pid: i64,
    title: Option<String>,
    cwd: Option<String>,
    session_id: Option<String>,
    provider: Option<String>,
) -> Result<FocusSessionResult, String> {
    if pid <= 0 {
        return Err("无效 pid".into());
    }
    // session_id 经 is_safe_id 校验（仅 `[A-Za-z0-9_-]`，杜绝注入：macOS 分支会把 id 注入 AppleScript）。
    // 必须用宽松校验——kimi 的 `session_<uuid>` 不合 UUID 形态，用严格 is_session_id 会把连接态的
    // kimi 卡挡在定位之前（Windows 上 session_id 实际并不参与 focus，仅 pid+title）。
    if let Some(id) = session_id.as_deref() {
        if !is_safe_id(id) {
            return Err("无效 session_id".into());
        }
        // 前端列表可能已过期，PID 也可能被同类 Agent 进程复用。只校验“这个 PID 是 Agent”不足以
        // 证明它仍属于用户点击的会话；必须与 DB 当前绑定一致，避免精准打开跳到另一会话。
        let id = id.to_string();
        let (owns_pid, sid) = tauri::async_runtime::spawn_blocking(move || {
            let store = open_store(&db_path())?;
            let Some(sid) = store.find_session_id_pub(&id).map_err(|e| e.to_string())? else {
                return Ok::<_, String>((false, None));
            };
            let owns = store
                .session_pid(sid)
                .map(|bound| bound == Some(pid))
                .map_err(|e| e.to_string())?;
            Ok((owns, Some(sid)))
        })
        .await
        .map_err(|e| e.to_string())??;
        if !owns_pid {
            return Ok(FocusSessionResult::ProcessEnded);
        }
        // 会话跑在 Meowo 自己的 PTY 里时，压根没有外部终端窗口可找：下面那套 WT 标签 / 窗口
        // 定位必然落空，用户只会收到一句「当前终端不支持自动跳转，会话仍在原终端运行」——
        // 而它根本不在什么原终端里。改按 session_open_in 把用户带到它真正所在的地方
        // （对话窗口，或 attach 到同一 PTY 的外部终端）。
        //
        // 注：只有**托管**会话走这里。用户自己在终端里敲起来的会话不归 Meowo 持有，没有 PTY
        // 可 attach，仍走下面的窗口定位——那本来就是它该去的地方。
        if let Some(sid) = sid.filter(|sid| state.ptys.is_managed(*sid)) {
            // reveal_session 含同步 IO（load_settings）与外部终端 spawn（杀软扫描可达数秒），
            // 与 terminal 模块其他 reveal_session 调用点一致放 blocking 池，不占 async 运行时线程。
            let app = app.clone();
            let ptys = state.ptys.clone();
            tauri::async_runtime::spawn_blocking(move || reveal_session(&app, &ptys, sid))
                .await
                .map_err(|e| e.to_string())??;
            return Ok(FocusSessionResult::Focused);
        }
    }
    #[cfg(target_os = "windows")]
    {
        if !pid_alive_agent_quick(pid) {
            return Ok(FocusSessionResult::ProcessEnded);
        }
        // 该 provider 是否把任务标题写进 WT 标签：决定按标题切标签还是按 cwd 目录名切标签。
        // 缺省(None)→默认 agent；未知 agent → false，走窗口级定位兜底（不按标题瞎切标签）。
        let title_based =
            meowo_agent::resolve(provider.as_deref()).is_some_and(|a| a.sets_terminal_tab_title());
        // 只有声明 writes_tab_token 的 agent 才拿 session token 匹配；盲传 sid8 可能偶然命中
        // 别的标签文本，并以最高分跳错会话。Codex 首条消息后会覆盖 token，此时自然回退 cwd 匹配。
        let token = meowo_agent::resolve(provider.as_deref())
            .filter(|a| a.writes_tab_token())
            .and(session_id.as_deref())
            .map(meowo_reporter::tabtitle::short_sid)
            .filter(|s| !s.is_empty());
        tauri::async_runtime::spawn_blocking(move || {
            focus_session_terminal(pid, title, cwd, token, title_based)
        })
        .await
        .map_err(|e| e.to_string())
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let _ = provider;
    #[cfg(target_os = "macos")]
    {
        let _ = title;
        if !pid_alive_agent_quick(pid) {
            return Ok(FocusSessionResult::ProcessEnded);
        }
        // ps/osascript（含首次 TCC 授权弹窗）可能长时间阻塞，放 blocking 池，不挡主线程事件循环；
        // 与旧 fire-and-forget 不同，这里 await 结果，让贴纸能解释“为什么没有跳转”。
        tauri::async_runtime::spawn_blocking(move || {
            let resume_argv = resume_argv_for(provider.as_deref(), session_id.as_deref());
            // 保留恢复参数供聚焦期间进程退出的判定路径使用；实际恢复改由前端明确确认。
            crate::macos::terminal::focus_session_terminal(
                pid,
                cwd.as_deref(),
                &resume_argv,
                resume_terminal_kind(),
            )
        })
        .await
        .map_err(|e| e.to_string())
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (pid, title, cwd, session_id);
        Err("当前平台不支持".into())
    }
}

/// macOS：直达「隐私与安全性 → 自动化」系统设置页。focus 跳转被 TCC 拒绝
/// （FocusSessionResult::PermissionDenied）时前端给出的一键入口——此前只有一句
/// 「请允许 Meowo 控制终端」，用户得自己翻系统设置找开关。
#[tauri::command]
pub(crate) fn open_automation_settings() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        crate::fsutil::spawn_detached(
            std::process::Command::new("open")
                .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Automation"),
        )
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("当前平台不支持".into())
    }
}

/// 在系统文件管理器中打开会话的项目目录（卡片右键菜单用）。
/// 目录须真实存在——DB 记录的 cwd 可能过期（项目被移动/删除），不存在时明确报错而非静默无事发生。
/// 不经 shell 直接 spawn 文件管理器，目录路径作为独立 argv 传入，无注入面。
#[tauri::command]
pub(crate) async fn open_project_dir(cwd: String) -> Result<(), String> {
    // async + spawn_blocking：is_dir 是文件 IO，spawn 子进程更是可被杀软拖到秒级的操作
    // （同类教训见 path_has_exe 的注释——0.2.0 设置页卡死的根因），不进主线程。
    tauri::async_runtime::spawn_blocking(move || open_project_dir_blocking(&cwd))
        .await
        .map_err(|e| e.to_string())?
}

fn open_project_dir_blocking(cwd: &str) -> Result<(), String> {
    let dir = cwd.trim();
    if dir.is_empty() || !std::path::Path::new(dir).is_dir() {
        return Err("目录不存在".into());
    }
    #[cfg(target_os = "windows")]
    {
        // kimi 等 provider 写入的 cwd 可能是正斜杠形式，explorer 对正斜杠路径会打开默认目录而非目标。
        let dir = dir.replace('/', "\\");
        std::process::Command::new("explorer")
            .arg(&dir)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    // macOS：open 偶发慢（Finder 冷启动），放后台线程；spawn_detached 负责 wait 回收，
    // 避免僵尸进程（教训见 fsutil::spawn_detached）。本函数语义不在乎拉起成败，错误吞掉。
    #[cfg(target_os = "macos")]
    {
        let dir = dir.to_string();
        std::thread::spawn(move || {
            let _ = crate::fsutil::spawn_detached(std::process::Command::new("open").arg(&dir));
        });
    }
    Ok(())
}

/// 已在线的外部视图带到前台：Some = 处理完毕（Ok 聚焦成功 / Err 聚焦失败必须让用户看见，
/// 静默成功就是「点了没反应」）；None = 没有可定位的在线视图（无视图，或 Windows 上无 pid
/// 的旧 reporter 视图——那种无从定位，由调用方决定怎么办）。
/// 在线判定与激活目标一次取齐（见 ExternalViewer）：拆成两问会被「关窗口同时点卡片」
/// 的 detach 竞态穿插，把新 reporter 误判成旧 reporter、按设置激活错误应用。
/// 从 attach_in_external_terminal 抽出：恢复判重（PTY 已在跑）时复用同一套聚焦——
/// 只聚焦、绝不再开新镜像。
pub(super) fn focus_online_external_viewer(
    broker: &crate::pty::PtyBroker,
    sid: i64,
    terminal: &str,
) -> Option<Result<(), String>> {
    #[cfg(target_os = "windows")]
    match broker.external_viewer(sid) {
        crate::pty::ExternalViewer::Pid(pid) => {
            // attach 客户端是控制台程序，宿主（WindowsTerminal/conhost/wezterm）是它的
            // 进程组祖先，窗口 pid 落在组内 → find_window_for_pids 可靠命中正确窗口。
            let targets = console_group_pids(pid);
            if let Some(hwnd) = find_window_for_pids(&targets) {
                force_foreground(hwnd);
                return Some(Ok(()));
            }
            return Some(Err("外部终端已在线，但没能带到前台，请手动切换".into()));
        }
        // 旧 reporter 的订阅没有 pid：无从定位。
        crate::pty::ExternalViewer::Legacy => {}
        // 无在线视图。
        crate::pty::ExternalViewer::None => {}
    }
    #[cfg(target_os = "macos")]
    match broker.external_viewer(sid) {
        crate::pty::ExternalViewer::Pid(pid) => {
            // 激活目标从订阅者 pid 反查实际宿主（精确 tab → 宿主级置前），绝不看「恢复
            // 终端」设置——设置与视图实际所在的应用可能不一致，按设置激活会跳错应用，
            // Ghostty 未运行时甚至凭空弹一扇空白窗。聚焦失败也不退回设置路径。
            return Some(if crate::macos::terminal::focus_attach_viewer(pid as i64) {
                Ok(())
            } else {
                Err("外部终端已在线，但没能带到前台，请手动切换".into())
            });
        }
        // 旧 reporter 的订阅没有 pid，才退回应用级兜底。
        crate::pty::ExternalViewer::Legacy => {
            activate_resume_terminal_app(terminal);
            return Some(Ok(()));
        }
        // 无在线视图。
        crate::pty::ExternalViewer::None => {}
    }
    let _ = (broker, sid, terminal);
    None
}

/// 在用户选定的外部终端里起 attach 客户端，把托管 PTY 镜像过去。
/// Agent 与 PTY 都不迁移——外部窗口只是同一个 PTY 的第二个视图。
///
/// **两个平台都先查重**：该会话已有在线的外部视图（broker 订阅表非空）时不再开新窗口，
/// 把已有视图带到前台。没有这层，每点一次卡片就多一个镜像窗口/标签——默认设置
/// （session_open_in=terminal）下点连接中的卡片就是这条路，连点几下就冒出几个标签。
/// macOS 按订阅者 pid 反查宿主精确聚焦；Windows 拿不到 attach 客户端所在的具体标签，
/// 但能按进程组命中宿主顶层窗口（与 focus_session_terminal 的兜底同一套原语）——
/// 「窗口级置前」不如精确切标签，但远好于无限多开。
pub(crate) fn attach_in_external_terminal(
    broker: &crate::pty::PtyBroker,
    sid: i64,
) -> Result<(), String> {
    broker.ensure_attachable(sid)?;
    let terminal = load_settings().resume_terminal;
    // 已有在线视图只聚焦（聚焦失败也直接上抛，见 helper）；Windows 上无 pid 的旧
    // reporter 视图无从定位，落到下方维持原行为（新开一扇）。
    if let Some(result) = focus_online_external_viewer(broker, sid, &terminal) {
        return result;
    }
    let reporter = crate::setup::sibling_reporter().ok_or("找不到 meowo-reporter attach 客户端")?;
    // endpoint/token/protocol 不进 argv：attach 客户端自行读 discovery 文件
    //（与审批桥接同一来源，含 pid 判活），token 不暴露在进程参数里。
    let argv = vec![
        reporter,
        "attach".into(),
        "--session".into(),
        sid.to_string(),
    ];
    if spawn_in_terminal(&argv, None, &terminal, &[]) {
        Ok(())
    } else {
        Err("打开外部同步终端失败".into())
    }
}

/// 把设置里选定的终端应用带到前台（`open -a`，不带 `-n` 不会新起实例、也不传参）。
/// 镜像与 spawn 路径同一套「未装回退 Terminal」判定——激活目标要对准视图实际所在的应用。
/// best-effort：激活失败没有更好的补救，也不值得为此报错打断用户。
#[cfg(target_os = "macos")]
fn activate_resume_terminal_app(terminal: &str) {
    let app = if terminal.eq_ignore_ascii_case("ghostty") && ghostty_installed() {
        "Ghostty"
    } else if terminal.to_ascii_lowercase().contains("iterm") && iterm_installed() {
        "iTerm"
    } else {
        "Terminal"
    };
    // fire-and-forget：拉起即可；wait 回收交给 spawn_detached，常驻进程下不留僵尸。
    let _ = crate::fsutil::spawn_detached(std::process::Command::new("open").args(["-a", app]));
}

/// 外部终端是不是用户的首选视图：只看 `session_open_in=terminal`。原「对话功能关闭（轻量
/// 模式）也强制外部终端」一条随 2026-11-20 去掉轻量模式删除（leader 决定）。
/// reveal（已托管会话拿什么看）与 resume（恢复时进程落在谁手里）共用同一判定。
pub(crate) fn prefers_external_terminal(settings: &crate::settings::Settings) -> bool {
    settings.session_open_in == "terminal"
}

/// 把用户带到会话所在的视图，按 `session_open_in` 分发。
///
/// 两种取值下 agent 都由 Meowo 的 PTY 持有——差的只是拿什么界面看它：`chat` 用对话窗口，
/// `terminal` 用 attach 客户端把同一个 PTY 镜像进用户选的外部终端。故这里不做任何进程决策。
///
/// attach 失败**不**回退去开对话窗口：外部终端起不来是要让用户看见的错误，静默换成 GUI
/// 只会让人以为设置没生效。
pub(crate) fn reveal_session(
    app: &tauri::AppHandle,
    broker: &crate::pty::PtyBroker,
    sid: i64,
) -> Result<(), String> {
    let settings = load_settings();
    // 对话会话没有 PTY，外部终端无从镜像：不论偏好都开对话窗。原先这里照偏好去 attach，
    // 「会话打开方式=外部终端」时新建对话会话直接报「该会话尚未由 Meowo 接管」（2026-12-03 实测）。
    if prefers_external_terminal(&settings) && !crate::acp::is_active(sid) {
        return attach_in_external_terminal(broker, sid);
    }
    // 同步等窗口创建结果：PTY 已经拉起、窗口却没开时，把错误交还调用方，
    // 而不是让前端误报成功（用户「点了没反应」会再点一次，重复起会话）。
    crate::window::open_chat_window_impl(app, sid, true)
}

#[cfg(test)]
mod external_preference_tests {
    use super::prefers_external_terminal;

    #[test]
    fn follows_session_open_in() {
        let make = |open_in: &str| crate::settings::Settings {
            session_open_in: open_in.into(),
            ..Default::default()
        };
        assert!(!prefers_external_terminal(&make("chat")));
        assert!(prefers_external_terminal(&make("terminal")));
    }
}

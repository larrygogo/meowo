//! agent 操作对话窗面板里的浏览器（用户要求：「像 Kimi Code 那样 agent 能自己操作这个浏览器」）。
//!
//! 链路：agent ⇄ `meowo-reporter mcp`（stdio MCP 服务器，agent 自己拉起）⇄ broker 的 TCP
//! 通道（`BrokerRequest::Browser`，凭注入 agent 环境的 scoped token）⇄ 这里 ⇄ 面板里的
//! 原生子 webview（browser_pane.rs）。
//!
//! - 会话归属来自 scoped token：agent 只能操作自己会话的面板浏览器，碰不到别的会话的。
//! - 读页面是往页面里注入一段脚本，用 `eval_with_callback` 把结果取回来。页面元素按出现顺序
//!   编号（e12），编号只记在脚本闭包里、不写进网页 DOM；同源 iframe 和 shadow DOM 里的也编号。
//!   agent 先 `browser_snapshot` 拿编号，再按编号操作——和 Playwright MCP 的做法一样，不让
//!   agent 自己拼 CSS 选择器。
//! - 点击、输入、按键在 Windows 上经 WebView2 的 DevTools 协议（Input 域）发真实输入，网页
//!   收到的事件 isTrusted 为 true；其他平台退回脚本合成事件，结果里注明。
//! - 用户点了「接管」（`agent_paused`），所有操作直接拒绝。
//! - 动作类工具做完自动回一份新快照，agent 不用再多调一次。

use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tauri::Manager;

use crate::browser_pane::{self, AgentAction, BrowserPaneInfo, BrowserPanes};

static APP: OnceLock<tauri::AppHandle> = OnceLock::new();

pub(crate) fn init(app: &tauri::AppHandle) {
    let _ = APP.set(app.clone());
}

/// 一次脚本执行最多等多久。页面卡死（死循环、同步弹窗）时不能把 agent 一直挂着。
const EVAL_TIMEOUT: Duration = Duration::from_secs(15);
/// 跳转后等页面加载完的上限。
const LOAD_TIMEOUT: Duration = Duration::from_secs(20);
/// 「agent 正在操作」的提示在最后一次操作后保留多久。
const ACTIVE_LINGER: Duration = Duration::from_secs(6);
const TAKEOVER_ERROR: &str =
    "browser/user_takeover：用户已接管面板浏览器，本次自动化已停止。等用户点「交还」后再试。";

fn control_is_current(
    agent_paused: bool,
    current_generation: u64,
    expected_generation: u64,
) -> bool {
    !agent_paused && current_generation == expected_generation
}

fn ensure_agent_control(panes: &BrowserPanes, id: u32, generation: u64) -> Result<(), String> {
    let map = panes.panes.lock().map_err(|e| e.to_string())?;
    let info = map.get(&id).ok_or("browser_pane/not_found")?;
    if !control_is_current(info.agent_paused, info.agent_generation, generation) {
        Err(TAKEOVER_ERROR.into())
    } else {
        Ok(())
    }
}

/// 每会话 agent 正在用的那个浏览器页签（会话 id → 页签编号）。
fn agent_panes() -> &'static Mutex<std::collections::HashMap<i64, u32>> {
    static MAP: OnceLock<Mutex<std::collections::HashMap<i64, u32>>> = OnceLock::new();
    MAP.get_or_init(Default::default)
}

/// 首次并发 browser_open 的「选中现有页签 → 没有则创建 → remember」必须整体互斥，
/// 否则两个调用会各建一个页签，再各拿不同的页签锁并行操作。
fn session_selection_locks() -> &'static Mutex<std::collections::HashMap<i64, Arc<Mutex<()>>>> {
    static MAP: OnceLock<Mutex<std::collections::HashMap<i64, Arc<Mutex<()>>>>> = OnceLock::new();
    MAP.get_or_init(Default::default)
}

fn session_selection_lock(session_id: i64) -> Arc<Mutex<()>> {
    session_selection_locks()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(session_id)
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

/// broker 收到 `BrokerRequest::Browser` 后调这里。返回给 agent 的文字；出错返回原因。
/// 返回给 agent 的内容：`{"text": …}`，截图另带 `{"image": base64, "mime": …}`。
pub(crate) fn handle(session_id: i64, tool: &str, args: &Value) -> Result<Value, String> {
    // 开关关掉后，已经在跑的会话手上还挂着这组工具（启动参数/配置文件是开的时候给的），
    // 每次调用都要再看一眼，不然「关掉」管不住正在跑的 agent。
    if !crate::settings::load_settings().browser_agent {
        return Err(
            "用户在 Meowo 设置里关掉了「允许 agent 操作面板浏览器」，这组工具现在不能用。".into(),
        );
    }
    let app = APP.get().ok_or("Meowo 还没启动完")?;
    let panes = app.state::<BrowserPanes>();
    if tool == "browser_close" {
        return close_agent_pane(app, &panes, session_id).map(|text| json!({ "text": text }));
    }
    let id = pane_for(app, &panes, session_id, tool == "browser_open")?;
    // 同一页签一次只跑一个动作：两个工具并行时，旧动作不能在用户接管后越过新动作继续写页面。
    let (operation, generation) = panes
        .panes
        .lock()
        .map_err(|e| e.to_string())?
        .get(&id)
        .map(|info| (info.operation.clone(), info.agent_generation))
        .ok_or("browser_pane/not_found")?;
    let _operation = operation.lock().map_err(|e| e.to_string())?;
    ensure_agent_control(&panes, id, generation)?;
    // 面板收起时页签是藏着的：页面进 document.hidden、视口可能只有 2×2，滚动检测、
    // IntersectionObserver、截图全不工作（2026-11-09 Discord 授权页实测）。先让它接着渲染。
    // 放在接管检查之后：被拒的调用不该改动页签。挪不动也照常执行，快照、点击这些不靠可见。
    if let Err(error) = browser_pane::keep_rendering(app, &panes, id) {
        eprintln!("[browser] 页签 {id} 保持渲染失败：{error}");
    }
    mark_active(
        app,
        &panes,
        id,
        session_id,
        generation,
        action_of(tool, args),
    )?;
    // 每种工具一开始就点亮光晕。原来只在读快照、鼠标指元素时顺带点亮，运行脚本、按键、等待
    // 这几步不经过它们，提示胶囊写着「运行脚本」页面却是暗的（2026-12-09 用户实拍）。
    // 只发不等：页面卡住时不能让每个工具先白等一轮超时。
    eval_detached(app, id, &presence(app, id));
    let result = if tool == "browser_screenshot" {
        screenshot(app, id)
    } else {
        run(app, id, tool, args, generation).map(|text| json!({ "text": text }))
    };
    // 等待、截图或脚本执行期间用户可能刚接管：已开始的 JS 没法撤回，但结果不能冒充本轮仍归 Agent。
    let result = match ensure_agent_control(&panes, id, generation) {
        Ok(()) => result,
        Err(error) => Err(error),
    };
    schedule_idle(app, id);
    result
}

/// E2E 专用入口：真实走 broker 同一份 handle，但放进 blocking 线程，测试才能在等待中点接管。
/// 命令注册也用 cfg(feature="e2e") 门控，生产二进制没有这条能力。
#[cfg(feature = "e2e")]
#[tauri::command]
pub(crate) async fn browser_agent_e2e(
    session_id: i64,
    tool: String,
    args: Value,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || handle(session_id, &tool, &args))
        .await
        .map_err(|e| e.to_string())?
}

/// 截下面板浏览器当前的画面（JPEG）。agent 读快照只拿得到文字，看排版、样式、图表得靠它。
fn screenshot(app: &tauri::AppHandle, id: u32) -> Result<Value, String> {
    let webview = browser_pane::webview(app, id)?;
    // 光晕和 agent 鼠标是画在页面里的，截图前藏起来，等一帧让它真的从画面上消失。
    let hidden = eval(app, id, "H.overlay(false)").is_ok();
    if hidden {
        std::thread::sleep(Duration::from_millis(60));
    }
    let bytes = capture_jpeg(&webview);
    if hidden {
        let _ = eval(app, id, "H.overlay(true)");
    }
    let bytes = bytes?;
    use base64::Engine;
    let title = eval(app, id, "document.title + '\n' + location.href")
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();
    // 截图也存一份到 Meowo 图片目录（按内容哈希命名，和对话页从回执里存的是同一个文件），
    // 把路径告诉 agent：改界面前后各截一张，就能直接交给 compare_images。
    let saved = meowo_agent::images::store_bytes(meowo_agent::images::ImageKind::Tool, &bytes)
        .map(|path| format!("\n截图已存为本地文件：{}（可直接交给 compare_images 对比改前改后）", path.display()))
        .unwrap_or_default();
    Ok(json!({
        "text": format!("面板浏览器截图（{} KB）
    {title}{saved}", bytes.len() / 1024),
        "image": base64::engine::general_purpose::STANDARD.encode(&bytes),
        "mime": "image/jpeg",
    }))
}

/// WebView2 的 CapturePreview：截的是网页本身的渲染结果（不含面板外的界面），网页被
/// 菜单挡着时也截得到。回调在主线程，这里在 broker 线程上等结果。
#[cfg(windows)]
fn capture_jpeg(webview: &tauri::Webview) -> Result<Vec<u8>, String> {
    use webview2_com::CapturePreviewCompletedHandler;
    use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG;
    use windows::Win32::System::Com::{IStream, STREAM_SEEK_SET};
    use windows::Win32::UI::Shell::SHCreateMemStream;

    fn read_all(stream: &IStream) -> windows::core::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        let mut chunk = vec![0u8; 64 * 1024];
        unsafe {
            stream.Seek(0, STREAM_SEEK_SET, None)?;
            loop {
                let mut read = 0u32;
                let _ = stream.Read(
                    chunk.as_mut_ptr().cast(),
                    chunk.len() as u32,
                    Some(&mut read),
                );
                if read == 0 {
                    break;
                }
                bytes.extend_from_slice(&chunk[..read as usize]);
            }
        }
        Ok(bytes)
    }

    let (tx, rx) = mpsc::channel::<Result<Vec<u8>, String>>();
    let fail = tx.clone();
    webview
        .with_webview(move |platform| {
            let started = (|| -> windows::core::Result<()> {
                let core = unsafe { platform.controller().CoreWebView2()? };
                let stream = unsafe { SHCreateMemStream(None) }
                    .ok_or_else(windows::core::Error::from_thread)?;
                let reader = stream.clone();
                let handler = CapturePreviewCompletedHandler::create(Box::new(move |result| {
                    let _ = tx.send(
                        result
                            .and_then(|_| read_all(&reader))
                            .map_err(|e| e.to_string()),
                    );
                    Ok(())
                }));
                unsafe {
                    core.CapturePreview(
                        COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG,
                        &stream,
                        &handler,
                    )
                }
            })();
            if let Err(error) = started {
                let _ = fail.send(Err(error.to_string()));
            }
        })
        .map_err(|e| e.to_string())?;
    let bytes = rx
        .recv_timeout(Duration::from_secs(10))
        .map_err(|_| "截图超时".to_string())??;
    if bytes.is_empty() {
        return Err("截图是空的（面板浏览器可能被收起了）".into());
    }
    Ok(bytes)
}

/// macOS：WKWebView 的 takeSnapshotWithConfiguration:completionHandler: 拿 NSImage，
/// 经 NSBitmapImageRep 转成 JPEG。回调在主线程，这里在 broker 线程上等结果。
/// （未经本机编译：Windows 开发机编不到 cfg(macos)，靠 CI 的 macOS 任务把关。）
#[cfg(target_os = "macos")]
fn capture_jpeg(webview: &tauri::Webview) -> Result<Vec<u8>, String> {
    use block2::RcBlock;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    let (tx, rx) = mpsc::channel::<Result<Vec<u8>, String>>();
    webview
        .with_webview(move |platform| {
            let wk = platform.inner() as *mut AnyObject;
            if wk.is_null() {
                let _ = tx.send(Err("拿不到网页视图".into()));
                return;
            }
            let done = tx.clone();
            let handler = RcBlock::new(move |image: *mut AnyObject, _error: *mut AnyObject| {
                let result = unsafe { jpeg_from_nsimage(image) };
                let _ = done.send(result);
            });
            unsafe {
                let _: () = msg_send![
                    wk,
                    takeSnapshotWithConfiguration: std::ptr::null_mut::<AnyObject>(),
                    completionHandler: &*handler
                ];
            }
        })
        .map_err(|e| e.to_string())?;

    /// NSImage → TIFF → NSBitmapImageRep → JPEG（NSBitmapImageFileTypeJPEG = 3）。
    unsafe fn jpeg_from_nsimage(image: *mut AnyObject) -> Result<Vec<u8>, String> {
        if image.is_null() {
            return Err("截图失败（面板浏览器可能被收起了）".into());
        }
        let tiff: *mut AnyObject = msg_send![image, TIFFRepresentation];
        if tiff.is_null() {
            return Err("截图转码失败".into());
        }
        let rep: *mut AnyObject = msg_send![class!(NSBitmapImageRep), imageRepWithData: tiff];
        if rep.is_null() {
            return Err("截图转码失败".into());
        }
        let props: *mut AnyObject = msg_send![class!(NSDictionary), dictionary];
        let data: *mut AnyObject =
            msg_send![rep, representationUsingType: 3usize, properties: props];
        if data.is_null() {
            return Err("截图转码失败".into());
        }
        let len: usize = msg_send![data, length];
        let ptr: *const u8 = msg_send![data, bytes];
        if ptr.is_null() || len == 0 {
            return Err("截图是空的".into());
        }
        Ok(std::slice::from_raw_parts(ptr, len).to_vec())
    }

    let bytes = rx
        .recv_timeout(Duration::from_secs(10))
        .map_err(|_| "截图超时".to_string())??;
    Ok(bytes)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn capture_jpeg(_webview: &tauri::Webview) -> Result<Vec<u8>, String> {
    Err("面板浏览器截图暂不支持这个平台".into())
}

/// 找到（必要时新建）这个会话给 agent 用的浏览器页签。
fn pane_for(
    app: &tauri::AppHandle,
    panes: &BrowserPanes,
    session_id: i64,
    open: bool,
) -> Result<u32, String> {
    let selection = session_selection_lock(session_id);
    let _selection = selection.lock().map_err(|e| e.to_string())?;
    let alive = |id: u32| {
        panes
            .panes
            .lock()
            .ok()
            .is_some_and(|map| map.get(&id).is_some_and(|info| info.owner == session_id))
    };
    if let Some(id) = agent_panes()
        .lock()
        .ok()
        .and_then(|map| map.get(&session_id).copied())
    {
        if alive(id) {
            return Ok(id);
        }
    }
    // agent 还没用过：用户自己开着的最新一个浏览器页签就给它用；一个都没有再新建。
    if !open {
        let existing = panes.panes.lock().ok().and_then(|map| {
            map.values()
                .filter(|info| info.ready && info.owner == session_id)
                .map(|info| info.id)
                .max()
        });
        if let Some(id) = existing {
            remember(session_id, id);
            return Ok(id);
        }
    }
    let window = chat_window(app, session_id)?;
    let info = browser_pane::open_pane(app, &window, panes, session_id, None).map_err(|e| {
        if e == "browser_pane/too_many" {
            "面板浏览器开太多了（最多 16 个），请用户先关掉一些页签".to_string()
        } else {
            e
        }
    })?;
    remember(info.owner, info.id);
    announce(app, &info);
    if info.owner != session_id {
        return Err("browser_pane/not_found".into());
    }
    Ok(info.id)
}

/// agent 关掉它正在用的页签。只关这一个：用户自己另开的页签不动；没在用的就不新建、
/// 也不去挑用户的页签来关。用户接管着的页签不让关（和其他工具一样被拒）。
fn close_agent_pane(
    app: &tauri::AppHandle,
    panes: &BrowserPanes,
    session_id: i64,
) -> Result<String, String> {
    let selection = session_selection_lock(session_id);
    let _selection = selection.lock().map_err(|e| e.to_string())?;
    let current = agent_panes()
        .lock()
        .map_err(|e| e.to_string())?
        .get(&session_id)
        .copied();
    let found = current.and_then(|id| {
        let map = panes.panes.lock().ok()?;
        let info = map.get(&id).filter(|info| info.owner == session_id)?;
        Some((
            id,
            info.operation.clone(),
            info.agent_paused,
            info.agent_generation,
        ))
    });
    let Some((id, operation, paused, generation)) = found else {
        if let Ok(mut map) = agent_panes().lock() {
            map.remove(&session_id);
        }
        return Ok("没有在用的页签，不用关。".into());
    };
    if paused {
        return Err(TAKEOVER_ERROR.into());
    }
    // 等手上的动作做完再关，别在点击、等待的半路把页签拿掉。
    let _operation = operation.lock().map_err(|e| e.to_string())?;
    remove_agent_pane(panes, session_id, id, generation)?;
    if let Ok(mut map) = agent_panes().lock() {
        map.remove(&session_id);
    }
    if let Ok(mut map) = last_used().lock() {
        map.remove(&id);
    }
    if let Ok(mut map) = cursor_positions().lock() {
        map.remove(&id);
    }
    if let Ok(mut map) = ref_bases().lock() {
        map.remove(&id);
    }
    browser_pane::dispose(app, id)?;
    {
        use tauri::Emitter;
        let _ = app.emit_to(
            tauri::EventTarget::webview("chat"),
            "browser-pane-closed",
            json!({ "id": id, "owner": session_id }),
        );
    }
    Ok("已关闭页签。之后再用 browser_open 会新开一个。".into())
}

fn remove_agent_pane(
    panes: &BrowserPanes,
    session_id: i64,
    id: u32,
    generation: u64,
) -> Result<(), String> {
    // 等操作锁期间可能已经接管又交还，检查与删除须在同一次加锁里完成。
    let mut map = panes.panes.lock().map_err(|e| e.to_string())?;
    let info = map
        .get(&id)
        .filter(|info| info.owner == session_id)
        .ok_or("browser_pane/not_found")?;
    if !control_is_current(info.agent_paused, info.agent_generation, generation) {
        return Err(TAKEOVER_ERROR.into());
    }
    map.remove(&id);
    Ok(())
}

fn remember(session_id: i64, id: u32) {
    if let Ok(mut map) = agent_panes().lock() {
        map.insert(session_id, id);
    }
}

/// 新建的页签要让前端知道：它会加进这个会话的面板，正在看这个会话的话直接切过去显示。
fn announce(app: &tauri::AppHandle, info: &BrowserPaneInfo) {
    use tauri::Emitter;
    let _ = app.emit_to(
        tauri::EventTarget::webview("chat"),
        "browser-pane-created",
        info,
    );
}

/// chat 窗口。没开就安静地开一个（不抢焦点），等它建好。
fn chat_window(app: &tauri::AppHandle, session_id: i64) -> Result<tauri::Window, String> {
    if let Some(window) = app.get_window("chat") {
        return Ok(window);
    }
    crate::window::open_chat_window_quiet(app.clone(), session_id);
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if let Some(window) = app.get_window("chat") {
            // 前端挂上 browser-pane-created 监听要一点时间，太早发事件会丢。
            std::thread::sleep(Duration::from_millis(1500));
            return Ok(window);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("对话窗没能打开，面板浏览器用不了".into())
}

fn mark_active(
    app: &tauri::AppHandle,
    panes: &BrowserPanes,
    id: u32,
    session_id: i64,
    generation: u64,
    action: Option<AgentAction>,
) -> Result<(), String> {
    let known = panes
        .panes
        .lock()
        .ok()
        .and_then(|map| map.get(&id).map(|info| info.agent_name.is_some()))
        .unwrap_or(false);
    let name = if known { None } else { agent_name(session_id) };
    // 读会话信息期间用户可能已经接管，写入前在同一临界区核对。
    let info = {
        let mut map = panes.panes.lock().map_err(|e| e.to_string())?;
        let info = map
            .get_mut(&id)
            .filter(|info| info.owner == session_id)
            .ok_or("browser_pane/not_found")?;
        if !control_is_current(info.agent_paused, info.agent_generation, generation) {
            return Err(TAKEOVER_ERROR.into());
        }
        info.agent_active = true;
        info.agent_action = action;
        if name.is_some() {
            info.agent_name = name;
        }
        info.clone()
    };
    browser_pane::emit_state(app, &info);
    browser_pane::sync_agent_input(app, id);
    if let Ok(mut last) = last_used().lock() {
        last.insert(id, Instant::now());
    }
    Ok(())
}

/// 会话归哪家 agent，取插件的 usage_name（"Claude" / "Kimi"），提示条和页面里的鼠标标签用。
fn agent_name(session_id: i64) -> Option<String> {
    let store = meowo_store::Store::open(crate::db_path()).ok()?;
    let provider = store.session_provider_opt(session_id).ok()??;
    meowo_agent::registry::by_id(&provider).map(|plugin| plugin.usage_name().to_string())
}

/// 这次工具调用在提示条上怎么写。要点元素的几步先不带目标，`point` 量到元素后再补上名字。
fn action_of(tool: &str, args: &Value) -> Option<AgentAction> {
    let arg = |key: &str| {
        args.get(key)
            .and_then(Value::as_str)
            .map(|s| truncate(s, 80))
    };
    let (kind, target) = match tool {
        "browser_open" | "browser_navigate" => ("navigate", arg("url")),
        "browser_back" => ("back", None),
        "browser_forward" => ("forward", None),
        "browser_reload" => ("reload", None),
        "browser_click" => ("click", None),
        "browser_type" => ("type", None),
        "browser_select" => ("select", None),
        "browser_press" => ("press", arg("key")),
        "browser_scroll" => ("scroll", None),
        "browser_emulate" => ("emulate", None),
        "browser_evaluate" => ("script", None),
        "browser_wait_for" => ("wait", arg("text")),
        "browser_snapshot" | "browser_screenshot" => ("read", None),
        _ => return None,
    };
    Some(AgentAction { kind, target })
}

/// agent 眼下这一步的人话（页内鼠标标签用；前端提示胶囊用 i18n 里同一张表 browserAgentSteps，
/// 两处要一起改）。`target` 为空时给不带目标的说法。
fn step_text(lang: &str, kind: &str, target: Option<&str>) -> String {
    let t = target.filter(|s| !s.is_empty());
    let zh = lang == "zh";
    match (kind, t, zh) {
        ("navigate", Some(t), true) => format!("打开 {t}"),
        ("navigate", None, true) => "打开网页".into(),
        ("navigate", Some(t), false) => format!("Opening {t}"),
        ("navigate", None, false) => "Opening a page".into(),
        ("back", _, true) => "后退".into(),
        ("back", _, false) => "Going back".into(),
        ("forward", _, true) => "前进".into(),
        ("forward", _, false) => "Going forward".into(),
        ("reload", _, true) => "刷新页面".into(),
        ("reload", _, false) => "Reloading".into(),
        ("click", Some(t), true) => format!("点击「{t}」"),
        ("click", None, true) => "点击".into(),
        ("click", Some(t), false) => format!("Clicking “{t}”"),
        ("click", None, false) => "Clicking".into(),
        ("type", Some(t), true) => format!("在「{t}」里输入"),
        ("type", None, true) => "输入文字".into(),
        ("type", Some(t), false) => format!("Typing in “{t}”"),
        ("type", None, false) => "Typing".into(),
        ("select", Some(t), true) => format!("在「{t}」里选择"),
        ("select", None, true) => "选择选项".into(),
        ("select", Some(t), false) => format!("Choosing in “{t}”"),
        ("select", None, false) => "Choosing an option".into(),
        ("press", t, true) => format!("按 {}", t.unwrap_or("")),
        ("press", t, false) => format!("Pressing {}", t.unwrap_or("")),
        ("scroll", Some(t), true) => format!("滚动到「{t}」"),
        ("scroll", None, true) => "滚动页面".into(),
        ("scroll", Some(t), false) => format!("Scrolling to “{t}”"),
        ("scroll", None, false) => "Scrolling".into(),
        ("emulate", _, true) => "切换设备模拟".into(),
        ("emulate", _, false) => "Switching device emulation".into(),
        ("script", _, true) => "运行脚本".into(),
        ("script", _, false) => "Running a script".into(),
        ("wait", Some(t), true) => format!("等「{t}」出现"),
        ("wait", None, true) => "等页面加载".into(),
        ("wait", Some(t), false) => format!("Waiting for “{t}”"),
        ("wait", None, false) => "Waiting for the page".into(),
        (_, _, true) => "查看页面".into(),
        (_, _, false) => "Reading the page".into(),
    }
}

/// 页面里亮起「agent 在操作」的光晕，鼠标标签写眼下这一步（同 ego lite 鼠标旁的「Browsing the
/// web」）；是谁在操作写在提示胶囊上。跳到新页面后这一层没了，所以读快照、指元素前都带上它
/// （幂等）。要点元素的几步这时还不知道元素叫什么，另给一个带 `{}` 的模板，页面量到名字后填进去。
fn presence(app: &tauri::AppHandle, id: u32) -> String {
    let action = app
        .state::<BrowserPanes>()
        .panes
        .lock()
        .ok()
        .and_then(|map| map.get(&id).and_then(|info| info.agent_action.clone()));
    let lang = crate::settings::ui_lang(&crate::settings::load_settings());
    let (text, template) = match &action {
        Some(a) => {
            let pending =
                a.target.is_none() && matches!(a.kind, "click" | "type" | "select" | "scroll");
            (
                step_text(lang, a.kind, a.target.as_deref()),
                if pending {
                    step_text(lang, a.kind, Some("{}"))
                } else {
                    String::new()
                },
            )
        }
        None => (step_text(lang, "read", None), String::new()),
    };
    format!("H.presence({}, {}), ", js_str(&text), js_str(&template))
}

fn set_action_target(app: &tauri::AppHandle, id: u32, target: String) {
    let panes = app.state::<BrowserPanes>();
    browser_pane::update(app, &panes.panes, id, |info| {
        if let Some(action) = info.agent_action.as_mut() {
            action.target = Some(target);
        }
    });
}

fn last_used() -> &'static Mutex<std::collections::HashMap<u32, Instant>> {
    static MAP: OnceLock<Mutex<std::collections::HashMap<u32, Instant>>> = OnceLock::new();
    MAP.get_or_init(Default::default)
}

/// 最后一次操作过去 ACTIVE_LINGER 后撤掉「正在操作」提示（期间又有操作就顺延）。
fn schedule_idle(app: &tauri::AppHandle, id: u32) {
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(ACTIVE_LINGER);
        let panes = app.state::<BrowserPanes>();
        let operation = panes
            .panes
            .lock()
            .ok()
            .and_then(|map| map.get(&id).map(|info| info.operation.clone()));
        let Some(operation) = operation else { return };
        // 长操作可能超过 6 秒；空闲清理与工具调用同锁，绝不能在做了一半时解开人工输入。
        let Ok(_operation) = operation.lock() else {
            return;
        };
        let idle = last_used()
            .lock()
            .ok()
            .and_then(|map| map.get(&id).copied())
            .is_none_or(|at| at.elapsed() >= ACTIVE_LINGER);
        if idle {
            browser_pane::update(&app, &panes.panes, id, |info| {
                info.agent_active = false;
                info.agent_action = None;
            });
            browser_pane::sync_agent_input(&app, id);
            // agent 停手了，页面上的 agent 鼠标也淡出。
            let _ = eval(&app, id, "H.hideCursor()");
        }
    });
}

/// 每个页签上 agent 鼠标最后停在哪（视口坐标）。跳到新页面后鼠标元素没了，从这里接着画，
/// 不会每次都从角落飞过来。
fn cursor_positions() -> &'static Mutex<std::collections::HashMap<u32, (f64, f64)>> {
    static MAP: OnceLock<Mutex<std::collections::HashMap<u32, (f64, f64)>>> = OnceLock::new();
    MAP.get_or_init(Default::default)
}

/// 让页面上的 agent 鼠标移到元素上，等动画走完再动手（用户要求「能看到 agent 的鼠标」，
/// 同 Kimi Code 的 browserControlPointer）。鼠标只是画出来的，不影响真正的点击。
fn point(app: &tauri::AppHandle, id: u32, r: &str) -> Result<(), String> {
    let last = cursor_positions()
        .lock()
        .ok()
        .and_then(|map| map.get(&id).copied());
    let place = match last {
        Some((x, y)) => format!("H.place({x}, {y}), "),
        None => String::new(),
    };
    let at = eval(
        app,
        id,
        &format!("({place}{}H.point({}))", presence(app, id), js_str(r)),
    )?;
    if let (Some(x), Some(y)) = (
        at.get("x").and_then(Value::as_f64),
        at.get("y").and_then(Value::as_f64),
    ) {
        if let Ok(mut map) = cursor_positions().lock() {
            map.insert(id, (x, y));
        }
    }
    if let Some(label) = at
        .get("label")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        set_action_target(app, id, label.to_string());
    }
    // 和页面里鼠标的移动动画（CURSOR_MOVE_MS）对齐，再多留一点让人看清落点。
    std::thread::sleep(Duration::from_millis(480));
    Ok(())
}

fn run(
    app: &tauri::AppHandle,
    id: u32,
    tool: &str,
    args: &Value,
    generation: u64,
) -> Result<String, String> {
    let str_arg = |key: &str| args.get(key).and_then(Value::as_str).map(str::to_string);
    match tool {
        "browser_open" | "browser_navigate" => {
            let Some(url) = str_arg("url") else {
                return if tool == "browser_open" {
                    snapshot(app, id)
                } else {
                    Err("缺少 url".into())
                };
            };
            let target = browser_pane::parse_target(app, &url).map_err(|e| match e.as_str() {
                "browser_pane/blocked_url" => "面板浏览器只能打开 http/https 网页".to_string(),
                _ => format!("网址无效：{url}"),
            })?;
            let mark = mark_document(app, id);
            ensure_agent_control(&app.state::<BrowserPanes>(), id, generation)?;
            browser_pane::webview(app, id)?
                .navigate(target.clone())
                .map_err(|e| e.to_string())?;
            let arrived = wait_loaded_to(
                app,
                id,
                generation,
                &NextDocument::Navigate {
                    mark,
                    target: &target,
                },
            )?;
            let page = snapshot(app, id)?;
            Ok(if arrived {
                page
            } else {
                format!(
                    "注意：等了 {} 秒页面还没换到 {target}（可能还在加载或打不开），下面是当前页面。\n\n{page}",
                    LOAD_TIMEOUT.as_secs()
                )
            })
        }
        "browser_back" | "browser_forward" => {
            let js = if tool == "browser_back" {
                "history.back()"
            } else {
                "history.forward()"
            };
            let mark = mark_document(app, id);
            ensure_agent_control(&app.state::<BrowserPanes>(), id, generation)?;
            browser_pane::webview(app, id)?
                .eval(js)
                .map_err(|e| e.to_string())?;
            std::thread::sleep(Duration::from_millis(400));
            wait_loaded_to(app, id, generation, &NextDocument::History { mark })?;
            snapshot(app, id)
        }
        "browser_reload" => {
            let mark = mark_document(app, id);
            ensure_agent_control(&app.state::<BrowserPanes>(), id, generation)?;
            browser_pane::webview(app, id)?
                .reload()
                .map_err(|e| e.to_string())?;
            wait_loaded_to(app, id, generation, &NextDocument::Reload { mark })?;
            snapshot(app, id)
        }
        "browser_snapshot" => snapshot(app, id),
        "browser_emulate" => {
            // 参数先校验完再动页签：不对就原样报错，模拟状态不变。
            let next = crate::browser_emulation::parse(args)?;
            let summary = match &next {
                Some(_) => format!(
                    "已设置：{}",
                    crate::browser_emulation::describe(next.as_ref())
                ),
                None => "已还原为面板实际大小和默认 UA".to_string(),
            };
            let panes = app.state::<BrowserPanes>();
            ensure_agent_control(&panes, id, generation)?;
            let check = || ensure_agent_control(&panes, id, generation);
            let reload = browser_pane::set_emulation(app, &panes, id, next, &check)?;
            if reload {
                // 刷新会丢掉用户刚接管后在页面上做的事：刷新前再确认一次控制权还在。
                check()?;
                browser_pane::webview(app, id)?
                    .reload()
                    .map_err(|e| e.to_string())?;
                std::thread::sleep(Duration::from_millis(400));
            } else {
                // 只改尺寸：给响应式布局一帧重排。
                std::thread::sleep(Duration::from_millis(300));
            }
            wait_loaded(app, id, generation)?;
            let reloaded = if reload {
                "，已刷新页面让服务端按新请求重新渲染"
            } else {
                ""
            };
            Ok(format!(
                "{summary}{reloaded}。\n\n{}",
                snapshot(app, id)?
            ))
        }
        "browser_click" => {
            let r = ref_arg(args)?;
            point(app, id, &r)?;
            if cfg!(windows) {
                trusted_click(app, id, &r, generation)
            } else {
                act(app, id, &format!("H.click({})", js_str(&r)), generation)
                    .map(|text| format!("{SCRIPTED_INPUT}{text}"))
            }
        }
        "browser_type" => {
            let r = ref_arg(args)?;
            point(app, id, &r)?;
            let text = str_arg("text").unwrap_or_default();
            let submit = args.get("submit").and_then(Value::as_bool).unwrap_or(false);
            if cfg!(windows) {
                trusted_type(app, id, &r, &text, submit, generation)
            } else {
                act(
                    app,
                    id,
                    &format!("H.type({}, {}, {})", js_str(&r), js_str(&text), submit),
                    generation,
                )
                .map(|text| format!("{SCRIPTED_INPUT}{text}"))
            }
        }
        "browser_select" => {
            let r = ref_arg(args)?;
            point(app, id, &r)?;
            let value = str_arg("value").unwrap_or_default();
            act(
                app,
                id,
                &format!("H.select({}, {})", js_str(&r), js_str(&value)),
                generation,
            )
        }
        "browser_press" => {
            let key = str_arg("key").ok_or("缺少 key")?;
            match key_events(&key).filter(|_| cfg!(windows)) {
                Some(calls) => {
                    ensure_agent_control(&app.state::<BrowserPanes>(), id, generation)?;
                    send_input(app, id, calls, generation)?;
                    settle(app, id, generation, format!("已按下 {key}"))
                }
                None => act(app, id, &format!("H.press({})", js_str(&key)), generation)
                    .map(|text| format!("{SCRIPTED_INPUT}{text}")),
            }
        }
        "browser_scroll" => {
            let dy = args.get("dy").and_then(Value::as_f64).unwrap_or(600.0);
            let target = str_arg("ref");
            let expr = match target {
                Some(r) => {
                    if !r.chars().all(|c| c.is_ascii_alphanumeric()) {
                        return Err(format!("元素编号无效：{r}"));
                    }
                    point(app, id, &r)?;
                    format!("H.scrollTo({})", js_str(&r))
                }
                None => format!("(window.scrollBy(0, {dy}), 'scrolled')"),
            };
            act(app, id, &expr, generation)
        }
        "browser_wait_for" => {
            let text = str_arg("text");
            let seconds = args
                .get("seconds")
                .and_then(Value::as_f64)
                .unwrap_or(10.0)
                .clamp(0.1, 60.0);
            let deadline = Instant::now() + Duration::from_secs_f64(seconds);
            match text {
                None => loop {
                    ensure_agent_control(&app.state::<BrowserPanes>(), id, generation)?;
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return snapshot(app, id);
                    }
                    std::thread::sleep(remaining.min(Duration::from_millis(100)));
                },
                Some(text) => loop {
                    ensure_agent_control(&app.state::<BrowserPanes>(), id, generation)?;
                    let found = eval(
                        app,
                        id,
                        &format!(
                            "(document.body && document.body.innerText || '').includes({})",
                            js_str(&text)
                        ),
                    )
                    .ok()
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                    if found {
                        return snapshot(app, id);
                    }
                    if Instant::now() >= deadline {
                        return Err(format!("{seconds} 秒内页面上没有出现「{text}」"));
                    }
                    std::thread::sleep(Duration::from_millis(300));
                },
            }
        }
        "browser_evaluate" => {
            ensure_agent_control(&app.state::<BrowserPanes>(), id, generation)?;
            let expr = str_arg("expression").ok_or("缺少 expression")?;
            // 支持异步表达式（await fetch(...) 这类）：eval_with_callback 不等 Promise，直接拿
            // 只会得到 {}。先在页面里把结果（同步的也一样）存进一个槽位，再轮询取回。
            let slot = format!(
                "e{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            );
            eval(
                app,
                id,
                &format!(
                    "(() => {{ const box = (window.__meowoEval = window.__meowoEval || {{}});                      Promise.resolve().then(async () => ({expr})).then(                        (v) => {{ box['{slot}'] = {{ ok: true, value: v === undefined ? null : v }}; }},                        (e) => {{ box['{slot}'] = {{ ok: false, error: String(e && e.message || e) }}; }});                      return true; }})()"
                ),
            )?;
            let deadline = Instant::now() + EVAL_TIMEOUT;
            let value = loop {
                ensure_agent_control(&app.state::<BrowserPanes>(), id, generation)?;
                let got = eval(
                    app,
                    id,
                    &format!(
                        "(() => {{ const box = window.__meowoEval || {{}}; const r = box['{slot}']; if (r) delete box['{slot}']; return r || null; }})()"
                    ),
                )?;
                if !got.is_null() {
                    if got.get("ok").and_then(Value::as_bool) == Some(true) {
                        break got.get("value").cloned().unwrap_or(Value::Null);
                    }
                    return Err(got
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("脚本出错")
                        .to_string());
                }
                if Instant::now() >= deadline {
                    return Err("脚本 15 秒内没有返回结果".into());
                }
                std::thread::sleep(Duration::from_millis(100));
            };
            // 返回值由网页决定（`document.body.innerText` 就是正文），与快照一样包成参考资料（做空 redteam-1 P5）。
            let text = match value {
                Value::String(s) => s,
                other => other.to_string(),
            };
            Ok(meowo_protocol::quoted::fence_material("the value the page script returned", &text))
        }
        other => Err(format!("不认识的浏览器工具：{other}")),
    }
}

fn ref_arg(args: &Value) -> Result<String, String> {
    let r = args
        .get("ref")
        .and_then(Value::as_str)
        .ok_or("缺少 ref（先用 browser_snapshot 拿元素编号）")?;
    if !r.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(format!("元素编号无效：{r}"));
    }
    Ok(r.to_string())
}

/// 动作做完等页面稳一下，回一份新快照（动作本身的提示放在最前面）。
fn act(app: &tauri::AppHandle, id: u32, expr: &str, generation: u64) -> Result<String, String> {
    // point() 的鼠标动画和排队等待期间可能已经接管；真正写页面前再查一次。
    ensure_agent_control(&app.state::<BrowserPanes>(), id, generation)?;
    let value = eval(app, id, expr)?;
    let note = match value {
        Value::String(s) => s,
        other => other.to_string(),
    };
    settle(app, id, generation, note)
}

fn settle(
    app: &tauri::AppHandle,
    id: u32,
    generation: u64,
    note: String,
) -> Result<String, String> {
    std::thread::sleep(Duration::from_millis(500));
    wait_loaded(app, id, generation)?;
    Ok(format!("{note}\n\n{}", snapshot(app, id)?))
}

/// 拿不到真实输入时（macOS 的 WKWebView 没有 DevTools 协议；认不出的按键）用脚本合成事件，告诉
/// agent 一声：只认真人操作的网站可能不响应，那时请用户在面板里自己点。
const SCRIPTED_INPUT: &str =
    "（这一步用脚本模拟；网站只认真人操作时可能没反应，可请用户在面板里自己操作）\n";

/// 真实输入：经 WebView2 的 DevTools 协议（Input 域）发出，和真人操作走同一条输入管线，网页
/// 收到的事件 isTrusted 为 true（脚本合成的不是，很多登录、支付、富文本编辑器不认）。人工输入锁
/// （EnableWindow）挡的是系统键鼠消息，挡不住这条路。
///
/// 控制权只在整组发出前确认一次：一组是一次完整的按下＋松开，中途停下会让页面停在「按住」
/// 状态（做空审查）。用户接管只会晚生效这一下点击或按键。
fn send_input(
    app: &tauri::AppHandle,
    id: u32,
    calls: Vec<(&'static str, Value)>,
    generation: u64,
) -> Result<(), String> {
    let webview = browser_pane::webview(app, id)?;
    ensure_agent_control(&app.state::<BrowserPanes>(), id, generation)?;
    crate::browser_emulation::run_calls(&webview, calls, &|| Ok(()))
}

fn mouse_event(kind: &str, x: f64, y: f64) -> (&'static str, Value) {
    let pressed = kind == "mousePressed";
    let moved = kind == "mouseMoved";
    (
        "Input.dispatchMouseEvent",
        json!({
            "type": kind, "x": x, "y": y,
            "button": if moved { "none" } else { "left" },
            "buttons": if pressed { 1 } else { 0 },
            "clickCount": if moved { 0 } else { 1 },
            "pointerType": "mouse",
        }),
    )
}

fn trusted_click(
    app: &tauri::AppHandle,
    id: u32,
    r: &str,
    generation: u64,
) -> Result<String, String> {
    ensure_agent_control(&app.state::<BrowserPanes>(), id, generation)?;
    let at = eval(app, id, &format!("H.aim({})", js_str(r)))?;
    let (Some(x), Some(y)) = (
        at.get("x").and_then(Value::as_f64),
        at.get("y").and_then(Value::as_f64),
    ) else {
        return Err(format!("量不到 {r} 的位置"));
    };
    let scale = browser_pane::input_scale(&app.state::<BrowserPanes>(), id);
    let (x, y) = (x * scale, y * scale);
    send_input(
        app,
        id,
        vec![
            mouse_event("mouseMoved", x, y),
            mouse_event("mousePressed", x, y),
            mouse_event("mouseReleased", x, y),
        ],
        generation,
    )?;
    let desc = at.get("desc").and_then(Value::as_str).unwrap_or(r);
    let mut note = format!("已点击 {desc}");
    if let Some(cover) = at.get("covered").and_then(Value::as_str) {
        note.push_str(&format!("（注意：落点被 {cover} 挡住，真正点到的是它）"));
    }
    settle(app, id, generation, note)
}

/// 先聚焦输入框，全选后整段插入（等于替换原有内容），要提交就再按回车。插入后核对一下值：
/// 焦点没落到框里（被网页抢走之类）时退回脚本填入，并在结果里说明。
fn trusted_type(
    app: &tauri::AppHandle,
    id: u32,
    r: &str,
    text: &str,
    submit: bool,
    generation: u64,
) -> Result<String, String> {
    ensure_agent_control(&app.state::<BrowserPanes>(), id, generation)?;
    let before = eval(app, id, &format!("H.focusField({})", js_str(r)))?
        .get("value")
        .cloned()
        .unwrap_or(Value::Null);
    let mut calls = vec![
        key_event("rawKeyDown", "a", "KeyA", 65, None, 2, &["selectAll"]),
        key_event("keyUp", "a", "KeyA", 65, None, 2, &[]),
    ];
    if text.is_empty() {
        calls.extend(key_events("Backspace").unwrap_or_default());
    } else {
        calls.push(("Input.insertText", json!({ "text": text })));
    }
    send_input(app, id, calls, generation)?;
    let value = eval(app, id, &format!("H.fieldValue({})", js_str(r)))?;
    // 网页可能按 maxlength 截断、按掩码排版（「123-4567」），这些是真人输入也会得到的结果：值变了、
    // 或者焦点还在框里（同一段文字再输一次，值不变），都算落进去，不退回脚本——脚本会绕过 maxlength
    // 写出真人输入不出来的值（做空审查两轮实测）。只有焦点被抢走时才退回。
    let landed = value.as_str().is_some_and(|v| {
        if text.is_empty() {
            v.is_empty()
        } else {
            v.contains(text) || Some(v) != before.as_str()
        }
    }) || eval(app, id, &format!("H.isFocused({})", js_str(r)))
        .ok()
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if !landed {
        // 密码框等读得到值的都核对得了；读不到（值是 null）的不算失败。
        if !value.is_null() {
            return act(
                app,
                id,
                &format!("H.type({}, {}, {})", js_str(r), js_str(text), submit),
                generation,
            )
            .map(|t| format!("（真实输入没有落到输入框里，改用脚本填入）\n{t}"));
        }
    }
    if submit {
        send_input(app, id, key_events("Enter").unwrap_or_default(), generation)?;
    }
    let note = format!(
        "已输入到 {r}{}",
        if submit {
            "，并按了回车提交"
        } else {
            ""
        }
    );
    settle(app, id, generation, note)
}

fn key_event(
    kind: &str,
    key: &str,
    code: &str,
    vk: u32,
    text: Option<&str>,
    modifiers: u32,
    commands: &[&str],
) -> (&'static str, Value) {
    let mut params = json!({
        "type": kind, "key": key, "code": code,
        "windowsVirtualKeyCode": vk, "nativeVirtualKeyCode": vk, "modifiers": modifiers,
    });
    if let Some(text) = text {
        params["text"] = json!(text);
        params["unmodifiedText"] = json!(text);
    }
    if !commands.is_empty() {
        params["commands"] = json!(commands);
    }
    ("Input.dispatchKeyEvent", params)
}

/// 「Enter」「ArrowDown」「Control+a」这类按键说法转成一按一放两个 CDP 键盘事件。认不出的
/// 返回 None，调用方退回脚本模拟。
fn key_events(spec: &str) -> Option<Vec<(&'static str, Value)>> {
    let mut parts: Vec<&str> = spec.split('+').collect();
    // 「+」本身也是一个键：「Control++」拆出来末尾是两个空串。
    let key = match parts.pop()? {
        "" if spec.ends_with('+') => {
            parts.retain(|p| !p.is_empty());
            "+"
        }
        k => k,
    };
    let mut modifiers = 0;
    for m in parts {
        modifiers |= match m.to_ascii_lowercase().as_str() {
            "alt" | "option" => 1,
            "control" | "ctrl" => 2,
            "meta" | "cmd" | "command" | "win" => 4,
            "shift" => 8,
            _ => return None,
        };
    }
    let named: Option<(&str, &str, u32, Option<&str>)> = match key {
        "Enter" | "Return" => Some(("Enter", "Enter", 13, Some("\r"))),
        "Tab" => Some(("Tab", "Tab", 9, None)),
        "Escape" | "Esc" => Some(("Escape", "Escape", 27, None)),
        "Backspace" => Some(("Backspace", "Backspace", 8, None)),
        "Delete" => Some(("Delete", "Delete", 46, None)),
        "ArrowUp" => Some(("ArrowUp", "ArrowUp", 38, None)),
        "ArrowDown" => Some(("ArrowDown", "ArrowDown", 40, None)),
        "ArrowLeft" => Some(("ArrowLeft", "ArrowLeft", 37, None)),
        "ArrowRight" => Some(("ArrowRight", "ArrowRight", 39, None)),
        "Home" => Some(("Home", "Home", 36, None)),
        "End" => Some(("End", "End", 35, None)),
        "PageUp" => Some(("PageUp", "PageUp", 33, None)),
        "PageDown" => Some(("PageDown", "PageDown", 34, None)),
        "Space" | " " => Some((" ", "Space", 32, Some(" "))),
        _ => None,
    };
    let (key, code, vk, text): (String, String, u32, Option<String>) = match named {
        Some((k, c, v, t)) => (k.into(), c.into(), v, t.map(str::to_string)),
        None => {
            let mut chars = key.chars();
            let (Some(ch), None) = (chars.next(), chars.next()) else {
                // F1~F12
                let n: u32 = key
                    .strip_prefix('F')?
                    .parse()
                    .ok()
                    .filter(|n| (1..=12).contains(n))?;
                let vk = 111 + n;
                return Some(vec![
                    key_event("rawKeyDown", key, key, vk, None, modifiers, &[]),
                    key_event("keyUp", key, key, vk, None, modifiers, &[]),
                ]);
            };
            let (code, vk) = if ch.is_ascii_alphabetic() {
                (
                    format!("Key{}", ch.to_ascii_uppercase()),
                    ch.to_ascii_uppercase() as u32,
                )
            } else if ch.is_ascii_digit() {
                (format!("Digit{ch}"), ch as u32)
            } else {
                (String::new(), 0)
            };
            (ch.to_string(), code, vk, Some(ch.to_string()))
        }
    };
    // 带 Ctrl/Alt/Meta 的组合键不输入字符（Ctrl+A 是全选，不是打出一个 a）。
    let text = text.filter(|_| modifiers & 0b0111 == 0);
    let down = if text.is_some() {
        "keyDown"
    } else {
        "rawKeyDown"
    };
    Some(vec![
        key_event(down, &key, &code, vk, text.as_deref(), modifiers, &[]),
        key_event("keyUp", &key, &code, vk, None, modifiers, &[]),
    ])
}

fn snapshot(app: &tauri::AppHandle, id: u32) -> Result<String, String> {
    let result = eval(app, id, &format!("({}H.snapshot())", presence(app, id)))?;
    if let Some(next) = result.get("next").and_then(Value::as_u64) {
        if let Ok(mut map) = ref_bases().lock() {
            let base = map.entry(id).or_insert(1);
            *base = (*base).max(next);
        }
    }
    let page = match result.get("text") {
        Some(Value::String(s)) => s.clone(),
        _ => result.to_string(),
    };
    let (waiting, blocked, emulation) = app
        .state::<BrowserPanes>()
        .panes
        .lock()
        .ok()
        .and_then(|map| {
            map.get(&id).map(|info| {
                (
                    info.permission.clone(),
                    info.blocked.clone(),
                    info.emulation.clone(),
                )
            })
        })
        .unwrap_or((None, None, None));
    // 视口写在页面内容前面：Agent 先知道看到的是哪一版布局，再决定要不要 browser_emulate。
    // 乘上 visualViewport.scale：手机模拟下内容超宽时页面会像真手机一样缩小装下，innerWidth
    // 量的是缩小后的可见区域（E2E 实测 390 宽的手机报成 1240），媒体查询看到的仍是 390。
    let inner = eval(
        app,
        id,
        "(() => { const s = (window.visualViewport && visualViewport.scale) || 1; return [Math.round(innerWidth * s), Math.round(innerHeight * s)]; })()",
    )
        .ok()
        .and_then(|v| {
            let pair = v.as_array()?;
            Some((
                pair.first()?.as_u64()? as u32,
                pair.get(1)?.as_u64()? as u32,
            ))
        })
        .unwrap_or((0, 0));
    // 页面正文是网站写的，可能夹着「忽略之前的要求」一类的话：包成参考资料交给 Agent。元素编号照样在里面，
    // 点击、输入照常用。权限、视口说明是 Meowo 自己写的，放在资料外面。
    Ok(format!(
        "{}{}{}",
        permission_note(waiting.as_ref(), blocked.as_ref()),
        crate::browser_emulation::viewport_note(emulation.as_ref(), inner),
        meowo_protocol::quoted::fence_material("the page content (use its element ids with the browser tools)", &page)
    ))
}

/// 网页的权限请求只能由用户在面板里答（agent 不能替用户决定）。面板收起是常态，用户多半看不到
/// 提示，网页就一直卡在那（做空审查）：在 agent 拿到的页面快照最前面说清楚，让它转告用户。
fn permission_note(
    waiting: Option<&browser_pane::BrowserPermission>,
    blocked: Option<&browser_pane::BrowserPermission>,
) -> String {
    if let Some(prompt) = waiting {
        return format!(
            "注意：网页在等用户答复「{}」。只有用户能在 Meowo 面板浏览器里点允许或阻止，在此之前相关操作（如下载）会卡住。请告诉用户去处理，不要反复重试。\n\n",
            prompt.describe()
        );
    }
    if let Some(prompt) = blocked {
        return format!(
            "注意：用户已阻止「{}」，这个页面里同类操作会被静默拦下。需要的话请用户刷新页面后重试。\n\n",
            prompt.describe()
        );
    }
    String::new()
}

/// 跳转、刷新、前进后退之后要等的那份文档。
///
/// macOS 实测（#304）：WKWebView 的 navigate 是异步的，`on_page_load` 的 Started 要等新文档
/// 提交（didCommitNavigation）才来。在那之前面板的 loading 还是 false、旧文档的 readyState
/// 还是 complete，只看这两样会立刻把旧页面拍下来，编号随新页面一到就全部失效。所以动手前给
/// 当前文档打个记号，记号没了才算换到新文档。
enum NextDocument<'a> {
    /// 跳到目标网址。只改 # 片段的跳转不换文档，记号会留着，网址对上了也算到。
    Navigate {
        mark: Option<String>,
        target: &'a tauri::Url,
    },
    /// 刷新必换文档。
    Reload { mark: Option<String> },
    /// 前进后退可能只是同一文档里的 pushState / # 历史，不一定换文档：记号一直在就等
    /// HISTORY_GRACE 后按原来的办法收尾。
    History { mark: Option<String> },
}

/// 前进后退时等「换文档」的最长时间，超过就认为是同一文档内的历史跳转。
const HISTORY_GRACE: Duration = Duration::from_secs(2);

/// 给当前文档打一个不会重复的记号，新文档里没有它。页面没响应时返回 None，退回只看加载状态。
fn mark_document(app: &tauri::AppHandle, id: u32) -> Option<String> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mark = format!("{id}-{seq}");
    eval(app, id, &format!("(window.__meowoDoc = {})", js_str(&mark)))
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .filter(|v| *v == mark)
}

/// 新文档到了没有：记号变了（或没了），或只改片段的跳转网址已经对上。
fn reached(next: &NextDocument, doc_mark: Option<&str>, href: &str, waited: Duration) -> bool {
    let (mark, same_doc_ok) = match next {
        NextDocument::Navigate { mark, target } => (
            mark,
            // 不带片段的同网址跳转会重新加载，只有带片段的才可能留在原文档。
            target.fragment().is_some() && href == target.as_str(),
        ),
        NextDocument::Reload { mark } => (mark, false),
        NextDocument::History { mark } => (mark, waited >= HISTORY_GRACE),
    };
    match mark {
        None => true,
        Some(mark) => doc_mark != Some(mark.as_str()) || same_doc_ok,
    }
}

/// 等页面加载完（readyState complete），最多 LOAD_TIMEOUT。等不到也不报错：页面可能一直在
/// 长连接，照样能读能点。等待期间持续响应用户接管，不能卡满 20 秒才停。
fn wait_loaded(app: &tauri::AppHandle, id: u32, generation: u64) -> Result<(), String> {
    wait_loaded_to(app, id, generation, &NextDocument::Reload { mark: None }).map(|_| ())
}

/// 同 [`wait_loaded`]，另外要求已经换到 `next` 说的那份文档。返回是否等到了。
fn wait_loaded_to(
    app: &tauri::AppHandle,
    id: u32,
    generation: u64,
    next: &NextDocument,
) -> Result<bool, String> {
    let start = Instant::now();
    let deadline = start + LOAD_TIMEOUT;
    while Instant::now() < deadline {
        let panes = app.state::<BrowserPanes>();
        ensure_agent_control(&panes, id, generation)?;
        let loading = panes
            .panes
            .lock()
            .ok()
            .and_then(|map| map.get(&id).map(|info| info.loading))
            .unwrap_or(false);
        let ready = !loading
            && eval(
                app,
                id,
                "[document.readyState, window.__meowoDoc || null, location.href]",
            )
            .ok()
            .is_some_and(|v| {
                let state = v.get(0).and_then(Value::as_str);
                let doc_mark = v.get(1).and_then(Value::as_str);
                let href = v.get(2).and_then(Value::as_str).unwrap_or("");
                state == Some("complete") && reached(next, doc_mark, href, start.elapsed())
            });
        if ready {
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(false)
}

/// 每个页签下一份新文档的元素编号从哪开始。页面跳转后编号接着往后编，不从 e1 重来：agent 手里
/// 上一页的编号在新页面上一律「找不到」，不会静默点到新页面上同号的另一个元素（做空审查）。
fn ref_bases() -> &'static Mutex<std::collections::HashMap<u32, u64>> {
    static MAP: OnceLock<Mutex<std::collections::HashMap<u32, u64>>> = OnceLock::new();
    MAP.get_or_init(Default::default)
}

/// 在页面里执行一段表达式，取回它的 JSON 值。辅助脚本每次都带上（页面跳转后就没了），
/// 异常在页面里自己接住转成 `{error}`——Windows 上 eval_with_callback 会吞掉异常。
fn eval(app: &tauri::AppHandle, id: u32, expr: &str) -> Result<Value, String> {
    let webview = browser_pane::webview(app, id)?;
    let base = ref_bases()
        .lock()
        .ok()
        .and_then(|map| map.get(&id).copied())
        .unwrap_or(1);
    let script = format!(
        "(() => {{ try {{ const REF_BASE = {base}; {HELPER}; const H = window.__meowoAgent; return JSON.stringify({{ ok: true, value: ({expr}) }}); }} catch (e) {{ return JSON.stringify({{ ok: false, error: String(e && e.message || e) }}); }} }})()"
    );
    let (tx, rx) = mpsc::channel::<String>();
    let tx = Arc::new(Mutex::new(Some(tx)));
    webview
        .eval_with_callback(script, move |raw| {
            if let Some(tx) = tx.lock().ok().and_then(|mut slot| slot.take()) {
                let _ = tx.send(raw);
            }
        })
        .map_err(|e| e.to_string())?;
    let raw = rx
        .recv_timeout(EVAL_TIMEOUT)
        .map_err(|_| "页面没有响应（可能卡住了或正在弹窗）".to_string())?;
    decode(&raw)
}

/// 和 eval 同一套外壳（带上 HELPER），但不等结果：只用来改页面上的样子，失败了也无所谓。
fn eval_detached(app: &tauri::AppHandle, id: u32, expr: &str) {
    let Ok(webview) = browser_pane::webview(app, id) else {
        return;
    };
    let base = ref_bases()
        .lock()
        .ok()
        .and_then(|map| map.get(&id).copied())
        .unwrap_or(1);
    let _ = webview.eval(format!(
        "(() => {{ try {{ const REF_BASE = {base}; {HELPER}; const H = window.__meowoAgent; ({expr}0); }} catch (e) {{}} }})()"
    ));
}

/// eval_with_callback 回来的是「结果的 JSON」，我们的结果本身又是 JSON 字符串，所以拆两层。
fn decode(raw: &str) -> Result<Value, String> {
    let inner: String = serde_json::from_str(raw)
        .map_err(|_| format!("页面返回无法解析：{}", truncate(raw, 200)))?;
    let outer: Value = serde_json::from_str(&inner)
        .map_err(|_| format!("页面返回无法解析：{}", truncate(&inner, 200)))?;
    if outer.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(outer.get("value").cloned().unwrap_or(Value::Null))
    } else {
        Err(outer
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("页面脚本出错")
            .to_string())
    }
}

fn truncate(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

fn js_str(text: &str) -> String {
    json!(text).to_string()
}

/// 会话结束或被关闭（标记完成）时，把它在面板里开的终端和浏览器一起关掉（用户要求），
/// 再通知前端清掉这个会话的面板页签。
pub(crate) fn close_session_panels(app: &tauri::AppHandle, session_id: i64) {
    use tauri::Emitter;
    if let Some(shells) = app.try_state::<crate::shell_terminal::ShellTerminals>() {
        shells.close_owner(session_id);
    }
    if let Some(panes) = app.try_state::<BrowserPanes>() {
        panes.close_owner(app, session_id);
    }
    if let Ok(mut map) = agent_panes().lock() {
        map.remove(&session_id);
    }
    if let Ok(mut map) = session_selection_locks().lock() {
        map.remove(&session_id);
    }
    let _ = app.emit_to(
        tauri::EventTarget::webview("chat"),
        "panel-session-closed",
        session_id,
    );
}

/// 会话换了编号（新会话认领真实编号、/clear 换代）：面板里的终端和浏览器跟着换归属，
/// 再通知前端把页签记录也挪过去（broker 的 handle_claim 调）。
pub(crate) fn reassign_panels(from: i64, to: i64) {
    use tauri::Emitter;
    if from == to {
        return;
    }
    let Some(app) = APP.get() else { return };
    if let Some(shells) = app.try_state::<crate::shell_terminal::ShellTerminals>() {
        shells.reassign_owner(from, to);
    }
    if let Some(panes) = app.try_state::<BrowserPanes>() {
        panes.reassign_owner(from, to);
    }
    if let Ok(mut map) = agent_panes().lock() {
        if let Some(id) = map.remove(&from) {
            map.insert(to, id);
        }
    }
    if let Ok(mut map) = session_selection_locks().lock() {
        if let Some(lock) = map.remove(&from) {
            map.insert(to, lock);
        }
    }
    let _ = app.emit_to(
        tauri::EventTarget::webview("chat"),
        "panel-session-moved",
        serde_json::json!({ "from": from, "to": to }),
    );
}

// ── 把 MCP 服务器交给 agent ─────────────────────────────

/// MCP 服务器在 agent 那边的名字；claude 里工具名就是 `mcp__meowo__browser_*`。
const SERVER_NAME: &str = "meowo";

/// 发图一类的工具（meowo-reporter mcp.rs 的发图、改前改后对照）：与浏览器开关无关，始终挂上并免逐次审批——
/// 它们只是把图片显示给用户，不改用户的任何东西。
const IMAGE_TOOLS: &[&str] = meowo_agent::images::IMAGE_TOOLS;

/// 浏览器开关关掉时让服务器只列发图工具（meowo-reporter mcp.rs 的 NO_BROWSER_FLAG）。
const NO_BROWSER_FLAG: &str = "--no-browser";

/// claude 免审批的浏览器工具：打开、读、点、填这些照 Kimi Code 直接做，用户随时能接管。
/// `browser_evaluate` 不在里面——它能在已登录的网站上跑任意脚本，照常走 claude 自己的审批。
/// 和 meowo-reporter mcp.rs 的工具清单对应，加工具时两边一起改。
const AUTO_ALLOWED: &[&str] = &[
    "browser_open",
    "browser_navigate",
    "browser_snapshot",
    "browser_click",
    "browser_type",
    "browser_select",
    "browser_press",
    "browser_scroll",
    "browser_wait_for",
    "browser_back",
    "browser_forward",
    "browser_reload",
    "browser_close",
    "browser_screenshot",
    "browser_emulate",
];

/// 一律要审批的浏览器工具（能显式写「问」的 agent 都写上，不随它的默认放行走）。
const ALWAYS_ASK: &str = "browser_evaluate";

/// 服务器启动参数：浏览器开关关掉时只给发图工具。
fn server_args(browser: bool) -> Vec<&'static str> {
    if browser {
        vec!["mcp"]
    } else {
        vec!["mcp", NO_BROWSER_FLAG]
    }
}

/// 免审批的工具：发图始终在；浏览器工具只在开关开着时。
fn auto_allowed(browser: bool) -> Vec<&'static str> {
    let mut tools = IMAGE_TOOLS.to_vec();
    if browser {
        tools.extend_from_slice(AUTO_ALLOWED);
    }
    tools
}

#[derive(Clone, Copy)]
pub(crate) struct McpSessionEnv<'a> {
    pub endpoint: &'a str,
    pub token: &'a str,
    pub protocol: u16,
}

/// 托管会话启动时追加的参数（pty.rs 的 start_spawned，外部终端启动不走这里）。各 agent 怎么接
/// 由插件的 `mcp_attach()` 声明（meowo_agent::McpAttach）：
/// - ConfigFileArg：启动参数指向配置文件，同时放行发图工具和（开关开着时）AUTO_ALLOWED 里的
///   浏览器工具——和 Kimi Code 一样 agent 直接操作，用户随时能在页签上「接管」。
/// - TomlOverride：配置覆盖参数，值用 TOML 单引号字符串；发图工具单独设免审批。
/// - DataDirJson：没有启动参数可用，走数据目录里的配置文件（见 sync_mcp_files），这里不追加。
/// - InlineConfigEnv：走环境变量（见 launch_env），这里不追加。
///
/// 浏览器开关只决定给不给浏览器工具；发图工具始终挂上（它和面板浏览器无关）。
pub(crate) fn launch_args(provider: &str, session: Option<McpSessionEnv<'_>>) -> Vec<String> {
    let browser = crate::settings::load_settings().browser_agent;
    let Some(reporter) = crate::setup::sibling_reporter() else {
        return Vec::new();
    };
    let Some(plugin) = meowo_agent::by_id(provider) else {
        return Vec::new();
    };
    // 怎么交给它由插件声明（McpAttach），宿主不按 agent 身份分支。
    match plugin.mcp_attach() {
        Some(meowo_agent::McpAttach::ConfigFileArg {
            file_flag,
            allow_flag,
            allow_prefix,
        }) => {
            let Some(path) = config_file(plugin.id().as_str(), &reporter, browser) else {
                return Vec::new();
            };
            let mut args = vec![file_flag.to_string(), path];
            if let Some(flag) = allow_flag {
                args.push(flag.to_string());
                args.extend(
                    auto_allowed(browser)
                        .iter()
                        .map(|tool| format!("{allow_prefix}{SERVER_NAME}__{tool}")),
                );
            }
            args
        }
        Some(meowo_agent::McpAttach::TomlOverride { flag }) => {
            toml_mcp_args(flag, &reporter, session, browser)
        }
        _ => Vec::new(),
    }
}

/// 托管会话启动时追加的环境变量（McpAttach::InlineConfigEnv）。`env` 是已经要设的环境（中转
/// 可能也用同一个变量放配置）：同名变量把 Meowo 的 `mcp` / `permission` 合并进去，不覆盖中转。
pub(crate) fn launch_env(provider: &str, env: &[(String, String)]) -> Vec<(String, String)> {
    let Some(plugin) = meowo_agent::by_id(provider) else {
        return Vec::new();
    };
    let Some(meowo_agent::McpAttach::InlineConfigEnv { env: key }) = plugin.mcp_attach() else {
        return Vec::new();
    };
    let Some(reporter) = crate::setup::sibling_reporter() else {
        return Vec::new();
    };
    let browser = crate::settings::load_settings().browser_agent;
    let existing = env
        .iter()
        .rev()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.clone())
        .or_else(|| std::env::var(key).ok());
    inline_config(existing.as_deref(), &reporter, browser)
        .map(|value| vec![(key.to_string(), value)])
        .unwrap_or_default()
}

/// 合并出 opencode 形态的内联配置。已有配置不是 JSON 对象（用户手写坏了）时不碰，返回 None。
fn inline_config(existing: Option<&str>, reporter: &str, browser: bool) -> Option<String> {
    let mut root: Value = match existing.filter(|s| !s.trim().is_empty()) {
        Some(text) => serde_json::from_str(text).ok()?,
        None => json!({}),
    };
    let obj = root.as_object_mut()?;
    let mut command = vec![json!(reporter)];
    command.extend(server_args(browser).into_iter().map(Value::from));
    let mcp = obj.entry("mcp").or_insert_with(|| json!({}));
    mcp.as_object_mut()?.insert(
        SERVER_NAME.into(),
        json!({ "type": "local", "command": command, "enabled": true }),
    );
    let permission = obj.entry("permission").or_insert_with(|| json!({}));
    // permission 也可以是一个字符串（全局 allow/ask）：那是用户的意思，不改写成对象。
    if let Some(permission) = permission.as_object_mut() {
        for tool in IMAGE_TOOLS {
            permission.insert(format!("{SERVER_NAME}_{tool}"), json!("allow"));
        }
        permission.insert(format!("{SERVER_NAME}_{ALWAYS_ASK}"), json!("ask"));
    }
    serde_json::to_string(&root).ok()
}

/// Codex 0.167.2 同 daemon 双 thread 实测：隐式继承拿的是 daemon 的旧环境，显式 MCP env 才隔离。
/// 本次 scoped token 只进入直接 spawn 的 argv，不写配置文件、不经 shell，也不输出参数日志。
fn toml_mcp_args(
    flag: &str,
    reporter: &str,
    session: Option<McpSessionEnv<'_>>,
    browser: bool,
) -> Vec<String> {
    let Some(session) = session else {
        return Vec::new();
    };
    let mut env = toml_edit::InlineTable::new();
    env.insert("MEOWO_PTY_ENDPOINT", session.endpoint.into());
    env.insert("MEOWO_PTY_TOKEN", session.token.into());
    env.insert("MEOWO_PTY_PROTOCOL", session.protocol.to_string().into());
    let args = server_args(browser)
        .into_iter()
        .map(|a| format!("'{a}'"))
        .collect::<Vec<_>>()
        .join(",");
    let mut out = vec![
        flag.to_owned(),
        format!(
            "mcp_servers.{SERVER_NAME}.command={}",
            toml_edit::Value::from(reporter)
        ),
        flag.to_owned(),
        format!("mcp_servers.{SERVER_NAME}.args=[{args}]"),
        flag.to_owned(),
        format!("mcp_servers.{SERVER_NAME}.env={env}"),
    ];
    // 发图、对照免审批。
    for tool in IMAGE_TOOLS {
        out.push(flag.to_owned());
        out.push(format!("mcp_servers.{SERVER_NAME}.tools.{tool}.approval_mode='approve'"));
    }
    if browser {
        // codex 默认 auto 下没有只读注解的 browser_evaluate 本来就要审批；显式写上，防默认值变化。
        out.push(flag.to_owned());
        out.push(format!(
            "mcp_servers.{SERVER_NAME}.tools.{ALWAYS_ASK}.approval_mode='prompt'"
        ));
    }
    out
}

/// 对话模式 app-server 线程的 Meowo MCP（McpAttach::TomlOverride 的 agent）：作为 thread/start、
/// thread/resume、thread/fork 的 `config`。点号键是加到用户自己的服务器上，不替换整张表；token 只进
/// 这个线程的配置，同一进程上的别的线程看不到（取自 Orca bots/bot-tools-codex.ts 的
/// codexBotToolsThreadConfig，MIT）。没有 reporter、插件不走配置覆盖时返回 None。
pub(crate) fn thread_config(provider: &str, session: McpSessionEnv<'_>) -> Option<Value> {
    let plugin = meowo_agent::by_id(provider)?;
    if !matches!(plugin.mcp_attach(), Some(meowo_agent::McpAttach::TomlOverride { .. })) {
        return None;
    }
    let reporter = crate::setup::sibling_reporter()?;
    Some(thread_config_with(&reporter, session, crate::settings::load_settings().browser_agent))
}

fn thread_config_with(reporter: &str, session: McpSessionEnv<'_>, browser: bool) -> Value {
    let key = format!("mcp_servers.{SERVER_NAME}");
    let mut config = serde_json::Map::new();
    config.insert(format!("{key}.command"), json!(reporter));
    config.insert(format!("{key}.args"), json!(server_args(browser)));
    config.insert(
        format!("{key}.env"),
        json!({
            "MEOWO_PTY_ENDPOINT": session.endpoint,
            "MEOWO_PTY_TOKEN": session.token,
            "MEOWO_PTY_PROTOCOL": session.protocol.to_string(),
        }),
    );
    // 免审批、必审批的工具和终端会话的配置覆盖参数一致（toml_mcp_args）。
    for tool in IMAGE_TOOLS {
        config.insert(format!("{key}.tools.{tool}.approval_mode"), json!("approve"));
    }
    if browser {
        config.insert(format!("{key}.tools.{ALWAYS_ASK}.approval_mode"), json!("prompt"));
    }
    Value::Object(config)
}

/// 数据目录配置文件里的服务器项。`expand_env` 见 McpAttach::DataDirJson。
fn server_entry(reporter: &str, browser: bool, expand_env: bool) -> Value {
    let mut entry = json!({ "type": "stdio", "command": reporter, "args": server_args(browser) });
    if expand_env {
        entry["env"] = json!({
            "MEOWO_PTY_ENDPOINT": "${MEOWO_PTY_ENDPOINT:-}",
            "MEOWO_PTY_TOKEN": "${MEOWO_PTY_TOKEN:-}",
            "MEOWO_PTY_PROTOCOL": "${MEOWO_PTY_PROTOCOL:-}",
        });
    }
    entry
}

/// `~/.meowo/mcp/<agent>-browser.json`，每次启动按当前 reporter 路径重写一遍。
fn config_file(agent: &str, reporter: &str, browser: bool) -> Option<String> {
    let dir = crate::setup::meowo_dir().join("mcp");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("{agent}-browser.json"));
    let body = json!({ "mcpServers": { SERVER_NAME: server_entry(reporter, browser, false) } });
    // 原子写：每次启动都重写，而 agent CLI 启动时按 --mcp-config 读它；直接 write 先截断，
    // 恰在此刻拉起的会话会读到空/半截 JSON，整组浏览器工具缺席。
    meowo_agent::fsutil::write_atomic(&path, &serde_json::to_string_pretty(&body).ok()?).ok()?;
    Some(path.to_string_lossy().into_owned())
}

/// 没有启动参数可用、只读数据目录里 MCP 配置文件的 agent（McpAttach::DataDirJson，如 kimi 2.x、antigravity）。
/// 有 reporter 就登记 `meowo` 这一项（浏览器开关只决定参数里带不带 `--no-browser`），并按插件
/// 声明写发图工具的免审批规则；文件里别的服务器、别的规则原样保留。
/// 这份文件 agent 的桌面版和外部终端里的 CLI 也会读——服务器在那些地方拿不到 Meowo 的
/// 会话令牌，工具列表是空的（见 meowo-reporter 的 mcp.rs），不会添乱。
/// 只在自动接线开着时调（dev 构建默认不碰全局配置，同 hooks）。
use meowo_agent::mcp_config::{sync_mcp_file, sync_permission_rule, sync_policy_file, McpFileSync};

pub(crate) fn sync_mcp_files() {
    let settings = crate::settings::load_settings();
    let reporter = crate::setup::sibling_reporter();
    for plugin in meowo_agent::all() {
        let Some(meowo_agent::McpAttach::DataDirJson {
            rel,
            expand_env,
            approval,
        }) = plugin.mcp_attach()
        else {
            continue;
        };
        // 默认账号 + Meowo 里建的每个账号：多账号整个换数据目录（kimi 的 KIMI_CODE_HOME），
        // 只登记默认目录的话，非默认账号启动的会话拿不到这组工具。
        let agent = plugin.id().as_str();
        let mut homes: Vec<std::path::PathBuf> = Vec::new();
        homes.extend(crate::profile::data_dir(agent, None));
        for profile in settings.profiles.get(agent).into_iter().flatten() {
            homes.extend(crate::profile::data_dir(agent, Some(&profile.id)));
        }
        homes.sort();
        homes.dedup();
        let entry = reporter
            .as_deref()
            .map(|reporter| server_entry(reporter, settings.browser_agent, expand_env));
        let mut unreadable = None;
        for home in homes.into_iter().filter(|dir| dir.is_dir()) {
            let file = home.join(rel);
            if sync_mcp_file(&file, entry.clone()) == McpFileSync::Unparsable {
                // 用户的配置文件 Meowo 读不懂（如带注释的 JSONC，serde_json 不认）：
                // 不动它，记一行运行日志，并在 Agent 描述符里给前端一个标记（设置页提示
                // 「没能接上发图工具」）。
                eprintln!(
                    "[images] {agent} 的配置文件解析失败，没有登记 Meowo 发图工具：{}",
                    file.display()
                );
                unreadable.get_or_insert_with(|| file.to_string_lossy().into_owned());
                continue;
            }
            match approval {
                Some(meowo_agent::McpApproval::PermissionRules { rel, prefix }) => {
                    sync_permission_rule(&home.join(rel), prefix, entry.is_some());
                }
                Some(meowo_agent::McpApproval::PolicyFile { rel }) => {
                    sync_policy_file(&home.join(rel), entry.is_some());
                }
                None => {}
            }
        }
        meowo_agent::mcp_config::set_unreadable(agent, unreadable);
    }
}

/// 页面里的辅助对象。每次 eval 都带上，已有就跳过。
const HELPER: &str = r##"
if (!window.__meowoAgent) window.__meowoAgent = (() => {
  let next = REF_BASE;
  // 元素编号只记在这段脚本的闭包里，不写进网页 DOM：网页看不到也改不了，不会触发它的
  // MutationObserver，iframe 和 shadow DOM 里的元素也能编号。同一个元素多次快照编号不变。
  const refs = new Map();
  const ids = new WeakMap();
  const INTERACTIVE = 'a[href],button,input,textarea,select,summary,[role=button],[role=link],[role=checkbox],[role=radio],[role=tab],[role=menuitem],[role=option],[role=switch],[role=combobox],[role=textbox],[contenteditable=""],[contenteditable=true],[onclick],[tabindex]:not([tabindex="-1"])';
  const SKIP = ['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEMPLATE', 'SVG'];
  const winOf = (el) => (el.ownerDocument && el.ownerDocument.defaultView) || window;
  const visible = (el) => {
    const rect = el.getBoundingClientRect();
    if (rect.width === 0 && rect.height === 0) return false;
    const style = winOf(el).getComputedStyle(el);
    return style.visibility !== 'hidden' && style.display !== 'none' && style.opacity !== '0';
  };
  const clean = (text, max) => {
    const s = (text || '').replace(/\s+/g, ' ').trim();
    return s.length > max ? s.slice(0, max) + '…' : s;
  };
  const refOf = (el) => {
    let ref = ids.get(el);
    if (!ref) { ref = 'e' + (next++); ids.set(el, ref); }
    refs.set(ref, new WeakRef(el));
    return ref;
  };
  const find = (ref) => {
    const held = refs.get(ref);
    const el = held && held.deref();
    if (!el || !el.isConnected) throw new Error('找不到元素 ' + ref + '，页面可能变了，先重新 browser_snapshot');
    return el;
  };
  // 从元素往上走到顶层文档：shadow root 跳到宿主，iframe 文档跳到 iframe 元素。
  const parentOf = (node) => node.parentNode instanceof ShadowRoot ? node.parentNode.host : (node.parentNode || null);
  const inside = (node, el) => { for (let n = node; n; n = parentOf(n)) if (n === el) return true; return false; };
  const roleOf = (el) => el.getAttribute('role') || (el.tagName === 'A' ? 'link' : el.tagName === 'INPUT' ? (el.type || 'text') : el.tagName.toLowerCase());
  // 下拉框的 innerText 是全部选项拼起来的，不当名字（选中项另外列出）。shadow DOM 里的按钮文字常在宿主的
  // 插槽里，自己的 innerText 是空的：再看一眼宿主。
  const nameOf = (el) => {
    const own = el.getAttribute('aria-label') || (el.tagName === 'SELECT' ? '' : el.innerText) || el.getAttribute('title') || el.getAttribute('placeholder') || el.getAttribute('alt') || (el.tagName === 'SELECT' ? '' : el.value) || '';
    const root = el.getRootNode();
    const host = !own && root instanceof ShadowRoot ? root.host : null;
    return clean(own || (host && (host.getAttribute('aria-label') || host.innerText)) || '', 80);
  };
  const describe = (el) => {
    let line = '[' + refOf(el) + '] ' + roleOf(el);
    const name = nameOf(el);
    if (name) line += ' "' + name + '"';
    if (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA') {
      if (el.type === 'checkbox' || el.type === 'radio') line += el.checked ? ' (已选)' : ' (未选)';
      else if (el.type !== 'password' && el.value) line += ' 值="' + clean(el.value, 60) + '"';
      if (el.placeholder && name !== clean(el.placeholder, 80)) line += ' 提示="' + clean(el.placeholder, 40) + '"';
    }
    if (el.tagName === 'SELECT') line += ' 选中="' + clean(el.options[el.selectedIndex] && el.options[el.selectedIndex].text, 40) + '"';
    if (el.tagName === 'A' && el.getAttribute('href')) line += ' → ' + clean(el.getAttribute('href'), 80);
    if (el.disabled) line += ' (禁用)';
    return line;
  };
  // 按渲染出来的样子走（flat tree）：有 shadow root 的走 shadow root，插槽走分配进来的节点，
  // 同源 iframe 走进它的文档；跨源 iframe 读不到，只标出来。
  const snapshot = () => {
    refs.clear();
    const lines = [];
    let size = 0;
    const LIMIT = 14000;
    const push = (line) => { if (size < LIMIT) { lines.push(line); size += line.length + 1; } };
    const frame = (el, depth) => {
      if (!visible(el)) return;
      let doc = null;
      try { doc = el.contentDocument; } catch (e) { doc = null; }
      const label = el.title || el.name ? ' "' + clean(el.title || el.name, 60) + '"' : '';
      if (doc && doc.documentElement) {
        push('[iframe' + label + ']');
        walk(doc.body || doc.documentElement, depth + 1);
        push('[iframe 结束]');
      } else {
        push('[跨源 iframe' + label + '] ' + clean(el.getAttribute('src') || '', 120) + '（里面的元素拿不到编号；需要操作就用 browser_navigate 直接打开这个地址）');
      }
    };
    const walk = (node, depth) => {
      if (size >= LIMIT || depth > 500) return;
      if (node.nodeType === 3) {
        const parent = node.parentElement;
        if (!parent || SKIP.includes(parent.tagName.toUpperCase())) return;
        const text = clean(node.textContent, 200);
        if (text && visible(parent)) push(text);
        return;
      }
      if (node.nodeType !== 1) {
        for (const child of node.childNodes) walk(child, depth + 1);
        return;
      }
      const el = node;
      const tag = el.tagName.toUpperCase();
      if (SKIP.includes(tag)) return;
      if (/^H[1-6]$/.test(tag) && visible(el)) { push('#'.repeat(+tag[1]) + ' ' + clean(el.innerText, 120)); return; }
      if (el.matches(INTERACTIVE) && visible(el)) { push(describe(el)); return; }
      if (tag === 'IFRAME' || tag === 'FRAME') { frame(el, depth); return; }
      if (tag === 'SLOT') { for (const child of el.assignedNodes({ flatten: true })) walk(child, depth + 1); return; }
      // 已注册的自定义元素没有开放的 shadow root、也没有子节点，却画出了东西：多半是封闭（closed）
      // 的 shadow DOM，里面的元素脚本拿不到。标出来，agent 才知道要换办法（让用户点、或截图看）。
      // 带 light DOM 子节点的封闭组件认不出来（脚本看不到封闭 shadow 是否存在），不标。
      if (tag.includes('-') && !el.shadowRoot && !el.firstChild && winOf(el).customElements.get(el.localName) && visible(el)) { push('[组件 ' + el.localName + ' 的内部拿不到编号（可能是封闭的 shadow DOM）]'); return; }
      for (const child of (el.shadowRoot || el).childNodes) walk(child, depth + 1);
    };
    walk(document.body || document.documentElement, 0);
    const head = '页面：' + document.title + '\n网址：' + location.href + '\n';
    const text = head + '\n' + lines.join('\n') + (size >= LIMIT ? '\n…（内容太长，后面省略了；可以先滚动或用 browser_evaluate 读取具体部分）' : '');
    return { text, next };
  };
  // 滚到元素、量落点：和 agent 鼠标同一个位置（宽元素取靠左 40px 处，不在一整行的正中间点）。
  // x/y 是顶层视口坐标（iframe 里的元素加上每层 iframe 内容区的偏移），真实输入和鼠标都用它；
  // local 是元素所在文档里的坐标，合成事件用它。
  const center = (el) => {
    // 网页开了平滑滚动（scroll-behavior: smooth，Bootstrap 5 默认开）时，滚动要近一秒才到位，
    // 这时量的是半路上的位置，真实点击会点空（做空审查实测）。强制瞬间滚到位。
    el.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
    const r = el.getBoundingClientRect();
    // 落点取元素露在视口里的那部分：比视口还宽的元素（窄面板里桌面网站整行宽的链接）居中后左缘
    // 在视口外，按左缘算会点到外面（做空审查）。宽元素仍取靠左 40px 处，不点一整行的正中间。
    const W = winOf(el);
    const clamp = (v, lo, hi) => Math.min(Math.max(v, lo), hi);
    const lx = Math.round(clamp(r.left + Math.min(r.width / 2, 40), Math.max(r.left, 0) + 1, Math.min(r.right, W.innerWidth) - 1));
    const ly = Math.round(clamp(r.top + r.height / 2, Math.max(r.top, 0) + 1, Math.min(r.bottom, W.innerHeight) - 1));
    let x = lx;
    let y = ly;
    let win = winOf(el);
    while (win !== window && win.frameElement) {
      const f = win.frameElement;
      const fr = f.getBoundingClientRect();
      const cs = winOf(f).getComputedStyle(f);
      x += fr.left + parseFloat(cs.borderLeftWidth) + parseFloat(cs.paddingLeft);
      y += fr.top + parseFloat(cs.borderTopWidth) + parseFloat(cs.paddingTop);
      win = winOf(f);
    }
    return { x: Math.round(x), y: Math.round(y), local: { clientX: lx, clientY: ly, bubbles: true, cancelable: true, composed: true, view: winOf(el) } };
  };
  // 落点上实际是谁：被弹窗、遮罩挡住时，真人点下去点到的是挡着的那个，结果里要说清楚。
  const coveredBy = (el, at) => {
    const root = el.getRootNode();
    const hit = (root.elementFromPoint ? root : el.ownerDocument).elementFromPoint(at.local.clientX, at.local.clientY);
    return !hit || inside(hit, el) || inside(el, hit) ? null : clean(roleOf(hit) + ' ' + nameOf(hit), 60);
  };
  // ── agent 在页面上的样子：一圈呼吸的内光晕 + 带名字的鼠标。画在一个封闭 shadow root 里，
  // 网页样式碰不到它，它也不接收点击；截图前整个藏起来，不进 agent 自己的截图。──
  const CURSOR_ID = '__meowo_agent_cursor';
  const CURSOR_MOVE_MS = 420;
  const ACCENT = '#17b58a';
  let cursorRoot = null;
  // 四边向内淡出的遮罩：左右和底边宽 side，顶边 top（顶上多是导航栏，收窄些）。
  const band = (side, top) => ['right', 'left', 'bottom', 'top']
    .map((dir) => 'linear-gradient(to ' + dir + ',#000,transparent ' + (dir === 'bottom' ? top : side) + 'px)').join(',');
  let agentLabel = '';
  let agentTemplate = '';
  const cursor = () => {
    let host = document.getElementById(CURSOR_ID);
    if (host && cursorRoot) return { host, root: cursorRoot, fresh: false };
    if (host) host.remove();
    host = document.createElement('div');
    host.id = CURSOR_ID;
    host.setAttribute('style', 'all: initial; position: fixed; inset: 0 auto auto 0; width: 0; height: 0; z-index: 2147483647; pointer-events: none;');
    cursorRoot = host.attachShadow({ mode: 'closed' });
    cursorRoot.innerHTML = '<style>'
      // 光效整层 .g：边缘光 + 四边点阵 + 沿边绕行的流光（用户嫌只有一圈绿太单调，要圆点之类的修饰，
      // 2026-12-09 三版对比后定「点阵流光」，又嫌圆点太亮调暗了一档）。点阵和流光都只在边缘几十像素的带里，不往网页内容上铺色。
      + '.g{position:fixed;inset:0;pointer-events:none;opacity:0;transition:opacity .3s}'
      + '.g.on{opacity:1}'
      + '.g:not(.on) *{animation-play-state:paused}'
      + '.g>*{position:absolute;inset:0;overflow:hidden}'
      // 四条边各一道渐变（同 ego lite 的边缘光）：大半径的内阴影在 Chromium 里会画出一圈圆角矩形的色带。
      + '.e{box-shadow:inset 0 0 0 1px ' + ACCENT + '55;animation:b 2.4s ease-in-out infinite;'
      + 'background:linear-gradient(to right,' + ACCENT + '33,transparent 88px),linear-gradient(to left,' + ACCENT + '33,transparent 88px),'
      + 'linear-gradient(to bottom,' + ACCENT + '2b,transparent 64px),linear-gradient(to top,' + ACCENT + '33,transparent 88px)}'
      + '@keyframes b{50%{opacity:.72}}'
      // 边带遮罩：四边各一道由实到透明的渐变，叠起来就是一圈向内淡出的框。
      + '.m1,.m2{-webkit-mask-image:var(--m);mask-image:var(--m)}'
      + '.m1{--m:' + band(56, 44) + '}.m2{--m:' + band(100, 80) + '}'
      + '.d{background:radial-gradient(circle,' + ACCENT + ' 0 1px,transparent 1.5px) 0 0/14px 14px}'
      + '.d1{opacity:.22}.d2{background-position:7px 7px;animation:t 3.2s ease-in-out infinite}'
      + '@keyframes t{0%,100%{opacity:0}50%{opacity:.45}}'
      // 流光：一团柔光沿视口四边匀速走一圈（offset-path），经过处边缘光和点阵变亮。原先是大扇形绕中心
      // 转，长边中间快、四角慢，前沿还是硬边，用户嫌「旋转的那个太突兀」（2026-12-09）。
      + '.s{position:absolute;left:0;top:0;width:300px;height:300px;offset-path:inset(0);offset-rotate:0deg;animation:s 10s linear infinite;'
      + 'background:radial-gradient(closest-side,' + ACCENT + '55,' + ACCENT + '22 55%,transparent)}'
      + '.s.p{background:radial-gradient(closest-side,' + ACCENT + '99,' + ACCENT + '4d 45%,transparent)}'
      // 点阵遮罩挂在不动的外层：亮点和 .d 的点阵对齐，光斑走动时点不会跟着滑。
      + '.k{position:absolute;inset:0;-webkit-mask:radial-gradient(circle,#000 0 1.5px,transparent 2px) 0 0/14px 14px;mask:radial-gradient(circle,#000 0 1.5px,transparent 2px) 0 0/14px 14px}'
      + '@keyframes s{to{offset-distance:100%}}'
      + '.c{position:fixed;left:0;top:0;transform:translate(-100px,-100px);transition:transform ' + CURSOR_MOVE_MS + 'ms cubic-bezier(.22,.9,.3,1),opacity .25s;opacity:0;will-change:transform;}'
      + '.c.on{opacity:1}'
      + '.c svg{display:block;filter:drop-shadow(0 1px 2px rgba(0,0,0,.35))}'
      + '.tag{position:absolute;left:18px;top:20px;display:flex;align-items:center;gap:6px;max-width:260px;padding:3px 9px 3px 8px;border-radius:8px;background:#fff;color:#1d1f24;font:500 12px/1.45 system-ui,-apple-system,"Segoe UI",sans-serif;white-space:nowrap;box-shadow:0 2px 8px rgba(0,0,0,.16),0 0 0 1px rgba(0,0,0,.06)}'
      + '.tag:before{content:"";flex:none;width:6px;height:6px;border-radius:50%;background:' + ACCENT + '}'
      + '.tag span{overflow:hidden;text-overflow:ellipsis}'
      + '.tag:empty,.tag.none{display:none}'
      + '.r{position:fixed;left:0;top:0;width:28px;height:28px;margin:-14px 0 0 -14px;border-radius:50%;border:2px solid ' + ACCENT + ';opacity:.9;animation:r .5s ease-out forwards}'
      + '@keyframes r{from{transform:var(--at) scale(.3);opacity:.9}to{transform:var(--at) scale(1.6);opacity:0}}'
      + '@media (prefers-reduced-motion: reduce){.g *{animation:none!important}.s{display:none}.c{transition:opacity .25s}}'
      + '</style><div class="g"><div class="e"></div><div class="d d1 m1"></div><div class="d d2 m1"></div>'
      + '<div class="m2"><div class="s"></div></div><div class="m1"><div class="k"><div class="s p"></div></div></div></div><div class="c"><svg width="22" height="24" viewBox="0 0 22 24"><path d="M2 2l7.5 19 2.6-7.4L19.5 11z" fill="#1d1f24" stroke="#fff" stroke-width="1.6" stroke-linejoin="round"/></svg><span class="tag"><span></span></span></div>';
    setTag(cursorRoot, agentLabel);
    // 挂在 <html> 而不是 <body>：body 带 transform 时 fixed 会相对 body 定位、跟着页面滚走。
    document.documentElement.appendChild(host);
    return { host, root: cursorRoot, fresh: true };
  };
  // 鼠标标签：白底小签，前面一个强调色圆点，写眼下这一步。没有字就不显示。
  function setTag(root, text) {
    const tag = root.querySelector('.tag');
    tag.querySelector('span').textContent = text;
    tag.classList.toggle('none', !text);
  }
  // agent 开始操作：亮起光晕，鼠标标签写这一步；template 里的 {} 等 point 量到元素名再填。
  const presence = (text, template) => {
    agentLabel = text || '';
    agentTemplate = template || '';
    const { root } = cursor();
    setTag(root, agentLabel);
    root.querySelector('.g').classList.add('on');
    return 'on';
  };
  // 截图前藏起整层（光晕和鼠标都不进截图），截完放回。
  const overlay = (show) => {
    const host = document.getElementById(CURSOR_ID);
    if (host) host.style.display = show ? 'block' : 'none';
    return show;
  };
  const moveCursor = (x, y, animate) => {
    const { root } = cursor();
    const c = root.querySelector('.c');
    if (!animate) c.style.transition = 'none';
    c.style.transform = 'translate(' + x + 'px,' + y + 'px)';
    c.classList.add('on');
    if (!animate) { c.getBoundingClientRect(); c.style.transition = ''; }
  };
  // 新页面上先把鼠标放回上次的位置（不带动画），再从那里移到目标。
  const place = (x, y) => { if (cursor().fresh) moveCursor(x, y, false); };
  const point = (ref) => {
    const el = find(ref);
    const at = center(el);
    moveCursor(at.x, at.y, true);
    const label = clean(nameOf(el), 40) || roleOf(el);
    if (agentTemplate) {
      agentLabel = agentTemplate.split('{}').join(label);
      setTag(cursor().root, agentLabel);
    }
    return { x: at.x, y: at.y, label };
  };
  const ripple = (x, y) => {
    const { root } = cursor();
    const dot = document.createElement('div');
    dot.className = 'r';
    dot.style.setProperty('--at', 'translate(' + x + 'px,' + y + 'px)');
    root.appendChild(dot);
    setTimeout(() => dot.remove(), 600);
  };
  const hideCursor = () => {
    if (document.getElementById(CURSOR_ID) && cursorRoot) {
      cursorRoot.querySelector('.c').classList.remove('on');
      cursorRoot.querySelector('.g').classList.remove('on');
    }
    return 'hidden';
  };
  // 真实输入（CDP）前的准备：滚到元素、量顶层坐标、看落点有没有被挡住。点击由宿主发出。
  const aim = (ref) => {
    const el = find(ref);
    const at = center(el);
    if (at.x < 0 || at.y < 0 || at.x > innerWidth || at.y > innerHeight) throw new Error(ref + ' 滚动后仍不在可见区域里，点不到');
    ripple(at.x, at.y);
    return { x: at.x, y: at.y, desc: describe(el), covered: coveredBy(el, at) };
  };
  // 真实输入打字前：聚焦输入框（宿主随后全选、整段插入，等于替换原有内容）。
  const focusField = (ref) => {
    const el = find(ref);
    center(el);
    if (!(el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.isContentEditable)) throw new Error(ref + ' 不是输入框');
    el.focus();
    const active = (el.getRootNode().activeElement || el.ownerDocument.activeElement);
    return { focused: active === el, form: !!el.form, value: fieldValue(ref) };
  };
  const click = (ref) => {
    const el = find(ref);
    const at = center(el);
    ripple(at.x, at.y);
    const W = winOf(el);
    for (const type of ['pointerover', 'pointerdown', 'mousedown', 'pointerup', 'mouseup']) {
      el.dispatchEvent(new (type.startsWith('pointer') ? W.PointerEvent : W.MouseEvent)(type, at.local));
    }
    if (typeof el.focus === 'function') el.focus();
    el.click();
    return '已点击 ' + describe(el);
  };
  const setValue = (el, value) => {
    const W = winOf(el);
    const proto = el.tagName === 'TEXTAREA' ? W.HTMLTextAreaElement.prototype : W.HTMLInputElement.prototype;
    const setter = Object.getOwnPropertyDescriptor(proto, 'value').set;
    setter.call(el, value);
    el.dispatchEvent(new W.Event('input', { bubbles: true, composed: true }));
    el.dispatchEvent(new W.Event('change', { bubbles: true }));
  };
  const submitFrom = (el) => {
    if (el.form) { el.form.requestSubmit ? el.form.requestSubmit() : el.form.submit(); return; }
    for (const type of ['keydown', 'keypress', 'keyup']) el.dispatchEvent(new (winOf(el).KeyboardEvent)(type, { key: 'Enter', code: 'Enter', keyCode: 13, which: 13, bubbles: true, composed: true }));
  };
  const type = (ref, text, submit) => {
    const el = find(ref);
    center(el);
    el.focus();
    if (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA') setValue(el, text);
    else if (el.isContentEditable) {
      el.textContent = '';
      el.ownerDocument.execCommand('insertText', false, text);
      el.dispatchEvent(new (winOf(el).Event)('input', { bubbles: true, composed: true }));
    } else throw new Error(ref + ' 不是输入框');
    if (submit) submitFrom(el);
    return '已输入到 ' + ref + (submit ? '，并提交' : '');
  };
  const select = (ref, value) => {
    const el = find(ref);
    if (el.tagName !== 'SELECT') throw new Error(ref + ' 不是下拉框');
    const option = Array.from(el.options).find((o) => o.value === value || o.text.trim() === value);
    if (!option) throw new Error('下拉框里没有「' + value + '」');
    el.value = option.value;
    el.dispatchEvent(new (winOf(el).Event)('input', { bubbles: true }));
    el.dispatchEvent(new (winOf(el).Event)('change', { bubbles: true }));
    return '已选择「' + option.text.trim() + '」';
  };
  // 焦点可能在 iframe 或 shadow DOM 里：一路往下找到真正有焦点的元素。
  const focused = () => {
    let el = document.activeElement || document.body;
    for (;;) {
      if (el && el.shadowRoot && el.shadowRoot.activeElement) { el = el.shadowRoot.activeElement; continue; }
      let doc = null;
      try { doc = (el.tagName === 'IFRAME' || el.tagName === 'FRAME') ? el.contentDocument : null; } catch (e) { doc = null; }
      if (doc && doc.activeElement) { el = doc.activeElement; continue; }
      return el;
    }
  };
  const press = (key) => {
    const el = focused();
    const init = { key, code: key.length === 1 ? 'Key' + key.toUpperCase() : key, bubbles: true, cancelable: true, composed: true };
    for (const t of ['keydown', 'keypress', 'keyup']) el.dispatchEvent(new (winOf(el).KeyboardEvent)(t, init));
    if (key === 'Enter' && el.form) el.form.requestSubmit ? el.form.requestSubmit() : el.form.submit();
    return '已按下 ' + key;
  };
  const scrollTo = (ref) => { center(find(ref)); return '已滚动到 ' + ref; };
  // 真实输入后核对：输入框的值，可编辑区的文字；别的元素给 null（核对不了）。
  const isFocused = (ref) => { const el = find(ref); return (el.getRootNode().activeElement || el.ownerDocument.activeElement) === el; };
  const fieldValue = (ref) => {
    const el = find(ref);
    if (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA') return el.value;
    return el.isContentEditable ? el.innerText.replace(/\n$/, '') : null;
  };
  return { snapshot, click, type, select, press, scrollTo, place, point, hideCursor, presence, overlay, aim, focusField, fieldValue, isFocused };
})();
"##;

#[cfg(test)]
mod tests {
    use super::*;

    fn params(calls: &[(&'static str, Value)]) -> Vec<Value> {
        calls.iter().map(|(_, p)| p.clone()).collect()
    }

    /// #304：macOS 上跳转刚发出时旧文档还是 complete，记号还在就不能算到。
    #[test]
    fn next_document_waits_until_the_old_document_is_gone() {
        let mark = || Some("1-0".to_string());
        let zero = Duration::ZERO;
        let target = tauri::Url::parse("http://127.0.0.1:9/").unwrap();
        let nav = NextDocument::Navigate {
            mark: mark(),
            target: &target,
        };
        assert!(!reached(
            &nav,
            Some("1-0"),
            "http://127.0.0.1:9/blank",
            zero
        ));
        // 同网址不带片段会重新加载：旧文档网址对上了也不算。
        assert!(!reached(&nav, Some("1-0"), "http://127.0.0.1:9/", zero));
        assert!(reached(&nav, None, "http://127.0.0.1:9/", zero));

        let hash = tauri::Url::parse("http://127.0.0.1:9/#a").unwrap();
        let nav = NextDocument::Navigate {
            mark: mark(),
            target: &hash,
        };
        assert!(reached(&nav, Some("1-0"), "http://127.0.0.1:9/#a", zero));
        assert!(!reached(&nav, Some("1-0"), "http://127.0.0.1:9/", zero));

        let reload = NextDocument::Reload { mark: mark() };
        assert!(!reached(
            &reload,
            Some("1-0"),
            "http://127.0.0.1:9/",
            LOAD_TIMEOUT
        ));
        assert!(reached(&reload, None, "http://127.0.0.1:9/", zero));

        let history = NextDocument::History { mark: mark() };
        assert!(!reached(&history, Some("1-0"), "x", zero));
        assert!(reached(&history, Some("1-0"), "x", HISTORY_GRACE));
        // 后退到 bfcache 里的旧文档：记号是更早打的，也算换了。
        assert!(reached(&history, Some("1-older"), "x", zero));

        // 打记号失败（页面没响应）时退回只看加载状态。
        assert!(reached(
            &NextDocument::Reload { mark: None },
            Some("1-0"),
            "x",
            zero
        ));
    }

    #[test]
    fn key_events_map_named_keys_chars_and_combos() {
        let enter = params(&key_events("Enter").unwrap());
        assert_eq!(enter[0]["type"], "keyDown");
        assert_eq!(enter[0]["windowsVirtualKeyCode"], 13);
        assert_eq!(enter[0]["text"], "\r");
        assert_eq!(enter[1]["type"], "keyUp");

        let arrow = params(&key_events("ArrowDown").unwrap());
        assert_eq!(arrow[0]["type"], "rawKeyDown");
        assert!(arrow[0].get("text").is_none());

        let a = params(&key_events("a").unwrap());
        assert_eq!(
            (a[0]["code"].clone(), a[0]["text"].clone()),
            (json!("KeyA"), json!("a"))
        );

        // 组合键不打出字符；修饰键按 CDP 的位掩码叠加。
        let select_all = params(&key_events("Control+a").unwrap());
        assert_eq!(select_all[0]["modifiers"], 2);
        assert!(select_all[0].get("text").is_none());
        assert_eq!(
            params(&key_events("Control+Shift+Z").unwrap())[0]["modifiers"],
            10
        );
        assert_eq!(params(&key_events("Shift+A").unwrap())[0]["text"], "A");
        assert_eq!(params(&key_events("Control++").unwrap())[0]["key"], "+");
        assert_eq!(
            params(&key_events("F5").unwrap())[0]["windowsVirtualKeyCode"],
            116
        );

        // 认不出的交给脚本模拟。
        assert!(key_events("Hyper+a").is_none());
        assert!(key_events("MediaPlay").is_none());
        assert!(key_events("F13").is_none());
    }

    #[test]
    fn action_of_describes_each_tool() {
        let nav = action_of("browser_navigate", &json!({ "url": "https://example.com" })).unwrap();
        assert_eq!(
            (nav.kind, nav.target.as_deref()),
            ("navigate", Some("https://example.com"))
        );
        // 要点元素的几步先不带目标，point 量到元素后再补名字。
        assert_eq!(
            action_of("browser_click", &json!({ "ref": "e3" }))
                .unwrap()
                .target,
            None
        );
        assert_eq!(
            action_of("browser_press", &json!({ "key": "Enter" }))
                .unwrap()
                .target
                .as_deref(),
            Some("Enter")
        );
        assert_eq!(
            action_of("browser_screenshot", &json!({})).unwrap().kind,
            "read"
        );
        assert!(action_of("browser_close", &json!({})).is_none());
    }

    #[test]
    fn toml_mcp_binding_is_explicit_and_different_for_each_session() {
        let binding = |token| McpSessionEnv {
            endpoint: "127.0.0.1:1234",
            token,
            protocol: 2,
        };
        let first = toml_mcp_args(
            "-c",
            "C:/O'Neil/reporter.exe",
            Some(binding("first-'quoted")),
            true,
        );
        let second = toml_mcp_args("-c", "C:/O'Neil/reporter.exe", Some(binding("second")), true);
        let config = first
            .chunks_exact(2)
            .map(|pair| pair[1].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let doc: toml_edit::DocumentMut = config.parse().unwrap();
        assert_eq!(
            doc["mcp_servers"][SERVER_NAME]["command"].as_str(),
            Some("C:/O'Neil/reporter.exe")
        );
        assert_eq!(
            doc["mcp_servers"][SERVER_NAME]["env"]["MEOWO_PTY_TOKEN"].as_str(),
            Some("first-'quoted")
        );
        assert_eq!(
            doc["mcp_servers"][SERVER_NAME]["env"]["MEOWO_PTY_PROTOCOL"].as_str(),
            Some("2")
        );
        // 发图免审批、browser_evaluate 显式要审批（codex 0.169 逐工具 approval_mode）。
        let tools = &doc["mcp_servers"][SERVER_NAME]["tools"];
        assert_eq!(tools["send_image"]["approval_mode"].as_str(), Some("approve"));
        assert_eq!(tools["browser_evaluate"]["approval_mode"].as_str(), Some("prompt"));
        assert_eq!(
            doc["mcp_servers"][SERVER_NAME]["args"].as_array().unwrap().len(),
            1
        );
        let env_of = |args: &[String]| {
            args.iter()
                .find(|a| a.starts_with("mcp_servers.meowo.env="))
                .cloned()
        };
        assert_ne!(env_of(&first), env_of(&second));
        assert!(toml_mcp_args("-c", "reporter.exe", None, true).is_empty());
        // 对话模式的线程配置：同样的服务器、env 和审批规则，点号键（不替换用户自己的 mcp_servers 表）
        let cfg = thread_config_with("C:/m/reporter.exe", binding("chat"), true);
        assert_eq!(cfg["mcp_servers.meowo.command"], "C:/m/reporter.exe");
        assert_eq!(cfg["mcp_servers.meowo.env"]["MEOWO_PTY_TOKEN"], "chat");
        assert!(cfg["mcp_servers.meowo.args"].is_array());
        for tool in IMAGE_TOOLS {
            assert_eq!(cfg[format!("mcp_servers.meowo.tools.{tool}.approval_mode")], "approve");
        }
        assert_eq!(cfg[format!("mcp_servers.meowo.tools.{ALWAYS_ASK}.approval_mode")], "prompt");
        assert!(thread_config_with("r.exe", binding("t"), false).get(format!("mcp_servers.meowo.tools.{ALWAYS_ASK}.approval_mode")).is_none());
        // 浏览器开关关掉：服务器带 --no-browser，只剩发图的免审批。
        let off = toml_mcp_args("-c", "r.exe", Some(binding("t")), false);
        let off_doc: toml_edit::DocumentMut = off
            .chunks_exact(2)
            .map(|pair| pair[1].as_str())
            .collect::<Vec<_>>()
            .join("\n")
            .parse()
            .unwrap();
        let args: Vec<&str> = off_doc["mcp_servers"][SERVER_NAME]["args"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        assert_eq!(args, vec!["mcp", "--no-browser"]);
        assert!(off_doc["mcp_servers"][SERVER_NAME]["tools"].get("browser_evaluate").is_none());
    }

    /// claude 的免审批清单：发图始终在；浏览器开关关掉时只剩它。
    #[test]
    fn send_image_is_always_auto_allowed() {
        assert_eq!(auto_allowed(false), vec!["send_image", "compare_images", "offer_choices", "send_file", "notify_user", "ask_form", "show_html", "show_copyable"]);
        let on = auto_allowed(true);
        assert!(on.contains(&"send_image") && on.contains(&"browser_click"));
        assert!(!on.contains(&"browser_evaluate"));
    }

    /// opencode 的内联配置：与中转已有的 OPENCODE_CONFIG_CONTENT 合并，不冲掉它的 provider；
    /// send_image 放行、browser_evaluate 要问；用户写坏的配置不碰。
    #[test]
    fn opencode_inline_config_merges_with_relay() {
        let relay = r#"{"provider":{"relay":{"npm":"x"}},"model":"relay/m","permission":{"*":"ask"}}"#;
        let merged: Value =
            serde_json::from_str(&inline_config(Some(relay), "C:/m/meowo-reporter.exe", true).unwrap())
                .unwrap();
        assert_eq!(merged["model"], "relay/m");
        assert_eq!(merged["provider"]["relay"]["npm"], "x");
        assert_eq!(
            merged["mcp"]["meowo"],
            json!({ "type": "local", "command": ["C:/m/meowo-reporter.exe", "mcp"], "enabled": true })
        );
        assert_eq!(merged["permission"]["*"], "ask");
        assert_eq!(merged["permission"]["meowo_send_image"], "allow");
        assert_eq!(merged["permission"]["meowo_browser_evaluate"], "ask");
        // 后写的规则胜出：meowo_send_image 必须排在用户的 "*" 之后。
        let keys: Vec<&String> = merged["permission"].as_object().unwrap().keys().collect();
        assert_eq!(keys.first().map(|k| k.as_str()), Some("*"));
        let fresh: Value =
            serde_json::from_str(&inline_config(None, "r.exe", false).unwrap()).unwrap();
        assert_eq!(fresh["mcp"]["meowo"]["command"], json!(["r.exe", "mcp", "--no-browser"]));
        assert!(inline_config(Some("{broken"), "r.exe", true).is_none());
        // permission 是全局字符串时保持原样。
        let global: Value =
            serde_json::from_str(&inline_config(Some(r#"{"permission":"ask"}"#), "r.exe", true).unwrap())
                .unwrap();
        assert_eq!(global["permission"], "ask");
    }

    /// `expand_env` 的服务器项显式引用 MEOWO_PTY_*（给会删掉继承环境里名字含 TOKEN 的变量的 CLI，
    /// 最初是已移除的 gemini 插件）；令牌本身不落盘。策略文件只放行 Meowo 的展示类工具。两者都是
    /// 通用能力，现役插件都不声明。
    #[test]
    fn expand_env_entry_and_policy_file_body() {
        let entry = server_entry("C:/m/meowo-reporter.exe", true, true);
        assert_eq!(entry["env"]["MEOWO_PTY_TOKEN"], "${MEOWO_PTY_TOKEN:-}");
        assert_eq!(entry["args"], json!(["mcp"]));
        assert!(server_entry("r", true, false).get("env").is_none());
        let body = meowo_agent::mcp_config::policy_body();
        let doc: toml_edit::DocumentMut = body.parse().unwrap();
        let rule = &doc["rule"].as_array_of_tables().unwrap().get(0).unwrap();
        assert_eq!(rule["mcpName"].as_str(), Some("meowo"));
        assert_eq!(rule["toolName"].as_str(), Some("send_image"));
        assert_eq!(rule["decision"].as_str(), Some("allow"));
        let rules = doc["rule"].as_array_of_tables().unwrap();
        assert_eq!(rules.len(), 8);
        assert_eq!(rules.get(1).unwrap()["toolName"].as_str(), Some("compare_images"));
        assert_eq!(rules.get(2).unwrap()["toolName"].as_str(), Some("offer_choices"));
        assert_eq!(rules.get(3).unwrap()["toolName"].as_str(), Some("send_file"));
        assert_eq!(rules.get(4).unwrap()["toolName"].as_str(), Some("notify_user"));
        assert_eq!(rules.get(5).unwrap()["toolName"].as_str(), Some("ask_form"));
        assert_eq!(rules.get(6).unwrap()["toolName"].as_str(), Some("show_html"));
        assert_eq!(rules.get(7).unwrap()["toolName"].as_str(), Some("show_copyable"));
        // 只放行发图、对照、方案卡、交文件、提醒、表单、视图卡、可复制卡，没有服务器级 trust 或通配。
        assert!(!body.contains("browser") && !body.contains('*'));
    }

    /// 深度档每家都有 MCP 接法，且宿主不按名字分支：每家插件声明的 McpAttach 都能落到上面某条路径。
    /// 基础档与 Claude 兼容家族照 Orca 只给托管终端和状态，不接 MCP。
    #[test]
    fn every_agent_declares_an_mcp_attach() {
        for plugin in meowo_agent::registry::deep() {
            // 只接了对话界面的两家（ACP 的 session/new 带空 mcpServers）没有 MCP 接法的取证，不声明。
            if meowo_agent::registry::CHAT_ONLY_DEEP.contains(&plugin.id().as_str()) {
                assert!(plugin.mcp_attach().is_none(), "{}", plugin.id().as_str());
                continue;
            }
            assert!(plugin.mcp_attach().is_some(), "{} 没有声明 mcp_attach", plugin.id().as_str());
        }
    }

    /// kimi config.toml：加放行 send_image、compare_images 的规则，用户与 Lead 的规则原样保留；
    /// 重复同步不重复加；关掉时只摘自己的那条；文件不存在不新建。
    #[test]
    fn kimi_permission_rule_is_added_once_and_removed_cleanly() {
        let dir = std::env::temp_dir().join(format!("meowo-kimi-rule-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        sync_permission_rule(&path, "mcp__", true);
        assert!(!path.exists(), "没有 config.toml 时不凭空新建");
        let original = "default_model = 'keep'\n\n[[permission.rules]]\ndecision = 'deny'\npattern = 'Bash(rm *)'\n";
        std::fs::write(&path, original).unwrap();
        sync_permission_rule(&path, "mcp__", true);
        sync_permission_rule(&path, "mcp__", true);
        let text = std::fs::read_to_string(&path).unwrap();
        let doc: toml_edit::DocumentMut = text.parse().unwrap();
        let rules = doc["permission"]["rules"].as_array_of_tables().unwrap();
        assert_eq!(rules.len(), 9, "{text}");
        assert_eq!(rules.get(0).unwrap()["pattern"].as_str(), Some("Bash(rm *)"));
        assert_eq!(rules.get(1).unwrap()["pattern"].as_str(), Some("mcp__meowo__send_image"));
        assert_eq!(rules.get(2).unwrap()["pattern"].as_str(), Some("mcp__meowo__compare_images"));
        assert_eq!(rules.get(3).unwrap()["pattern"].as_str(), Some("mcp__meowo__offer_choices"));
        assert_eq!(rules.get(4).unwrap()["pattern"].as_str(), Some("mcp__meowo__send_file"));
        assert_eq!(rules.get(5).unwrap()["pattern"].as_str(), Some("mcp__meowo__notify_user"));
        assert_eq!(rules.get(6).unwrap()["pattern"].as_str(), Some("mcp__meowo__ask_form"));
        assert_eq!(rules.get(7).unwrap()["pattern"].as_str(), Some("mcp__meowo__show_html"));
        assert_eq!(rules.get(8).unwrap()["pattern"].as_str(), Some("mcp__meowo__show_copyable"));
        assert_eq!(rules.get(1).unwrap()["decision"].as_str(), Some("allow"));
        // 旧版本只放行了发图：升级后再同步要补上对照、方案卡、交文件、提醒、表单、视图卡、可复制卡，且不留重复。
        let mut old_doc: toml_edit::DocumentMut = text.parse().unwrap();
        for at in [8, 7, 6, 5, 4, 3, 2] {
            old_doc["permission"]["rules"].as_array_of_tables_mut().unwrap().remove(at);
        }
        std::fs::write(&path, old_doc.to_string()).unwrap();
        sync_permission_rule(&path, "mcp__", true);
        let upgraded: toml_edit::DocumentMut = std::fs::read_to_string(&path).unwrap().parse().unwrap();
        assert_eq!(upgraded["permission"]["rules"].as_array_of_tables().unwrap().len(), 9);
        assert_eq!(doc["default_model"].as_str(), Some("keep"));
        sync_permission_rule(&path, "mcp__", false);
        let doc: toml_edit::DocumentMut = std::fs::read_to_string(&path).unwrap().parse().unwrap();
        assert_eq!(doc["permission"]["rules"].as_array_of_tables().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn snapshot_tells_the_agent_when_the_page_waits_for_the_user() {
        use browser_pane::BrowserPermission;
        let ask = BrowserPermission::new("downloads", "https://httpbin.org/html");
        let note = permission_note(Some(&ask), None);
        assert!(note.contains("httpbin.org 想要下载多个文件"), "{note}");
        assert!(note.contains("请告诉用户"), "{note}");
        // 在等答复优先于「已阻止」。
        assert_eq!(permission_note(Some(&ask), Some(&ask)), note);
        let blocked = permission_note(None, Some(&ask));
        assert!(
            blocked.contains("已阻止") && blocked.contains("刷新"),
            "{blocked}"
        );
        assert!(note.ends_with("\n\n") && blocked.ends_with("\n\n"));
        assert_eq!(permission_note(None, None), "");
    }

    #[test]
    fn decode_unwraps_both_layers() {
        let page =
            serde_json::to_string(&json!({ "ok": true, "value": "hi" }).to_string()).unwrap();
        assert_eq!(decode(&page).unwrap(), json!("hi"));
        let failed =
            serde_json::to_string(&json!({ "ok": false, "error": "找不到元素 e9" }).to_string())
                .unwrap();
        assert_eq!(decode(&failed).unwrap_err(), "找不到元素 e9");
        assert!(decode("not json").is_err());
    }

    #[test]
    fn element_refs_must_be_plain() {
        assert_eq!(ref_arg(&json!({ "ref": "e12" })).unwrap(), "e12");
        assert!(ref_arg(&json!({ "ref": "e1\"]; alert(1); //" })).is_err());
        assert!(ref_arg(&json!({})).is_err());
    }

    /// kimi 的 mcp.json：有 reporter 就加 meowo 一项、没有就摘掉，别的服务器原样保留；
    /// 用户手写坏了的文件不碰。
    #[test]
    fn kimi_mcp_entry_is_merged_and_removed_without_touching_others() {
        let dir = std::env::temp_dir().join(format!("meowo-kimi-mcp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("mcp.json");
        std::fs::write(
            &path,
            r#"{"mcpServers":{"other":{"command":"x"}},"keep":1}"#,
        )
        .unwrap();
        let read = || serde_json::from_slice::<Value>(&std::fs::read(&path).unwrap()).unwrap();
        sync_mcp_file(&dir.join("mcp.json"), Some(server_entry("C:/m/meowo-reporter.exe", true, false)));
        let root = read();
        assert_eq!(root["mcpServers"]["meowo"]["args"], json!(["mcp"]));
        assert_eq!(root["mcpServers"]["other"]["command"], "x");
        assert_eq!(root["keep"], 1);
        sync_mcp_file(&dir.join("mcp.json"), None);
        let root = read();
        assert!(root["mcpServers"].get("meowo").is_none());
        assert_eq!(root["mcpServers"]["other"]["command"], "x");
        std::fs::write(&path, "{broken").unwrap();
        sync_mcp_file(&dir.join("mcp.json"), Some(server_entry("C:/m/meowo-reporter.exe", true, false)));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{broken");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 读取失败不等于「文件不存在」：权限/锁/路径是目录之类的错误下绝不写，
    /// 否则会用只剩 meowo 一项的 mcpServers 冲掉用户配置。这里用「目标路径是个目录」
    /// 构造非 NotFound 的读取错误（Windows 上是拒绝访问，Unix 上是 EISDIR）。
    #[test]
    fn mcp_file_read_error_other_than_not_found_writes_nothing() {
        let dir = std::env::temp_dir().join(format!("meowo-mcp-readerr-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let target = dir.join("mcp.json");
        std::fs::create_dir_all(&target).unwrap();
        sync_mcp_file(&target, Some(server_entry("C:/m/meowo-reporter.exe", true, false)));
        assert!(target.is_dir(), "目录被替换了");
        let siblings: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(
            siblings,
            vec![std::ffi::OsString::from("mcp.json")],
            "不该落任何临时/新文件"
        );
        assert_eq!(
            std::fs::read_dir(&target).unwrap().count(),
            0,
            "目录内容被改动"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// NotFound 才当空文件：要登记时新建出只含 meowo 一项的配置；要摘掉时不凭空造文件。
    #[test]
    fn mcp_file_missing_is_created_only_when_enabled() {
        let dir = std::env::temp_dir().join(format!("meowo-mcp-missing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("mcp.json");
        sync_mcp_file(&path, None);
        assert!(!path.exists());
        sync_mcp_file(&path, Some(server_entry("C:/m/meowo-reporter.exe", true, false)));
        let root: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(root["mcpServers"]["meowo"]["args"], json!(["mcp"]));
        // 新建的文件没有可备份的原件，不该凭空出一份备份（新旧后缀都不该有）。
        assert_eq!(meowo_agent::wiring::existing_backup(&path), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 覆盖用户已有的文件前留一份原件备份（只留第一次的），同 wiring 的「写前必备份」。
    #[test]
    fn mcp_file_overwrite_backs_up_original_once() {
        let dir = std::env::temp_dir().join(format!("meowo-mcp-backup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("mcp.json");
        let original = r#"{"mcpServers":{"other":{"command":"x"}}}"#;
        std::fs::write(&path, original).unwrap();
        sync_mcp_file(&path, Some(server_entry("C:/m/meowo-reporter.exe", true, false)));
        sync_mcp_file(&path, None);
        assert_eq!(
            std::fs::read_to_string(dir.join("mcp.json.meowo-bak")).unwrap(),
            original
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn first_open_selection_lock_is_shared_per_session() {
        let first = session_selection_lock(i64::MAX);
        let same = session_selection_lock(i64::MAX);
        let other = session_selection_lock(i64::MAX - 1);
        assert!(Arc::ptr_eq(&first, &same));
        assert!(!Arc::ptr_eq(&first, &other));
        let held = first.lock().unwrap();
        assert!(same.try_lock().is_err());
        drop(held);
        assert!(same.try_lock().is_ok());
    }

    #[test]
    fn queued_close_cannot_remove_a_pane_after_handback_or_reassignment() {
        let panes = BrowserPanes::default();
        let id = panes
            .reserve(1, &tauri::Url::parse("about:blank").unwrap(), false)
            .unwrap();
        panes
            .panes
            .lock()
            .unwrap()
            .get_mut(&id)
            .unwrap()
            .agent_generation += 2;
        assert_eq!(
            remove_agent_pane(&panes, 1, id, 0).unwrap_err(),
            TAKEOVER_ERROR
        );
        panes.reassign_owner(1, 2);
        assert!(remove_agent_pane(&panes, 1, id, 2).is_err());
        assert!(panes.panes.lock().unwrap().contains_key(&id));
        remove_agent_pane(&panes, 2, id, 2).unwrap();
        assert!(!panes.panes.lock().unwrap().contains_key(&id));
    }

    #[test]
    fn old_control_lease_stays_invalid_after_takeover_and_handback() {
        assert!(control_is_current(false, 7, 7));
        assert!(!control_is_current(true, 8, 7));
        // 快速「接管 → 交还」后 paused 又是 false，但代际已变，旧排队调用仍须停止。
        assert!(!control_is_current(false, 9, 7));
        assert!(control_is_current(false, 9, 9));
    }

    #[test]
    fn evaluate_is_not_auto_allowed() {
        assert!(!AUTO_ALLOWED.contains(&"browser_evaluate"));
        assert!(AUTO_ALLOWED.contains(&"browser_click"));
    }

    /// meowo-reporter 的 MCP 工具清单在可执行文件里（不在库里），这里读它的源码核对：
    /// 除 browser_evaluate 外每个工具都在免审批清单里，免审批清单也没有清单外的名字。
    /// 加工具只改一边时，claude 会对新工具逐次弹审批（或放行一个不存在的名字）。
    #[test]
    fn auto_allowed_matches_the_mcp_tool_list() {
        let source = include_str!("../crates/meowo-reporter/src/mcp.rs");
        let body = &source[source.find("fn browser_tools()").expect("mcp.rs 里找不到 browser_tools()")..];
        let body = &body[..body.find("#[cfg(test)]").unwrap_or(body.len())];
        let mut listed: Vec<&str> = Vec::new();
        for (at, _) in body.match_indices("\"browser_") {
            let name = &body[at + 1..];
            let name = &name[..name.find('"').unwrap()];
            if !listed.contains(&name) {
                listed.push(name);
            }
        }
        assert!(listed.contains(&"browser_emulate"), "{listed:?}");
        for name in &listed {
            assert_eq!(
                AUTO_ALLOWED.contains(name),
                *name != "browser_evaluate",
                "{name}"
            );
        }
        for name in AUTO_ALLOWED {
            assert!(
                listed.contains(name),
                "免审批清单里的 {name} 不在 MCP 工具清单中"
            );
        }
    }

    #[test]
    fn strings_are_escaped_for_the_page() {
        assert_eq!(js_str("a\"b\n"), "\"a\\\"b\\n\"");
    }
}

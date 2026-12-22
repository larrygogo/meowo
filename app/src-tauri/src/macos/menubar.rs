use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};
use tauri::menu::{MenuBuilder, MenuItemBuilder, PredefinedMenuItem, SubmenuBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::AppHandle;

use crate::macos::notch;
use crate::tray_anim::{self, Face, Mood};

/// 前端能看到所有实例的会话。状态和表情要同时切换，避免提醒首帧染到旧表情上。
static STATUS: Mutex<(Mood, Face)> = Mutex::new((Mood::Idle, Face::Auto));

pub fn set_status(
    app: &AppHandle,
    tone: &str,
    mood: Option<&str>,
    segments: &[crate::macos::status_title::Segment],
) {
    *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = (Mood::parse(tone), Face::parse(mood));
    crate::macos::status_title::apply(app, segments);
}

/// watch.rs 只统计本实例，供 Windows 托盘提示用。macOS 用上面的跨实例状态。
pub fn update_tray_status(app: &AppHandle, running: usize, waiting: usize) {
    let _ = (app, running, waiting);
}

#[derive(Default)]
struct BarStyle {
    dark: bool,
    reduce_motion: bool,
}

/// 桌面背景能改变菜单栏明暗，应用主题不足以决定提醒帧的底色。
fn bar_style(tray: &tauri::tray::TrayIcon) -> Option<BarStyle> {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};
    use objc2_foundation::{NSArray, NSString};

    tray.with_inner_tray_icon(|inner| {
        let item = inner.ns_status_item()?;
        // SAFETY：with_inner_tray_icon 在主线程执行，item 持有按钮。所有 AppKit 对象都留在闭包内。
        unsafe {
            let ptr: *const AnyObject = Retained::as_ptr(&item).cast();
            let button: *mut AnyObject = msg_send![ptr, button];
            if button.is_null() {
                return None;
            }
            let appearance: *mut AnyObject = msg_send![button, effectiveAppearance];
            let light = NSString::from_str("NSAppearanceNameAqua");
            let dark = NSString::from_str("NSAppearanceNameDarkAqua");
            let names = NSArray::from_slice(&[&*light, &*dark]);
            let best: Option<Retained<NSString>> =
                msg_send![appearance, bestMatchFromAppearancesWithNames: &*names];
            let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
            let reduce: Bool = msg_send![workspace, accessibilityDisplayShouldReduceMotion];
            Some(BarStyle {
                dark: best?.isEqualToString(&dark),
                reduce_motion: reduce.as_bool(),
            })
        }
    })
    .ok()
    .flatten()
}

fn icon_image(frame: &tray_anim::Frame) -> tauri::image::Image<'_> {
    tauri::image::Image::new(
        &frame.pixels,
        tray_anim::WIDTH as u32,
        tray_anim::HEIGHT as u32,
    )
}

fn spawn_icon_animator(app: AppHandle) {
    use std::time::{Duration, Instant};

    std::thread::spawn(move || {
        let mut start = Instant::now();
        let mut prev_mood = None;
        let mut last = None;
        let mut style = BarStyle::default();
        let mut checked = start;
        loop {
            std::thread::sleep(Duration::from_millis(100));
            let Some(tray) = app.tray_by_id("meowo-tray") else {
                continue;
            };
            let (mood, face) = *STATUS.lock().unwrap_or_else(|e| e.into_inner());
            let changed = prev_mood != Some(mood);
            if changed {
                start = Instant::now();
                prev_mood = Some(mood);
            }
            // 进入提醒时立即取色，停留期间跟踪桌面和辅助功能变化，避免每帧都唤醒主线程。
            if changed || checked.elapsed() >= Duration::from_secs(2) {
                if let Some(current) = bar_style(&tray) {
                    style = current;
                }
                checked = Instant::now();
            }
            let t = if style.reduce_motion {
                0.0
            } else {
                start.elapsed().as_secs_f32()
            };
            let frame = tray_anim::render(t, mood, face, style.dark);
            if last.as_ref() == Some(&frame) {
                continue;
            }
            if tray
                .set_icon_with_as_template(Some(icon_image(&frame)), frame.is_template)
                .is_ok()
            {
                last = Some(frame);
            }
        }
    });
}

/// 托盘右键菜单（打开对话窗口 / 使用引导 / 设置 / 官网 / 退出），按语言构建；
/// 「找回贴纸」随贴纸一起去掉了（2026-11-05，与 Windows 同）。
/// 切语言/改设置时由 lib.rs 的 apply_language 重建。菜单构成与 Windows
/// （window::build_tray_menu）对齐：同一组项、同一顺序。「打开对话窗口」恒在（2026-11-20
/// 起没有轻量模式，原按 chat_enabled 隐藏这一项的分支删除）。
pub fn build_tray_menu(
    app: &AppHandle,
    lang: &str,
) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    let chat = MenuItemBuilder::with_id("chat", crate::tr(lang, "tray.chat")).build(app)?;
    let guide = MenuItemBuilder::with_id("guide", crate::tr(lang, "tray.guide")).build(app)?;
    let settings =
        MenuItemBuilder::with_id("settings", crate::tr(lang, "tray.settings")).build(app)?;
    let website =
        MenuItemBuilder::with_id("website", crate::tr(lang, "tray.website")).build(app)?;
    let quit = MenuItemBuilder::with_id("quit", crate::tr(lang, "tray.quit")).build(app)?;
    MenuBuilder::new(app)
        .item(&chat)
        .items(&[&guide, &settings, &website, &quit])
        .build()
}

/// 应用主菜单自定义项的 id。与托盘菜单的 "settings" 等错开：两套菜单的事件都会
/// 经各自 handler 派发，id 不同才不会在托盘 handler 里被重复响应。
const APP_MENU_SETTINGS_ID: &str = "appmenu.settings";
/// 「关于 Meowo」不走系统 About 面板（只有名字和版本号），而是打开本应用的更新窗口：
/// 版本号、检查更新、安装都在那里，和设置 → 关于一致。
const APP_MENU_ABOUT_ID: &str = "appmenu.about";

/// macOS 顶部应用主菜单（Accessory 模式下不可见；打开设置窗/对话窗切到 Regular 时露出）。
/// 不建它 Tauri 会自动装一套写死英文的默认菜单（File / Edit / View / Window / Help），
/// 中文界面下顶栏仍是英文。这里按语言自建，切语言时随托盘菜单一起重建（apply_language）。
/// 编辑菜单的 撤销/剪切/拷贝/粘贴/全选 必须保留：WKWebView 的 ⌘Z/⌘X/⌘C/⌘V/⌘A 靠这些
/// predefined 项派发，没有菜单项快捷键就失灵。File/View/Help 没有本应用用得上的项，不建。
pub fn build_app_menu(app: &AppHandle, lang: &str) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    let pkg = app.package_info();
    let t = |key: &str| crate::tr(lang, key);
    let app_menu = SubmenuBuilder::new(app, pkg.name.clone())
        .item(&MenuItemBuilder::with_id(APP_MENU_ABOUT_ID, t("menu.about")).build(app)?)
        .separator()
        .item(
            &MenuItemBuilder::with_id(APP_MENU_SETTINGS_ID, t("menu.settings"))
                .accelerator("Cmd+,")
                .build(app)?,
        )
        .separator()
        .item(&PredefinedMenuItem::services(app, Some(t("menu.services")))?)
        .separator()
        .item(&PredefinedMenuItem::hide(app, Some(t("menu.hide")))?)
        .item(&PredefinedMenuItem::hide_others(app, Some(t("menu.hideOthers")))?)
        .item(&PredefinedMenuItem::show_all(app, Some(t("menu.showAll")))?)
        .separator()
        .item(&PredefinedMenuItem::quit(app, Some(t("menu.quit")))?)
        .build()?;
    let edit_menu = SubmenuBuilder::new(app, t("menu.edit"))
        .item(&PredefinedMenuItem::undo(app, Some(t("menu.undo")))?)
        .item(&PredefinedMenuItem::redo(app, Some(t("menu.redo")))?)
        .separator()
        .item(&PredefinedMenuItem::cut(app, Some(t("menu.cut")))?)
        .item(&PredefinedMenuItem::copy(app, Some(t("menu.copy")))?)
        .item(&PredefinedMenuItem::paste(app, Some(t("menu.paste")))?)
        .item(&PredefinedMenuItem::select_all(app, Some(t("menu.selectAll")))?)
        .build()?;
    let window_menu = SubmenuBuilder::new(app, t("menu.window"))
        .item(&PredefinedMenuItem::minimize(app, Some(t("menu.minimize")))?)
        .separator()
        .item(&PredefinedMenuItem::close_window(app, Some(t("menu.close")))?)
        .build()?;
    MenuBuilder::new(app)
        .items(&[&app_menu, &edit_menu, &window_menu])
        .build()
}

/// 装上应用主菜单并接自定义项的事件（setup 里调用一次；之后切语言只 set_menu 重建，
/// handler 按 id 匹配不用重挂）。
pub fn setup_app_menu(app: &AppHandle, lang: &str) -> tauri::Result<()> {
    app.set_menu(build_app_menu(app, lang)?)?;
    app.on_menu_event(|app, event| match event.id().as_ref() {
        APP_MENU_SETTINGS_ID => crate::open_settings_window(app, None),
        APP_MENU_ABOUT_ID => crate::open_update_window(app.clone()),
        _ => {}
    });
    Ok(())
}

/// 创建 macOS 状态栏托盘：左键见 [`on_left_click`]，右键弹菜单。
pub fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let boot_settings = crate::load_settings();
    let menu = build_tray_menu(app, crate::ui_lang(&boot_settings))?;

    // 启动和动画共用同一张脸，避免首帧闪过旧图标。
    let initial = tray_anim::render(0.0, Mood::Idle, Face::Open, false);
    TrayIconBuilder::with_id("meowo-tray")
        .icon(icon_image(&initial))
        .icon_as_template(initial.is_template)
        .tooltip("Meowo")
        .menu(&menu)
        .show_menu_on_left_click(false) // 左键不弹菜单 => 留给右键
        .on_menu_event(|app, event| match event.id().as_ref() {
            "chat" => crate::open_latest_chat_window(app),
            "guide" => crate::open_onboarding_window(app),
            "settings" => crate::open_settings_window(app, None),
            "website" => {
                let _ = crate::settings::open_url(crate::settings::SITE_URL.to_string());
            }
            "quit" => crate::window::request_quit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            let app = tray.app_handle();
            // positioner 需要每次托盘事件记录图标坐标
            tauri_plugin_positioner::on_tray_event(app, &event);
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                on_left_click(app);
            }
        })
        .build(app)?;
    spawn_icon_animator(app.clone());
    Ok(())
}

/// 单击菜单栏图标：
/// - 有刘海：岛就在刘海上，图标和 Windows 托盘一样打开对话窗口。
/// - 没刘海：点它在下方弹出 / 收起岛的面板（前端 island-tray-toggle）。
///
/// 托盘事件在主线程，这里可以直接重新探测刘海。
fn on_left_click(app: &AppHandle) {
    use tauri::Emitter;
    let (has_notch, _) = notch::refresh();
    // 原「轻量模式下展开岛（recall_panel）」一支随 2026-11-20 去掉轻量模式删除。
    if has_notch.is_some() || !crate::island::enabled() {
        crate::open_latest_chat_window(app);
        return;
    }
    let _ = app.emit_to("main", "island-tray-toggle", ());
}

/// macOS 激活策略的引用计数：当前处于「需要 Regular」状态的窗口 label 集合。
/// 设置/引导/更新/新建会话/对话窗口各自在打开时切 Regular、关闭时归还计数；两个窗口同开时
/// 关掉任一个，不能把仍开着的另一个误切回 Accessory（Dock 图标消失、剩余窗口无法获焦），
/// 故按 label 计数、归零才切回。
fn regular_policy_windows() -> &'static Mutex<HashSet<&'static str>> {
    static SET: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(HashSet::new()))
}

/// 引用计数纯逻辑（便于单测）：登记一个窗口打开。按 label 去重——窗口已存在时打开路径
/// 只是聚焦、会重入，同一窗口不得产生两笔计数。
fn track_regular_open(set: &mut HashSet<&'static str>, label: &'static str) {
    set.insert(label);
}

/// 引用计数纯逻辑（便于单测）：登记一个窗口关闭，返回是否可以切回 Accessory（最后一个
/// 窗口关闭才为 true）。同一窗口的 CloseRequested 与 Destroyed 会各来一次：set 语义下
/// 第二次是空操作，不会提前归零。
fn track_regular_close(set: &mut HashSet<&'static str>, label: &'static str) -> bool {
    set.remove(label);
    set.is_empty()
}

/// 打开设置类窗口前临时切到 Regular 以便获焦（挂在各窗口的创建/聚焦路径上）。
pub fn settings_window_will_open(app: &AppHandle, label: &'static str) {
    if let Ok(mut set) = regular_policy_windows().lock() {
        track_regular_open(&mut set, label);
    }
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
}

/// 归还激活策略计数（挂在各窗口的关闭事件里）：最后一个这类窗口关闭才切回 Accessory。
pub fn settings_window_did_close(app: &AppHandle, label: &'static str) {
    let may_restore = match regular_policy_windows().lock() {
        Ok(mut set) => track_regular_close(&mut set, label),
        // 锁损坏：退化为旧行为（无条件切回），好过永远不切、Dock 图标一直挂着。
        Err(_) => true,
    };
    if may_restore {
        let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 激活策略引用计数：两个窗口同开时关掉任一个不得切回 Accessory；同一窗口的
    /// CloseRequested/Destroyed 双回调与「已存在窗口的重复打开」都不得扰乱计数。
    #[test]
    fn regular_policy_reference_counting() {
        let mut set = HashSet::new();
        track_regular_open(&mut set, "updater");
        track_regular_open(&mut set, "chat");
        // 已存在的窗口再次「打开」（聚焦路径）重入，不产生额外计数。
        track_regular_open(&mut set, "chat");
        // 关掉任一个：仍有窗口开着，不切回。
        assert!(!track_regular_close(&mut set, "chat"));
        // 同一窗口的 CloseRequested + Destroyed 双回调：第二次是空操作，不得提前归零。
        assert!(!track_regular_close(&mut set, "chat"));
        // 最后一个窗口关闭 → 归零，切回 Accessory。
        assert!(track_regular_close(&mut set, "updater"));
    }
}

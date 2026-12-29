//! 应用设置：持久化、默认值、i18n 文案，以及设置页相关命令。

use crate::{apply_language, db_path};
use std::path::PathBuf;
use tauri::Emitter;
use tauri_plugin_autostart::ManagerExt;

fn default_idle_compact_min() -> u64 {
    100_000
}

/// 设置里的压缩时机换成插件要的形态（0 = 跟随 CLI）。
pub(crate) fn compaction_prefs(settings: &Settings) -> meowo_agent::CompactionPrefs {
    meowo_agent::CompactionPrefs {
        idle_min: (settings.idle_compact_min > 0).then_some(settings.idle_compact_min),
        auto_at: (settings.auto_compact_at > 0).then_some(settings.auto_compact_at),
    }
}

fn default_true() -> bool {
    true
}
/// 外观默认值（与前端 appearance.ts / styles.css 的初值保持一致）。
fn default_theme() -> String {
    "dark".to_string()
}
fn default_opacity() -> u32 {
    100
}
fn default_ui_scale() -> u32 {
    // 档位 2026-10 整体上调一档（前端 fontSizeOptions 90/100/112 → 100/112/124，
    // 实拍反馈默认偏小），默认「中」随之为 112。老用户已落盘的值不受影响。
    112
}
fn default_resume_terminal() -> String {
    "terminal".to_string()
}
fn default_language() -> String {
    "auto".to_string()
}
/// 打开终端的方式：card = 点击卡片直接打开（默认），button = 卡片上单独的打开按钮。
fn default_terminal_open_mode() -> String {
    "card".to_string()
}
/// 打开会话时把用户带到哪个**视图**：terminal = 外部终端（默认），chat = Meowo 对话窗口。
///
/// 只是视图之争，不是「谁持有 agent」之争：两种取值下会话都由 Meowo 的 PTY 持有，
/// terminal 只是改为用 attach 客户端把同一个 PTY 镜像到用户选的外部终端里。
///
/// 缺省 terminal：点卡片去终端是终端托管之前就有的习惯，老用户升级不该被静默改掉落点。
/// 新建会话默认用哪种界面：chat = 对话（结构化协议），terminal = CLI 原生终端。每家可以在 `agent_ui`
/// 里单独改；没单独改的跟这里。默认对话（2026-12-04 用户决定取消「终端会话套对话页」、默认对话；
/// 做法取自 Orca 的 agentDefaultSurface，Orca 默认 terminal，这里偏离）。
fn default_agent_default_ui() -> String {
    "chat".to_string()
}
fn default_session_open_in() -> String {
    "terminal".to_string()
}
/// 卡片菜单（星标/重命名/归档等）触发方式：button = 卡片上的常显菜单按钮（默认），
/// context = 右键菜单，两者二选一。
/// 切换账号时运行中的会话：ask = 每次问（默认，Orca 的缺省同样是 ask）。
fn default_profile_switch_running() -> String {
    "ask".into()
}

fn default_card_menu_mode() -> String {
    "button".to_string()
}
fn default_island_compact() -> String {
    "counts".into()
}

fn default_island_alerts() -> Vec<String> {
    ["waiting", "approval", "question", "error"].map(String::from).to_vec()
}

/// 提醒种类 → 设置里的开关键。计划确认、屏幕上挂着交互都算「等待审批」，用户分不出也不必分
/// （与前端 App.tsx 的 islandAlertSwitch 同一口径）。
fn alert_switch(kind: &str) -> &str {
    match kind {
        "plan" | "blocked" => "approval",
        other => other,
    }
}

/// 这类事要不要弹系统通知：总开关开着且该种类勾着。watch.rs 每个弹系统通知的地方都过这里。
pub(crate) fn notify_kind_enabled(settings: &Settings, kind: &str) -> bool {
    let key = alert_switch(kind);
    settings.notifications_enabled && settings.notify_kinds.iter().any(|k| k == key)
}

fn default_island_alert_seconds() -> u32 {
    6
}

/// 贴纸风格：flat = 扁平（默认），elevated = 立体感。
fn default_sticker_style() -> String {
    "flat".to_string()
}
/// 贴纸底色预设 key（neutral = 无色，默认）。
fn default_sticker_color() -> String {
    "neutral".to_string()
}
/// 在贴纸底栏显示配额的 provider key 列表，默认只有默认 agent 那一个。
/// 取 [`meowo_agent::DEFAULT_ID`] 而非字面量：默认 agent 是谁只该有一处定义，
/// 它与 DB 的 `sessions.provider` 缺省值、建表 SQL 的 DEFAULT 是同一个事实源。
fn default_sticker_quota_providers() -> Vec<String> {
    vec![meowo_agent::DEFAULT_ID.as_str().to_string()]
}
/// 新建会话默认选中的 agent（provider key）。同上，取唯一的默认 agent 定义。
fn default_default_agent() -> String {
    meowo_agent::DEFAULT_ID.as_str().to_string()
}
/// 终端（PTY 画面）字号，px。缺省 12，与前端 xterm 的历史硬编码一致。
fn default_terminal_font_size() -> u32 {
    12
}
/// 终端行高预设：compact / normal / relaxed。缺省 normal（即历史硬编码的 1.22）。
fn default_terminal_line_height() -> String {
    "normal".to_string()
}
/// 对话内容列宽：fixed = 居中定宽阅读列（默认，即历史的 720px）/ full = 铺满窗口。
fn default_chat_content_width() -> String {
    "fixed".to_string()
}
/// 终端回滚缓冲行数（xterm scrollback）。缺省 5000，与前端 xterm 的历史硬编码一致。
fn default_terminal_scrollback() -> u32 {
    5000
}
/// 远程访问默认端口。避开常见服务端口段，可在设置里改。
fn default_remote_port() -> u32 {
    18620
}

// 老版本只保存了中转连接串，缺少开关字段时必须继续保持启用。
fn default_remote_relay_enabled() -> bool {
    true
}
/// 远程桥默认绑定模式：all = 所有网卡（0.0.0.0）。缺省保持旧行为，不破坏已开启的用户；
/// 收窄（loopback/tailscale）必须由用户显式选择。
fn default_remote_bind() -> String {
    "all".to_string()
}

/// 贴纸主窗口几何（W-17）：正常态尺寸/吸附边/置顶/位置统一收进 settings.json 原子落盘，
/// 取代旧版散落的三套 localStorage 键（meowo-normal-size/-snap-edge/-pinned）与 window-state
/// 插件管的 main 位置——四套存储各写各的，清空 WebView 存储即半吊子状态（有位置没尺寸、
/// 有吸附边没尺寸基准）。尺寸为逻辑像素、位置为物理像素（与前端 outerPosition、
/// window-state 旧文件同口径）。
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct StickerWindowState {
    /// 正常（非吸附）态窗口逻辑宽/高。None = 未记录过（前端按 tauri.conf 默认 360×440 处理）。
    #[serde(default)]
    pub(crate) normal_width: Option<f64>,
    #[serde(default)]
    pub(crate) normal_height: Option<f64>,
    /// 吸附边（"left"/"right"/"top"）；None = 未吸附。
    #[serde(default)]
    pub(crate) snap_edge: Option<String>,
    /// 用户置顶偏好。吸附/展开态的强制置顶是临时行为（snap_* 命令负责），不写这里。
    #[serde(default)]
    pub(crate) pinned: bool,
    /// 正常态窗口左上角（物理像素）。None = 未记录过（交 OS 默认摆放）。
    #[serde(default)]
    pub(crate) x: Option<i32>,
    #[serde(default)]
    pub(crate) y: Option<i32>,
    /// 灵动岛中心点在所在屏工作区里的横向比例（0..1，用户左右拖过才有）。None = 居中。
    #[serde(default)]
    pub(crate) island_center: Option<f64>,
    /// 灵动岛所在显示器的系统名（Windows 上形如 `\\.\DISPLAY2`）。只记比例的话，拖到副屏的岛
    /// 重启后按同一比例落回主屏（审查发现）。None 或那块屏不在了 = 窗口当前所在屏。
    #[serde(default)]
    pub(crate) island_monitor: Option<String>,
}

/// 应用设置（持久化到 ~/.meowo/settings.json）。
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct Settings {
    /// 桌面通知总开关（待交互 + 错误）。缺省为开启，兼容老 settings.json。
    #[serde(default = "default_true")]
    pub(crate) notifications_enabled: bool,
    /// 会话需要关注(出错/待审批/待交互)且 Meowo 窗口都不在前台时,请求任务栏注意力
    /// (Windows 任务栏闪烁)。与 toast 独立开关:通知会消失,任务栏高亮驻留到用户点开。
    /// 缺省开启,兼容老 settings.json。
    #[serde(default = "default_true")]
    pub(crate) attention_flash_enabled: bool,
    /// 外部终端里的会话（用户在别处手起、被 Meowo 捕捉到的，判据见
    /// session_query::is_external_session）也提醒：系统通知、灵动岛、Bark、任务栏、托盘计数、
    /// 未读标记全按旧行为来。缺省关（2026-12-05 用户反馈常被外部会话打扰），老 settings.json 缺席 → 关。
    #[serde(default)]
    pub(crate) notify_external_sessions: bool,
    /// 会话列表里显示外部终端的会话（判据同上）。缺省关：外部会话默认整组不出现在列表里，
    /// 当前打开的那条除外（2026-12-05 用户要求「勾了才显示」）。老 settings.json 缺席 → 关。
    #[serde(default)]
    pub(crate) show_external_sessions: bool,
    /// 后台自动清理已合并、闲置一小时以上的 worktree（worktree/auto.rs）。缺省关：Meowo 不替所有用户
    /// 默认删目录；老 settings.json 缺席 → 关。
    #[serde(default)]
    pub(crate) worktree_auto_clean: bool,
    /// 自动检查并下载软件更新。缺省开启，兼容老 settings.json。
    #[serde(default = "default_true")]
    pub(crate) auto_update_enabled: bool,
    /// 更新通道："stable" / "beta"；None = 没设过，按当前装的版本推断（见 update_channel::effective）。
    /// 存 None 而不是缺省填 "stable"：填死的话，手动装了试用版的老用户会被默认成正式通道。
    #[serde(default)]
    pub(crate) update_channel: Option<String>,
    /// 外观模式：dark / light / system（跟随系统）。缺省 dark，兼容老 settings.json。
    #[serde(default = "default_theme")]
    pub(crate) theme: String,
    /// 贴纸背景不透明度（百分比 25–100）。缺省 100（完全不透明）。
    #[serde(default = "default_opacity")]
    pub(crate) opacity: u32,
    /// 界面密度/字号缩放（百分比，紧凑 90 / 标准 100 / 宽松 112）。
    #[serde(default = "default_ui_scale")]
    pub(crate) ui_scale: u32,
    /// 打开未连接会话用的终端（macOS）：terminal = Terminal.app，iterm = iTerm2，ghostty = Ghostty。缺省 terminal，兼容老 settings.json。
    #[serde(default = "default_resume_terminal")]
    pub(crate) resume_terminal: String,
    /// 界面/通知语言：auto（跟随系统）/ zh / en。缺省 auto，兼容老 settings.json。
    #[serde(default = "default_language")]
    pub(crate) language: String,
    /// 打开终端方式：card = 点击卡片（默认），button = 卡片单独打开按钮。兼容老 settings.json。
    #[serde(default = "default_terminal_open_mode")]
    pub(crate) terminal_open_mode: String,
    /// 打开会话落到哪个视图：terminal = 外部终端（默认），chat = Meowo 对话窗口。
    /// 兼容老 settings.json（缺席 → terminal）。
    #[serde(default = "default_session_open_in")]
    pub(crate) session_open_in: String,
    // 原 `chat_enabled`（对话窗口功能总开关，「轻量模式」）2026-11-20 起删除（leader 决定：
    // 产品只有完整工作台一种形态）。老 settings.json 里的该键（含 false）靠 serde 默认的
    // 「忽略未知字段」读入即丢，下次落盘自然消失；本结构体不得加 deny_unknown_fields。
    /// 卡片菜单触发方式：button = 卡片菜单按钮（默认），context = 右键菜单。兼容老 settings.json。
    #[serde(default = "default_card_menu_mode")]
    pub(crate) card_menu_mode: String,
    /// 切换账号时运行中的会话怎么办：ask = 每次问 / restart = 直接重启到新账号 / keep = 留在原账号。
    /// 照 Orca 的 `claudeAccountSwitchRunningSessions`（2026-11-27 leader 决定多账号完全照 Orca）。
    /// 由前端在切换后执行（桌面设置页与手机端同一份判断），兼容老 settings.json（缺席 → ask）。
    #[serde(default = "default_profile_switch_running")]
    pub(crate) profile_switch_running: String,
    /// 关掉了定时用量轮询的 agent（照 Orca 的「Claude 用量轮询」开关 `claudeOAuthUsageEnabled`）。
    /// 在名单里的只在打开用量面板或手动刷新时才取额度。存「关掉的」而不是「开着的」：
    /// 缺席即全开，老 settings.json 和以后新接入的 agent 都不用迁移。
    #[serde(default)]
    pub(crate) usage_polling_disabled: Vec<String>,
    /// 闲置时提前压缩：上下文到这个大小、会话闲置到缓存快过期时，由 CLI 自己先压缩（启动时按会话传给支持的
    /// agent，不写它们的配置文件）。缺省 100000；0 = 关闭（跟随 CLI 自己的设置）。
    #[serde(default = "default_idle_compact_min")]
    pub(crate) idle_compact_min: u64,
    /// 自动压缩点（token 数），启动时按会话传给支持的 agent。0 / 缺省 = 跟随 CLI 自己的设置。
    #[serde(default)]
    pub(crate) auto_compact_at: u64,
    /// 是否显示卡片 hover「轻推」预览（最近一条 AI 正文）。缺省开启，兼容老 settings.json。
    #[serde(default = "default_true")]
    pub(crate) preview_enabled: bool,
    /// 已停用的「点击穿透」（W-8）。功能只在 Windows 有，Windows 换成灵动岛后打开它
    /// 岛就点不动了，2026-11-05 移除；字段留着让旧 settings.json 照常读写，不再生效。
    #[serde(default)]
    pub(crate) click_through_enabled: bool,
    /// 允许 agent 操作对话窗面板里的浏览器（browser_agent.rs）。开着时托管会话启动会挂上
    /// Meowo 的浏览器 MCP 服务器。默认开（用户要求「像 Kimi Code 那样 agent 能自己操作」）。
    #[serde(default = "default_true")]
    pub(crate) browser_agent: bool,
    /// 面板浏览器是否启用扩展隔离环境（仅 Windows WebView2，见 browser_extensions.rs）。
    /// 由 `browser_ext_*` 独立命令维护，防止设置窗旧快照误覆盖。
    #[serde(default)]
    pub(crate) browser_extensions_enabled: bool,
    /// 用户勾选的 Edge/Chrome 扩展或手动添加的本地解压目录引用。
    #[serde(default)]
    pub(crate) browser_extensions: Vec<crate::browser_extensions::BrowserExtensionEntry>,
    /// 终端（PTY 画面）字号（px）。缺省 12，兼容老 settings.json。
    #[serde(default = "default_terminal_font_size")]
    pub(crate) terminal_font_size: u32,
    /// 终端行高预设：compact / normal（默认）/ relaxed。兼容老 settings.json。
    #[serde(default = "default_terminal_line_height")]
    pub(crate) terminal_line_height: String,
    /// 终端回滚缓冲行数。缺省 5000，兼容老 settings.json。
    #[serde(default = "default_terminal_scrollback")]
    pub(crate) terminal_scrollback: u32,
    /// 对话内容列宽：fixed（默认）/ full。缺省 fixed，兼容老 settings.json。
    #[serde(default = "default_chat_content_width")]
    pub(crate) chat_content_width: String,
    /// 贴纸风格：flat = 扁平（默认），elevated = 立体感。缺省 flat，兼容老 settings.json。
    #[serde(default = "default_sticker_style")]
    pub(crate) sticker_style: String,
    /// 贴纸底色预设 key（neutral/classic/slate/moss/plum/rose/amber）。缺省 neutral，兼容老 settings.json。
    #[serde(default = "default_sticker_color")]
    pub(crate) sticker_color: String,
    /// 老配置缺字段时继续显示。隐藏不改极简模式、位置和各类提醒的选择。
    #[serde(default = "default_true")]
    pub(crate) island_visible: bool,
    /// 灵动岛（Windows）收起时显示什么：counts（状态计数，默认）/ focus（最要紧的会话）/ minimal（只有色点）。
    #[serde(default = "default_island_compact")]
    pub(crate) island_compact: String,
    /// 灵动岛极简模式：收起时只在屏幕顶边留一条细条，点它展开（用户 2026-11-05 要求）。
    /// 缺省关闭，兼容老 settings.json。
    #[serde(default)]
    pub(crate) island_strip: bool,
    /// 灵动岛压在前台最大化窗口的标题栏上时自动收成细条，光标靠近恢复胶囊（UI 优化关卡 A 定案，
    /// Windows）。缺省开：岛默认在屏幕顶部正中，正好挡最大化窗口标题栏中间的可点区域。
    #[serde(default = "default_true")]
    pub(crate) island_auto_strip: bool,
    /// 哪些事让灵动岛弹提醒：waiting（跑完）/ approval（含计划确认、屏幕上挂着交互）/ question / error。缺省全开。
    #[serde(default = "default_island_alerts")]
    pub(crate) island_alerts: Vec<String>,
    /// 哪些事弹系统通知，种类与 island_alerts 同一套（二期 #6，2026-11-10 定）。总开关
    /// notifications_enabled 仍在上面，这里只分种类。缺省四类全开（含回合结束）：老设置文件
    /// 没有这个字段，升级后行为不变。
    #[serde(default = "default_island_alerts")]
    pub(crate) notify_kinds: Vec<String>,
    /// 提醒停留秒数（前端给 4 / 6 / 10 三档）。缺省 6。
    #[serde(default = "default_island_alert_seconds")]
    pub(crate) island_alert_seconds: u32,
    /// 从列表里移除的工作空间：归一后的目录 → 移除时刻（毫秒）。只是不显示，磁盘不动（用户要求，
    /// 2026-11-09）；之后这个目录里又有了新会话就自动回来。由 hide_workspace 单独维护。
    #[serde(default)]
    pub(crate) hidden_workspaces: std::collections::BTreeMap<String, i64>,
    // 原 `worktree`（「在新 worktree 里开」的位置、分支前缀、setup 信任记录）随该功能删除。
    // 老 settings.json 里的该键同 chat_enabled，靠「忽略未知字段」读入即丢。
    /// 在贴纸底栏显示配额的 provider key 列表（如 "claude"/"kimi"/"codex"）。
    /// 缺省 ["claude"]，旧 settings.json 无此字段时反序列化给默认，不 panic。
    #[serde(default = "default_sticker_quota_providers")]
    pub(crate) sticker_quota_providers: Vec<String>,
    /// 「新建会话」面板默认选中的 agent（claude/kimi/codex）。缺省 claude，兼容老 settings.json。
    #[serde(default = "default_default_agent")]
    pub(crate) default_agent: String,
    /// 出站代理：用量查询 / OAuth 刷新 / 下载 agent 二进制 / 自更新。
    /// 可按 agent 覆盖（`api.anthropic.com` 走代理、Kimi 直连是常态）。见 [`crate::proxy`]。
    #[serde(default)]
    pub(crate) proxy: crate::proxy::ProxySettings,
    /// 多账号：每个 agent 的**自定义** profile 列表（键＝agent id）。
    ///
    /// **默认账号不在里面**——它是隐式的，指向 agent 自己的目录（`~/.claude`），且不注入任何
    /// 环境变量。于是不建 profile 的用户零感知：这两个字段为空时，一切与从前一模一样。
    #[serde(default)]
    pub(crate) profiles: std::collections::BTreeMap<String, Vec<crate::profile::Profile>>,
    /// 每个 agent 当前**活跃**的 profile id。键缺席 = 用默认账号。
    #[serde(default)]
    pub(crate) active_profile: std::collections::BTreeMap<String, String>,
    /// 每个 agent 新建会话用哪种界面（键＝agent id）：`"chat"` = 对话界面（结构化协议，不起终端）、
    /// `"terminal"` = CLI 原生终端；缺席或其他值 = 跟 `agent_default_ui`。对话只对声明了结构化协议的 agent 生效。
    #[serde(default)]
    pub(crate) agent_ui: std::collections::BTreeMap<String, String>,
    /// 新建会话的全局默认界面（见 default_agent_default_ui）。老 settings.json 缺席 → chat。
    #[serde(default = "default_agent_default_ui")]
    pub(crate) agent_default_ui: String,
    /// 关掉了「状态上报」的 Claude 兼容家族成员（agent id）。在这里的不接 hook、已接的摘掉
    /// （照 Orca 停用 agent 时 removeManagedAgentHooks）。由 `set_agent_hooks` 独立维护。
    #[serde(default)]
    pub(crate) hooks_off: std::collections::BTreeSet<String>,
    /// 每家的自定义命令、启动参数、环境变量名（键＝agent id）。环境变量的值不在这里，
    /// 见 `agent_launch`。由 `set_agent_command` 等独立命令维护。
    #[serde(default)]
    pub(crate) agent_launch: std::collections::BTreeMap<String, crate::agent_launch::AgentLaunchConfig>,
    /// 用户给**默认账号**起的名字（键＝agent id）。缺席 → 前端显示本地化的「默认账号」。
    ///
    /// 默认账号本身是隐式的（不在 `profiles` 里），但「不能改名」纯粹是当初的疏漏，不是设计：
    /// 名字只是个显示串，不碰任何文件。而两个账号里有一个永远叫「默认账号」，用起来很别扭。
    #[serde(default)]
    pub(crate) default_profile_names: std::collections::BTreeMap<String, String>,
    /// API 中转元数据。密钥单独存储，绝不随 Settings 序列化或事件下发。
    #[serde(default)]
    pub(crate) relay: crate::relay::RelaySettings,
    /// 首次启动是否完成。沿用旧版引导标记，避免老用户升级后被打断。
    #[serde(default)]
    pub(crate) onboarding_seen: bool,
    /// 远程访问总开关（手机浏览器经局域网/Tailscale 使用对话页，见 remote.rs）。
    /// 缺省关闭：这是唯一会监听非 loopback 端口的功能，必须显式打开。
    #[serde(default)]
    pub(crate) remote_access_enabled: bool,
    /// 远程访问监听端口。缺省 18620，兼容老 settings.json。
    #[serde(default = "default_remote_port")]
    pub(crate) remote_access_port: u32,
    /// 远程桥绑定网卡：all = 所有网卡（0.0.0.0，缺省，兼容旧行为）/ loopback = 仅本机
    /// （127.0.0.1）/ tailscale = 仅 Tailscale 接口。全程明文 HTTP，绑得越窄暴露面越小；
    /// tailscale 模式找不到接口时拒绝启动而非回退 0.0.0.0（见 remote.rs resolve_bind_addr）。
    #[serde(default = "default_remote_bind")]
    pub(crate) remote_access_bind: String,
    /// 留空时不联系协商服务，升级不会自动开启跨网直连。
    #[serde(default)]
    pub(crate) remote_direct_origin: String,
    /// 自建中转连接串 `turn://密钥@地址:端口`。直连打不通时经它转发。含密钥，和远程
    /// token 一样不随 get_settings/settings-changed 下发，只经 set_direct_relay 写入。
    #[serde(default)]
    pub(crate) remote_direct_relay: String,
    /// 自建中转开关。缺少字段的旧配置按已启用处理，避免升级后现有中转突然失效。
    #[serde(default = "default_remote_relay_enabled")]
    pub(crate) remote_direct_relay_enabled: bool,
    /// 手机预览（remote_preview.rs）：手机上点对话里的本机链接，经远程桥旁开一个端口代理到
    /// 电脑上的 dev server。缺省开（leader 2026-11-24 关卡 B 选「远程访问开着就自动可用」），
    /// 只在远程访问开着时生效；关掉后已开的预览代理立即回收。
    #[serde(default = "default_true")]
    pub(crate) remote_preview_enabled: bool,
    /// 远程访问 token（64 位十六进制，remote::generate_token 严格生成）。空 = 未生成，
    /// server 不会启动。落盘持久化，但**不随 get_settings/settings-changed 下发**——
    /// 窗口侧唯一的取得口是配对命令 remote_access_info（见 without_remote_token）。
    #[serde(default)]
    pub(crate) remote_access_token: String,
    /// 手机推送（Bark）地址，Bark App 里复制的 `https://api.day.app/<key>/`。空 = 不推送。
    /// 会话需要关注时推一条到手机，见 push.rs。
    #[serde(default)]
    pub(crate) bark_url: String,
    /// 暂停手机推送（地址留着，只是先不推）。开会、睡觉时在手机上临时关掉，不用删了地址再填回来。
    #[serde(default)]
    pub(crate) bark_paused: bool,
    /// 侧栏「按工作区分组 + 手动排序」时工作区组的顺序（路径，前端按斜杠 / 大小写归一后比较）。
    /// 桌面拖、手机长按拖分组头时经 set_workspace_order 写入，两端按同一顺序显示。空 = 没排过，组序随组内会话位置。
    #[serde(default)]
    pub(crate) workspace_order: Vec<String>,
    /// 固定的常用工作区（原样路径，按固定的先后）。工作区清单把它们排在最前、久不用也照样列出；
    /// 侧栏按工作区分组时这些组也排在最前。由 pin_workspace 单独维护（2026-11-23 用户要求）。
    #[serde(default)]
    pub(crate) pinned_workspaces: Vec<String>,
    /// 有会话在跑时防止电脑休眠（对照 Kimi「防止休眠」：电脑睡过去，跑到一半的 agent 就停了）。
    /// 只拦系统休眠、不拦息屏；没有会话在跑立刻交还系统的休眠策略。见 power.rs。
    #[serde(default = "default_true")]
    pub(crate) keep_awake_while_running: bool,
    /// 有 Lead 关卡在等 leader 拍板时也防止休眠（2026-11-09 用户在关卡 B 决定，默认开）。
    /// leader 多半在手机上隔几小时作答，电脑一睡就连不上。见 power.rs。
    #[serde(default = "default_true")]
    pub(crate) keep_awake_for_lead_gate: bool,
    /// 系统通知是否带提示音（对照 Kimi「通知提示音」）。只管声音，通知照弹；关掉后 Windows
    /// toast 走 silent、macOS 不挂 sound。老 settings.json 缺席 = 开，与改之前的行为一致。
    #[serde(default = "default_true")]
    pub(crate) notification_sound: bool,
    /// 贴纸主窗口几何（W-17，见 [`StickerWindowState`]）。兼容老 settings.json：缺席 →
    /// 全 None/false，前端启动时从 localStorage 旧键（及后端从 window-state 旧文件）一次性迁移。
    #[serde(default)]
    pub(crate) sticker_window: StickerWindowState,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            notifications_enabled: true,
            attention_flash_enabled: true,
            notify_external_sessions: false,
            worktree_auto_clean: false,
            show_external_sessions: false,
            auto_update_enabled: true,
            update_channel: None,
            theme: default_theme(),
            opacity: default_opacity(),
            ui_scale: default_ui_scale(),
            resume_terminal: default_resume_terminal(),
            language: default_language(),
            terminal_open_mode: default_terminal_open_mode(),
            session_open_in: default_session_open_in(),
            card_menu_mode: default_card_menu_mode(),
            profile_switch_running: default_profile_switch_running(),
            usage_polling_disabled: Vec::new(),
            idle_compact_min: default_idle_compact_min(),
            auto_compact_at: 0,
            preview_enabled: true,
            click_through_enabled: false,
            browser_agent: true,
            browser_extensions_enabled: false,
            browser_extensions: Vec::new(),
            terminal_font_size: default_terminal_font_size(),
            terminal_line_height: default_terminal_line_height(),
            terminal_scrollback: default_terminal_scrollback(),
            chat_content_width: default_chat_content_width(),
            sticker_style: default_sticker_style(),
            sticker_color: default_sticker_color(),
            island_visible: true,
            island_compact: default_island_compact(),
            island_strip: false,
            island_auto_strip: true,
            island_alerts: default_island_alerts(),
            notify_kinds: default_island_alerts(),
            island_alert_seconds: default_island_alert_seconds(),
            hidden_workspaces: Default::default(),
            sticker_quota_providers: default_sticker_quota_providers(),
            default_agent: default_default_agent(),
            proxy: crate::proxy::ProxySettings::default(),
            // 空 = 只有默认账号（agent 自己的目录），不注入任何环境变量。
            profiles: Default::default(),
            active_profile: Default::default(),
            agent_ui: Default::default(),
            agent_default_ui: default_agent_default_ui(),
            hooks_off: Default::default(),
            agent_launch: Default::default(),
            default_profile_names: Default::default(),
            relay: crate::relay::RelaySettings::default(),
            onboarding_seen: false,
            remote_access_enabled: false,
            remote_access_port: default_remote_port(),
            remote_access_bind: default_remote_bind(),
            remote_direct_origin: String::new(),
            remote_direct_relay: String::new(),
            remote_direct_relay_enabled: false,
            remote_preview_enabled: true,
            remote_access_token: String::new(),
            bark_url: String::new(),
            bark_paused: false,
            workspace_order: Vec::new(),
            pinned_workspaces: Vec::new(),
            keep_awake_while_running: true,
            keep_awake_for_lead_gate: true,
            notification_sound: true,
            sticker_window: StickerWindowState::default(),
        }
    }
}

/// 解析生效语言：settings.language 为 zh/en 用之；auto 按系统 locale（zh* → zh，其余 en）。
pub(crate) fn ui_lang(settings: &Settings) -> &'static str {
    match settings.language.as_str() {
        "zh" => "zh",
        "en" => "en",
        _ => {
            if sys_locale::get_locale()
                .map(|l| l.starts_with("zh"))
                .unwrap_or(false)
            {
                "zh"
            } else {
                "en"
            }
        }
    }
}

/// 状态词表：与前端同一份 JSON（app/src/i18n/statusVocab.json），编译期读入。
/// 通知标题里的状态词从它取，侧栏、灵动岛、通知说的是同一个词（走查显示 B7）。
static STATUS_VOCAB: std::sync::LazyLock<serde_json::Value> = std::sync::LazyLock::new(|| {
    serde_json::from_str(include_str!("../../src/i18n/statusVocab.json"))
        .expect("statusVocab.json 必须是合法 JSON")
});

/// 通知用的状态键 → 词表里的（分组，键）。不在表里的键不是状态词，走下面的字面量。
fn notify_status_slot(key: &str) -> Option<(&'static str, &'static str)> {
    Some(match key {
        "notify.error" => ("session", "error"),
        "notify.waiting" => ("session", "waiting"),
        "notify.pending.approval" => ("request", "approval"),
        "notify.pending.question" => ("request", "question"),
        "notify.pending.plan" => ("request", "plan"),
        "notify.pending.gate" => ("request", "gate"),
        "notify.blocked" => ("request", "blocked"),
        _ => return None,
    })
}

/// 取词表里的一个词。语言只认 zh / en，其余按 zh。
pub(crate) fn status_word(lang: &str, group: &str, key: &str) -> &'static str {
    let lang = if lang == "en" { "en" } else { "zh" };
    STATUS_VOCAB[lang][group][key].as_str().unwrap_or("")
}

/// Rust 侧用户可见文案（仅通知/托盘/窗口标题数条，不引 i18n 库）。
pub(crate) fn tr(lang: &str, key: &str) -> &'static str {
    if let Some((group, word)) = notify_status_slot(key) {
        return status_word(lang, group, word);
    }
    match (lang, key) {
        ("en", "notify.open") => "Open session",
        ("en", "notify.pushTest") => "Phone push is working",
        ("en", "tray.chat") => "Open chat window",
        ("en", "tray.recall") => "Recall sticker",
        ("en", "tray.guide") => "Getting started",
        ("en", "tray.settings") => "Settings",
        ("en", "tray.website") => "Website",
        ("en", "tray.quit") => "Quit",
        ("en", "quit.confirmTitle") => "Quit Meowo?",
        ("en", "quit.confirmMessage") => {
            "Sessions still running: {n}. Quitting stops them. Their history is kept, so you can resume later."
        }
        ("en", "quit.confirmQuit") => "Quit",
        ("en", "quit.shellBusy") => "Programs are still running in panel terminals. Quitting stops them.",
        ("en", "window.updater") => "Software Update",
        ("en", "window.onboarding") => "Getting started",
        ("en", "menu.about") => "About Meowo",
        ("en", "menu.settings") => "Settings…",
        ("en", "menu.services") => "Services",
        ("en", "menu.hide") => "Hide Meowo",
        ("en", "menu.hideOthers") => "Hide Others",
        ("en", "menu.showAll") => "Show All",
        ("en", "menu.quit") => "Quit Meowo",
        ("en", "menu.edit") => "Edit",
        ("en", "menu.undo") => "Undo",
        ("en", "menu.redo") => "Redo",
        ("en", "menu.cut") => "Cut",
        ("en", "menu.copy") => "Copy",
        ("en", "menu.paste") => "Paste",
        ("en", "menu.selectAll") => "Select All",
        ("en", "menu.window") => "Window",
        ("en", "menu.minimize") => "Minimize",
        ("en", "menu.close") => "Close Window",
        (_, "notify.open") => "打开会话",
        (_, "notify.pushTest") => "手机推送已接通",
        (_, "tray.chat") => "打开对话窗口",
        (_, "tray.recall") => "找回贴纸",
        (_, "tray.guide") => "使用引导",
        (_, "tray.settings") => "设置",
        (_, "tray.website") => "官方网站",
        (_, "tray.quit") => "退出",
        (_, "quit.confirmTitle") => "退出 Meowo？",
        (_, "quit.confirmMessage") => "{n} 个会话还在运行，退出会中断它们。对话记录不受影响，之后可以恢复。",
        (_, "quit.confirmQuit") => "退出",
        (_, "quit.shellBusy") => "面板终端还有程序在跑，退出会一并结束。",
        (_, "window.updater") => "软件更新",
        (_, "window.onboarding") => "使用引导",
        (_, "menu.about") => "关于 Meowo",
        (_, "menu.settings") => "设置…",
        (_, "menu.services") => "服务",
        (_, "menu.hide") => "隐藏 Meowo",
        (_, "menu.hideOthers") => "隐藏其他",
        (_, "menu.showAll") => "显示全部",
        (_, "menu.quit") => "退出 Meowo",
        (_, "menu.edit") => "编辑",
        (_, "menu.undo") => "撤销",
        (_, "menu.redo") => "重做",
        (_, "menu.cut") => "剪切",
        (_, "menu.copy") => "拷贝",
        (_, "menu.paste") => "粘贴",
        (_, "menu.selectAll") => "全选",
        (_, "menu.window") => "窗口",
        (_, "menu.minimize") => "最小化",
        (_, "menu.close") => "关闭窗口",
        _ => "",
    }
}

fn settings_path() -> PathBuf {
    db_path().with_file_name("settings.json")
}

static SETTINGS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn load_settings_unlocked() -> Settings {
    load_settings_from(&settings_path())
}

/// 读盘/解析失败一律回退默认，但**先把原文件隔离**为 `<文件名>.corrupt-<毫秒>`：回退之后
/// 任何一次 update_settings 都会把默认值全量落盘，不挪走原文件的话，用户配置（代理、
/// 中转元数据、profiles、远程 token）会被静默覆盖，连恢复线索都不剩。「文件不存在」是
/// 正常首启，不算损坏、不备份。隔离失败只打日志不阻塞启动——回退默认已是兜底，
/// 兜底自身不能再拖死启动。
fn load_settings_from(path: &std::path::Path) -> Settings {
    match std::fs::read_to_string(path) {
        Ok(raw) => match serde_json::from_str::<Settings>(&raw) {
            Ok(mut settings) => {
                sanitize_island(&mut settings);
                crate::agent_launch::apply(&settings);
                settings
            }
            Err(e) => {
                eprintln!("[settings] settings.json 解析失败，回退默认设置（原文件已隔离）: {e}");
                quarantine_corrupt_settings(path);
                Settings::default()
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Settings::default(),
        Err(e) => {
            eprintln!("[settings] settings.json 读取失败，回退默认设置（原文件已隔离）: {e}");
            quarantine_corrupt_settings(path);
            Settings::default()
        }
    }
}

fn quarantine_corrupt_settings(path: &std::path::Path) {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("settings.json");
    let backup = path.with_file_name(format!("{name}.corrupt-{}", crate::now_ms()));
    if let Err(e) = std::fs::rename(path, &backup) {
        eprintln!("[settings] 隔离损坏的 settings.json 失败（配置可能被默认值覆盖）: {e}");
    }
}

pub(crate) fn load_settings() -> Settings {
    let _guard = SETTINGS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    load_settings_unlocked()
}

/// 落盘 settings.json（原子写）。**只管存**——不校验代理、不重建托盘、不 emit 事件，那些是
/// [`set_settings`] 这条用户路径的事。profile 的增删/切换走它。
fn save_settings_unlocked(s: &Settings) -> Result<(), String> {
    crate::agent_launch::apply(s);
    let body = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    let path = settings_path();
    // 写盘失败给结构化 reason（T-2，2026-11-12 走查）：此前是 `e.to_string()` 原话，设置页只显示
    // 「拒绝访问。 (os error 5)」，没有主语，英文界面还会降级成「Operation failed: 拒绝访问…」。
    // 前缀与前端 i18n/errors.ts 的 `settings/write_failed`（tail）约定，系统原话接在后面供排障。
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(write_failed)?;
    }
    // 原子写：后台轮询线程每 5s 裸读本文件，直写可能被读到半截而回退默认值。
    crate::fsutil::write_atomic(&path, &body).map_err(write_failed)?;
    crate::island::set_enabled(s.island_visible);
    Ok(())
}

/// settings.json 写不进去时的统一 reason（见 [`save_settings_unlocked`]）。
fn write_failed(e: impl std::fmt::Display) -> String {
    format!("{SETTINGS_WRITE_FAILED}：{e}")
}

/// 与前端 errors.ts 约定的 sentinel，改这里必须同步那边。
pub(crate) const SETTINGS_WRITE_FAILED: &str = "settings/write_failed";

/// 在同一把锁内完成 settings 的读取、修改与落盘，防止并发命令互相覆盖整份文件。
pub(crate) fn update_settings<T>(
    update: impl FnOnce(&mut Settings) -> Result<T, String>,
) -> Result<T, String> {
    let _guard = SETTINGS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut settings = load_settings_unlocked();
    let result = update(&mut settings)?;
    save_settings_unlocked(&settings)?;
    Ok(result)
}

#[cfg(test)]
mod load_tests {
    use super::{load_settings_from, Settings};

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "meowo-settings-test-{}-{}-{tag}",
            std::process::id(),
            crate::now_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn corrupt_backups(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
        std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.file_name().unwrap().to_string_lossy().contains(".corrupt-"))
            .collect()
    }

    /// 文件不存在 = 正常首启：回退默认，且不得产生任何隔离备份。
    #[test]
    fn missing_file_is_clean_first_run() {
        let dir = temp_dir("missing");
        let path = dir.join("settings.json");
        let s = load_settings_from(&path);
        assert_eq!(s.theme, "dark", "缺省值");
        assert!(corrupt_backups(&dir).is_empty(), "首启不该有备份");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 解析失败：回退默认前先把原文件隔离——否则随后任意 update_settings 会把默认值
    /// 落盘覆盖原文件，用户配置（代理/远程 token 等）静默蒸发。
    #[test]
    fn corrupt_file_is_quarantined_before_fallback() {
        let dir = temp_dir("corrupt");
        let path = dir.join("settings.json");
        std::fs::write(&path, "{broken json").unwrap();

        let s = load_settings_from(&path);
        assert_eq!(s.theme, "dark", "回退默认值");
        assert!(!path.exists(), "原文件已被挪走，不会被默认值覆盖");
        let backups = corrupt_backups(&dir);
        assert_eq!(backups.len(), 1, "恰好一份隔离备份");
        assert_eq!(std::fs::read_to_string(&backups[0]).unwrap(), "{broken json");

        // 再次加载：原文件已不在，按首启处理，不得重复备份。
        let _ = load_settings_from(&path);
        assert_eq!(corrupt_backups(&dir).len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 正常文件：按内容解析，文件原地不动、无备份。
    #[test]
    fn valid_file_loads_in_place() {
        let dir = temp_dir("valid");
        let path = dir.join("settings.json");
        std::fs::write(&path, r#"{"theme": "light"}"#).unwrap();
        let s: Settings = load_settings_from(&path);
        assert_eq!(s.theme, "light");
        assert!(path.exists());
        assert!(corrupt_backups(&dir).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 2026-11-20 去掉轻量模式后：老用户 settings.json 里残留的 `chat_enabled: false` 必须
    /// 读入即忽略——不能让整份文件解析失败被隔离（那会把代理、远程 token 等一起丢掉），
    /// 其余字段原样保留；再序列化时不再写出这个键。
    #[test]
    fn legacy_chat_enabled_false_is_ignored_without_losing_fields() {
        let dir = temp_dir("legacy-chat-enabled");
        let path = dir.join("settings.json");
        std::fs::write(
            &path,
            r#"{"chat_enabled": false, "theme": "light", "session_open_in": "chat",
                "remote_access_port": 23456, "language": "en", "preview_enabled": false}"#,
        )
        .unwrap();
        let s: Settings = load_settings_from(&path);
        assert_eq!(s.theme, "light");
        assert_eq!(s.session_open_in, "chat");
        assert_eq!(s.remote_access_port, 23456);
        assert_eq!(s.language, "en");
        assert!(!s.preview_enabled);
        assert!(path.exists(), "不得被当成损坏文件隔离");
        assert!(corrupt_backups(&dir).is_empty());
        let out = serde_json::to_value(&s).unwrap();
        assert!(
            out.get("chat_enabled").is_none(),
            "序列化不再写 chat_enabled"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 删掉「在新 worktree 里开」后：老 settings.json 里的 `worktree` 段（位置、分支前缀、信任记录）
    /// 读入即忽略，其余字段照常，再落盘不再写出。
    #[test]
    fn legacy_worktree_section_is_ignored_without_losing_fields() {
        let dir = temp_dir("legacy-worktree");
        let path = dir.join("settings.json");
        std::fs::write(
            &path,
            r#"{"worktree": {"location": "meowo", "branch_prefix": "wt/", "trusted": {"c:/r/.git": "abc"}},
                "theme": "light", "remote_access_port": 23456}"#,
        )
        .unwrap();
        let s: Settings = load_settings_from(&path);
        assert_eq!(s.theme, "light");
        assert_eq!(s.remote_access_port, 23456);
        assert!(path.exists(), "不得被当成损坏文件隔离");
        assert!(corrupt_backups(&dir).is_empty());
        let out = serde_json::to_value(&s).unwrap();
        assert!(out.get("worktree").is_none(), "序列化不再写 worktree");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

// 本文件的 command 一律 async + spawn_blocking：同步命令跑在主线程，settings.json 虽小，
// 但杀软扫描/同步盘接管目录时任何一次读写都可能拖到秒级，冻住消息泵。
/// get_settings / settings-changed 的出口收敛：远程 token 不下发给任何本地窗口。所有
/// webview（含 confirm-* 审批小窗）都能调 get_settings，整份下发等于把「手机进门凭据」
/// 摊给每个窗口；窗口侧唯一取得口是设置页配对命令 remote_access_info（remote.rs）。
/// 空串回传不坏写路径：set_settings 落盘前会以磁盘值回填 token
/// （preserve_independently_managed_fields）。纯函数便于单测。
fn without_remote_token(mut s: Settings) -> Settings {
    s.remote_access_token = String::new();
    s.remote_direct_relay = String::new();
    s
}

#[tauri::command]
pub(crate) async fn get_settings() -> Result<Settings, String> {
    tauri::async_runtime::spawn_blocking(|| without_remote_token(load_settings()))
        .await
        .map_err(|e| e.to_string())
}

// 首次建窗和手动关闭引导都只需翻一个布尔，避免 set_settings 重写各 Agent 配置。
pub(crate) fn finish_first_run() -> Result<(), String> {
    update_settings(|s| {
        s.onboarding_seen = true;
        Ok(())
    })
}

#[tauri::command]
pub(crate) async fn mark_onboarding_seen() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(finish_first_run)
        .await
        .map_err(|e| e.to_string())?
}

/// 工作区分组的手动顺序（侧栏拖分组头）。单独开口子而不走 set_settings：手机页也要能拖，
/// 而 set_settings 在远程是禁区（整份设置写入能反手开大暴露面），这里只碰这一个字段。
/// 条数与单条长度设上限，防远程端塞超大载荷进 settings.json。
#[tauri::command]
pub(crate) async fn set_workspace_order(
    app: tauri::AppHandle,
    order: Vec<String>,
) -> Result<(), String> {
    const MAX_ENTRIES: usize = 1000;
    const MAX_PATH_LEN: usize = 4096;
    if order.len() > MAX_ENTRIES || order.iter().any(|p| p.len() > MAX_PATH_LEN) {
        return Err("settings/workspace_order_too_large".into());
    }
    patch_settings(app, move |s| s.workspace_order = order).await
}

/// 「有会话在跑时防止休眠」开关。手机也能拨：出门后才发现没开，电脑睡过去任务就停了。
/// power.rs 每拍读设置，改完下一拍生效。
#[tauri::command]
pub(crate) async fn set_keep_awake(app: tauri::AppHandle, enabled: bool) -> Result<(), String> {
    patch_settings(app, move |s| s.keep_awake_while_running = enabled).await
}

/// 暂停 / 恢复手机推送。只动开关不动地址：远程端改不了推送发到哪。
#[tauri::command]
pub(crate) async fn set_push_paused(app: tauri::AppHandle, paused: bool) -> Result<(), String> {
    patch_settings(app, move |s| s.bark_paused = paused).await
}

/// 只改设置里的个别字段（手机也调得到的那几个窄口子共用）：落盘后发 settings-changed，
/// 桌面各窗立刻跟上，手机靠轮询 get_settings 跟上。
pub(crate) async fn patch_settings(
    app: tauri::AppHandle,
    patch: impl FnOnce(&mut Settings) + Send + 'static,
) -> Result<(), String> {
    let settings = tauri::async_runtime::spawn_blocking(move || {
        update_settings(|s| {
            patch(s);
            Ok(s.clone())
        })
    })
    .await
    .map_err(|e| e.to_string())??;
    let _ = app.emit("settings-changed", without_remote_token(settings));
    Ok(())
}

/// `set_sticker_window_state` 落盘前的兜底钳值（与前端 windowState.ts 同口径）：尺寸须落在
/// [正常态最小值, 20000]，越界/非有限数丢弃（None → 前端回落默认，毒化值进不了盘）；
/// 吸附边只认 left/right/top；位置钳到 ±100000，防手改 settings.json 塞天文数字。纯函数便于单测。
fn sanitize_sticker_window(mut s: StickerWindowState) -> StickerWindowState {
    let dim = |v: Option<f64>, min: f64| {
        v.filter(|d| d.is_finite() && *d >= min && *d <= crate::snap::SIZE_MAX_LOGICAL)
    };
    s.normal_width = dim(s.normal_width, crate::snap::STICKER_MIN_W);
    s.normal_height = dim(s.normal_height, crate::snap::STICKER_MIN_H);
    s.snap_edge = s
        .snap_edge
        .filter(|e| matches!(e.as_str(), "left" | "right" | "top"));
    s.x = s.x.map(|v| v.clamp(-100_000, 100_000));
    s.y = s.y.map(|v| v.clamp(-100_000, 100_000));
    s.island_center = s.island_center.filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0));
    s.island_monitor = s
        .island_monitor
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty() && m.chars().count() <= 256);
    s
}

/// 灵动岛设置的取值保护：提醒停留秒数钳到 2..=30（与设置页滑块、前端一致），收起样式只认
/// 三种，手改 settings.json 塞的怪值回落默认。纯函数便于单测。
fn sanitize_island(s: &mut Settings) {
    s.island_alert_seconds = s.island_alert_seconds.clamp(2, 30);
    if !matches!(s.island_compact.as_str(), "counts" | "focus" | "minimal") {
        s.island_compact = default_island_compact();
    }
}

/// 贴纸主窗口几何读取（W-17）。与 get_settings 分开：贴纸窗启动路径只需要这一小块，
/// 拉整份设置还得过 token 收敛等加工，不值。
#[tauri::command]
pub(crate) async fn get_sticker_window_state() -> Result<StickerWindowState, String> {
    tauri::async_runtime::spawn_blocking(|| load_settings().sticker_window)
        .await
        .map_err(|e| e.to_string())
}

/// 贴纸主窗口几何落盘（W-17）：update_settings 锁内单字段原子改写，替代旧版 localStorage
/// 三键分写（清空 WebView 存储即丢一半状态）。前端启动时做一次性旧键迁移（windowState.ts）。
#[tauri::command]
pub(crate) async fn set_sticker_window_state(state: StickerWindowState) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = sanitize_sticker_window(state);
        update_settings(|s| {
            s.sticker_window = state;
            Ok(())
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// `set_settings` 落盘前的字段保护：profiles 三字段由独立账号命令维护、`onboarding_seen` 由
/// [`mark_onboarding_seen`] 单独落盘，而设置窗口回传的是打开时的整对象快照。以磁盘最新值
/// 回填这些字段——否则窗口打开期间创建/改名/切换的账号会被旧快照覆盖，刚完成的引导标记
/// 也会被写回 false（引导重复弹出）。纯函数便于单测。
fn preserve_independently_managed_fields(incoming: &mut Settings, current: &Settings) {
    incoming.profiles = current.profiles.clone();
    incoming.active_profile = current.active_profile.clone();
    incoming.default_profile_names = current.default_profile_names.clone();
    incoming.onboarding_seen = current.onboarding_seen;
    // 远程 token 由 remote_access_info 惰性生成落盘；设置窗打开期间刚生成的 token
    // 不得被旧快照的空串抹掉（enabled/port 是设置窗自己编辑的字段，仍以快照为准）。
    incoming.remote_access_token = current.remote_access_token.clone();
    // 中转连接串含密钥，窗口拿到的是空串，只由 set_direct_relay 改。
    incoming.remote_direct_relay = current.remote_direct_relay.clone();
    incoming.remote_direct_relay_enabled = current.remote_direct_relay_enabled;
    // 贴纸窗口几何（W-17）由贴纸窗经 set_sticker_window_state 独立维护；设置窗不编辑它，
    // 一次外观保存不得把窗口打开期间的移动/吸附/pin 变更用旧快照盖掉。
    incoming.sticker_window = current.sticker_window.clone();
    // 隐藏的工作空间由 hide_workspace 独立维护，设置窗的旧快照不得把它盖掉。
    incoming.hidden_workspaces = current.hidden_workspaces.clone();
    // 固定的工作区由 pin_workspace 独立维护，同理不让设置窗的旧快照盖掉。
    incoming.pinned_workspaces = current.pinned_workspaces.clone();
    // 「状态上报」开关由 set_agent_hooks 独立维护（它同时摘/接 hook），旧快照不得把它改回去。
    incoming.hooks_off = current.hooks_off.clone();
    // 自定义命令/参数/环境变量由 set_agent_command 等独立维护，同理。
    incoming.agent_launch = current.agent_launch.clone();
    // 面板浏览器扩展由 browser_ext_* 命令独立维护，避免设置窗旧快照盖掉。
    incoming.browser_extensions_enabled = current.browser_extensions_enabled;
    incoming.browser_extensions = current.browser_extensions.clone();
}

#[tauri::command]
pub(crate) async fn set_settings(
    app: tauri::AppHandle,
    mut settings: Settings,
) -> Result<(), String> {
    // 后端兜底钳值（与前端 appearance.ts 一致），防越界值落盘后被 5s 轮询线程读到。
    settings.opacity = settings.opacity.clamp(25, 100);
    settings.ui_scale = settings.ui_scale.clamp(50, 200);
    // 前端滑杆范围 10–18，这里放宽到 8–24 兜底（手改 settings.json 也不至于出 0 号字）。
    settings.terminal_font_size = settings.terminal_font_size.clamp(8, 24);
    // 回滚缓冲下限留一屏余量，上限防手改 settings.json 塞出吃内存的天文数字
    // （scrollback 按行 × 单元格常驻内存）。
    settings.terminal_scrollback = settings.terminal_scrollback.clamp(500, 50_000);
    // 代理地址落盘前校验。非法值一旦写进去，后台只会静默降级直连，用户对着「用量查不到」
    // 毫无线索——在这里拦下，把具体原因回给设置页。
    // 先清洗再校验：粘贴进来的地址常混入零宽字符（中转还有全角冒号的情况），肉眼看着
    // 完全正确却过不了校验；洗完仍不合法的才是真错误。
    settings.proxy.normalize();
    settings.proxy.validate()?;
    settings.relay.normalize();
    settings.relay.validate()?;
    // 只认 stable/beta，其余当没设过（按装的版本推断），不让怪值把检查更新指到不存在的通道。
    settings.update_channel = crate::update_channel::normalize_setting(settings.update_channel.take());
    // 落盘 + 写各 agent 配置都是文件 IO，且 apply_to_agent_configs 要排队等启动线程的同一把
    // 锁——同步命令会拿这些卡主线程消息泵，故整段挪进 blocking 池。
    let io_app = app.clone();
    let (settings, list_visibility_changed) = tauri::async_runtime::spawn_blocking(move || -> Result<(Settings, bool), String> {
        // profiles 三个字段由独立账号命令维护，onboarding_seen 由 mark_onboarding_seen 单独落盘；
        // 设置窗口可能持有较旧的整对象快照，一次外观/网络保存不得把窗口打开期间的并发变更覆盖掉。
        let list_visibility_changed = update_settings(|current| {
            preserve_independently_managed_fields(&mut settings, current);
            let changed = current.show_external_sessions != settings.show_external_sessions;
            *current = settings.clone();
            Ok(changed)
        })?;
        // 代理落盘后立刻写进各 agent 自己的配置（claude 的 settings.json env 块），改完即生效——
        // 否则用户改了代理还得重启 Meowo 才作数。best-effort：写不进去不影响 Meowo 自己的设置已保存。
        let reports = crate::proxy::apply_to_agent_configs();
        let _ = io_app.emit("proxy-applied", &reports);
        // 「允许 Agent 操作面板浏览器」开关同步到 kimi 的 mcp.json（claude/codex 走启动参数，
        // 下次启动自然生效）。dev 构建不碰全局配置，同 hooks 自动接线。
        if crate::setup::auto_wire_enabled() {
            crate::browser_agent::sync_mcp_files();
        }
        Ok((settings, list_visibility_changed))
    })
    .await
    .map_err(|e| e.to_string())??;
    // 切语言后重建托盘菜单/窗口标题（无条件重建，菜单仅两项，幂等且廉价）。
    // 托盘/菜单对象有线程亲和（muda 在其创建线程即主线程上操作），不能在 blocking 池里碰。
    let lang = ui_lang(&settings);
    let menu_app = app.clone();
    app.run_on_main_thread(move || apply_language(&menu_app, lang))
        .map_err(|e| e.to_string())?;
    // 改了外观：已开着的 Mica 窗口换成对应明暗的背板（否则深色界面垫着浅色材质）。
    crate::material::sync_theme(&app, &settings.theme);
    // 通知贴纸窗口实时套用新设置。与 get_settings 同一出口收敛:事件载荷不含远程 token
    // （前端快照写回由 preserve_independently_managed_fields 兜底,不丢 token）。
    let _ = app.emit("settings-changed", without_remote_token(settings.clone()));
    // 「显示外部会话」改了：列表、角标、目录候选的口径都变了（后端按它过滤），广播一次会话变动，
    // 桌面侧栏、看板、手机列表各自重拉，不用每个界面再盯这个字段。
    if list_visibility_changed {
        crate::watch::emit_board_changed(&app, "show-external-sessions");
    }
    // 远程访问开关/端口热生效（fire-and-forget，内部自行读最新 settings 并比对差异）。
    crate::remote::apply(&app);
    // 手机预览关掉了：已开的代理立即回收（开着时由 remote_preview 按需开，不用在这里做事）。
    if !settings.remote_preview_enabled {
        crate::remote_preview::close_all();
    }
    Ok(())
}

/// 某 agent（`agent = None` → 全局规则）当前**生效**的代理串；`None` 表示直连。
///
/// 存在的理由只有一个：自更新走 `tauri-plugin-updater`（内部是 reqwest），**不经过 ports.rs 的
/// ureq 客户端**，拿不到我们解析出来的代理。前端更新窗口只能靠这个命令取值，再喂给
/// `check({ proxy })`。设置页也用它显示「system 模式下实际读到的环境变量代理是什么」。
///
/// 注意：解析结果可能是 `socks5://`，而 updater 的 reqwest 未必编进 socks 支持——前端据此提示。
#[tauri::command]
pub(crate) async fn get_effective_proxy(agent: Option<String>) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || crate::ports::resolve_proxy(agent.as_deref()))
        .await
        .map_err(|e| e.to_string())
}

/// 设置窗口用：读取/切换开机自启（原来只在托盘，托盘精简后搬到设置页）。
/// autolaunch 的读写都碰注册表（Windows）或 LaunchAgents plist 文件（macOS），
/// 且 auto-launch 内部有 `home_dir().unwrap()`——照本文件的纪律走 blocking 池。
#[tauri::command]
pub(crate) async fn get_autostart(app: tauri::AppHandle) -> Result<bool, String> {
    // dev 下自启会注册 dev 二进制(开机连不上 dev server → 白屏)，一律视为关闭，避免误导。
    if tauri::is_dev() {
        return Ok(false);
    }
    tauri::async_runtime::spawn_blocking(move || app.autolaunch().is_enabled().unwrap_or(false))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) async fn set_autostart(app: tauri::AppHandle, enabled: bool) -> Result<(), String> {
    // dev 下拒绝写入：否则会把 target/debug 的调试二进制注册进开机自启，开机白屏。仅安装版可用。
    if tauri::is_dev() {
        return Err(
            "开机自启仅在安装版可用（dev 下会注册调试二进制，开机连不上 dev server）".into(),
        );
    }
    tauri::async_runtime::spawn_blocking(move || {
        let mgr = app.autolaunch();
        if enabled {
            mgr.enable().map_err(|e| e.to_string())?;
            // auto-launch 写 Run 项用 format!("{} {}", path, args)——路径不加引号。路径含空格(如用户名
            // "First Last" → C:\Users\First Last\...)会被 Windows 拆成「程序+参数」，开机自启直接失败。
            // enable 成功后把该 Run 值重写为带引号的可执行路径修正（值名与插件一致 = package_info().name）。
            #[cfg(target_os = "windows")]
            quote_autostart_run_value(&app);
            Ok(())
        } else {
            mgr.disable().map_err(|e| e.to_string())
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 把 HKCU\...\Run 下本应用的自启项值重写为带引号的可执行路径，修正 auto-launch 不加引号、
/// 含空格路径开机自启失败的问题。失败不致命（仅日志），不影响开关状态。
#[cfg(target_os = "windows")]
fn quote_autostart_run_value(app: &tauri::AppHandle) {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};
    use winreg::RegKey;

    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("[autostart] current_exe 失败，跳过路径加引号: {e}");
            return;
        }
    };
    let name = app.package_info().name.clone(); // 与 tauri-plugin-autostart 的 Run 项名一致
    let value = format!("\"{}\"", exe.display());
    let run = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(
        r"Software\Microsoft\Windows\CurrentVersion\Run",
        KEY_SET_VALUE,
    );
    match run {
        Ok(run) => {
            if let Err(e) = run.set_value(&name, &value) {
                eprintln!("[autostart] 重写带引号路径失败: {e}");
            }
        }
        Err(e) => eprintln!("[autostart] 打开 Run 注册表键失败: {e}"),
    }
}

pub(crate) const SITE_URL: &str = "https://meowo.io";

fn is_allowed_url(raw: &str) -> bool {
    let Ok(url) = url::Url::parse(raw) else {
        return false;
    };
    if url.scheme() != "https"
        || url.port_or_known_default() != Some(443)
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return false;
    }
    match url.host_str() {
        Some("meowo.io") => true,
        Some("github.com") => {
            let path = url.path().trim_end_matches('/');
            path == "/larrygogo/meowo" || path.starts_with("/larrygogo/meowo/")
        }
        _ => false,
    }
}

/// 在默认浏览器打开 `url`。Windows 用 explorer、macOS 用 open（均不经 shell）。
/// 只做「打开」这一件事——放行哪些链接由两个命令各自的校验负责。
fn spawn_browser(url: String) -> Result<(), String> {
    // Windows：CreateProcess 在杀软实时扫描下 100ms+ 是常态，且本函数会被托盘菜单回调
    // 在主线程直接调用（0.2.0 曾因主线程 spawn 子进程卡死设置页）——放后台线程。
    // status() 同 macOS 分支的理由：已在后台线程，阻塞等待无害。
    // 不能用 `explorer <url>`：explorer 自己解析命令行，带 `?…&…` 查询串的长链接（如飞书
    // 设备码授权页）会被当成路径，打开的是「文档」文件夹而不是浏览器。ShellExecuteW 直接
    // 按 URL 协议关联交给默认浏览器，不经任何命令行解析。
    #[cfg(target_os = "windows")]
    std::thread::spawn(move || shell_open_url(&url));
    // macOS：open 偶发慢（默认浏览器冷启动），放后台线程不挡主线程。
    // spawn_detached 负责拉起后 wait 回收：spawn 后不 wait，Unix 上 Child 被 drop 不会
    // reap，常驻托盘的本进程会积累 <defunct> 僵尸。本函数语义不在乎拉起成败，错误吞掉。
    #[cfg(target_os = "macos")]
    std::thread::spawn(move || {
        let _ = crate::fsutil::spawn_detached(std::process::Command::new("open").arg(&url));
    });
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let _ = url;
    Ok(())
}

/// 用系统的 URL 协议关联打开链接（默认浏览器）。调用方已校验 scheme 只能是 http/https。
#[cfg(target_os = "windows")]
fn shell_open_url(url: &str) {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (verb, file) = (wide("open"), wide(url));
    // SAFETY：两个指针都指向本函数内存活、以 0 结尾的 UTF-16 缓冲；其余参数按文档可为空。
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// 设置/关于页与托盘用：打开官网或本仓库链接。只放行白名单前缀——这些入口是**应用自己**
/// 发起的导航，用户没有机会审视目标，必须收紧到可信域，杜绝被滥用打开任意/恶意目标。
#[tauri::command]
pub(crate) fn open_url(url: String) -> Result<(), String> {
    if !is_allowed_url(&url) {
        return Err("不允许的链接".into());
    }
    spawn_browser(url)
}

/// 对话内容里的链接用：用户**主动点击**模型输出中的 URL，与浏览器/聊天工具的行为一致，
/// 不做域名白名单——但 scheme 必须是 http/https：explorer/open 对 file:、ms-settings: 等
/// scheme 同样来者不拒，任由 transcript 内容触发本地程序是注入通道，不是链接。
#[tauri::command]
pub(crate) fn open_link(url: String) -> Result<(), String> {
    let parsed = url::Url::parse(&url).map_err(|_| "无效链接")?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("只支持 http/https 链接".into());
    }
    spawn_browser(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 退出确认的正文靠 `{n}` 填会话数（window.rs request_quit），改文案时占位符丢了就会显示成
    /// 没有数字的半句话；两种语言都得有一个专门的标题和按钮，不能落到 tr 的兜底空串。
    #[test]
    fn quit_confirm_texts_carry_count_placeholder() {
        for lang in ["zh", "en"] {
            assert!(tr(lang, "quit.confirmMessage").contains("{n}"), "{lang}");
            assert!(!tr(lang, "quit.confirmTitle").is_empty(), "{lang}");
            assert!(!tr(lang, "quit.confirmQuit").is_empty(), "{lang}");
            assert!(!tr(lang, "quit.shellBusy").is_empty(), "{lang}");
        }
    }

    /// 通知标题里的状态词取自词表（与侧栏、灵动岛同一个词），两种语言每个键都有词。
    #[test]
    fn notify_status_words_come_from_the_shared_vocab() {
        assert_eq!(tr("zh", "notify.error"), "出错");
        assert_eq!(tr("zh", "notify.waiting"), "等待输入");
        assert_eq!(tr("zh", "notify.pending.approval"), "待批准");
        assert_eq!(tr("zh", "notify.blocked"), "待处理");
        assert_eq!(tr("en", "notify.error"), "Error");
        assert_eq!(tr("en", "notify.pending.approval"), "Needs approval");
        for lang in ["zh", "en"] {
            for key in [
                "notify.error",
                "notify.waiting",
                "notify.pending.approval",
                "notify.pending.question",
                "notify.pending.plan",
                "notify.pending.gate",
                "notify.blocked",
            ] {
                let (group, word) = notify_status_slot(key).expect(key);
                assert_eq!(tr(lang, key), status_word(lang, group, word), "{lang} {key}");
                assert!(!tr(lang, key).is_empty(), "{lang} {key}");
            }
        }
        // 系统语言等其他取值按中文说，不落空串。
        assert_eq!(status_word("auto", "session", "error"), "出错");
    }

    #[test]
    fn default_agent_defaults_to_claude() {
        assert_eq!(Settings::default().default_agent, "claude");
    }

    #[test]
    fn external_url_allowlist_checks_origin_and_repo_path() {
        assert!(is_allowed_url("https://meowo.io/docs"));
        assert!(is_allowed_url(
            "https://github.com/larrygogo/meowo/releases/latest"
        ));
        assert!(!is_allowed_url("https://meowo.io.evil.example/"));
        assert!(!is_allowed_url(
            "https://github.com/larrygogo/meowo-malware"
        ));
        assert!(!is_allowed_url("https://meowo.io@evil.example/"));
        assert!(!is_allowed_url("https://meowo.io:444/"));
        assert!(!is_allowed_url("http://meowo.io/"));
    }

    #[test]
    fn old_settings_json_without_default_agent_deserializes() {
        // 旧 settings.json 无 default_agent 字段：serde default 兜底 claude，不 panic。
        let v: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(v.default_agent, "claude");
    }

    #[test]
    fn open_link_rejects_non_http_schemes() {
        // 校验只看 scheme 是否放行，不真的打开浏览器——非 windows/macos 的 spawn_browser
        // 是 no-op，windows 上 explorer 对 Err 分支根本不会执行。
        assert!(open_link("javascript:alert(1)".into()).is_err());
        assert!(open_link("file:///C:/Windows/System32/calc.exe".into()).is_err());
        assert!(open_link("ms-settings:display".into()).is_err());
        assert!(open_link("not a url".into()).is_err());
    }

    #[test]
    fn old_settings_json_without_session_open_in_defaults_to_terminal() {
        // 老用户的 settings.json 没有这个字段：必须落到 terminal（= 托管之前的既有习惯），
        // 且不 panic。
        let v: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(v.session_open_in, "terminal");
        assert_eq!(Settings::default().session_open_in, "terminal");
    }

    #[test]
    fn old_settings_json_without_terminal_scrollback_defaults_to_5000() {
        // 老 settings.json 无此字段：serde default 落到历史硬编码的 5000，不 panic。
        let v: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(v.terminal_scrollback, 5000);
        assert_eq!(Settings::default().terminal_scrollback, 5000);
    }

    #[test]
    fn old_settings_json_keeps_awake_while_running_by_default() {
        // 老 settings.json 无此字段：默认开（运行中防止休眠），与 Settings::default 一致。
        let v: Settings = serde_json::from_str("{}").unwrap();
        assert!(v.keep_awake_while_running);
        assert!(Settings::default().keep_awake_while_running);
        let off: Settings =
            serde_json::from_str(r#"{"keep_awake_while_running":false}"#).unwrap();
        assert!(!off.keep_awake_while_running);
    }

    #[test]
    fn old_settings_json_defaults_notification_sound_on() {
        // 老 settings.json 无此字段：提示音保持原来的「有声」。
        let v: Settings = serde_json::from_str("{}").unwrap();
        assert!(v.notification_sound);
        assert!(Settings::default().notification_sound);
        // 已下线的折叠开关（chat_turn_folding / chat_fold_turns）读入即丢，不再写回。
        let legacy: Settings =
            serde_json::from_str(r#"{"notification_sound":false,"chat_turn_folding":false,"chat_fold_turns":false}"#)
                .unwrap();
        assert!(!legacy.notification_sound);
        let out = serde_json::to_string(&legacy).unwrap();
        assert!(!out.contains("chat_turn_folding") && !out.contains("chat_fold_turns"));
    }

    #[test]
    fn session_open_in_round_trips_through_json() {
        let v: Settings = serde_json::from_str(r#"{"session_open_in":"chat"}"#).unwrap();
        assert_eq!(v.session_open_in, "chat");
        // 写回去的值必须原样保住，否则用户改了设置却看不出任何变化。
        let json = serde_json::to_string(&v).unwrap();
        assert!(json.contains(r#""session_open_in":"chat""#));
    }

    #[test]
    fn auto_update_defaults_on_for_new_and_old_settings() {
        assert!(Settings::default().auto_update_enabled);
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(old.auto_update_enabled);
        let disabled: Settings = serde_json::from_str(r#"{"auto_update_enabled":false}"#).unwrap();
        assert!(!disabled.auto_update_enabled);
    }

    #[test]
    fn old_settings_json_without_click_through_defaults_off() {
        // 老 settings.json 无此字段：必须落关闭——升级后贴纸突然不吃鼠标是不可接受的静默变化。
        let v: Settings = serde_json::from_str("{}").unwrap();
        assert!(!v.click_through_enabled);
        assert!(!Settings::default().click_through_enabled);
    }

    #[test]
    fn old_settings_json_without_proxy_defaults_to_system() {
        // 老 settings.json 完全没有 proxy 段 → 跟随系统环境变量（而非直连）。
        let v: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(v.proxy.mode, "system");
        assert!(v.proxy.per_agent.is_empty());
        assert!(v.proxy.validate().is_ok());
    }

    #[test]
    fn per_agent_proxy_roundtrips_through_settings_json() {
        // 设置页写入的形态能原样读回（含 per_agent 覆盖）。
        let src = r#"{"proxy":{"mode":"custom","url":"http://127.0.0.1:7890",
                     "per_agent":{"kimi":{"mode":"off","url":""}}}}"#;
        let v: Settings = serde_json::from_str(src).unwrap();
        assert_eq!(
            v.proxy.resolve(Some("claude")).as_deref(),
            Some("http://127.0.0.1:7890")
        );
        assert_eq!(v.proxy.resolve(Some("kimi")), None);
        let text = serde_json::to_string(&v).unwrap();
        let back: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(back.proxy, v.proxy);
    }

    #[test]
    fn old_settings_without_relay_defaults_off_and_contains_no_secret_field() {
        let v: Settings = serde_json::from_str("{}").unwrap();
        assert!(v.relay.per_agent.is_empty());
        let text = serde_json::to_string(&v).unwrap();
        assert!(!text.contains("api_key"));
        assert!(!text.contains("secret"));
    }

    #[test]
    fn old_settings_json_without_remote_access_defaults_off() {
        // 老 settings.json 无远程字段：开关必须落关闭（唯一监听非 loopback 的功能，
        // 绝不许升级后静默打开），端口落默认、token 落空。
        let v: Settings = serde_json::from_str("{}").unwrap();
        assert!(!v.remote_access_enabled);
        assert_eq!(v.remote_access_port, 18620);
        assert!(v.remote_access_token.is_empty());
    }

    #[test]
    fn old_settings_with_remote_relay_keep_it_enabled() {
        let v: Settings = serde_json::from_str(
            r#"{"remote_direct_relay":"turn://relaysecretfeedface00@203.0.113.5:3478"}"#,
        )
        .unwrap();
        assert!(v.remote_direct_relay_enabled);
        assert!(!Settings::default().remote_direct_relay_enabled);
    }

    #[test]
    fn remote_access_fields_round_trip_through_json() {
        let src = r#"{"remote_access_enabled":true,"remote_access_port":9999,"remote_access_token":"deadbeef"}"#;
        let v: Settings = serde_json::from_str(src).unwrap();
        assert!(v.remote_access_enabled);
        assert_eq!(v.remote_access_port, 9999);
        let json = serde_json::to_string(&v).unwrap();
        assert!(json.contains(r#""remote_access_port":9999"#));
        assert!(json.contains(r#""remote_access_token":"deadbeef""#));
    }

    #[test]
    fn old_settings_json_without_remote_bind_defaults_to_all() {
        // 老 settings.json 无绑定字段:必须落 all(= 0.0.0.0,旧行为),升级不得静默收窄
        // 已开启用户的监听面(手机突然连不上)。
        let v: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(v.remote_access_bind, "all");
        assert_eq!(Settings::default().remote_access_bind, "all");
    }

    /// get_settings / settings-changed 的出口收敛:token 置空下发,其余字段原样。
    /// 持久化路径(落盘 JSON)不受影响,仍由上面的 round_trip 测试钉住。
    #[test]
    fn local_egress_strips_remote_token_only() {
        let s = Settings {
            remote_access_token: "1f1325d4deadbeef".into(),
            remote_direct_relay: "turn://relaysecretfeedface00@203.0.113.5:3478".into(),
            remote_access_port: 18621,
            remote_access_bind: "tailscale".into(),
            ..Default::default()
        };
        let out = without_remote_token(s);
        assert!(out.remote_access_token.is_empty());
        assert_eq!(out.remote_access_port, 18621);
        assert_eq!(out.remote_access_bind, "tailscale");
        let json = serde_json::to_string(&out).unwrap();
        assert!(json.contains(r#""remote_access_token":"""#));
        assert!(!json.contains("deadbeef"));
        assert!(!json.contains("feedface"));
    }

    #[test]
    fn write_failed_reason_is_structured() {
        // T-2（2026-11-12）：前端 errors.ts 按 `settings/write_failed` 前缀（tail）映射，系统原话接在后面。
        let e = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "拒绝访问。 (os error 5)");
        assert_eq!(write_failed(e), "settings/write_failed：拒绝访问。 (os error 5)");
    }

    /// 设置窗口回传的是打开时的整对象快照：由独立命令维护的字段必须以磁盘最新值为准，
    /// 尤其 onboarding_seen——窗口打开期间刚完成引导，一次外观保存不得把它写回 false。
    #[test]
    fn set_settings_preserves_independently_managed_fields() {
        let mut incoming = Settings {
            opacity: 60, // 这次保存真正想改的字段
            ..Default::default()
        };
        let mut current = Settings {
            onboarding_seen: true, // 窗口打开期间完成了引导
            remote_access_token: "freshly-generated".into(), // 期间生成了远程 token
            remote_direct_relay: "turn://relaysecretfeedface00@203.0.113.5:3478".into(),
            remote_direct_relay_enabled: true,
            ..Default::default()
        };
        current.profiles.insert("claude".into(), vec![]); // 期间建过账号
        current
            .active_profile
            .insert("claude".into(), "work".into()); // 期间切了账号
        current
            .default_profile_names
            .insert("claude".into(), "公司号".into());
        // 窗口打开期间贴纸被移动/吸附/置顶（W-17：sticker_window 由贴纸窗独立命令维护）。
        current.sticker_window = StickerWindowState {
            normal_width: Some(420.0),
            normal_height: Some(500.0),
            snap_edge: Some("left".into()),
            pinned: true,
            x: Some(100),
            y: Some(200),
            island_center: None,
            island_monitor: None,
        };

        preserve_independently_managed_fields(&mut incoming, &current);

        assert!(incoming.onboarding_seen, "引导标记不得被旧快照写回 false");
        assert_eq!(
            incoming.remote_access_token, "freshly-generated",
            "远程 token 不得被旧快照的空串抹掉"
        );
        assert_eq!(
            incoming.remote_direct_relay,
            "turn://relaysecretfeedface00@203.0.113.5:3478"
        );
        assert!(incoming.remote_direct_relay_enabled);
        assert!(incoming.profiles.contains_key("claude"));
        assert_eq!(
            incoming.active_profile.get("claude"),
            Some(&"work".to_string())
        );
        assert_eq!(
            incoming.default_profile_names.get("claude"),
            Some(&"公司号".to_string())
        );
        // 其余字段仍以用户提交的快照为准——那才是这次保存的内容。
        assert_eq!(incoming.opacity, 60);
        assert_eq!(
            incoming.sticker_window,
            StickerWindowState {
                normal_width: Some(420.0),
                normal_height: Some(500.0),
                snap_edge: Some("left".into()),
                pinned: true,
                x: Some(100),
                y: Some(200),
                island_center: None,
                island_monitor: None,
            },
            "贴纸几何不得被设置窗旧快照盖掉（W-17）"
        );
    }

    /// W-17：老 settings.json 没有 sticker_window 字段——serde default 给全 None/false（前端据此
    /// 触发 localStorage 旧键一次性迁移），不 panic。
    #[test]
    fn old_settings_json_without_sticker_window_defaults() {
        let v: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(v.sticker_window, StickerWindowState::default());
        assert!(!v.sticker_window.pinned);
    }

    /// W-17 落盘钳值：尺寸越界/非有限数/毒化细条尺寸丢弃（None → 前端回落默认）；
    /// 吸附边只认三值；位置钳到 ±100000；合法值原样保留。
    #[test]
    fn sticker_window_sanitize_rules() {
        let s = sanitize_sticker_window(StickerWindowState {
            normal_width: Some(80.0),            // 细条毒化尺寸（< 最小宽）
            normal_height: Some(f64::NAN),       // 非有限数
            snap_edge: Some("bottom".into()),    // 非法边
            pinned: true,
            x: Some(9_999_999),
            y: Some(-9_999_999),
            island_center: None,
            island_monitor: None,
        });
        assert_eq!(s.normal_width, None);
        assert_eq!(s.normal_height, None);
        assert_eq!(s.snap_edge, None);
        assert!(s.pinned, "pinned 是布尔，无值可钳");
        assert_eq!(s.x, Some(100_000));
        assert_eq!(s.y, Some(-100_000));

        let ok = StickerWindowState {
            normal_width: Some(480.0),
            normal_height: Some(330.0),
            snap_edge: Some("top".into()),
            pinned: false,
            x: Some(-1600), // 多屏负坐标是合法位置
            y: Some(0),
            island_center: None,
            island_monitor: None,
        };
        assert_eq!(sanitize_sticker_window(ok.clone()), ok);
    }

    /// W-17：sticker_window 随 settings.json 整份序列化往返，字段名与前端 windowState.ts 对齐。
    #[test]
    fn sticker_window_round_trips_through_json() {
        let src = r#"{"sticker_window":{"normal_width":400.0,"normal_height":460.0,
                     "snap_edge":"right","pinned":true,"x":120,"y":-40}}"#;
        let v: Settings = serde_json::from_str(src).unwrap();
        assert_eq!(v.sticker_window.normal_width, Some(400.0));
        assert_eq!(v.sticker_window.snap_edge.as_deref(), Some("right"));
        assert!(v.sticker_window.pinned);
        let json = serde_json::to_string(&v).unwrap();
        assert!(json.contains(r#""snap_edge":"right""#));
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.sticker_window, v.sticker_window);
    }

    #[test]
    fn island_visibility_defaults_on_and_round_trips_without_changing_alerts() {
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(serde_json::to_value(&old).unwrap()["island_visible"], true);
        let hidden: Settings = serde_json::from_str(
            r#"{"island_visible":false,"island_strip":true,"island_alerts":["approval"]}"#,
        ).unwrap();
        let saved = serde_json::to_value(hidden).unwrap();
        assert_eq!(saved["island_visible"], false);
        assert_eq!(saved["island_strip"], true);
        assert_eq!(saved["island_alerts"], serde_json::json!(["approval"]));
        assert_eq!(serde_json::to_value(Settings::default()).unwrap()["island_visible"], true);
    }

    #[test]
    fn island_settings_out_of_range_fall_back() {
        let mut s = Settings { island_alert_seconds: 999, island_compact: "huge".into(), ..Settings::default() };
        sanitize_island(&mut s);
        assert_eq!(s.island_alert_seconds, 30);
        assert_eq!(s.island_compact, "counts");
        s.island_alert_seconds = 0;
        s.island_compact = "focus".into();
        sanitize_island(&mut s);
        assert_eq!(s.island_alert_seconds, 2);
        assert_eq!(s.island_compact, "focus");
    }

    /// 二期 #6：系统通知按种类开关，种类与灵动岛一致。老设置文件没有这个字段，
    /// 升级后行为不能变：四类（含回合结束）都照常弹。
    #[test]
    fn notify_kinds_default_on_for_legacy_files() {
        let legacy: Settings = serde_json::from_str(r#"{"notifications_enabled":true}"#).unwrap();
        for kind in ["waiting", "approval", "plan", "blocked", "question", "error"] {
            assert!(notify_kind_enabled(&legacy, kind), "老文件 {kind} 应照常通知");
        }
        assert!(notify_kind_enabled(&Settings::default(), "waiting"));
    }

    #[test]
    fn notify_kinds_follow_switches_and_master() {
        let only_approval: Settings =
            serde_json::from_str(r#"{"notify_kinds":["approval"]}"#).unwrap();
        // 计划确认、屏幕上挂着交互与灵动岛同口径归「等待审批」。
        assert!(notify_kind_enabled(&only_approval, "approval"));
        assert!(notify_kind_enabled(&only_approval, "plan"));
        assert!(notify_kind_enabled(&only_approval, "blocked"));
        assert!(!notify_kind_enabled(&only_approval, "waiting"));
        assert!(!notify_kind_enabled(&only_approval, "error"));
        assert!(!notify_kind_enabled(&only_approval, "question"));
        // 总开关关了，种类全开也不弹。
        let off: Settings = serde_json::from_str(r#"{"notifications_enabled":false}"#).unwrap();
        assert!(!notify_kind_enabled(&off, "error"));
    }

    /// 「取消gh」：旧设置「GitHub 连接方式」（auto / meowo / gh / off）不再有含义。四种值都照常读得进来（字段被忽略），
    /// 下次保存时自然去掉；github.com 是否可用只看有没有 Meowo 的 GitHub 账号（github.rs），没有就视为未添加。
    #[test]
    fn 旧的_github_连接方式_读得进来且不再保存() {
        for old in ["auto", "meowo", "gh", "off"] {
            let s: Settings = serde_json::from_str(&format!(r#"{{"github_connection":"{old}","theme":"dark"}}"#)).unwrap();
            assert_eq!(s.theme, "dark", "{old}：其余设置照常读");
            assert!(!serde_json::to_string(&s).unwrap().contains("github_connection"), "{old}：保存时去掉旧字段");
        }
    }
}

#[test]
fn delegation_native_settings_ignore_the_old_switch() {
    for raw in ["{}", r#"{"delegation_enabled":false}"#, r#"{"delegation_enabled":true}"#] {
        let settings: Settings = serde_json::from_str(raw).unwrap();
        assert!(serde_json::to_value(settings).unwrap().get("delegation_enabled").is_none());
    }
}

//! 对话会话的适配器接口。宿主（[`super`]）只认这一层：新建、恢复、分叉按 Agent 声明的协议找适配器，
//! 发消息、停止、中断按会话登记的适配器分派，不按 Agent 身份分支，也不挨个问各宿主的会话表。
//!
//! 接口划分与「声明了能力就必须有对应方法」的校验取自 Orca 的
//! `structured-agent-session-adapter.ts`、`agent-session-capabilities.ts`、`structured-agent-registry.ts`（MIT）。
//! 三个实现：Claude（stream-json）、Codex（app-server）、ACP（通用实现 + 各家方言）。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use meowo_agent::acp::{acp_permission_tier, codex_permission_policy, AcpTier, ChatProtocol};
use meowo_agent::LaunchOption;

/// 适配器种类，也是会话登记表里记的值。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    Claude,
    Codex,
    KimiKap,
    Acp,
}

/// 能不能从这条会话分出一段新会话（`/fork`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ForkSupport {
    /// 协议都支持（Claude 的 `--fork-session`、Codex 的 `thread/fork`）。
    Always,
    /// 看这家 Agent 握手时有没有声明（ACP 的 `sessionCapabilities.fork`），逐会话判断。
    Declared,
}

/// 能力声明。宿主和界面按这里分支，不按 Agent 名字。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Capabilities {
    pub fork: ForkSupport,
    /// 对话内容由适配器写进 Meowo 的对话日志（界面订阅日志，不再读 CLI 的会话文件）。
    pub writes_journal: bool,
    /// 回合进行中发的话 CLI 自己接得住（Claude 的 stream-json 下一步读到、Codex 并进当前回合）。
    /// 没有这个能力的（ACP 一次只跑一个 session/prompt），界面把回合中发的话放进宿主排队卡片。
    pub mid_turn_input: bool,
}

/// 可选方法。能力声明里打开的，适配器必须在 [`ChatAdapter::optional`] 里列出并真的实现。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Optional {
    Fork,
}

/// 新建、恢复、分叉要用到的启动信息。各适配器自己从启动选择换算权限（ACP/Claude 的权限档、Codex 的策略）。
pub(crate) struct Launch<'a> {
    pub app: tauri::AppHandle,
    pub broker: crate::pty::PtyBroker,
    pub provider: &'a str,
    pub options: &'a [LaunchOption],
    /// 终端会话本来的 argv：各适配器取其程序、按需沿用其余参数。
    pub argv: &'a [String],
    pub cwd: &'a str,
    pub env: &'a [(String, String)],
    pub selections: &'a HashMap<String, String>,
}

impl Launch<'_> {
    fn tier(&self) -> Option<AcpTier> {
        acp_permission_tier(self.options, self.selections)
    }

    fn exe(&self) -> Result<&str, String> {
        self.argv.first().map(String::as_str).ok_or_else(|| "找不到启动命令".to_string())
    }
}

pub(crate) trait ChatAdapter: Sync {
    fn kind(&self) -> Kind;
    fn capabilities(&self) -> Capabilities;
    /// 实现了哪些可选方法（与能力声明一一对应，见 [`validate`]）。
    fn optional(&self) -> &'static [Optional] {
        &[]
    }
    fn start(&self, launch: &Launch) -> Result<i64, String>;
    /// 恢复已结束的会话，沿用原会话行 `sid` 和原生会话 id `prior_id`。
    fn reopen(&self, launch: &Launch, sid: i64, prior_id: &str) -> Result<(), String>;
    fn fork(&self, _launch: &Launch, _native_id: &str) -> Result<i64, String> {
        Err("这个对话不支持分叉".into())
    }
    /// [`ForkSupport::Declared`] 的逐会话判断。
    fn forkable(&self, _sid: i64) -> bool {
        false
    }
    fn prompt(&self, app: tauri::AppHandle, sid: i64, text: String) -> Result<(), String>;
    fn cancel(&self, sid: i64) -> Result<(), String>;
    fn stop(&self, sid: i64) -> Result<(), String>;
    /// CLI 自己报回的当前模式值（维度 = 启动选项 id）：Codex 打开 thread 时应答里的权限档、ACP 的 mode 配置项。
    /// 会话没在跑、或这家不报的返回空。底栏的合并规则见 [`current_modes`]。
    fn reported_modes(&self, _sid: i64) -> Vec<(String, String)> {
        Vec::new()
    }
}

struct ClaudeAdapter;
struct CodexAdapter;
struct KimiKapAdapter;
struct AcpAdapter;

impl ChatAdapter for ClaudeAdapter {
    fn kind(&self) -> Kind {
        Kind::Claude
    }
    fn reported_modes(&self, sid: i64) -> Vec<(String, String)> {
        super::claude::reported_modes(sid)
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities { fork: ForkSupport::Always, writes_journal: true, mid_turn_input: true }
    }
    fn optional(&self) -> &'static [Optional] {
        &[Optional::Fork]
    }
    fn start(&self, l: &Launch) -> Result<i64, String> {
        super::claude::start(l.app.clone(), l.broker.clone(), l.argv, l.cwd, l.env, l.tier())
    }
    fn reopen(&self, l: &Launch, sid: i64, prior_id: &str) -> Result<(), String> {
        super::claude::reopen(l.app.clone(), l.broker.clone(), sid, l.argv, prior_id, l.cwd, l.env, l.tier())
    }
    fn fork(&self, l: &Launch, native_id: &str) -> Result<i64, String> {
        super::claude::fork(l.app.clone(), l.broker.clone(), l.argv, l.cwd, l.env, l.tier(), native_id)
    }
    fn prompt(&self, app: tauri::AppHandle, sid: i64, text: String) -> Result<(), String> {
        super::claude::prompt(app, sid, text)
    }
    fn cancel(&self, sid: i64) -> Result<(), String> {
        super::claude::cancel(sid)
    }
    fn stop(&self, sid: i64) -> Result<(), String> {
        super::claude::stop(sid)
    }
}

impl ChatAdapter for CodexAdapter {
    fn kind(&self) -> Kind {
        Kind::Codex
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities { fork: ForkSupport::Always, writes_journal: true, mid_turn_input: true }
    }
    fn optional(&self) -> &'static [Optional] {
        &[Optional::Fork]
    }
    fn start(&self, l: &Launch) -> Result<i64, String> {
        let policy = codex_permission_policy(l.options, l.selections);
        super::codex::start(l.app.clone(), l.broker.clone(), l.argv, l.cwd, l.env, policy)
    }
    fn reopen(&self, l: &Launch, sid: i64, prior_id: &str) -> Result<(), String> {
        let policy = codex_permission_policy(l.options, l.selections);
        super::codex::reopen(l.app.clone(), l.broker.clone(), sid, l.argv, prior_id, l.cwd, l.env, policy)
    }
    fn fork(&self, l: &Launch, native_id: &str) -> Result<i64, String> {
        let policy = codex_permission_policy(l.options, l.selections);
        super::codex::fork(l.app.clone(), l.broker.clone(), l.argv, l.cwd, l.env, policy, native_id)
    }
    fn prompt(&self, app: tauri::AppHandle, sid: i64, text: String) -> Result<(), String> {
        super::codex::prompt(app, sid, text)
    }
    fn cancel(&self, sid: i64) -> Result<(), String> {
        super::codex::cancel(sid)
    }
    fn stop(&self, sid: i64) -> Result<(), String> {
        super::codex::stop(sid)
    }
    fn reported_modes(&self, sid: i64) -> Vec<(String, String)> {
        super::codex::reported_modes(sid)
    }
}

impl ChatAdapter for AcpAdapter {
    fn kind(&self) -> Kind {
        Kind::Acp
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities { fork: ForkSupport::Declared, writes_journal: true, mid_turn_input: false }
    }
    fn optional(&self) -> &'static [Optional] {
        &[Optional::Fork]
    }
    fn start(&self, l: &Launch) -> Result<i64, String> {
        super::session::start(l.app.clone(), l.broker.clone(), l.provider, l.exe()?, l.cwd, l.env, l.tier())
    }
    fn reopen(&self, l: &Launch, sid: i64, prior_id: &str) -> Result<(), String> {
        super::session::reopen(l.app.clone(), l.broker.clone(), sid, l.provider, l.exe()?, prior_id, l.cwd, l.env, l.tier())
    }
    fn fork(&self, l: &Launch, native_id: &str) -> Result<i64, String> {
        super::session::fork(l.app.clone(), l.broker.clone(), l.provider, l.exe()?, l.cwd, l.env, l.tier(), native_id)
    }
    fn forkable(&self, sid: i64) -> bool {
        super::session::forkable(sid)
    }
    fn prompt(&self, app: tauri::AppHandle, sid: i64, text: String) -> Result<(), String> {
        super::session::prompt(app, sid, text)
    }
    fn cancel(&self, sid: i64) -> Result<(), String> {
        super::session::cancel(sid)
    }
    fn stop(&self, sid: i64) -> Result<(), String> {
        super::session::stop(sid)
    }
    fn reported_modes(&self, sid: i64) -> Vec<(String, String)> {
        super::session::reported_modes(sid)
    }
}

impl ChatAdapter for KimiKapAdapter {
    fn kind(&self) -> Kind {
        Kind::KimiKap
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities { fork: ForkSupport::Always, writes_journal: true, mid_turn_input: true }
    }
    fn optional(&self) -> &'static [Optional] {
        &[Optional::Fork]
    }
    fn start(&self, l: &Launch) -> Result<i64, String> {
        super::kimi_kap::start(l.app.clone(), l.broker.clone(), l.exe()?, l.cwd, l.env, l.selections)
    }
    fn reopen(&self, l: &Launch, sid: i64, prior_id: &str) -> Result<(), String> {
        super::kimi_kap::reopen(l.app.clone(), l.broker.clone(), sid, l.exe()?, prior_id, l.cwd, l.env, l.selections)
    }
    fn fork(&self, l: &Launch, native_id: &str) -> Result<i64, String> {
        super::kimi_kap::fork(l.app.clone(), l.broker.clone(), l.exe()?, l.cwd, l.env, l.selections, native_id)
    }
    fn prompt(&self, app: tauri::AppHandle, sid: i64, text: String) -> Result<(), String> {
        super::kimi_kap::prompt(app, sid, text)
    }
    fn cancel(&self, sid: i64) -> Result<(), String> {
        super::kimi_kap::cancel(sid)
    }
    fn stop(&self, sid: i64) -> Result<(), String> {
        super::kimi_kap::stop(sid)
    }
    fn reported_modes(&self, sid: i64) -> Vec<(String, String)> {
        super::kimi_kap::reported_modes(sid)
    }
}

static ADAPTERS: [&dyn ChatAdapter; 4] = [&ClaudeAdapter, &CodexAdapter, &KimiKapAdapter, &AcpAdapter];

fn by_kind(kind: Kind) -> &'static dyn ChatAdapter {
    let adapter = ADAPTERS.iter().copied().find(|a| a.kind() == kind).expect("每种适配器都登记了");
    // 声明和实现对不上是代码错误，开发版当场暴露（测试 every_adapter_declares_what_it_implements 也守着）。
    debug_assert!(validate(adapter).is_ok(), "{:?}", validate(adapter));
    adapter
}

/// Agent 声明的协议 → 适配器。
pub(crate) fn for_protocol(protocol: &ChatProtocol) -> &'static dyn ChatAdapter {
    by_kind(match protocol {
        ChatProtocol::ClaudeStreamJson => Kind::Claude,
        ChatProtocol::CodexAppServer => Kind::Codex,
        ChatProtocol::KimiKap => Kind::KimiKap,
        ChatProtocol::Acp(_) => Kind::Acp,
    })
}

/// 这家 Agent 的对话会话写不写对话日志。
/// 这家的对话会话回合进行中能直接收话（见 [`Capabilities::mid_turn_input`]）。
pub(crate) fn mid_turn_input(provider: &str) -> bool {
    meowo_agent::registry::by_id(provider)
        .and_then(|a| a.chat_protocol())
        .is_some_and(|p| for_protocol(&p).capabilities().mid_turn_input)
}

pub(crate) fn writes_journal(provider: &str) -> bool {
    meowo_agent::registry::by_id(provider)
        .and_then(|a| a.chat_protocol())
        .is_some_and(|p| for_protocol(&p).capabilities().writes_journal)
}

fn live() -> &'static Mutex<HashMap<i64, Kind>> {
    static LIVE: OnceLock<Mutex<HashMap<i64, Kind>>> = OnceLock::new();
    LIVE.get_or_init(Default::default)
}

/// 宿主把进程登记进自己的会话表时调：之后发消息、停止、中断按这里找适配器。
pub(crate) fn bind(sid: i64, kind: Kind) {
    if let Ok(mut live) = live().lock() {
        live.insert(sid, kind);
    }
}

/// 宿主把会话移出会话表时调（进程退出、被顶掉）。
pub(crate) fn unbind(sid: i64, kind: Kind) {
    if let Ok(mut live) = live().lock() {
        // 同一会话行可能已被新进程顶替成别的种类（恢复时换了协议），不误删。
        if live.get(&sid) == Some(&kind) {
            live.remove(&sid);
        }
    }
}

/// 正在跑的全部对话会话行 id。切账号时要把它们和终端托管的会话一起重启到新账号：
/// 只数 PTY 的话，对话通道的会话数成 0，不弹确认也不重启（用户报障 2026-12-05：「切换账号之后，会话还是原来那个账号下」）。
pub(crate) fn live_ids() -> Vec<i64> {
    live().lock().map(|live| live.keys().copied().collect()).unwrap_or_default()
}

/// 正在跑的对话会话的适配器。
pub(crate) fn of(sid: i64) -> Option<&'static dyn ChatAdapter> {
    let kind = *live().lock().ok()?.get(&sid)?;
    Some(by_kind(kind))
}

/// 对话会话底栏的当前模式值，不读 CLI 的会话文件（规则取自 Orca `reportedCodexSessionOptions`，MIT）：
/// 每个启动选项，用户选过非默认档的用用户选的（宿主每回合都把它带给 CLI，设不上会报错）；
/// 没选、或选的是默认档（「跟 CLI 自己的配置」）的，用 CLI 报回的；都没有就是默认档。
pub(crate) fn current_modes(sid: i64, options: &[LaunchOption], selections: &HashMap<String, String>) -> Vec<(String, String)> {
    let reported = of(sid).map(|a| a.reported_modes(sid)).unwrap_or_default();
    merge_modes(options, selections, &reported)
}

fn merge_modes(options: &[LaunchOption], selections: &HashMap<String, String>, reported: &[(String, String)]) -> Vec<(String, String)> {
    options
        .iter()
        // 模型不是模式：底栏右边的模型选择已经显示它。新建时选了模型（Claude 的 `model` 栏）的会话，原先底栏
        // 多出一颗带盾牌图标的「opus」（2026-12-04 用户截图）。
        .filter(|o| o.id != "model")
        .filter_map(|o| {
            let picked = selections.get(o.id).filter(|v| v.as_str() != o.default);
            let cli = reported.iter().find(|(d, _)| d == o.id).map(|(_, v)| v);
            match picked.or(cli) {
                Some(value) => Some((o.id.to_string(), value.clone())),
                // 只能新建时选、没选也没报的栏（Claude 的模型、计划开关）不当成会话的模式：底栏多出一排
                // 「默认」（第三期 Claude 改走日志后实拍）。会话里能切的栏照旧给默认档，底栏要显示它。
                None if o.switch == meowo_agent::ModeSwitch::LaunchOnly => None,
                None => Some((o.id.to_string(), o.default.to_string())),
            }
        })
        .collect()
}

/// 能力声明和可选方法要一一对应（校验规则取自 Orca 的适配器注册表，MIT）。
pub(crate) fn validate(adapter: &dyn ChatAdapter) -> Result<(), String> {
    let has_fork = adapter.optional().contains(&Optional::Fork);
    match (adapter.capabilities().fork, has_fork) {
        (ForkSupport::Always | ForkSupport::Declared, false) => {
            Err(format!("{:?} 声明能分叉但没有实现", adapter.kind()))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 切账号要靠它把对话会话数进「待重启」：登记了就在，移出后就不在。用大负数 id 避开别的测试。
    #[test]
    fn live_ids_lists_bound_chat_sessions() {
        let sid = -9_100_001;
        bind(sid, Kind::Claude);
        assert!(live_ids().contains(&sid));
        unbind(sid, Kind::Claude);
        assert!(!live_ids().contains(&sid));
    }

    #[test]
    fn every_adapter_declares_what_it_implements() {
        for adapter in ADAPTERS {
            validate(adapter).unwrap();
        }
    }

    #[test]
    fn modes_prefer_the_pick_then_what_the_cli_reports() {
        let options = meowo_agent::registry::by_id("codex").unwrap().launch_options();
        let pick = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<HashMap<_, _>>();
        let reported = vec![("approval".to_string(), "yolo".to_string())];
        let get = |modes: Vec<(String, String)>, d: &str| modes.into_iter().find(|(k, _)| k == d).map(|(_, v)| v);
        // 没选：用 CLI 报的；CLI 不报的维度是默认档
        let m = merge_modes(options, &pick(&[]), &reported);
        assert_eq!(get(m.clone(), "approval").as_deref(), Some("yolo"));
        assert_eq!(get(m, "collaboration").as_deref(), Some("default"));
        // 选了：用选的
        let m = merge_modes(options, &pick(&[("approval", "ask"), ("collaboration", "plan")]), &reported);
        assert_eq!(get(m.clone(), "approval").as_deref(), Some("ask"));
        assert_eq!(get(m, "collaboration").as_deref(), Some("plan"));
        // 选的是默认档（跟 CLI 配置）：仍用 CLI 报的
        let m = merge_modes(options, &pick(&[("approval", "default")]), &reported);
        assert_eq!(get(m, "approval").as_deref(), Some("yolo"));
    }

    /// Claude：只能新建时选的模型、计划开关没选也没报时不进底栏；权限按 CLI 报的。
    #[test]
    fn launch_only_options_need_a_pick_or_a_report() {
        let options = meowo_agent::registry::by_id("claude").unwrap().launch_options();
        let reported = vec![("permission".to_string(), "default".to_string())];
        let m = merge_modes(options, &HashMap::new(), &reported);
        assert_eq!(m, vec![("permission".to_string(), "default".to_string())]);
        let picked = HashMap::from([("work".to_string(), "plan".to_string())]);
        assert!(merge_modes(options, &picked, &reported).contains(&("work".to_string(), "plan".to_string())));
        // 新建时选的模型不进底栏的模式：模型选择另有一颗按钮。
        let picked = HashMap::from([("model".to_string(), "opus".to_string())]);
        assert!(merge_modes(options, &picked, &reported).iter().all(|(dimension, _)| dimension != "model"));
    }

    #[test]
    fn each_kind_has_exactly_one_adapter() {
        for kind in [Kind::Claude, Kind::Codex, Kind::KimiKap, Kind::Acp] {
            assert_eq!(ADAPTERS.iter().filter(|a| a.kind() == kind).count(), 1, "{kind:?}");
        }
    }

    #[test]
    fn validate_rejects_mismatch() {
        struct Liar;
        impl ChatAdapter for Liar {
            fn kind(&self) -> Kind {
                Kind::Acp
            }
            fn capabilities(&self) -> Capabilities {
                Capabilities { fork: ForkSupport::Always, writes_journal: false, mid_turn_input: true }
            }
            fn start(&self, _: &Launch) -> Result<i64, String> {
                Err(String::new())
            }
            fn reopen(&self, _: &Launch, _: i64, _: &str) -> Result<(), String> {
                Err(String::new())
            }
            fn prompt(&self, _: tauri::AppHandle, _: i64, _: String) -> Result<(), String> {
                Err(String::new())
            }
            fn cancel(&self, _: i64) -> Result<(), String> {
                Err(String::new())
            }
            fn stop(&self, _: i64) -> Result<(), String> {
                Err(String::new())
            }
        }
        assert!(validate(&Liar).is_err());
    }

    #[test]
    fn bind_and_unbind_route_by_session() {
        bind(-901, Kind::Codex);
        assert_eq!(of(-901).map(|a| a.kind()), Some(Kind::Codex));
        unbind(-901, Kind::Acp);
        assert!(of(-901).is_some(), "别的种类不误删");
        unbind(-901, Kind::Codex);
        assert!(of(-901).is_none());
    }
}

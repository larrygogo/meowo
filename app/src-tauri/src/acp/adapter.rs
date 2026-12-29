//! 对话会话的适配器接口。宿主（[`super`]）只认这一层：新建、恢复、分叉、热切模式、撤回、继续、接管
//! 均按 Agent 声明的协议找适配器或按会话登记的适配器分派，不按 Agent 身份分支，也不挨个问各宿主的会话表。
//!
//! 接口划分与「声明了能力就必须有对应方法」的校验取自 Orca 的
//! `structured-agent-session-adapter.ts`、`agent-session-capabilities.ts`、`structured-agent-registry.ts`（MIT）。
//! 五个实现：Claude（stream-json）、Codex（app-server）、Kimi（KAP 1.0.0）、OpenCode（HTTP+SSE）、ACP（通用）。

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use meowo_agent::acp::{acp_permission_tier, codex_permission_policy, AcpTier, ChatProtocol};
use meowo_agent::{AgentPlugin, LaunchOption};
use meowo_protocol::ipc::{ChatMidTurnDelivery, ChatTaskStop, ChatUndoScope};

/// 适配器种类，也是会话登记表里记的值。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    Claude,
    Codex,
    KimiKap,
    OpencodeHttp,
    Acp,
}

/// 能不能从这条会话分出一段新会话（`/fork`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ForkSupport {
    /// 协议都支持（Claude `--fork-session`、Codex `thread/fork`、Kimi `:fork`、OpenCode `/fork`）。
    Always,
    /// 看这家 Agent 握手时有没有声明（ACP 的 `sessionCapabilities.fork`），逐会话判断。
    Declared,
}

/// 结构化发话载荷：前端可把附件路径与正文分开传来，支持原生多模态的协议直接以图片块/文件上传发送，
/// 不支持的协议经 [`PromptInput::to_plain_text`] 回退为路径拼入正文。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PromptInput {
    pub text: String,
    pub attachments: Vec<String>,
    // 只在宿主构造，不从 IPC、用户文本或历史消息推断来源。
    delegation: bool,
    /// 换引擎后带给新引擎的前文（[`super::handoff_context`]）。只进发给 CLI 的正文，不进日志和标题。
    pub context: Option<String>,
}

impl PromptInput {
    pub(crate) fn plain(text: String) -> Self {
        Self { text, ..Self::default() }
    }

    pub(crate) fn user(text: String, attachments: Vec<String>) -> Self {
        Self { text, attachments, ..Self::default() }
    }

    #[cfg(test)]
    pub(crate) fn delegation(text: String) -> Self {
        Self { text, delegation: true, ..Self::default() }
    }

    pub(crate) fn delegation_with_attachments(text: String, attachments: Vec<String>) -> Self {
        Self { text, attachments, delegation: true, ..Self::default() }
    }

    pub(crate) fn is_delegation(&self) -> bool {
        self.delegation
    }

    /// 委派事件已单独保存。它启动真实回合，但不能成为用户首句、最近输入或自动标题的来源。
    pub(crate) fn record_start(&self, db: &meowo_store::Store, sid: i64, now: i64) {
        if self.delegation {
            let _ = db.touch_session_turn_open(sid, now);
        } else {
            let text = self.to_plain_text();
            let _ = db.on_user_prompt(sid, &text, now);
            let _ = db.set_last_user_text(sid, &text, now);
        }
        let _ = db.set_session_status(sid, meowo_store::SessionStatus::Running, now);
    }

    /// 供对话日志显示、不支持原生附件的协议回退、以及非图片附件降级使用。
    pub(crate) fn to_plain_text(&self) -> String {
        self.text_with_paths(self.attachments.iter().map(String::as_str))
    }

    /// 发给 CLI 的正文：前文 + [`Self::text_with_paths`]。
    pub(super) fn wire_text<'a>(&'a self, paths: impl IntoIterator<Item = &'a str>) -> String {
        let text = self.text_with_paths(paths);
        match &self.context {
            Some(context) => format!("{context}{text}"),
            None => text,
        }
    }

    /// 只按完整路径行去重。目录名、文件名和扩展名都可能互为前缀。
    pub(super) fn text_with_paths<'a>(&'a self, paths: impl IntoIterator<Item = &'a str>) -> String {
        let mut paths = paths.into_iter().peekable();
        if paths.peek().is_none() {
            return self.text.clone();
        }
        let mut seen: std::collections::HashSet<_> = self.text.lines().map(str::trim).collect();
        let mut out = self.text.trim_end().to_string();
        for path in paths {
            let trimmed = path.trim();
            if trimmed.is_empty() || !seen.insert(trimmed) {
                continue;
            }
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(trimmed);
        }
        out
    }
}

/// 按扩展名识别常见图片 MIME，供各协议把本地图片编码或上传为原生多模态内容块。
pub(crate) fn image_mime(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

/// 能力声明。宿主和界面按这里分支，不按 Agent 名字。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Capabilities {
    pub fork: ForkSupport,
    /// 对话内容由适配器写进 Meowo 的对话日志（界面订阅日志，不再读 CLI 的会话文件）。
    pub writes_journal: bool,
    /// 回合进行中发的话 CLI 自己接得住（Claude stream-json、Codex turn/start、Kimi KAP /steer、OpenCode prompt_async）。
    /// 没有这个能力的（ACP 一次只跑一个 session/prompt），界面把回合中发的话放进宿主排队卡片。
    pub mid_turn_delivery: Option<ChatMidTurnDelivery>,
    /// 支持原生多模态附件（图片块/文件上传），非图片附件自动降级为路径文本。
    pub native_attachments: bool,
    /// 支持撤回上一轮（Kimi KAP `:undo`、OpenCode `/revert`、Codex `thread/rollback`）。
    pub undo_scope: Option<ChatUndoScope>,
    /// 支持中断/失败后原位续跑上一轮（Kimi KAP `:continue`）。
    pub continue_turn: bool,
    /// 支持接管被另一终端/窗口占用的会话（Kimi KAP `:takeover`）。
    pub takeover: bool,
    /// 能单独停下哪些子任务和后台命令。
    pub task_stop: Option<ChatTaskStop>,
}

/// 可选方法。能力声明里打开的，适配器必须在 [`ChatAdapter::optional`] 里列出并真的实现。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Optional {
    Fork,
    Undo,
    Continue,
    Takeover,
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
    /// 新建的原生会话接到这条已有的对话上（对话里换引擎）；None = 另建会话行。只有 `start` 看它。
    pub adopt: Option<&'a Adopt>,
}

/// 换引擎时要接管的会话行。`expected` 是换之前的原生会话 id，对不上说明会话已被别处换过。
pub(crate) struct Adopt {
    pub sid: i64,
    pub expected: String,
    /// 换下来的引擎看到的日志位置。
    pub seen: i64,
    /// 存进会话行的启动选择（带对话标记、账号标记），和传给进程的那份不同。
    pub launch_args: String,
}

impl Launch<'_> {
    fn tier(&self) -> Option<AcpTier> {
        acp_permission_tier(self.options, self.selections)
    }

    fn exe(&self) -> Result<&str, String> {
        self.argv.first().map(String::as_str).ok_or_else(|| "找不到启动命令".to_string())
    }
}

/// 会话进行中热切模式时传给适配器的上下文，避免 `acp/mod.rs` 按协议分支。
pub(crate) struct ModeSwitchCtx<'a> {
    pub session_id: i64,
    pub agent: &'static dyn AgentPlugin,
    pub permission_option: Option<&'static str>,
    pub after: &'a HashMap<String, String>,
    pub changed: &'a [&'a str],
    pub was_tier: Option<AcpTier>,
    pub now_tier: Option<AcpTier>,
}

impl ModeSwitchCtx<'_> {
    fn only(&self, allowed: &[&str]) -> bool {
        self.changed
            .iter()
            .all(|k| allowed.contains(k) || Some(*k) == self.permission_option)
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
    fn prompt(&self, app: tauri::AppHandle, sid: i64, input: PromptInput) -> Result<(), String>;
    fn cancel(&self, sid: i64) -> Result<(), String>;
    fn stop(&self, sid: i64) -> Result<(), String>;
    /// 单独停下一个子任务或后台命令，`item` 是它在对话日志里的条目 id。
    fn stop_task(&self, _sid: i64, _item: &str) -> Result<(), String> {
        Err("chat/task_stop_unsupported".into())
    }
    /// 撤回上一轮（或指定回合 id）。
    fn undo(&self, _app: tauri::AppHandle, _sid: i64, _turn_id: Option<&str>) -> Result<(), String> {
        Err("这个对话不支持撤回上一轮".into())
    }
    /// 中断或失败后继续上一轮。
    fn continue_turn(&self, _app: tauri::AppHandle, _sid: i64) -> Result<(), String> {
        Err("这个对话不支持继续上一轮".into())
    }
    /// 接管被外部窗口占用的会话。
    fn takeover(&self, _sid: i64) -> Result<(), String> {
        Err("这个对话不支持接管占用".into())
    }
    /// 会话进行中写模式变更前的选择规整（仅 Claude 需要把权限栏里的 `plan` 折进 `work`）。
    fn fold_selections(
        &self,
        _options: &[LaunchOption],
        _permission_option: Option<&str>,
        _modes: &mut HashMap<String, String>,
    ) {
    }
    /// 会话进行中热切模式；`Ok(true)` 表示当场或下一句生效，`Ok(false)` 表示下次重开生效。
    fn apply_modes(&self, ctx: &ModeSwitchCtx) -> Result<bool, String>;
    /// 对话里切不了的模式栏 id（默认空，ACP 按 `plan_option` 过滤）。
    fn fixed_modes(&self, _agent: &'static dyn AgentPlugin) -> Vec<String> {
        Vec::new()
    }
    /// 这家能不能带子任务。默认不能。
    fn delegator(&self) -> Option<&'static dyn super::delegator::Delegator> {
        None
    }
    /// CLI 自己报回的当前模式值（维度 = 启动选项 id）。
    fn reported_modes(&self, _sid: i64) -> Vec<(String, String)> {
        Vec::new()
    }
}

struct ClaudeAdapter;
struct CodexAdapter;
struct KimiKapAdapter;
struct OpencodeHttpAdapter;
struct AcpAdapter;

impl ChatAdapter for ClaudeAdapter {
    fn kind(&self) -> Kind {
        Kind::Claude
    }
    fn reported_modes(&self, sid: i64) -> Vec<(String, String)> {
        super::claude::reported_modes(sid)
    }
    fn delegator(&self) -> Option<&'static dyn super::delegator::Delegator> {
        Some(&super::delegator::Claude)
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            fork: ForkSupport::Always,
            writes_journal: true,
            mid_turn_delivery: Some(ChatMidTurnDelivery::CurrentTurn),
            native_attachments: true,
            undo_scope: None,
            continue_turn: false,
            takeover: false,
            task_stop: Some(ChatTaskStop::All),
        }
    }
    fn optional(&self) -> &'static [Optional] {
        &[Optional::Fork]
    }
    fn start(&self, l: &Launch) -> Result<i64, String> {
        super::claude::start(l.app.clone(), l.broker.clone(), l.argv, l.cwd, l.env, l.tier(), l.selections, l.adopt)
    }
    fn reopen(&self, l: &Launch, sid: i64, prior_id: &str) -> Result<(), String> {
        super::claude::reopen(l.app.clone(), l.broker.clone(), sid, l.argv, prior_id, l.cwd, l.env, l.tier(), l.selections)
    }
    fn fork(&self, l: &Launch, native_id: &str) -> Result<i64, String> {
        super::claude::fork(l.app.clone(), l.broker.clone(), l.argv, l.cwd, l.env, l.tier(), native_id)
    }
    fn prompt(&self, app: tauri::AppHandle, sid: i64, input: PromptInput) -> Result<(), String> {
        super::claude::prompt(app, sid, input)
    }
    fn cancel(&self, sid: i64) -> Result<(), String> {
        super::claude::cancel(sid)
    }
    fn stop(&self, sid: i64) -> Result<(), String> {
        super::claude::stop(sid)
    }
    fn stop_task(&self, sid: i64, item: &str) -> Result<(), String> {
        super::claude::stop_task(sid, item)
    }
    fn fold_selections(
        &self,
        options: &[LaunchOption],
        permission_option: Option<&str>,
        modes: &mut HashMap<String, String>,
    ) {
        // stream-json 宿主：权限栏里选「计划模式」（终端 Shift+Tab 循环里的那一档）记成计划开关，权限档不动；
        // 在权限栏选了别的档就把计划关掉，免得下次打开又落回计划。两者都是 --permission-mode。
        super::fold_plan_into_work(options, permission_option, modes);
    }
    fn apply_modes(&self, ctx: &ModeSwitchCtx) -> Result<bool, String> {
        let entering_full_access =
            ctx.now_tier == Some(AcpTier::FullAccess) && ctx.was_tier != Some(AcpTier::FullAccess);
        // 进完全访问要 --dangerously-skip-permissions 启动参数，下次打开生效；从完全访问收紧当场切。
        if !ctx.only(&["work"]) || entering_full_access {
            return Ok(false);
        }
        const LIVE: &[&str] = &["default", "acceptEdits", "auto", "dontAsk", "plan"];
        let picked = ctx.permission_option.and_then(|id| ctx.after.get(id)).map(String::as_str);
        let mode = if ctx.after.get("work").map(String::as_str) == Some("plan") {
            Some("plan")
        } else {
            match picked {
                Some("own") | None => Some("default"),
                Some("bypassPermissions") => Some("bypassPermissions"),
                other => other.filter(|mode| LIVE.contains(mode)),
            }
        };
        let Some(mode) = mode else { return Ok(false) };
        super::claude::set_permission_mode(ctx.session_id, mode).map(|_| true)
    }
}

impl ChatAdapter for CodexAdapter {
    fn kind(&self) -> Kind {
        Kind::Codex
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            fork: ForkSupport::Always,
            writes_journal: true,
            mid_turn_delivery: Some(ChatMidTurnDelivery::CurrentTurn),
            native_attachments: true,
            undo_scope: Some(ChatUndoScope::Conversation),
            continue_turn: false,
            takeover: false,
            task_stop: Some(ChatTaskStop::Subagents),
        }
    }
    fn optional(&self) -> &'static [Optional] {
        &[Optional::Fork, Optional::Undo]
    }
    fn start(&self, l: &Launch) -> Result<i64, String> {
        let policy = codex_permission_policy(l.options, l.selections);
        super::codex::start(l.app.clone(), l.broker.clone(), l.argv, l.cwd, l.env, policy, l.adopt)
    }
    fn reopen(&self, l: &Launch, sid: i64, prior_id: &str) -> Result<(), String> {
        let policy = codex_permission_policy(l.options, l.selections);
        super::codex::reopen(l.app.clone(), l.broker.clone(), sid, l.argv, prior_id, l.cwd, l.env, policy)
    }
    fn fork(&self, l: &Launch, native_id: &str) -> Result<i64, String> {
        let policy = codex_permission_policy(l.options, l.selections);
        super::codex::fork(l.app.clone(), l.broker.clone(), l.argv, l.cwd, l.env, policy, native_id)
    }
    fn prompt(&self, app: tauri::AppHandle, sid: i64, input: PromptInput) -> Result<(), String> {
        super::codex::prompt(app, sid, input)
    }
    fn cancel(&self, sid: i64) -> Result<(), String> {
        super::codex::cancel(sid)
    }
    fn stop(&self, sid: i64) -> Result<(), String> {
        super::codex::stop(sid)
    }
    fn stop_task(&self, sid: i64, item: &str) -> Result<(), String> {
        super::codex::stop_task(sid, item)
    }
    fn undo(&self, app: tauri::AppHandle, sid: i64, _turn_id: Option<&str>) -> Result<(), String> {
        super::codex::undo_turn(app, sid)
    }
    fn apply_modes(&self, ctx: &ModeSwitchCtx) -> Result<bool, String> {
        // 计划、权限档每回合从存档读、带进 turn/start，下一句就生效；模型下次打开生效。
        Ok(ctx.only(&["collaboration"]))
    }
    fn reported_modes(&self, sid: i64) -> Vec<(String, String)> {
        super::codex::reported_modes(sid)
    }
    fn delegator(&self) -> Option<&'static dyn super::delegator::Delegator> {
        Some(&super::delegator::Codex)
    }
}

impl ChatAdapter for KimiKapAdapter {
    fn kind(&self) -> Kind {
        Kind::KimiKap
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            fork: ForkSupport::Always,
            writes_journal: true,
            mid_turn_delivery: Some(ChatMidTurnDelivery::Agent),
            native_attachments: true,
            undo_scope: Some(ChatUndoScope::Conversation),
            continue_turn: true,
            takeover: true,
            task_stop: None,
        }
    }
    fn optional(&self) -> &'static [Optional] {
        &[Optional::Fork, Optional::Undo, Optional::Continue, Optional::Takeover]
    }
    fn start(&self, l: &Launch) -> Result<i64, String> {
        super::kap::start(l.app.clone(), l.broker.clone(), l.exe()?, l.cwd, l.env, l.selections, l.adopt)
    }
    fn reopen(&self, l: &Launch, sid: i64, prior_id: &str) -> Result<(), String> {
        super::kap::reopen(l.app.clone(), l.broker.clone(), sid, l.exe()?, prior_id, l.cwd, l.env, l.selections)
    }
    fn fork(&self, l: &Launch, native_id: &str) -> Result<i64, String> {
        super::kap::fork(l.app.clone(), l.broker.clone(), l.exe()?, l.cwd, l.env, l.selections, native_id, None)
    }
    fn prompt(&self, app: tauri::AppHandle, sid: i64, input: PromptInput) -> Result<(), String> {
        super::kap::prompt(app, sid, input)
    }
    fn cancel(&self, sid: i64) -> Result<(), String> {
        super::kap::cancel(sid)
    }
    fn stop(&self, sid: i64) -> Result<(), String> {
        super::kap::stop(sid)
    }
    fn undo(&self, app: tauri::AppHandle, sid: i64, turn_id: Option<&str>) -> Result<(), String> {
        super::kap::undo_turn(app, sid, turn_id)
    }
    fn continue_turn(&self, app: tauri::AppHandle, sid: i64) -> Result<(), String> {
        super::kap::continue_turn(app, sid)
    }
    fn takeover(&self, sid: i64) -> Result<(), String> {
        super::kap::takeover(sid)
    }
    fn apply_modes(&self, ctx: &ModeSwitchCtx) -> Result<bool, String> {
        if !ctx.only(&["work"]) {
            return Err(format!("{} 在对话里切不了这一项", ctx.agent.display_name()));
        }
        let permission = ctx
            .permission_option
            .filter(|id| ctx.changed.contains(id))
            .and_then(|id| ctx.after.get(id))
            .map(String::as_str);
        let plan = ctx
            .changed
            .contains(&"work")
            .then(|| ctx.after.get("work").map(String::as_str) == Some("plan"));
        super::kap::apply_profile(ctx.session_id, permission, plan, None, None).map(|_| true)
    }
    fn reported_modes(&self, sid: i64) -> Vec<(String, String)> {
        super::kap::reported_modes(sid)
    }
}

impl ChatAdapter for OpencodeHttpAdapter {
    fn kind(&self) -> Kind {
        Kind::OpencodeHttp
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            fork: ForkSupport::Always,
            writes_journal: true,
            mid_turn_delivery: Some(ChatMidTurnDelivery::Agent),
            native_attachments: true,
            undo_scope: Some(ChatUndoScope::Workspace),
            continue_turn: false,
            takeover: false,
            task_stop: None,
        }
    }
    fn optional(&self) -> &'static [Optional] {
        &[Optional::Fork, Optional::Undo]
    }
    fn start(&self, l: &Launch) -> Result<i64, String> {
        super::opencode::start(l.app.clone(), l.broker.clone(), l.exe()?, l.cwd, l.env, l.tier(), l.selections, l.adopt)
    }
    fn reopen(&self, l: &Launch, sid: i64, prior_id: &str) -> Result<(), String> {
        super::opencode::reopen(
            l.app.clone(),
            l.broker.clone(),
            sid,
            l.exe()?,
            prior_id,
            l.cwd,
            l.env,
            l.tier(),
            l.selections,
        )
    }
    fn fork(&self, l: &Launch, native_id: &str) -> Result<i64, String> {
        super::opencode::fork(
            l.app.clone(),
            l.broker.clone(),
            l.exe()?,
            l.cwd,
            l.env,
            l.tier(),
            l.selections,
            native_id,
        )
    }
    fn prompt(&self, app: tauri::AppHandle, sid: i64, input: PromptInput) -> Result<(), String> {
        super::opencode::prompt(app, sid, input)
    }
    fn cancel(&self, sid: i64) -> Result<(), String> {
        super::opencode::cancel(sid)
    }
    fn stop(&self, sid: i64) -> Result<(), String> {
        super::opencode::stop(sid)
    }
    fn undo(&self, app: tauri::AppHandle, sid: i64, turn_id: Option<&str>) -> Result<(), String> {
        super::opencode::undo_turn(app, sid, turn_id)
    }
    fn apply_modes(&self, ctx: &ModeSwitchCtx) -> Result<bool, String> {
        if !ctx.only(&["agent"]) {
            return Err(format!("{} 在对话里切不了这一项", ctx.agent.display_name()));
        }
        if let Some(agent_name) = ctx.after.get("agent") {
            super::opencode::set_agent(ctx.session_id, agent_name)?;
        }
        Ok(true)
    }
    fn reported_modes(&self, sid: i64) -> Vec<(String, String)> {
        super::opencode::reported_modes(sid)
    }
}

impl ChatAdapter for AcpAdapter {
    fn kind(&self) -> Kind {
        Kind::Acp
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            fork: ForkSupport::Declared,
            writes_journal: true,
            mid_turn_delivery: None,
            native_attachments: false,
            undo_scope: None,
            continue_turn: false,
            takeover: false,
            task_stop: None,
        }
    }
    fn optional(&self) -> &'static [Optional] {
        &[Optional::Fork]
    }
    fn start(&self, l: &Launch) -> Result<i64, String> {
        super::session::start(
            l.app.clone(),
            l.broker.clone(),
            l.provider,
            l.exe()?,
            l.cwd,
            l.env,
            l.tier(),
            l.adopt,
            l.selections,
        )
    }
    fn reopen(&self, l: &Launch, sid: i64, prior_id: &str) -> Result<(), String> {
        super::session::reopen(l.app.clone(), l.broker.clone(), sid, l.provider, l.exe()?, prior_id, l.cwd, l.env, l.tier())
    }
    fn fork(&self, l: &Launch, native_id: &str) -> Result<i64, String> {
        super::session::fork(
            l.app.clone(),
            l.broker.clone(),
            l.provider,
            l.exe()?,
            l.cwd,
            l.env,
            l.tier(),
            native_id,
            l.selections,
        )
    }
    fn forkable(&self, sid: i64) -> bool {
        super::session::forkable(sid)
    }
    fn prompt(&self, app: tauri::AppHandle, sid: i64, input: PromptInput) -> Result<(), String> {
        super::session::prompt(app, sid, input.to_plain_text())
    }
    fn cancel(&self, sid: i64) -> Result<(), String> {
        super::session::cancel(sid)
    }
    fn stop(&self, sid: i64) -> Result<(), String> {
        super::session::stop(sid)
    }
    fn apply_modes(&self, ctx: &ModeSwitchCtx) -> Result<bool, String> {
        let Some(spec) = ctx.agent.acp() else { return Ok(false) };
        let plan_only: Vec<&str> = spec.plan_option.into_iter().collect();
        if !ctx.only(&plan_only) {
            return Err(format!("{} 在对话里切不了这一项", ctx.agent.display_name()));
        }
        if ctx.changed.iter().all(|k| Some(*k) != ctx.permission_option) {
            return Ok(true);
        }
        let full_access_involved =
            ctx.was_tier == Some(AcpTier::FullAccess) || ctx.now_tier == Some(AcpTier::FullAccess);
        if full_access_involved && (!spec.full_access_args.is_empty() || spec.full_access_answers_requests) {
            return Ok(false);
        }
        let Some(tier) = ctx.now_tier else {
            return Ok(false);
        };
        super::session::set_tier(ctx.session_id, spec, tier).map(|_| true)
    }
    fn fixed_modes(&self, agent: &'static dyn AgentPlugin) -> Vec<String> {
        let Some(spec) = agent.acp() else { return Vec::new() };
        agent
            .launch_options()
            .iter()
            .filter(|o| o.id != "permission" && o.id != "approval" && o.id != "model" && Some(o.id) != spec.plan_option)
            .map(|o| o.id.to_string())
            .collect()
    }
    fn reported_modes(&self, sid: i64) -> Vec<(String, String)> {
        super::session::reported_modes(sid)
    }
}

static ADAPTERS: [&dyn ChatAdapter; 5] = [
    &ClaudeAdapter,
    &CodexAdapter,
    &KimiKapAdapter,
    &OpencodeHttpAdapter,
    &AcpAdapter,
];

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
        ChatProtocol::OpencodeHttp => Kind::OpencodeHttp,
        ChatProtocol::Acp(_) => Kind::Acp,
    })
}

/// 查这家 Agent 的对话协议能力集合（供宿主、队列、DTO 统一使用，不按名字分支）。
pub(crate) fn capabilities(provider: &str) -> Option<Capabilities> {
    meowo_agent::registry::by_id(provider)
        .and_then(|a| a.chat_protocol())
        .map(|p| protocol_capabilities(&p))
}

fn protocol_capabilities(protocol: &ChatProtocol) -> Capabilities {
    let mut caps = for_protocol(protocol).capabilities();
    if let ChatProtocol::Acp(spec) = protocol {
        if super::acp_dialect::of(spec.dialect).concurrent_steer {
            caps.mid_turn_delivery = Some(ChatMidTurnDelivery::CurrentTurn);
        }
    }
    caps
}

/// 这家的对话会话回合进行中能直接收话（见 [`Capabilities::mid_turn_delivery`]）。
pub(crate) fn mid_turn_input(provider: &str) -> bool {
    capabilities(provider).is_some_and(|c| c.mid_turn_delivery.is_some())
}

/// 这家 Agent 的对话会话写不写对话日志。
pub(crate) fn writes_journal(provider: &str) -> bool {
    capabilities(provider).is_some_and(|c| c.writes_journal)
}

struct LiveSession {
    kind: Kind,
    shells: HashSet<String>,
    subagents: HashSet<String>,
}

fn live() -> &'static Mutex<HashMap<i64, LiveSession>> {
    static LIVE: OnceLock<Mutex<HashMap<i64, LiveSession>>> = OnceLock::new();
    LIVE.get_or_init(Default::default)
}

/// 终端记录未必包含对话协议的后台回执。只在当前宿主的生命周期内按日志条目去重，
/// 会话退出即清空。Claude 已按 Stop 清单对账，不能再用较早的日志覆盖清单。
pub(crate) fn track_background(sid: i64, item_id: &str, tool: meowo_protocol::ipc::ToolKind, running: bool) {
    use meowo_protocol::ipc::ToolKind;
    let Ok(mut live) = live().lock() else { return };
    let Some(session) = live.get_mut(&sid) else { return };
    let items = match (tool, session.kind) {
        // ACP 的异步委派由磁盘对账收尾，不能让早期日志盖住已结算的结果。
        (ToolKind::Agent, Kind::KimiKap) => &mut session.subagents,
        (ToolKind::Run, Kind::Codex | Kind::KimiKap) => &mut session.shells,
        _ => return,
    };
    if running {
        items.insert(item_id.to_owned());
    } else {
        items.remove(item_id);
    }
}

#[derive(Default)]
pub(crate) struct BackgroundCounts {
    pub shells: u32,
    pub subagents: u32,
}

impl BackgroundCounts {
    pub(crate) fn busy(&self) -> bool {
        self.shells > 0 || self.subagents > 0
    }

    /// 转录记录与对话日志可能描述同一项活动，不能相加。
    pub(crate) fn merge(&self, shells: &mut u32, subagents: &mut u32) {
        *shells = (*shells).max(self.shells);
        *subagents = (*subagents).max(self.subagents);
    }
}

pub(crate) fn background_counts(sid: i64) -> BackgroundCounts {
    live().lock().ok().and_then(|all| all.get(&sid).map(|s| BackgroundCounts {
        shells: s.shells.len() as u32,
        subagents: s.subagents.len() as u32,
    })).unwrap_or_default()
}

/// 分页首屏只按当前存活的任务补取日志，不扫描历次回合里的工具输出。
pub(crate) fn background_ids(sid: i64) -> Vec<String> {
    let Ok(live) = live().lock() else { return Vec::new() };
    let Some(session) = live.get(&sid) else { return Vec::new() };
    session.shells.iter().chain(&session.subagents).cloned().collect()
}

/// 宿主把进程登记进自己的会话表时调：之后发消息、停止、中断按这里找适配器。
pub(crate) fn bind(sid: i64, kind: Kind) {
    if let Ok(mut live) = live().lock() {
        live.insert(sid, LiveSession { kind, shells: HashSet::new(), subagents: HashSet::new() });
    }
}

/// 宿主把会话移出会话表时调（进程退出、被顶掉）。
pub(crate) fn unbind(sid: i64, kind: Kind) {
    if let Ok(mut live) = live().lock() {
        // 同一会话行可能已被新进程顶替成别的种类（恢复时换了协议），不误删。
        if live.get(&sid).map(|s| s.kind) == Some(kind) {
            live.remove(&sid);
        }
    }
}

/// 正在跑的全部对话会话行 id。切账号时要把它们和终端托管的会话一起重启到新账号。
pub(crate) fn live_ids() -> Vec<i64> {
    live().lock().map(|live| live.keys().copied().collect()).unwrap_or_default()
}

/// 正在跑的对话会话的适配器。
pub(crate) fn of(sid: i64) -> Option<&'static dyn ChatAdapter> {
    let kind = live().lock().ok()?.get(&sid)?.kind;
    Some(by_kind(kind))
}

/// 对话会话底栏的当前模式值，不读 CLI 的会话文件（规则取自 Orca `reportedCodexSessionOptions`，MIT）。
pub(crate) fn current_modes(
    sid: i64,
    options: &[LaunchOption],
    selections: &HashMap<String, String>,
) -> Vec<(String, String)> {
    let reported = of(sid).map(|a| a.reported_modes(sid)).unwrap_or_default();
    merge_modes(options, selections, &reported)
}

fn merge_modes(
    options: &[LaunchOption],
    selections: &HashMap<String, String>,
    reported: &[(String, String)],
) -> Vec<(String, String)> {
    options
        .iter()
        .filter(|o| o.id != "model")
        .filter_map(|o| {
            let picked = selections.get(o.id).filter(|v| v.as_str() != o.default);
            let cli = reported.iter().find(|(d, _)| d == o.id).map(|(_, v)| v);
            match picked.or(cli) {
                Some(value) => Some((o.id.to_string(), value.clone())),
                None if o.switch == meowo_agent::ModeSwitch::LaunchOnly => None,
                None => Some((o.id.to_string(), o.default.to_string())),
            }
        })
        .collect()
}

/// 能力声明和可选方法要一一对应（校验规则取自 Orca 的适配器注册表，MIT）。
pub(crate) fn validate(adapter: &dyn ChatAdapter) -> Result<(), String> {
    let caps = adapter.capabilities();
    let opt = adapter.optional();
    if matches!(caps.fork, ForkSupport::Always | ForkSupport::Declared) && !opt.contains(&Optional::Fork) {
        return Err(format!("{:?} 声明能分叉但没有实现", adapter.kind()));
    }
    if caps.undo_scope.is_some() && !opt.contains(&Optional::Undo) {
        return Err(format!("{:?} 声明能撤回但没有实现", adapter.kind()));
    }
    if caps.continue_turn && !opt.contains(&Optional::Continue) {
        return Err(format!("{:?} 声明能继续回合但没有实现", adapter.kind()));
    }
    if caps.takeover && !opt.contains(&Optional::Takeover) {
        return Err(format!("{:?} 声明能接管会话但没有实现", adapter.kind()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let pick = |pairs: &[(&str, &str)]| {
            pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<HashMap<_, _>>()
        };
        let reported = vec![("approval".to_string(), "yolo".to_string())];
        let get = |modes: Vec<(String, String)>, d: &str| {
            modes.into_iter().find(|(k, _)| k == d).map(|(_, v)| v)
        };
        let m = merge_modes(options, &pick(&[]), &reported);
        assert_eq!(get(m.clone(), "approval").as_deref(), Some("yolo"));
        assert_eq!(get(m, "collaboration").as_deref(), Some("default"));
        let m = merge_modes(options, &pick(&[("approval", "ask"), ("collaboration", "plan")]), &reported);
        assert_eq!(get(m.clone(), "approval").as_deref(), Some("ask"));
        assert_eq!(get(m, "collaboration").as_deref(), Some("plan"));
        let m = merge_modes(options, &pick(&[("approval", "default")]), &reported);
        assert_eq!(get(m, "approval").as_deref(), Some("yolo"));
    }

    #[test]
    fn launch_only_options_need_a_pick_or_a_report() {
        let options = meowo_agent::registry::by_id("claude").unwrap().launch_options();
        let reported = vec![("permission".to_string(), "default".to_string())];
        let m = merge_modes(options, &HashMap::new(), &reported);
        assert_eq!(m, vec![("permission".to_string(), "default".to_string())]);
        let picked = HashMap::from([("work".to_string(), "plan".to_string())]);
        assert!(merge_modes(options, &picked, &reported).contains(&("work".to_string(), "plan".to_string())));
        let picked = HashMap::from([("model".to_string(), "opus".to_string())]);
        assert!(merge_modes(options, &picked, &reported).iter().all(|(dimension, _)| dimension != "model"));
    }

    #[test]
    fn each_kind_has_exactly_one_adapter() {
        for kind in [Kind::Claude, Kind::Codex, Kind::KimiKap, Kind::OpencodeHttp, Kind::Acp] {
            assert_eq!(ADAPTERS.iter().filter(|a| a.kind() == kind).count(), 1, "{kind:?}");
        }
    }

    #[test]
    fn conversation_send_and_undo_capabilities_are_independent_of_terminal_keys() {
        use ChatMidTurnDelivery::{Agent, CurrentTurn};
        use ChatUndoScope::{Conversation, Workspace};
        for (provider, delivery, undo) in [
            ("claude", CurrentTurn, None),
            ("codex", CurrentTurn, Some(Conversation)),
            ("kimi", Agent, Some(Conversation)),
            ("opencode", Agent, Some(Workspace)),
            ("antigravity", CurrentTurn, None),
        ] {
            let caps = capabilities(provider).unwrap();
            assert_eq!(caps.mid_turn_delivery, Some(delivery), "{provider}");
            assert_eq!(caps.undo_scope, undo, "{provider}");
            assert!(mid_turn_input(provider));
        }
        for queued in ["grok", "qwen-code"] {
            assert_eq!(capabilities(queued).unwrap().mid_turn_delivery, None, "{queued}");
            assert!(!mid_turn_input(queued), "{queued}");
        }
        assert!(!mid_turn_input("unregistered"));
    }

    #[test]
    fn validate_rejects_mismatch() {
        struct Liar;
        impl ChatAdapter for Liar {
            fn kind(&self) -> Kind {
                Kind::Acp
            }
            fn capabilities(&self) -> Capabilities {
                Capabilities {
                    fork: ForkSupport::Always,
                    writes_journal: false,
                    mid_turn_delivery: Some(ChatMidTurnDelivery::Agent),
                    native_attachments: false,
                    undo_scope: Some(ChatUndoScope::Conversation),
                    continue_turn: false,
                    takeover: false,
                    task_stop: None,
                }
            }
            fn start(&self, _: &Launch) -> Result<i64, String> {
                Err(String::new())
            }
            fn reopen(&self, _: &Launch, _: i64, _: &str) -> Result<(), String> {
                Err(String::new())
            }
            fn prompt(&self, _: tauri::AppHandle, _: i64, _: PromptInput) -> Result<(), String> {
                Err(String::new())
            }
            fn cancel(&self, _: i64) -> Result<(), String> {
                Err(String::new())
            }
            fn stop(&self, _: i64) -> Result<(), String> {
                Err(String::new())
            }
            fn apply_modes(&self, _: &ModeSwitchCtx) -> Result<bool, String> {
                Ok(false)
            }
        }
        assert!(validate(&Liar).is_err());
    }

    #[test]
    fn prompt_input_preserves_distinct_full_paths() {
        let short = "C:/my docs/计划.md";
        let long = "C:/my docs/计划.md.bak";
        for (a, b) in [(long, short), (short, long)] {
            let mut input = PromptInput {
                text: "compare".into(),
                attachments: vec![a.into(), b.into(), a.into(), "  ".into()],
                ..Default::default()
            };
            let expected = format!("compare\n{a}\n{b}");
            assert_eq!(input.to_plain_text(), expected);
            input.text = format!("compare\n  {a}  \n");
            assert_eq!(input.to_plain_text(), format!("compare\n  {a}\n{b}"));
        }
    }

    #[test]
    fn prompt_input_plain_text_deduplicates_paths_and_detects_image_mime() {
        let p = PromptInput {
            text: "look at this".into(),
            attachments: vec!["/tmp/a.png".into(), "/tmp/b.txt".into()],
            ..Default::default()
        };
        assert_eq!(p.to_plain_text(), "look at this\n/tmp/a.png\n/tmp/b.txt");
        assert_eq!(image_mime(Path::new("/tmp/a.PNG")), Some("image/png"));
        assert_eq!(image_mime(Path::new("/tmp/a.jpeg")), Some("image/jpeg"));
        assert_eq!(image_mime(Path::new("/tmp/b.txt")), None);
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

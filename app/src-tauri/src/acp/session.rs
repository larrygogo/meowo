//! 对话界面会话：宿主拉起 `<cli> acp` 子进程，一个进程一个会话（照 Orca 的 AcpSessionHost）。
//!
//! 对话内容不经这里转发：kimi 的 ACP 会话与 TUI 写同一套会话存储，对话页照旧用 kimi 的
//! transcript 解析读出来（decisions D11）。这里只做这几件事：
//! 1. 建会话行（`cc_session_id` = ACP 的 sessionId，provider = agent id），写 pid 让存活判定认得它；
//!    已结束的会话可以 [`reopen`]：重新拉起进程、接上原会话，沿用原来那一行；
//! 2. 发消息（`session/prompt`）、中断（`session/cancel`），并把回合状态写进 sessions；
//! 3. 把 `session/request_permission` 接到现有审批卡，把 agent 的提问（`elicitation/create` 表单、
//!    Antigravity 的 `interaction_` 请求）接到提问卡（[`crate::pty::PtyBroker::hold_external_approval`]）；
//! 4. 出错不吞：回合失败、进程意外退出、握手失败都经 [`super::failure`] 显示给用户，附上 stderr 末尾；
//! 5. 进程退出时收尾会话行，撤掉挂着的卡。

use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use meowo_agent::acp::{AcpLaunchSpec, AcpTier};
use meowo_protocol::broker::{ApprovalDecision, ApprovalRequest};
use meowo_protocol::journal::JournalTurnState;
use serde_json::{json, Map, Value};

use super::failure::{self, Kind};
use super::peer::{AcpError, Incoming, Peer};
use super::unapplied::Setting;

/// 握手、建会话这类短请求的等待上限。kimi 冷启动（含加载 MCP）实测数秒。
const SETUP_TIMEOUT: Duration = Duration::from_secs(60);
/// 权限卡、提问卡不设等待上限，一直等到作答、撤回（中断、退出）或进程结束。对话宿主的请求没有
/// CLI 自己的时限，替用户超时只会在人离开时打断回合（decisions D9）。`Duration::MAX` 让 std 的
/// `recv_timeout` 算截止时间溢出，退回不限时的 `recv`。
const NO_DEADLINE: Duration = Duration::MAX;
/// stderr 只留最后这么多字节，握手失败、进程意外退出时附在错误里。
const STDERR_TAIL_BYTES: usize = 4096;
/// 提问卡的 request_id 前缀：不带 ACP 权限前缀，审批表按这家插件的提问能力出表单（同 Claude 宿主）。
const QUESTION_PREFIX: &str = "chat-q-";
/// ACP 的「资源不存在」：重新打开时原会话找不到。
const RESOURCE_NOT_FOUND: i64 = -32002;
/// ACP 的「需要登录」。
const AUTH_REQUIRED: i64 = -32000;
/// OpenCode 给模型服务商失败起的名字（`error.data.errorName`），其余名字是它自己的拒绝。
const PROVIDER_ERROR_NAMES: &[&str] = &[
    "APIError",
    "provider.error",
    "provider.rate-limit",
    "provider.quota",
    "provider.chatgpt-limit",
    "provider.free-limit",
    "provider.budget-limit",
    "provider.model-budget-limit",
    "provider.go-limit",
    "provider.transport",
    "provider.internal",
    "provider.invalid-output",
    "provider.invalid-request",
    "provider.unknown",
    "provider.timeout",
];

struct AcpSession {
    _gateway: Option<super::agy_gateway::Gateway>,
    peer: Arc<Peer>,
    child: Mutex<Child>,
    acp_session_id: String,
    /// 显示名（「Kimi」），出错提示里用。
    name: &'static str,
    /// 本回合 agent 回复的正文累积（agent_message_chunk），回合结束时写进 last_ai_text。
    reply: Mutex<String>,
    /// 还没答的权限请求、提问 id，中断或退出时撤卡。
    open_requests: super::OpenRequests,
    /// 撤卡要经审批表（中断时用）。
    broker: crate::pty::PtyBroker,
    /// 完全访问且这家声明由宿主答权限请求：直接允许，不弹卡。
    /// 提问不在此列。
    auto_allow: bool,
    stderr: StderrTail,
    /// 用户主动结束（[`stop`]）：进程退出不算意外，不报错。
    stopping: AtomicBool,
    /// `session/new|resume|load` 的回包：会话进行中改权限档时据它决定写 configOption 还是 set_mode。
    current_model: Mutex<Option<String>>,
    opened: Value,
    /// 对话里不给用的命令（插件声明），不进命令目录。
    withheld: &'static [&'static str],
    /// Agent 报的配置项（`configOptions`），随 `config_option_update` 和 set_config_option 回包更新：
    /// 存档里选的模型、思考档、计划与这里的当前值不同，就在下一条消息前写过去。
    config: Mutex<Vec<Value>>,
    /// 切计划用的启动选项 id（插件声明，见 `AcpLaunchSpec::plan_option`）。
    plan_option: Option<&'static str>,
    /// `initialize` 声明了 `sessionCapabilities.fork`：对话里能 `/fork`（`session/fork`）。
    forkable: bool,
    /// `session/update` → 对话日志条目（翻译 + 组装，按这家声明的方言规整）。
    journal: Mutex<super::acp_journal::AcpJournal>,
    /// 这家的方言（回合静默失败时去哪儿找原因）。
    dialect: &'static super::acp_dialect::Dialect,
    /// 启动时给进程的环境变量。
    launch_env: Vec<(String, String)>,
    /// 这条会话挂 Meowo MCP（面板浏览器、发图、方案卡……）用的 scoped token，进程退出时吊销。
    mcp_token: Option<String>,
    /// 还没发出的消息。同一时刻只投递一个 `session/prompt`，上一回合结束才发下一条：并发投递会让
    /// 两个回合的输出和结局对不上（redteam-3 N2）。界面在回合进行中发的话先进宿主队列（能看、能改、
    /// 能撤，同终端会话），这里只接住「回合已开始、界面还没见到」那一瞬间发来的。
    outbox: Mutex<Outbox>,
    /// 并发插话（`Dialect::concurrent_steer`）的在途请求代数；非并发方言始终为空。
    steer: Mutex<SteerState>,
    app: tauri::AppHandle,
    /// 哪一家（`kimi`、`opencode`…）。
    provider: String,
    /// 已经请求过（或正在请求）起标题，见 [`request_title`]。
    titled: super::title::TitleGate,
}

#[derive(Default)]
struct Outbox {
    pending: std::collections::VecDeque<String>,
    /// 投递线程在跑：新消息只入列，由它按先后发出。
    draining: bool,
}

#[derive(Default)]
struct SteerState {
    next_gen: u64,
    /// 还没收到回包、且未因连接断开退出的并发 `session/prompt` 代数。
    in_flight: Vec<u64>,
}

/// 子进程 stderr 的末尾：后台线程一直读，只留最后 [`STDERR_TAIL_BYTES`] 字节。
/// 不读的话管道写满会把 CLI 卡住；全丢（以前的 `Stdio::null()`）则出错时什么线索都没有。
#[derive(Clone, Default)]
struct StderrTail {
    buf: Arc<Mutex<VecDeque<u8>>>,
    ended: Arc<AtomicBool>,
}

impl StderrTail {
    fn follow(mut reader: impl Read + Send + 'static) -> Self {
        let tail = Self::default();
        let sink = tail.clone();
        let spawned = std::thread::Builder::new()
            .name("acp-stderr".into())
            .spawn(move || {
                let mut chunk = [0u8; 1024];
                loop {
                    match reader.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => sink.push(&chunk[..n]),
                    }
                }
                sink.ended.store(true, Ordering::Release);
            });
        if spawned.is_err() {
            tail.ended.store(true, Ordering::Release);
        }
        tail
    }

    fn push(&self, bytes: &[u8]) {
        if let Ok(mut buf) = self.buf.lock() {
            buf.extend(bytes);
            let over = buf.len().saturating_sub(STDERR_TAIL_BYTES);
            buf.drain(..over);
        }
    }

    fn text(&self) -> String {
        let bytes: Vec<u8> = self.buf.lock().map(|b| b.iter().copied().collect()).unwrap_or_default();
        // 截断处可能落在多字节字符中间，解出的替换符去掉。
        // 这段会显示给用户：带着的密钥换掉（见 crate::redact）。
        crate::redact::redact(String::from_utf8_lossy(&bytes).trim_start_matches('\u{FFFD}').trim())
    }

    /// 进程已经退出时，等 stderr 读到头再取（最多 `wait`），免得最后几行还在管道里。
    fn settled_text(&self, wait: Duration) -> String {
        let until = Instant::now() + wait;
        while !self.ended.load(Ordering::Acquire) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        self.text()
    }
}

/// 建会话、重新打开失败时给用户看的：种类决定出口（未登录给「去登录」），`detail` 是 CLI 原话。
#[derive(Debug, Clone, PartialEq)]
struct StartError {
    kind: Kind,
    message: String,
    detail: Option<String>,
}

impl StartError {
    fn plain(message: impl Into<String>) -> Self {
        Self { kind: Kind::Other, message: message.into(), detail: None }
    }

    /// 新建会话没有会话行可挂失败提示，整段作为错误文本交给调用方。未登录只给那句人话：
    /// CLI 原话（如 Grok 的「no auth method id provided」）对用户没有可做的事，只记日志。
    fn into_text(self) -> String {
        if self.kind == Kind::Auth {
            if let Some(d) = &self.detail {
                eprintln!("[acp] 未登录：{d}");
            }
            return self.message;
        }
        match self.detail {
            Some(d) => format!("{}\n{}", self.message, tail_chars(&d, 600)),
            None => self.message,
        }
    }
}

fn tail_chars(text: &str, n: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    chars[chars.len().saturating_sub(n)..].iter().collect()
}

fn sessions() -> &'static Mutex<HashMap<i64, Arc<AcpSession>>> {
    static S: OnceLock<Mutex<HashMap<i64, Arc<AcpSession>>>> = OnceLock::new();
    S.get_or_init(Mutex::default)
}

fn get(session_id: i64) -> Option<Arc<AcpSession>> {
    sessions().lock().ok()?.get(&session_id).cloned()
}

pub(crate) fn is_active(session_id: i64) -> bool {
    sessions().lock().is_ok_and(|s| s.contains_key(&session_id))
}

/// 这家 agent 新建会话是否走对话界面：声明了结构化协议，且这次选的是对话。选法依次看：新建时临时选的
/// （`launch` = `"chat"` / `"terminal"`），设置里这家单独选的，全局默认（默认对话）。
pub(crate) fn chat_ui_selected(agent_id: &str, launch: Option<&str>) -> bool {
    meowo_agent::registry::by_id(agent_id).is_some_and(|a| a.chat_protocol().is_some())
        && surface_of(&crate::settings::load_settings(), agent_id, launch) == "chat"
}

/// 这家这次用哪种界面（不看协议支不支持）：临时选的 > 这家单独选的 > 全局默认。只认 chat / terminal，
/// 别的值当没选。
pub(crate) fn surface_of<'a>(settings: &'a crate::settings::Settings, agent_id: &str, launch: Option<&'a str>) -> &'a str {
    let valid = |value: &str| value == "chat" || value == "terminal";
    if let Some(choice) = launch.filter(|value| valid(value)) {
        return choice;
    }
    if let Some(choice) = settings.agent_ui.get(agent_id).map(String::as_str).filter(|value| valid(value)) {
        return choice;
    }
    if settings.agent_default_ui == "terminal" { "terminal" } else { "chat" }
}

/// 已拉起、握过手的子进程，还没挂到会话表上。
struct Launched {
    gateway: Option<super::agy_gateway::Gateway>,
    child: Child,
    pid: u32,
    peer: Arc<Peer>,
    /// 读线程认会话行 id 的槽：挂上会话表之后才填，之前来的通知、反向请求不处理。
    slot: Arc<OnceLock<i64>>,
    stderr: StderrTail,
    initialized: Value,
    /// 挂上会话表之前就到了的命令目录（多数 agent 在 session/new 应答后立刻推一次）：挂上时补用。
    early_commands: Arc<Mutex<Option<Value>>>,
    withheld: &'static [&'static str],
    plan_option: Option<&'static str>,
    dialect: meowo_agent::acp::AcpDialect,
    /// 启动时给进程的环境变量（账号目录等）：方言去 Agent 自己的数据目录查回合结局时要用。
    env: Vec<(String, String)>,
    /// Meowo MCP 的 scoped token（见 [`issue_mcp_token`]）：挂上会话表时改绑到会话行，启动失败时吊销。
    mcp_token: Option<String>,
    broker: crate::pty::PtyBroker,
    /// 哪一家（`kimi`、`opencode`…）：起标题按家分（见 [`request_title`]）。
    provider: String,
}

impl Launched {
    /// 启动途中失败都走这里（`abort` 也是）：结束子进程，同时吊销还没交出去的 MCP token。
    fn kill(&mut self) {
        // 先杀子孙再杀本体（同 Codex、KAP 宿主）：npm 装的 CLI 在 Windows 上拉起的是 `<cli>.cmd`，本体是
        // cmd.exe、干活的 node 是它的子进程；只杀 cmd.exe 时 node 一直挂着管道不退（qwen 0.29.1 实测 28 秒
        // 不退），stdout 不 EOF，会话也收不了尾。
        crate::proc::kill_descendants(self.child.id());
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(token) = self.mcp_token.take() {
            self.broker.revoke_chat_token(&token);
        }
    }

    /// 启动途中某一步失败：结束子进程，把 ACP 错误和 stderr 末尾整理成给用户看的错误（RPC 原话 +
    /// stderr 末尾；未登录只说未登录）。
    fn abort(&mut self, name: &str, what: &str, e: &AcpError) -> StartError {
        self.kill();
        startup_error(name, what, e, &self.stderr.settled_text(Duration::from_millis(500)))
    }
}

fn startup_error(name: &str, what: &str, e: &AcpError, stderr: &str) -> StartError {
    if matches!(e, AcpError::Rpc { code: AUTH_REQUIRED, .. }) {
        return StartError {
            kind: Kind::Auth,
            // 新建页没有「去登录」按钮，这句就是用户能拿到的全部指引：说清在哪登录。
            message: format!("{name} 没登录或登录已失效。新建会话时切到 CLI，在终端里登录后再开对话"),
            detail: Some(error_words(e)),
        };
    }
    let words = error_words(e);
    let detail = [words.as_str(), stderr]
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    StartError {
        kind: failure::classify(&detail),
        message: format!("{name} {what}：{e}"),
        detail: (!detail.is_empty()).then_some(detail),
    }
}

/// ACP 错误里给人看的原话：`data` 是字符串或带 `details` 时用它，否则用 message。
fn error_words(e: &AcpError) -> String {
    match e {
        AcpError::Rpc { message, data, .. } => {
            let words = match data {
                Some(Value::String(s)) => Some(s.as_str()),
                Some(d) => d.get("details").and_then(Value::as_str),
                None => None,
            };
            words
                .filter(|w| !w.trim().is_empty())
                .unwrap_or(message)
                .to_string()
        }
        other => other.to_string(),
    }
}

/// `session/prompt` 失败的种类：-32000 是未登录；
/// `data.errorName` 是服务商失败名的归服务商；其余按原话归类。
fn prompt_failure_kind(e: &AcpError) -> Kind {
    match e {
        AcpError::Rpc { code: AUTH_REQUIRED, .. } => Kind::Auth,
        AcpError::Rpc { data: Some(data), .. }
            if data
                .get("errorName")
                .and_then(Value::as_str)
                .is_some_and(|n| PROVIDER_ERROR_NAMES.contains(&n)) =>
        {
            Kind::Provider
        }
        other => failure::classify(&format!("{other} {}", error_words(other))),
    }
}

/// session/new、load、resume、fork 的参数。cwd 是虚拟工作区的中枢目录时带上 `additionalDirectories`
/// （ACP 会话的附加工作目录；kimi 2.9 的 `kimi acp` 没有 `--add-dir`，只能走协议字段），
/// 不认这个字段的 agent 会忽略它，中枢目录里的 AGENTS.md 仍会告诉模型各目录的绝对路径。
/// 每次现读登记：编辑工作区后接上旧对话也按新列表（任务 20261205-virtual-workspace 验收 4）。
fn session_params(cwd: &str, session_id: Option<&str>) -> Value {
    let mut params = json!({"cwd": cwd, "mcpServers": []});
    if let Some(id) = session_id {
        params["sessionId"] = json!(id);
    }
    let dirs: Vec<String> = crate::workspace::grant_dirs(Some(cwd))
        .into_iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    if !dirs.is_empty() {
        params["additionalDirectories"] = json!(dirs);
    }
    params
}

/// 签发这条会话的 Meowo MCP token。重新打开的沿用原会话行；新开、分叉的这时还没有会话行，先记一个
/// 不会和真实行撞上的负数占位（同 claude.rs），挂上会话表时改绑。没有 broker 端点时返回 None。
fn issue_mcp_token(broker: &crate::pty::PtyBroker, owner: Option<i64>) -> Option<(String, String)> {
    let owner = owner
        .unwrap_or_else(|| i64::MIN / 2 - i64::from(std::process::id()) - (crate::now_ms() & 0xFFFF_FFFF));
    crate::redact::issue_chat_token(broker, owner)
}

/// 拉起 `<cli> acp`、起读线程和 stderr 线程、握手。
#[allow(clippy::too_many_arguments)]
fn launch(
    app: &tauri::AppHandle,
    broker: &crate::pty::PtyBroker,
    provider: &str,
    name: &str,
    spec: &AcpLaunchSpec,
    exe: &str,
    cwd: &str,
    env: &[(String, String)],
    full_access: bool,
    owner: Option<i64>,
) -> Result<Launched, StartError> {
    let mut cmd = Command::new(exe);
    cmd.args(spec.args)
        .args(if full_access { spec.full_access_args } else { &[] })
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // 外层会话的标记不能漏给它（与 Claude、Codex 宿主一致）：继承的 MEOWO_PROFILE 会让 reporter
    // 把这条会话记到外层账号上，「在终端继续」时按那个账号找目录，找不到就报「账号已被删除」（redteam-2 N1）。
    crate::clean_env::strip_inherited_agent_env_cmd(&mut cmd, true);
    for (k, v) in env {
        cmd.env(k, v);
    }
    for (k, v) in spec.env {
        cmd.env(k, v);
    }
    // 走环境变量交 MCP 的 agent（opencode 的内联配置）：和终端会话同一份（pty.rs start_spawned），
    // 之前对话会话漏了这一步。虚拟工作区的放行规则（opencode 也走这个变量）叠在它上面。
    // 参数形式的授权（--add-dir）`<cli> acp` 不收，目录改由 session_params 的协议字段交过去。
    let mut grant_env = crate::browser_agent::launch_env(provider, env);
    let _ = crate::lead_runtime::workspace_grant(provider, env, Some(cwd), &mut grant_env);
    for (k, v) in &grant_env {
        cmd.env(k, v);
    }
    // 托管终端注入的 hook 端点不给 ACP 进程：它没有终端，状态由这里直接写。
    // 权限由这里经协议问（session/request_permission），hook 不再拦一次：现在这几家都不让 hook 决权，
    // 标上是防哪家以后声明了 permission_hook_decides 时弹两张卡（同 claude.rs）。
    cmd.env_remove(meowo_reporter::hook_http::ENV_PORT)
        .env_remove(meowo_reporter::hook_http::ENV_TOKEN)
        .env(meowo_agent::acp::CHAT_HOST_ENV, "1");
    // Meowo 的 MCP（面板浏览器、发图、方案卡、表单……）：kimi / antigravity 从数据目录的配置文件起
    // reporter，凭据靠进程环境传下去；上面 clean_env 把继承来的剥掉了，又没人补，reporter 拿不到
    // 凭据就给空工具列表，Kimi 说「无法控制 Meowo 的浏览器」（2026-12-08 用户实拍，wire 首行
    // `mcp.tools_discovered serverName=meowo tools:[]`）。和 Claude 宿主（claude.rs）同一套。
    let mcp_token = issue_mcp_token(broker, owner);
    match &mcp_token {
        Some((endpoint, token)) => {
            cmd.env("MEOWO_PTY_ENDPOINT", endpoint)
                .env("MEOWO_PTY_TOKEN", token)
                .env("MEOWO_PTY_PROTOCOL", meowo_protocol::broker::CURRENT_PROTOCOL_VERSION.to_string());
        }
        None => {
            cmd.env_remove("MEOWO_PTY_ENDPOINT").env_remove("MEOWO_PTY_TOKEN");
        }
    }
    let revoke = || {
        if let Some((_, token)) = &mcp_token {
            broker.revoke_chat_token(token);
        }
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let gateway = super::agy_gateway::attach(super::acp_dialect::of(spec.dialect), env, &mut cmd)
        .map_err(|err| StartError::plain(err.to_string()))?;
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            revoke();
            return Err(StartError::plain(format!("启动 {exe} acp 失败：{e}")));
        }
    };
    let pid = child.id();
    // Meowo 被强制结束时一并结束，不留孤儿进程（见 chat_orphans）。
    crate::chat_orphans::bind_to_app(&child);
    let (Some(stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        let _ = child.kill();
        revoke();
        return Err(StartError::plain("拿不到 ACP 进程的标准输入输出"));
    };
    let stderr = StderrTail::follow(stderr);

    // 读线程先起来，握手期间来的通知也不丢；会话行挂上之前不处理反向请求。
    let slot: Arc<OnceLock<i64>> = Arc::default();
    let handler_slot = slot.clone();
    let handler_app = app.clone();
    let handler_broker = broker.clone();
    let handler_provider = provider.to_string();
    let peer_cell: Arc<OnceLock<Arc<Peer>>> = Arc::default();
    let handler_peer = peer_cell.clone();
    let early_commands: Arc<Mutex<Option<Value>>> = Arc::default();
    let handler_early = early_commands.clone();
    let peer = Peer::start(Box::new(stdout), Box::new(stdin), move |msg| {
        let Some(&sid) = handler_slot.get() else {
            if let Incoming::Notification { method, params } = &msg {
                if method == "session/update" && params["update"]["sessionUpdate"] == "available_commands_update" {
                    if let Ok(mut early) = handler_early.lock() {
                        *early = Some(params["update"].clone());
                    }
                }
            }
            return;
        };
        on_incoming(&handler_app, &handler_broker, &handler_provider, sid, &handler_peer, msg);
    });
    let _ = peer_cell.set(peer.clone());

    let mut launched = Launched {
        gateway,
        child,
        pid,
        peer,
        slot,
        stderr,
        initialized: Value::Null,
        early_commands,
        withheld: spec.withheld_commands,
        plan_option: spec.plan_option,
        dialect: spec.dialect,
        env: env.to_vec(),
        mcp_token: mcp_token.map(|(_, token)| token),
        broker: broker.clone(),
        provider: provider.to_string(),
    };
    let mut caps = json!({"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false});
    if let Ok(Value::Object(extra)) = serde_json::from_str::<Value>(spec.extra_client_capabilities) {
        for (k, v) in extra {
            caps[k] = v;
        }
    }
    match launched.peer.request(
        "initialize",
        json!({
            "protocolVersion": 1,
            "clientCapabilities": caps,
            "clientInfo": {"name": "meowo", "version": env!("CARGO_PKG_VERSION")},
        }),
        Some(SETUP_TIMEOUT),
    ) {
        Ok(v) => launched.initialized = v,
        Err(e) => return Err(launched.abort(name, "握手失败", &e)),
    }
    Ok(launched)
}

/// 握手、建会话、设好权限档之后挂到会话表上，从此读线程才处理这条会话的消息。
#[allow(clippy::too_many_arguments)]
fn register(
    app: &tauri::AppHandle,
    broker: &crate::pty::PtyBroker,
    launched: Launched,
    sid: i64,
    acp_id: String,
    name: &'static str,
    auto_allow: bool,
    opened: Value,
    titled: bool,
) {
    let forkable = fork_supported(&launched.initialized);
    let Launched { child, peer, slot, stderr, early_commands, withheld, plan_option, dialect, env, mcp_token, provider, .. } =
        launched;
    // 新会话签发时还没有会话行，记的是占位；回合（工具调用）只会在挂上之后开始。
    if let Some(token) = &mcp_token {
        broker.rebind_chat_token(token, sid);
    }
    super::commands::forget(sid);
    super::options::forget(sid);
    let dialect = super::acp_dialect::of(dialect);
    let mut config: Vec<Value> = opened["configOptions"].as_array().cloned().unwrap_or_default();
    let gateway = prefer_gateway_models(&mut config, &opened["models"], dialect, &env);
    match super::options::acp_options(&config, &opened["models"], gateway) {
        Some(options) => super::options::set(sid, options),
        None => super::options::forget(sid),
    }
    if let Some(update) = early_commands.lock().ok().and_then(|mut e| e.take()) {
        if let Some(list) = super::commands::acp_available(&update, withheld) {
            super::commands::set(sid, list);
        }
    }
    let session = Arc::new(AcpSession {
        _gateway: launched.gateway,
        peer: peer.clone(),
        child: Mutex::new(child),
        acp_session_id: acp_id,
        name,
        reply: Mutex::default(),
        open_requests: Default::default(),
        broker: broker.clone(),
        auto_allow,
        stderr,
        stopping: AtomicBool::new(false),
        current_model: Mutex::default(),
        opened,
        withheld,
        config: Mutex::new(config),
        plan_option,
        forkable,
        journal: Mutex::new(super::acp_journal::AcpJournal::new(dialect)),
        dialect,
        launch_env: env,
        mcp_token,
        outbox: Mutex::default(),
        steer: Mutex::default(),
        app: app.clone(),
        provider,
        titled: super::title::TitleGate::new(titled),
    });
    if let Ok(mut table) = sessions().lock() {
        table.insert(sid, session);
        super::adapter::bind(sid, super::adapter::Kind::Acp);
    }
    let _ = slot.set(sid);
    // 挂上之前进程就退了：读线程的 Closed 因为槽还空被跳过，这里补一次收尾（收尾只对表里的会话生效一次）。
    if peer.is_closed() {
        on_closed(app, broker, sid, &peer);
    }
    crate::watch::emit_board_changed(app, "acp-start");
}

/// 拉起 ACP 子进程、握手、建会话，返回 sessions 表的行 id。
#[allow(clippy::too_many_arguments)]
pub(crate) fn start(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    provider: &str,
    exe: &str,
    cwd: &str,
    env: &[(String, String)],
    tier: Option<AcpTier>,
    adopt: Option<&super::adapter::Adopt>,
    selections: &std::collections::HashMap<String, String>,
) -> Result<i64, String> {
    open_new(app, broker, provider, exe, cwd, env, tier, None, adopt, Some(selections))
}

/// 对话里 `/fork`：拉起新进程，`session/fork` 从 `from_acp_id` 分出一个新会话，建新会话行。
/// 这家 `initialize` 没声明 `sessionCapabilities.fork` 时失败。
#[allow(clippy::too_many_arguments)]
pub(crate) fn fork(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    provider: &str,
    exe: &str,
    cwd: &str,
    env: &[(String, String)],
    tier: Option<AcpTier>,
    from_acp_id: &str,
    selections: &std::collections::HashMap<String, String>,
) -> Result<i64, String> {
    open_new(app, broker, provider, exe, cwd, env, tier, Some(from_acp_id), None, Some(selections))
}

/// 这条对话会话能不能 `/fork`（进程在跑且这家声明了分叉能力）。
pub(crate) fn forkable(session_id: i64) -> bool {
    get(session_id).is_some_and(|s| s.forkable)
}

/// 底栏用：Agent 报的 mode 配置项当前值，记在切计划的启动选项名下（OpenCode 的 `agent`：build / plan，
/// 档 id 就是 mode 的取值）。mode 当权限档用的（Kimi、Antigravity）不报：宿主每条消息前把用户选的档
/// 写过去、写不上就报错，选的就是当前值。
pub(crate) fn reported_modes(session_id: i64) -> Vec<(String, String)> {
    let Some(session) = get(session_id) else { return Vec::new() };
    let Some(option) = session.plan_option else { return Vec::new() };
    let Ok(config) = session.config.lock() else { return Vec::new() };
    config
        .iter()
        .find(|o| o["category"] == "mode" || o["id"] == "mode")
        .and_then(|o| o["currentValue"].as_str())
        .map(|value| vec![(option.to_string(), value.to_string())])
        .unwrap_or_default()
}

fn fork_supported(initialized: &Value) -> bool {
    initialized["agentCapabilities"]
        .pointer("/sessionCapabilities/fork")
        .is_some_and(|v| !v.is_null())
}

#[allow(clippy::too_many_arguments)]
fn open_new(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    provider: &str,
    exe: &str,
    cwd: &str,
    env: &[(String, String)],
    tier: Option<AcpTier>,
    fork_from: Option<&str>,
    adopt: Option<&super::adapter::Adopt>,
    selections: Option<&std::collections::HashMap<String, String>>,
) -> Result<i64, String> {
    let agent = meowo_agent::registry::by_id(provider).ok_or("未知 agent")?;
    let spec = agent.acp().ok_or("这个 agent 没有对话界面")?;
    let name = agent.display_name();
    let full_access = tier == Some(AcpTier::FullAccess);
    let mut launched =
        launch(&app, &broker, provider, name, spec, exe, cwd, env, full_access, None).map_err(StartError::into_text)?;
    let (method, params, what) = match fork_from {
        Some(from) => {
            if !fork_supported(&launched.initialized) {
                launched.kill();
                return Err(format!("{name} 不支持分叉对话"));
            }
            ("session/fork", session_params(cwd, Some(from)), "分叉对话失败")
        }
        None => ("session/new", session_params(cwd, None), "建会话失败"),
    };
    let created = match launched.peer.request(method, params, Some(SETUP_TIMEOUT)) {
        Ok(v) => v,
        Err(e) => return Err(launched.abort(name, what, &e).into_text()),
    };
    let Some(acp_id) = created.get("sessionId").and_then(Value::as_str).map(str::to_string) else {
        launched.kill();
        return Err(format!("{name} 建会话没有返回 sessionId"));
    };
    if let Err(e) = apply_permission_mode(&launched.peer, spec, name, &acp_id, &created, tier) {
        launched.kill();
        return Err(e);
    }
    let sid = match claim_row(provider, cwd, &acp_id, launched.pid, env, adopt, selections) {
        Ok(sid) => sid,
        Err(e) => {
            launched.kill();
            return Err(e);
        }
    };
    // 新会话的内容从第一条起就由日志记，不再从 CLI 存储导入。分叉出来的不标：它继承了原会话的历史，
    // 第一次打开时从 CLI 存储导入一次（同 Codex 的 fork；redteam-3 N1）。
    if fork_from.is_none() {
        crate::journal::mark_native(sid);
    }
    register(&app, &broker, launched, sid, acp_id, name, full_access && spec.full_access_answers_requests, created, false);
    Ok(sid)
}

/// 重新打开已结束的对话会话，回到对话里接着聊：重新拉起进程、接上原会话。
///
/// - 按 `initialize` 声明的能力接上 `prior_acp_id`：有 `sessionCapabilities.resume` 先用 `session/resume`，
///   接不上且有 `loadSession` 再用 `session/load`。优先 resume：对话页读 CLI 自己的存储（D11），不需要
///   load 回放历史（回放的通知在会话挂上之前到达，读线程不处理）。
/// - 原会话找不到（-32002；kimi 2.8.1 报 -32602 并在 data 里带回这个 id）且这条会话没交换过回合：`session/new`
///   新开，同一行改指新 id。交换过回合、或其他失败：报「会话没能恢复」，不悄悄新开（新开会让对话页
///   读不到原来的内容）。
/// - 权限档按 `tier` 重新设，设不上同样失败。
/// - 沿用原会话行 `sid`，状态写回 waiting。失败时子进程结束、会话行保持已结束，失败原因经
///   [`failure::report`] 显示在这条对话的输入框上方，同时作为 `Err` 返回。
// 命令注册和前端入口另行接上；接上之前先放行未使用告警。
#[allow(clippy::too_many_arguments, dead_code)]
pub(crate) fn reopen(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    sid: i64,
    provider: &str,
    exe: &str,
    prior_acp_id: &str,
    cwd: &str,
    env: &[(String, String)],
    tier: Option<AcpTier>,
) -> Result<(), String> {
    if is_active(sid) {
        return Err("这条对话还开着".into());
    }
    let agent = meowo_agent::registry::by_id(provider).ok_or("未知 agent")?;
    let spec = agent.acp().ok_or("这个 agent 没有对话界面")?;
    let name = agent.display_name();
    let full_access = tier == Some(AcpTier::FullAccess);
    let fail = |e: StartError| {
        failure::report(sid, e.kind, e.message.clone(), e.detail);
        e.message
    };
    let mut launched = launch(&app, &broker, provider, name, spec, exe, cwd, env, full_access, Some(sid)).map_err(fail)?;
    let params = session_params(cwd, Some(prior_acp_id));
    let mut reopened = Err(AcpError::Rpc {
        code: -32601,
        message: "这一版不能接上已有的会话".into(),
        data: None,
    });
    for method in reopen_methods(&launched.initialized) {
        reopened = launched.peer.request(method, params.clone(), Some(SETUP_TIMEOUT));
        // resume 接不上时再试 load：agy 1.5 的 resume 对找不到的会话只回 -32603「retry, or load it with
        // session/load」，load 才明说 -32002。未登录、进程已退出就不必再试。
        match &reopened {
            Ok(_) | Err(AcpError::Rpc { code: AUTH_REQUIRED, .. }) | Err(AcpError::Closed) => break,
            Err(_) => {}
        }
    }
    let (acp_id, opened, rebound) = match reopened {
        Ok(v) => (prior_acp_id.to_string(), v, false),
        Err(e) => match reopen_verdict(&e, prior_acp_id, || super::runtime::exchanged_turns(sid)) {
            ReopenVerdict::StartNew => {
                let created = match launched.peer.request(
                    "session/new",
                    session_params(cwd, None),
                    Some(SETUP_TIMEOUT),
                ) {
                    Ok(v) => v,
                    Err(e) => return Err(fail(launched.abort(name, "建会话失败", &e))),
                };
                let Some(id) = created.get("sessionId").and_then(Value::as_str).map(str::to_string) else {
                    launched.kill();
                    return Err(fail(StartError::plain(format!("{name} 建会话没有返回 sessionId"))));
                };
                (id, created, true)
            }
            ReopenVerdict::Fail => return Err(fail(launched.abort(name, "会话没能恢复", &e))),
        },
    };
    if let Err(e) = apply_permission_mode(&launched.peer, spec, name, &acp_id, &opened, tier) {
        launched.kill();
        return Err(fail(StartError::plain(e)));
    }
    let row = if rebound {
        super::rebind_row(sid, &acp_id)
    } else {
        Ok(())
    }
    .and_then(|_| super::revive_row(sid, launched.pid));
    if let Err(e) = row {
        launched.kill();
        return Err(fail(StartError::plain(format!("会话没能恢复：{e}"))));
    }
    failure::clear(sid);
    // 恢复的会话：agent 自己的记录里已有标题时顺手补同步一次（首轮没走到 Stop 就结束的旧会话
    // 标题仍停在首句截断，见 2026-12-12 Antigravity 实拍）；已有标题或用户改过名就不再起。
    let agent_title = super::title::agent_title(provider, cwd, &acp_id);
    if let Some(title) = agent_title.as_deref() {
        super::title::adopt(&app, sid, title);
    }
    let titled = agent_title.is_some() || !super::title::still_provisional(sid);
    register(&app, &broker, launched, sid, acp_id, name, full_access && spec.full_access_answers_requests, opened, titled);
    Ok(())
}

/// 会话进行中改权限档：对话里切档当场生效，不重开会话。请求批准也照写（建会话时
/// 不写是因为 CLI 默认就会问，进行中从别的档切回来就得写）。设不上报错，不假装切成了。
pub(crate) fn set_tier(session_id: i64, spec: &AcpLaunchSpec, tier: AcpTier) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    let Some(mode) = wanted_mode(spec, tier).or(spec.modes.ask) else {
        return Err(format!("{} 没有可切的档", session.name));
    };
    write_mode(
        &session.peer,
        session.name,
        &session.acp_session_id,
        &session.opened,
        mode,
        tier_label(tier),
    )
}

/// 接上已有会话依次试哪些方法：声明了 `sessionCapabilities.resume` 先 resume，声明了 `loadSession` 再 load。
fn reopen_methods(initialized: &Value) -> Vec<&'static str> {
    let caps = &initialized["agentCapabilities"];
    let mut out = Vec::new();
    if caps.pointer("/sessionCapabilities/resume").is_some_and(|v| !v.is_null()) {
        out.push("session/resume");
    }
    if caps["loadSession"] == true {
        out.push("session/load");
    }
    out
}

#[derive(Debug, PartialEq)]
enum ReopenVerdict {
    /// 原会话不存在、也没交换过回合：新开一个顶上。
    StartNew,
    /// 报「会话没能恢复」。
    Fail,
}

/// 接不上原会话时怎么办。`exchanged` 只在原会话确实不存在时才查。
fn reopen_verdict(e: &AcpError, prior_acp_id: &str, exchanged: impl FnOnce() -> bool) -> ReopenVerdict {
    let not_found = match e {
        AcpError::Rpc { code: RESOURCE_NOT_FOUND, .. } => true,
        // kimi 2.8.1 实测：不认识的 id 回 -32602「Unknown sessionId」，data 里带回这个 id。
        AcpError::Rpc { code: -32602, data: Some(d), .. } => d["sessionId"] == prior_acp_id,
        _ => false,
    };
    if not_found && !exchanged() {
        ReopenVerdict::StartNew
    } else {
        ReopenVerdict::Fail
    }
}

/// 权限档在界面上的名字（出错提示用）。
fn tier_label(tier: AcpTier) -> &'static str {
    match tier {
        AcpTier::Ask => "请求批准",
        AcpTier::AcceptEdits => "接受编辑",
        AcpTier::Auto => "替我批准",
        AcpTier::FullAccess => "完全访问",
    }
}

/// 这一档要写的 mode。这家没声明对应 mode 时：完全访问且由宿主答请求的（OpenCode）不写；请求批准不写
/// （照 CLI 默认就会问）；其余退回请求批准那一档（这家没有的档按询问走，绝不放宽）。
fn wanted_mode(spec: &AcpLaunchSpec, tier: AcpTier) -> Option<&'static str> {
    spec.modes.mode_for(tier).or(match tier {
        AcpTier::Ask => None,
        AcpTier::FullAccess if spec.full_access_answers_requests => None,
        _ => spec.modes.ask,
    })
}

#[derive(Debug, PartialEq)]
enum ModeWrite {
    /// `session/set_config_option`，带 category 为 mode 的那一项的 id。
    ConfigOption(String),
    /// `session/set_mode`。
    SetMode,
}

/// 按 `session/new|resume|load` 的回包决定怎么写 mode：有 category 为 mode 的 `configOptions` 就用
/// `session/set_config_option`，否则 `session/set_mode`。回包列了可选值而 `mode` 不在里面：`Err`。
fn plan_mode_write(opened: &Value, mode: &str) -> Result<ModeWrite, ()> {
    let option = opened["configOptions"]
        .as_array()
        .and_then(|list| list.iter().find(|o| o["category"] == "mode"));
    if let Some(option) = option {
        let id = option["id"].as_str().unwrap_or("mode").to_string();
        return if select_values(option).iter().any(|v| v == mode) {
            Ok(ModeWrite::ConfigOption(id))
        } else {
            Err(())
        };
    }
    match opened.pointer("/modes/availableModes").and_then(Value::as_array) {
        Some(list) if !list.iter().any(|m| m["id"] == mode) => Err(()),
        // 没列可用 mode：照写，以返回结果为准。
        _ => Ok(ModeWrite::SetMode),
    }
}

/// select 型配置项的全部取值（选项可以分组：`{group, options:[…]}`）。
fn select_values(option: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for item in option["options"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
        match item["options"].as_array() {
            Some(group) => out.extend(group.iter().filter_map(|o| o["value"].as_str().map(str::to_string))),
            None => out.extend(item["value"].as_str().map(str::to_string)),
        }
    }
    out
}

/// `session/set_config_option` 的回包里，这一项的当前值是不是写进去的那个。
fn config_confirmed(reply: &Value, config_id: &str, mode: &str) -> bool {
    reply["configOptions"]
        .as_array()
        .and_then(|list| list.iter().find(|o| o["id"] == config_id))
        .is_some_and(|o| o["currentValue"] == mode)
}

/// 照用户选的档写 mode，设不上就失败：不悄悄停在 CLI 的
/// 默认档，免得用户以为在「请求批准」，实际跑在更松的档上（或反过来）。
fn apply_permission_mode(
    peer: &Peer,
    spec: &AcpLaunchSpec,
    name: &str,
    acp_id: &str,
    opened: &Value,
    tier: Option<AcpTier>,
) -> Result<(), String> {
    let Some(tier) = tier else { return Ok(()) };
    let Some(mode) = wanted_mode(spec, tier) else { return Ok(()) };
    write_mode(peer, name, acp_id, opened, mode, tier_label(tier))
}

/// 写一次 mode 并确认（configOption 的回包要带回新值）。
fn write_mode(
    peer: &Peer,
    name: &str,
    acp_id: &str,
    opened: &Value,
    mode: &str,
    label: &str,
) -> Result<(), String> {
    let write = plan_mode_write(opened, mode).map_err(|_| format!("{name} 这一版没有『{label}』档"))?;
    let refused = |e: AcpError| format!("{name} 没能切到『{label}』档：{e}");
    match write {
        ModeWrite::ConfigOption(config_id) => {
            let reply = peer
                .request(
                    "session/set_config_option",
                    json!({"sessionId": acp_id, "configId": config_id, "value": mode}),
                    Some(SETUP_TIMEOUT),
                )
                .map_err(refused)?;
            if !config_confirmed(&reply, &config_id, mode) {
                return Err(format!("{name} 没能确认已切到『{label}』档"));
            }
        }
        ModeWrite::SetMode => {
            peer.request(
                "session/set_mode",
                json!({"sessionId": acp_id, "modeId": mode}),
                Some(SETUP_TIMEOUT),
            )
            .map_err(refused)?;
        }
    }
    Ok(())
}

/// 新的原生会话建好了：另建一条会话行，或接到 `adopt` 指定的已有对话上。
pub(crate) fn claim_row(
    provider: &str,
    cwd: &str,
    native_id: &str,
    pid: u32,
    env: &[(String, String)],
    adopt: Option<&super::adapter::Adopt>,
    selections: Option<&std::collections::HashMap<String, String>>,
) -> Result<i64, String> {
    let Some(adopt) = adopt else {
        return create_row_with_selections(provider, cwd, native_id, pid, env, selections);
    };
    let next = meowo_store::bindings::Binding {
        native_id: native_id.into(),
        provider: provider.into(),
        profile: profile_in_env(env).map(str::to_owned),
        launch_args: Some(adopt.launch_args.clone()),
        seen: 0,
    };
    crate::open_store(&crate::db_path())?
        .switch_binding(adopt.sid, &adopt.expected, &next, adopt.seen, crate::now_ms())
        .map_err(|e| e.to_string())?;
    super::revive_row(adopt.sid, pid)?;
    Ok(adopt.sid)
}

pub(crate) fn create_row(
    provider: &str,
    cwd: &str,
    acp_id: &str,
    pid: u32,
    env: &[(String, String)],
) -> Result<i64, String> {
    create_row_with_selections(provider, cwd, acp_id, pid, env, None)
}

/// 会话行在 `register` 广播前就要带上启动选择。否则用户切换会话的那一瞬间会读到空 map，
/// Antigravity 会把空权限档解释成 `auto`，随后把原来选的完全访问显示成编辑档。这里和建行
/// 使用同一个 Store 连接，避免先广播再补写造成半初始化状态。
fn create_row_with_selections(
    provider: &str,
    cwd: &str,
    acp_id: &str,
    pid: u32,
    env: &[(String, String)],
    selections: Option<&std::collections::HashMap<String, String>>,
) -> Result<i64, String> {
    let store = crate::open_store(&crate::db_path())?;
    let now = crate::now_ms();
    let (root, name) = meowo_reporter::dispatch::project_root_and_name_pub(cwd);
    let project = store
        .upsert_project_by_root(&root, &name, now)
        .map_err(|e| e.to_string())?;
    let (sid, _) = store
        .start_session(project, acp_id, now)
        .map_err(|e| e.to_string())?;
    if let Some(selections) = selections {
        let json = serde_json::to_string(selections).map_err(|e| e.to_string())?;
        store.set_session_launch_args(sid, &json).map_err(|e| e.to_string())?;
    }
    // 对话界面新建（含 /clear、/fork 出来的新段）：算 Meowo 建的，「显示外部会话」关着时照常显示。
    store.mark_created_in_meowo(sid).map_err(|e| e.to_string())?;
    store.set_session_provider(sid, provider).map_err(|e| e.to_string())?;
    store.set_session_cwd(sid, cwd, now).map_err(|e| e.to_string())?;
    // 记下这条会话跑在哪个账号上：对话界面多数家不开 hook（Codex 对话关了 hook，ACP 各家没有
    // SessionStart），等不到 reporter 写。漏记时恢复会落回默认账号，API 账号的中转参数也跟着丢。
    if let Some(profile) = profile_in_env(env) {
        store.set_session_profile(sid, Some(profile)).map_err(|e| e.to_string())?;
    }
    // 写 pid：没有它，存活判定看不到这条会话，reaper 两分钟后就把它收尾成「已结束」。
    store
        .set_session_shared_pid(sid, i64::from(pid), now)
        .map_err(|e| e.to_string())?;
    store
        .set_session_status(sid, meowo_store::SessionStatus::Waiting, now)
        .map_err(|e| e.to_string())?;
    Ok(sid)
}

pub(super) fn profile_in_env(env: &[(String, String)]) -> Option<&str> {
    env.iter()
        .find(|(key, _)| key == crate::profile::PROFILE_ENV)
        .map(|(_, value)| value.as_str())
        .filter(|value| !value.is_empty())
}

/// 发一句话：立刻返回，回合在后台线程里跑完后把状态写回 waiting。
pub(crate) fn prompt(app: tauri::AppHandle, session_id: i64, text: String) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    if let Some(command) = withheld_command(&text, session.withheld) {
        return Err(format!("/{command} 在 {} 的对话里不能用，没有发出", session.name));
    }
    if session.dialect.concurrent_steer && session.open_requests.has_open() {
        return Err("chat/waiting_for_answer".into());
    }
    if let Ok(store) = crate::open_store(&crate::db_path()) {
        let now = crate::now_ms();
        let _ = store.on_user_prompt(session_id, &text, now);
        let _ = store.set_last_user_text(session_id, &text, now);
        let _ = store.set_session_status(session_id, meowo_store::SessionStatus::Running, now);
    }
    crate::watch::emit_board_changed(&app, "acp-prompt");
    request_title(&app, session_id, &session, &text);
    // 老会话（改动前开的、终端转来的）先从 CLI 存储导入一次，免得新回合先占了日志、旧内容再也导不进来。
    crate::chat::ensure_journal_for(session_id);
    let spawn = {
        let mut outbox = session.outbox.lock().map_err(|_| "对话发送队列失效")?;
        outbox.pending.push_back(text);
        !std::mem::replace(&mut outbox.draining, true)
    };
    if spawn {
        let steer = session.dialect.concurrent_steer;
        std::thread::Builder::new()
            .name("acp-turn".into())
            .spawn(move || {
                if steer {
                    dispatch_steered(&app, &session, session_id);
                } else {
                    drain(&app, &session, session_id);
                }
            })
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 第一句发出后请这家起标题（见 [`super::title`]）。只有 Kimi 要宿主出面：`kimi acp` 不起标题，
/// Kimi 自己的终端界面首轮结束后调它的 `chat_title` 接口起，这里调同一个接口，用这条会话所在账号的
/// 官方登录。OpenCode、Antigravity 在对话窗里照样自己起，不用管。每个进程只成功起一次，失败（没有
/// 官方登录、走中转、网络错）清标记，下一句再试。
fn request_title(app: &tauri::AppHandle, sid: i64, session: &Arc<AcpSession>, text: &str) {
    if session.provider != meowo_agent::id::KIMI.as_str() || !session.titled.begin() {
        return;
    }
    let Some(description) = super::title::description(None, text) else {
        session.titled.skip();
        return;
    };
    let (app, worker) = (app.clone(), session.clone());
    let spawned = std::thread::Builder::new()
        .name("acp-title".into())
        .spawn(move || match kimi_title(sid, &description) {
            Some(title) => super::title::adopt(&app, sid, &title),
            None => worker.titled.failed(),
        });
    if spawned.is_err() {
        session.titled.failed();
    }
}

/// 用这条会话所在 Kimi 账号的官方登录调 `chat_title`。走中转时没有官方登录，直接放弃。
fn kimi_title(sid: i64, description: &str) -> Option<String> {
    let kimi = meowo_agent::id::KIMI;
    if crate::settings::load_settings().relay.enabled(kimi) {
        return None;
    }
    let profile = crate::open_store(&crate::db_path()).ok()?.session_profile(sid).ok().flatten();
    let inst = crate::account::installation_for_profile(kimi, profile.as_deref())?;
    let ports = crate::ports::HostPorts::for_agent(kimi);
    // chat_content 按 Kimi 自己的格式：每段 `user: …`。
    let raw = meowo_agent::plugins::kimi::account::generate_chat_title(&inst, &ports.as_ports(), &format!("user: {description}"))?;
    super::title::clean(&raw)
}

/// 按先后发出排着的消息，一条跑完再发下一条；排空就退出。
fn drain(app: &tauri::AppHandle, session: &Arc<AcpSession>, session_id: i64) {
    // 上一回合因为「后面还排着」没收尾成等待，留下的回复。排着的被停止取走、这里排空退出时补上收尾，
    // 不让会话一直停在运行中（redteam-5 N11）。
    let mut owed: Option<String> = None;
    loop {
        wait_self_turn(session);
        let Some(text) = session.outbox.lock().ok().and_then(|mut o| {
            let next = o.pending.pop_front();
            o.draining = next.is_some();
            next
        }) else {
            if let Some(reply) = owed {
                finish(app, session_id, &reply);
            }
            return;
        };
        // 进程已经结束（结束会话、意外退出）：不往断开的管道发，退回宿主队列。
        if session.stopping.load(Ordering::Acquire) || get(session_id).is_none() {
            hold_back(session, session_id, vec![text]);
            continue;
        }
        match run_turn(app, session, session_id, text) {
            Turn::Closed => return,
            Turn::Finished => owed = None,
            Turn::Deferred(reply) => owed = Some(reply),
            Turn::Unsent(text) => {
                // 后面排着的用的是同一份设置，一起扣下：放着不管，下一句会接着用原来的模型发出。
                // 先扣下再改回等待，界面看到空闲时队列已经暂停，不会自动续发。
                let mut texts = vec![text];
                texts.extend(take_pending(session));
                hold_back(session, session_id, texts);
                crate::prompt_queue::pause(app, session_id);
                match owed.take() {
                    Some(reply) => finish(app, session_id, &reply),
                    None => {
                        if let Ok(store) = crate::open_store(&crate::db_path()) {
                            let _ = store.set_session_status(session_id, meowo_store::SessionStatus::Waiting, crate::now_ms());
                        }
                        crate::watch::emit_board_changed(app, "acp-prompt-unsent");
                    }
                }
            }
        }
    }
}

/// agent 自己开的回合还在跑：先不发，等它收尾（transcript 记了回合结束、进程退出）。这家回合中发
/// `session/prompt` 只会被拒（-32600，会话 3627 实拍），话还留在发送队列里，停止时照常退回宿主队列。
fn wait_self_turn(session: &AcpSession) {
    while !session.stopping.load(Ordering::Acquire) && session.journal.lock().is_ok_and(|j| j.in_self_turn()) {
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
}

/// 一个回合跑完的去向。
enum Turn {
    /// 进程退出，由 Closed 处理收尾。
    Closed,
    /// 已收尾成等待。
    Finished,
    /// 后面还排着，先不收尾（带着这回合的回复，排空时补收尾用）。
    Deferred(String),
    /// 设置没写进去，这句话没有交给 Agent。
    Unsent(String),
}

/// 回合收尾：会话写成等待、记下最后的回复。
fn finish(app: &tauri::AppHandle, session_id: i64, reply: &str) {
    if let Ok(store) = crate::open_store(&crate::db_path()) {
        let last = (!reply.trim().is_empty()).then_some(reply);
        let _ = store.finish_turn(session_id, last, crate::now_ms());
    }
    crate::watch::emit_board_changed(app, "acp-turn-done");
}

/// 没发出的消息退回宿主队列（停止、结束会话时）：在排队卡片上照样看得到、能改能删，不会自己发出去，
/// 也不会悄悄丢掉（Orca 停止时同样把没发出的消息还给用户）。
fn hold_back(session: &AcpSession, session_id: i64, texts: Vec<String>) {
    crate::prompt_queue::hold_front(&session.app, session_id, texts);
}

/// 跑一个回合。
fn run_turn(app: &tauri::AppHandle, session: &Arc<AcpSession>, session_id: i64, text: String) -> Turn {
    // 排队的回合开始时重新标「运行中」：上一回合的 finish_turn 已经把状态写成等待（redteam-4 N7）。
    if let Ok(store) = crate::open_store(&crate::db_path()) {
        let _ = store.set_session_status(session_id, meowo_store::SessionStatus::Running, crate::now_ms());
    }
    // 先写设置再记日志：没写进去这句就不发，对话里不能留一条看起来已经发出的消息。
    if let Err((setting, e)) = apply_selections(session, session_id) {
        // 进程断开由 Closed 报原因，这里只把话退回去。
        if e != Some(AcpError::Closed) {
            super::unapplied::report_refusal(session_id, setting, &e.as_ref().map(error_words).unwrap_or_default());
        }
        return Turn::Unsent(text);
    }
    if let Ok(mut reply) = session.reply.lock() {
        reply.clear();
    }
    let (turn, outs) = session
        .journal
        .lock()
        .map(|mut j| j.begin_prompt(&text, crate::now_ms()))
        .unwrap_or_default();
    crate::journal::write_outs(app, session_id, outs);
    // 排队时上一句可能还没有答复。到真正投递时再看日志，避免重复带前文或把前文加到斜杠命令上。
    let context = super::handoff_context::for_prompt(session_id, &text).unwrap_or_default();
    let wire = format!("{context}{text}");
    let params = json!({
        "sessionId": session.acp_session_id,
        "prompt": [{"type": "text", "text": wire}],
    });
    let result = send_prompt(
        || {
            // 被拒期间流进来的是 agent 那一轮的尾巴，回复只算被接下的这次。
            if let Ok(mut reply) = session.reply.lock() {
                reply.clear();
            }
            session.peer.request("session/prompt", params.clone(), None)
        },
        session.dialect.self_turns,
        || !session.stopping.load(Ordering::Acquire) && session.journal.lock().is_ok_and(|j| j.awaiting(&turn)),
        std::thread::sleep,
    );
    let Some(reply) = settle_prompt_turn(app, session, session_id, &turn, &result) else {
        return Turn::Closed;
    };
    // 后面还排着消息就不收尾成等待：否则看板闪一下空闲、回合结束提醒提前发出。
    let more = session.outbox.lock().map(|o| !o.pending.is_empty()).unwrap_or(false);
    if more {
        crate::watch::emit_board_changed(app, "acp-turn-done");
        return Turn::Deferred(reply);
    }
    finish(app, session_id, &reply);
    Turn::Finished
}

/// 并发插话方言的派发循环：按入列顺序完成设置写入、日志记录与 `send_request` 写管道，
/// 随后各自在后台线程等回包，不阻塞下一条插话。
fn dispatch_steered(app: &tauri::AppHandle, session: &Arc<AcpSession>, session_id: i64) {
    loop {
        let Some(text) = session.outbox.lock().ok().and_then(|mut o| {
            let next = o.pending.pop_front();
            o.draining = next.is_some();
            next
        }) else {
            return;
        };
        if session.stopping.load(Ordering::Acquire) || get(session_id).is_none() || session.open_requests.has_open() {
            hold_back(session, session_id, vec![text]);
            continue;
        }
        if let Err((setting, e)) = apply_selections(session, session_id) {
            if e != Some(AcpError::Closed) {
                super::unapplied::report_refusal(session_id, setting, &e.as_ref().map(error_words).unwrap_or_default());
            }
            let idle = session.steer.lock().map(|s| s.in_flight.is_empty()).unwrap_or(true);
            if idle {
                let mut texts = vec![text];
                texts.extend(take_pending(session));
                hold_back(session, session_id, texts);
                crate::prompt_queue::pause(app, session_id);
                if let Ok(store) = crate::open_store(&crate::db_path()) {
                    let _ = store.set_session_status(session_id, meowo_store::SessionStatus::Waiting, crate::now_ms());
                }
                crate::watch::emit_board_changed(app, "acp-prompt-unsent");
            } else {
                hold_back(session, session_id, vec![text]);
            }
            continue;
        }
        let Ok((gen, first)) = session.steer.lock().map(|mut s| {
            s.next_gen += 1;
            let gen = s.next_gen;
            s.in_flight.push(gen);
            (gen, s.in_flight.len() == 1)
        }) else {
            return;
        };
        if first {
            if let Ok(store) = crate::open_store(&crate::db_path()) {
                let _ = store.set_session_status(session_id, meowo_store::SessionStatus::Running, crate::now_ms());
            }
            if let Ok(mut reply) = session.reply.lock() {
                reply.clear();
            }
        }
        let at = crate::now_ms();
        let (turn, outs) = session
            .journal
            .lock()
            .map(|mut j| {
                if first {
                    j.begin_prompt(&text, at)
                } else {
                    j.begin_prompt_steered(&text, at)
                }
            })
            .unwrap_or_default();
        crate::journal::write_outs(app, session_id, outs);
        let context = super::handoff_context::for_prompt(session_id, &text).unwrap_or_default();
        let params = json!({
            "sessionId": session.acp_session_id,
            "prompt": [{"type": "text", "text": format!("{context}{text}")}],
        });
        match session.peer.send_request("session/prompt", params) {
            Ok(pending) => {
                let (w_app, w_session, w_turn, w_text) = (app.clone(), session.clone(), turn.clone(), text.clone());
                let spawned = std::thread::Builder::new()
                    .name("acp-turn-wait".into())
                    .spawn(move || {
                        let result = pending.wait(None);
                        settle_steered_result(&w_app, &w_session, session_id, gen, &w_turn, &w_text, &result);
                    });
                if let Err(e) = spawned {
                    settle_steered_result(app, session, session_id, gen, &turn, &text, &Err(AcpError::Io(e.to_string())));
                }
            }
            Err(e) => settle_steered_result(app, session, session_id, gen, &turn, &text, &Err(e)),
        }
    }
}

fn settle_steered_result(
    app: &tauri::AppHandle,
    session: &Arc<AcpSession>,
    session_id: i64,
    gen: u64,
    turn: &str,
    text: &str,
    result: &Result<Value, AcpError>,
) {
    let last = session
        .steer
        .lock()
        .map(|mut s| {
            s.in_flight.retain(|id| *id != gen);
            s.in_flight.is_empty()
        })
        .unwrap_or(true);
    if matches!(result, Err(AcpError::Closed)) {
        return;
    }
    if !last {
        if matches!(result, Err(e) if waiting_for_answer(e)) {
            hold_back(session, session_id, vec![text.to_string()]);
            let outs = session
                .journal
                .lock()
                .map(|mut j| j.note_unsent("待批准或待回答，已放回待发送"))
                .unwrap_or_default();
            crate::journal::write_outs(app, session_id, outs);
        }
        return;
    }
    let Some(reply) = settle_prompt_turn(app, session, session_id, turn, result) else {
        return;
    };
    let more = session.outbox.lock().map(|o| !o.pending.is_empty()).unwrap_or(false);
    if more {
        crate::watch::emit_board_changed(app, "acp-turn-done");
    } else {
        finish(app, session_id, &reply);
    }
}

/// 结算一次 `session/prompt` 回包；进程断开返回 `None`（交由 `on_closed` 收尾）。
fn settle_prompt_turn(
    app: &tauri::AppHandle,
    session: &Arc<AcpSession>,
    session_id: i64,
    turn: &str,
    result: &Result<Value, AcpError>,
) -> Option<String> {
    let at = crate::now_ms();
    let outs = match result {
        Err(AcpError::Closed) => return None,
        // 等 agent 那一轮停下时用户点了停止：这句没发出去，回合按中断收，不报错。
        Err(e) if turn_busy(e) && session.journal.lock().is_ok_and(|j| !j.awaiting(turn)) => {
            session.journal.lock().map(|mut j| j.on_prompt_result(turn, Some("cancelled"), at)).unwrap_or_default()
        }
        // 回合失败显示在输入框上方，不再吞掉；日志里同时记一行失败。
        Err(e) => {
            let kind = prompt_failure_kind(e);
            failure::report(session_id, kind, format!("{} 这一轮出错：{e}", session.name), Some(error_words(e)));
            let label = if kind == Kind::Auth { "需要重新登录" } else { "回合出错" };
            let (message, data) = match e {
                AcpError::Rpc { message, data, .. } => (message.clone(), data.as_ref()),
                other => (other.to_string(), None),
            };
            session.journal.lock().map(|mut j| j.on_prompt_error(turn, label, &message, data, at)).unwrap_or_default()
        }
        Ok(v) => {
            let stop = v["stopReason"].as_str();
            // 正常结束却一个字没回：有的家把模型报错的回合也报成 end_turn（Kimi，见方言 silent_failure），
            // 去它自己的记录里找原因，找到就按出错收尾，不让用户只看到一个空回合（redteam-9 R5）。
            let silent = stop == Some("end_turn") && session.reply.lock().map(|r| r.trim().is_empty()).unwrap_or(false);
            let hidden = if silent { (session.dialect.silent_failure)(&session.acp_session_id, &session.launch_env) } else { None };
            if silent {
                eprintln!("[acp] 会话 {session_id} 回合正常结束但没有回复；记录里的原因：{hidden:?}");
            }
            match hidden {
                Some(message) => {
                    failure::report(session_id, Kind::Provider, format!("{} 这一轮出错：{message}", session.name), Some(message.clone()));
                    session.journal.lock().map(|mut j| j.on_prompt_error(turn, "回合出错", &message, None, at)).unwrap_or_default()
                }
                None => session.journal.lock().map(|mut j| j.on_prompt_result(turn, stop, at)).unwrap_or_default(),
            }
        }
    };
    crate::journal::write_outs(app, session_id, outs);
    if session.dialect.async_subagent {
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || crate::chat::reconcile_delegations(&app, session_id));
    }
    Some(session.reply.lock().map(|r| r.clone()).unwrap_or_default())
}

/// `agy acp` 1.6.4 在等待权限/提问期间收到并发 `session/prompt` 时返回 -32603（2026-12-29 实测）。
fn waiting_for_answer(e: &AcpError) -> bool {
    matches!(e, AcpError::Rpc { code: -32603, message, .. } if message.contains("waiting for a permission or question answer"))
}

/// 这家回合中被拒时隔多久重发一次。
const BUSY_RETRY_EVERY: Duration = Duration::from_millis(500);
/// 最多等多久。agent 自己开的回合能跑好几分钟（会话 3627 实拍：6 个自发回合连跑 36 分钟），等不到
/// 就报出去的话，这句又成了「另一回合在跑」的失败；真卡住时用户点停止即可脱身（`awaiting` 变 false）。
const BUSY_RETRY_FOR: Duration = Duration::from_secs(30 * 60);

/// agent 还在自己的回合里，拒了这条 `session/prompt`（Kimi 2.9.0：-32600「Invalid request: another turn
/// is already in progress」，meowo.log 实拍 2026-12-07，会话 3591、3627）。
fn turn_busy(e: &AcpError) -> bool {
    matches!(e, AcpError::Rpc { code: -32600, message, .. } if message.contains("another turn"))
}

/// 发 `session/prompt`。会自己开回合的家（`Dialect::self_turns`）回合中被拒，就隔一会儿重发同一句，直到
/// 被接下、用户点停止（`awaiting` 为 false）或到 [`BUSY_RETRY_FOR`]。
/// 发送前已经等过 agent 回合收尾（`wait_self_turn`），仍会被拒的有两种：刚点停止，Kimi 还没退出那一轮
/// （Ctrl+Enter 中断并发送、排队面板「插话」都是 cancel 后紧跟 prompt）；agent 回合刚收、下一轮还没出
/// 第一段输出就又开了。两种都只能问 Kimi 本身，宿主这边没有信号可等，所以重发而不是去等日志。
/// 同一句沿用已写进日志的回合，不另起一行用户消息。
fn send_prompt(
    mut send: impl FnMut() -> Result<Value, AcpError>,
    self_turns: bool,
    awaiting: impl Fn() -> bool,
    sleep: impl Fn(Duration),
) -> Result<Value, AcpError> {
    let tries = BUSY_RETRY_FOR.as_millis() / BUSY_RETRY_EVERY.as_millis();
    let mut tried = 0;
    loop {
        let result = send();
        tried += 1;
        match &result {
            Err(e) if self_turns && turn_busy(e) && tried < tries && awaiting() => sleep(BUSY_RETRY_EVERY),
            _ => return result,
        }
    }
}

/// 把还没发出的消息全部取走（停止、进程退出时）。
fn take_pending(session: &AcpSession) -> Vec<String> {
    session.outbox.lock().map(|mut o| o.pending.drain(..).collect()).unwrap_or_default()
}

pub(crate) fn cancel(session_id: i64) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    // 用户按了停止：排着的消息不再接着发（redteam-4 N6）。后端兜底队列里的退回宿主队列，宿主队列里
    // 排着的整体改成 paused（存库里，换窗口、手机页都不会自动发出，redteam-5 N10），用户再发一句才放行。
    hold_back(&session, session_id, take_pending(&session));
    crate::prompt_queue::pause(&session.app, session_id);
    let now = crate::now_ms();
    let outs = session.journal.lock().map(|mut j| j.on_cancel(now)).unwrap_or_default();
    // 停的是 agent 自己开的回合：日志当场收了，库里状态也没有 prompt 返回来改，这里一并改回等待。
    if !outs.is_empty() {
        crate::journal::write_outs(&session.app, session_id, outs);
        if let Ok(store) = crate::open_store(&crate::db_path()) {
            let _ = store.set_session_status(session_id, meowo_store::SessionStatus::Waiting, now);
        }
        crate::watch::emit_board_changed(&session.app, "acp-agent-turn-cancel");
    }
    let sent = session
        .peer
        .notify("session/cancel", json!({"sessionId": session.acp_session_id}))
        .map_err(|e| e.to_string());
    session.open_requests.cancel_all(&session.broker, false);
    sent
}

/// agent 自己开了一轮：会话标运行中。这种回合不经宿主的 prompt，库里状态没人改，会一直停在上一回合
/// 收尾时的等待（实拍 2026-12-08，会话 3627：Kimi 自发回合连跑 36 分钟，看板一直「等待输入」；对话页
/// 只剩日志回合一道闸，排着的话还是被发了出去，撞上 -32600）。
/// 回合结束由 liveness 按 transcript 的回合结束校正回等待（`watch::reconcile_transcript_completion`）。
fn mark_self_turn_running(app: &tauri::AppHandle, session_id: i64) {
    if let Ok(store) = crate::open_store(&crate::db_path()) {
        let _ = store.set_session_status(session_id, meowo_store::SessionStatus::Running, crate::now_ms());
    }
    crate::watch::emit_board_changed(app, "acp-agent-turn");
}

/// agent 侧记录说主回合已结束：收掉 agent 自己开的回合（为什么见 `AcpJournal::on_agent_idle`）。
pub(crate) fn settle_agent_turn(app: &tauri::AppHandle, session_id: i64, info: &meowo_agent::TranscriptInfo) {
    let Some((ended_at, state)) = self_turn_end(info) else { return };
    let Some(session) = get(session_id) else { return };
    let error = info.error.as_ref().map(|e| e.raw.as_str());
    let outs = session.journal.lock().map(|mut j| j.on_agent_idle(ended_at, state, error)).unwrap_or_default();
    if outs.is_empty() {
        return;
    }
    crate::journal::write_outs(app, session_id, outs);
    // 正常完成的由 liveness 接着按 `completed_at` 改回等待（`watch::reconcile_transcript_completion`，
    // 顺带记最后的回复）；没正常完成的没有 `completed_at`，`mark_self_turn_running` 标的运行中只能在这里改回。
    if state != JournalTurnState::Completed {
        if let Ok(store) = crate::open_store(&crate::db_path()) {
            let _ = store.set_session_status(session_id, meowo_store::SessionStatus::Waiting, crate::now_ms());
        }
    }
    crate::watch::emit_board_changed(app, "acp-agent-turn-done");
}

/// transcript 说主回合在何时、以什么结局结束。`completed_at` 只记正常完成，失败（模型 503 之类）、取消结束的
/// 要看不分原因的 `ended_at`：只凭前者的话，自发回合失败后对话页一直「运行中」、排着的话一直等着。
fn self_turn_end(info: &meowo_agent::TranscriptInfo) -> Option<(i64, JournalTurnState)> {
    let at = info.ended_at.or(info.completed_at)?;
    let state = if info.completed_at == Some(at) {
        JournalTurnState::Completed
    } else if info.error.is_some() {
        JournalTurnState::Failed
    } else {
        JournalTurnState::Interrupted
    };
    Some((at, state))
}

/// 结束 ACP 进程。会话行由 Closed 处理收尾成 ended；之后可以 [`reopen`] 回到对话，或在终端里接着。
pub(crate) fn stop(session_id: i64) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    session.stopping.store(true, Ordering::Release);
    let mut child = session.child.lock().map_err(|_| "ACP 进程锁失效")?;
    // 连子孙一起杀，理由见 Launched::kill。
    crate::proc::kill_descendants(child.id());
    child.kill().map_err(|e| e.to_string())?;
    let _ = child.wait();
    Ok(())
}

fn on_incoming(
    app: &tauri::AppHandle,
    broker: &crate::pty::PtyBroker,
    provider: &str,
    sid: i64,
    peer: &OnceLock<Arc<Peer>>,
    msg: Incoming,
) {
    match msg {
        Incoming::Notification { method, params } if method == "session/update" => {
            // 先写日志（界面订阅它），再更新命令、配置和回复累积。
            if let Some(session) = get(sid) {
                let (outs, began) = session
                    .journal
                    .lock()
                    .map(|mut j| {
                        let before = j.in_self_turn();
                        let outs = j.on_update(&params, crate::now_ms());
                        (outs, !before && j.in_self_turn())
                    })
                    .unwrap_or_default();
                crate::journal::write_outs(app, sid, outs);
                if began {
                    mark_self_turn_running(app, sid);
                }
            }
            on_update(app, sid, &params);
        }
        Incoming::Notification { .. } => {}
        Incoming::Request { id, method, params } => {
            let Some(peer) = peer.get().cloned() else { return };
            if method != "session/request_permission" && method != "elicitation/create" {
                let _ = peer.respond(id, Err((-32601, format!("Meowo 不支持 {method}"))));
                return;
            }
            // 等人作答可能要很久，不能占着读线程。
            let Some(session) = get(sid).filter(|session| Arc::ptr_eq(&session.peer, &peer)) else { return };
            let Some(key) = session.open_requests.reserve(None) else { return };
            let provider = provider.to_string();
            let _ = std::thread::Builder::new()
                .name("acp-request".into())
                .spawn(move || {
                    let reply = if method == "elicitation/create" {
                        ask_form(&session, &key, &provider, sid, &params)
                    } else {
                        Ok(ask_permission(&session, &key, &provider, sid, &params))
                    };
                    session.open_requests.release(&key);
                    let _ = peer.respond(id, reply);
                });
        }
        Incoming::Closed => {
            if let Some(peer) = peer.get() {
                on_closed(app, broker, sid, peer);
            }
        }
    }
}

/// 进程退出：撤卡、收尾会话行。不是用户结束的，把 stderr 末尾作为原因显示出来。只对还在会话表里的会话做一次。
fn on_closed(app: &tauri::AppHandle, broker: &crate::pty::PtyBroker, sid: i64, peer: &Arc<Peer>) {
    let Some(session) = sessions().lock().ok().and_then(|mut sessions| {
        if !Arc::ptr_eq(&sessions.get(&sid)?.peer, peer) {
            return None;
        }
        sessions.remove(&sid)
    }) else {
        return;
    };
    hold_back(&session, sid, take_pending(&session));
    // 结束对话（或进程退出）同样不自动发：重新打开后由用户决定（Orca 关闭对话时同样撤回没发出的消息）。
    crate::prompt_queue::pause(app, sid);
    let outs = session.journal.lock().map(|mut j| j.on_stopped(crate::now_ms())).unwrap_or_default();
    crate::journal::write_outs(app, sid, outs);
    super::commands::forget(sid);
    super::options::forget(sid);
    session.open_requests.cancel_all(broker, true);
    if let Some(token) = &session.mcp_token {
        broker.revoke_chat_token(token);
    }
    if let Ok(mut child) = session.child.lock() {
        let _ = child.kill();
        let _ = child.wait();
    }
    if !session.stopping.load(Ordering::Acquire) {
        let tail = session.stderr.settled_text(Duration::from_millis(500));
        failure::report(
            sid,
            failure::classify(&tail),
            format!("{} 进程意外退出", session.name),
            (!tail.is_empty()).then_some(tail),
        );
    }
    if let Ok(store) = crate::open_store(&crate::db_path()) {
        let _ = store.end_session(sid, crate::now_ms());
    }
    super::adapter::unbind(sid, super::adapter::Kind::Acp);
    crate::watch::emit_board_changed(app, "acp-closed");
}

/// 整条消息是一条斜杠命令、且这家声明对话里不给用：返回命令名（带参数也算）。
/// 下一条消息发出前，把存档里选的模型、思考档、计划写给 Agent（与 Agent 当前值相同的不写）。
/// 写不进去时按 [`super::unapplied`] 的规则决定这句话还发不发（选择留着，下一句再试）。
fn prefer_gateway_models(
    config: &mut Vec<Value>,
    models: &Value,
    dialect: &super::acp_dialect::Dialect,
    env: &[(String, String)],
) -> bool {
    if dialect.gateway_models
        && env.iter().any(|(key, _)| key == "AGY_LLM_GATEWAY_MODELS")
        && models["availableModels"].as_array().is_some_and(|list| !list.is_empty())
    {
        config.retain(|item| item["id"] != "model" && item["category"] != "model" && item["category"] != "thought_level");
        return true;
    }
    false
}

fn selection_state(session: &AcpSession) -> (Vec<Value>, Value, bool) {
    let mut config = session.config.lock().map(|cfg| cfg.clone()).unwrap_or_default();
    let mut models = session.opened["models"].clone();
    let gateway = prefer_gateway_models(&mut config, &models, session.dialect, &session.launch_env);
    if let Some(model) = session.current_model.lock().ok().and_then(|model| model.clone()) {
        models["currentModelId"] = Value::String(model);
    }
    (config, models, gateway)
}

fn apply_selections(session: &AcpSession, sid: i64) -> Result<(), (Setting, Option<AcpError>)> {
    let selections = crate::session_settings::stored_selections_of(sid);
    let (config, models, gateway) = selection_state(session);
    // Antigravity 官方清单也可能只返回 `gemini-*-{low,high,...}`，而旧存档或中转配置存的是
    // 基础型号。与网关一样在发 set_model 前还原成 ACP 实际列出的完整 id，避免两条账号路径都报
    // model_not_applied。
    let variant_models = gateway || session.provider == meowo_agent::id::ANTIGRAVITY.as_str();
    let pending = pending_writes(&config, &models, &selections, session.plan_option, variant_models).ok_or((Setting::Model, None))?;
    if pending.is_empty() {
        return Ok(());
    }
    let writes = pending.into_iter().map(|(want, setting)| (setting, want));
    let write = |want: Write| {
        let result = match &want {
            Write::Config { id, value } => session
                .peer
                .request(
                    "session/set_config_option",
                    json!({"sessionId": session.acp_session_id, "configId": id, "value": value}),
                    Some(SETUP_TIMEOUT),
                )
                .map(|reply| {
                    if let (Some(list), Ok(mut config)) = (reply["configOptions"].as_array(), session.config.lock()) {
                        super::options::merge_config(&mut config, list);
                    }
                }),
            Write::Model(model) => session
                .peer
                .request(
                    "session/set_model",
                    json!({"sessionId": session.acp_session_id, "modelId": model}),
                    Some(SETUP_TIMEOUT),
                )
                .map(|reply| {
                    // ACP 的 set_model 回包通常带 currentModelId。不要无条件把请求值当成事实，
                    // Antigravity 某些版本会 RPC 成功却保留旧型号，下一步应按真实值拒绝发消息。
                    let confirmed = reply["currentModelId"]
                        .as_str()
                        .or_else(|| reply["modelId"].as_str())
                        .or_else(|| reply["models"]["currentModelId"].as_str())
                        .unwrap_or(model);
                    if let Ok(mut current) = session.current_model.lock() {
                        *current = Some(confirmed.to_string());
                    }
                }),
        };
        if matches!(result, Err(AcpError::Timeout)) {
            forget_current(session, &want);
        }
        result
    };
    let written = super::unapplied::write_all(writes, write, |e| super::unapplied::report_effort(sid, session.name, &error_words(&e)));
    refresh_options(session, sid);
    written.map_err(|(setting, error)| (setting, Some(error)))?;
    // RPC 成功也可能仍返回旧值。使用合并后的配置确认，不能把旧模型当作切换成功。
    let (config, models, _) = selection_state(session);
    let remaining = pending_writes(&config, &models, &selections, session.plan_option, variant_models)
        .ok_or((Setting::Model, None))?;
    if let Some((_, setting)) = remaining.into_iter().find(|(_, setting)| setting.holds_message()) {
        return Err((setting, None));
    }
    Ok(())
}

/// 超时的写入可能稍后才生效，Agent 的当前值已经说不准：清掉，下一句一定重写一次。
fn forget_current(session: &AcpSession, want: &Write) {
    match want {
        Write::Config { id, .. } => {
            if let Ok(mut config) = session.config.lock() {
                forget_option(&mut config, id);
            }
        }
        Write::Model(_) => {
            if let Ok(mut current) = session.current_model.lock() {
                *current = Some(String::new());
            }
        }
    }
}

fn forget_option(config: &mut [Value], id: &str) {
    if let Some(option) = config.iter_mut().find(|option| option["id"] == id) {
        option["currentValue"] = Value::Null;
    }
}

#[derive(Debug, PartialEq)]
enum Write {
    /// `session/set_config_option`。
    Config { id: String, value: String },
    /// `session/set_model`（没有模型配置项、只报了 models 状态的家）。
    Model(String),
}

/// None 表示目标模型已不在清单中。此时跳过设置继续发送，会把排队的消息发给旧模型。
fn pending_writes(
    config: &[Value],
    models_state: &Value,
    selections: &HashMap<String, String>,
    plan_option: Option<&str>,
    gateway: bool,
) -> Option<Vec<(Write, Setting)>> {
    use super::options::{config_option, select_choices};
    let mut out = Vec::new();
    let mut config_write = |category: &str, wanted: Option<&str>, setting: Setting| {
        let Some(option) = config_option(config, category) else { return false };
        if let Some(wanted) = wanted {
            let offered = select_choices(option).iter().any(|(value, _)| value == wanted);
            if offered && option["currentValue"].as_str() != Some(wanted) {
                let id = option["id"].as_str().unwrap_or(category).to_string();
                out.push((Write::Config { id, value: wanted.to_string() }, setting));
            }
        }
        true
    };
    let model_option = config_option(config, "model");
    // 有 configOptions["model"] 时（官方 agy 1.6.4/1.6.5 等），模型和思考档分两项写入：
    // 不得用 selected_variant 把基础型号拼成完整型号再去查 configOptions；相反，若存档存的是
    // 新建页 `agy models` 带进来的完整型号（如 gemini-helium-xhigh），按基础型号 + 思考档拆开写入。
    let (model, split_effort): (Option<String>, Option<String>) = if let Some(option) = model_option {
        let raw = selections.get("model").map(String::as_str);
        let choices = select_choices(option);
        if let Some(raw) = raw {
            if !choices.iter().any(|(value, _)| value == raw) && gateway {
                if let Some((base, level)) = meowo_agent::plugins::antigravity::split_variant(raw) {
                    if choices.iter().any(|(value, _)| value == base) {
                        (Some(base.to_string()), Some(level.to_string()))
                    } else {
                        (Some(raw.to_string()), None)
                    }
                } else {
                    (Some(raw.to_string()), None)
                }
            } else {
                (Some(raw.to_string()), None)
            }
        } else {
            (None, None)
        }
    } else {
        let variant = gateway.then(|| super::agy_gateway::selected_variant(models_state, selections)).flatten();
        (variant.or_else(|| selections.get("model").cloned()), None)
    };
    let has_model_config = config_write("model", model.as_deref(), Setting::Model);
    let effort = selections.get("effort").map(String::as_str).or(split_effort.as_deref());
    config_write("thought_level", effort, Setting::Effort);
    if let Some(option) = plan_option {
        config_write("mode", selections.get(option).map(String::as_str), Setting::Mode);
    }
    if let Some(model) = model.as_deref().filter(|m| !m.is_empty()) {
        if has_model_config {
            let option = model_option?;
            if option["currentValue"] != model && !out.iter().any(|(_, s)| *s == Setting::Model) {
                return None;
            }
        } else {
            let offered = models_state["availableModels"]
                .as_array()
                .is_some_and(|list| list.iter().any(|m| m["modelId"] == model));
            if models_state["currentModelId"].as_str() != Some(model) {
                if !offered {
                    return None;
                }
                out.push((Write::Model(model.to_string()), Setting::Model));
            }
        }
    }
    Some(out)
}

/// 配置项变了：重算推给前端的模型、思考档清单。
fn refresh_options(session: &AcpSession, sid: i64) {
    let (config, models, gateway) = selection_state(session);
    match super::options::acp_options(&config, &models, gateway) {
        Some(options) => super::options::set(sid, options),
        None => super::options::forget(sid),
    }
}

fn withheld_command<'a>(text: &'a str, withheld: &[&str]) -> Option<&'a str> {
    let name = text.trim_end().strip_prefix('/')?.split_whitespace().next()?;
    withheld.iter().any(|w| w.eq_ignore_ascii_case(name)).then_some(name)
}

fn on_update(app: &tauri::AppHandle, sid: i64, params: &Value) {
    apply_update(sid, params, |title| {
        if let Some(session) = get(sid) {
            session.titled.mark_done();
        }
        super::title::adopt(app, sid, title);
    });
}

/// ACP `session_info_update` 携带的新标题（Antigravity 在首句后约 2s 推送；实测 2026-12-12
/// `acp-server-*.log`: `Sending session_info_update ... title=...`）。不含 title、空串或 OpenCode
/// 占位标题一律忽略。
fn session_info_title(update: &Value) -> Option<String> {
    if update["sessionUpdate"] != "session_info_update" {
        return None;
    }
    update["title"]
        .as_str()
        .and_then(super::title::clean)
        .filter(|t| !t.starts_with("New session - "))
}

fn apply_update(sid: i64, params: &Value, on_title: impl FnOnce(&str)) {
    let update = &params["update"];
    if let Some(title) = session_info_title(update) {
        on_title(&title);
        return;
    }
    if update["sessionUpdate"] == "available_commands_update" {
        let withheld = get(sid).map(|s| s.withheld).unwrap_or_default();
        if let Some(list) = super::commands::acp_available(update, withheld) {
            super::commands::set(sid, list);
        }
        return;
    }
    if update["sessionUpdate"] == "config_option_update" {
        if let (Some(list), Some(session)) = (update["configOptions"].as_array(), get(sid)) {
            if let Ok(mut config) = session.config.lock() {
                super::options::merge_config(&mut config, list);
            }
            refresh_options(&session, sid);
        }
        return;
    }
    if update["sessionUpdate"] == "agent_message_chunk" {
        if let (Some(text), Some(session)) = (update["content"]["text"].as_str(), get(sid)) {
            if let Ok(mut reply) = session.reply.lock() {
                reply.push_str(text);
            }
        }
    }
}

/// 一张卡挂到审批表上等人作答，记进 open_requests 以便中断、退出时撤回。不设截止时间。
fn hold(session: &AcpSession, key: &str, request: &ApprovalRequest) -> ApprovalDecision {
    session.open_requests.hold(key, &request.request_id, || {
        super::requests::hold(&session.app, &session.broker, request, super::requests::Subject::Tool, NO_DEADLINE)
    })
}

/// 一个 ACP 权限请求走现有审批卡，返回 `session/request_permission` 的整个响应（`{outcome, ...}`）。
fn ask_permission(
    session: &AcpSession,
    key: &str,
    provider: &str,
    sid: i64,
    params: &Value,
) -> Value {
    let options = params["options"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    // Antigravity 没有表单能力时把提问伪装成权限请求：做成提问卡，完全访问也不替用户答：
    // 这是在问用户，不是在要权限。
    if let Some(card) = interaction_question(provider, sid, params) {
        let decision = hold(session, key, &card);
        return json!({"outcome": interaction_outcome(&decision, options)});
    }
    // 提问工具走权限请求、答案放响应顶层 `answers`（qwen 的 ask_user_question）：同上，不替用户答。
    if let Some((card, questions)) = tool_questions(provider, sid, params) {
        let decision = hold(session, key, &card);
        return tool_questions_reply(&decision, &questions, options);
    }
    // 完全访问：宿主替用户允许，不弹卡。
    if session.auto_allow {
        return json!({"outcome": outcome_for(&ApprovalDecision::Allow, options)});
    }
    let request = approval_request(provider, sid, params);
    let decision = hold(session, key, &request);
    json!({"outcome": outcome_for(&decision, options)})
}

/// 权限请求里的提问工具（`toolCall._meta.toolName` / `name` 命中已知提问工具名，或带 `questions` 数组）：
/// 不是要权限（qwen 0.29.1：选项只有 Submit / Cancel，答案要放响应顶层 `answers`，键是问题序号
/// 「0」「1」…、值是字符串；不带 answers 时模型收到「No valid answers were provided.」）。
/// 题目形状和 Claude AskUserQuestion 一致，直接做成提问卡。按协议形状认，不按 agent 名认。
fn tool_questions(provider: &str, sid: i64, params: &Value) -> Option<(ApprovalRequest, Vec<Value>)> {
    let call = &params["toolCall"];
    let tool_name = call["_meta"]["toolName"]
        .as_str()
        .or_else(|| call["name"].as_str())
        .unwrap_or_default();
    if !meowo_agent::tool_semantics::is_ask_tool_name(tool_name) {
        return None;
    }
    let questions = call["rawInput"]["questions"]
        .as_array()
        .or_else(|| call["rawInput"]["Questions"].as_array())
        .filter(|q| !q.is_empty())?
        .clone();
    let call_id = call["toolCallId"].as_str().unwrap_or("question");
    Some((question_card(provider, sid, call_id, questions.clone()), questions))
}

/// 提问卡的决定 → `{outcome, answers}`。作答了选「允许」那一项并按题号带答案；跳过、拒绝、
/// 撤回都回 cancelled（模型收到「用户没有回答」，不会拿空答案往下做）。
fn tool_questions_reply(decision: &ApprovalDecision, questions: &[Value], options: &[Value]) -> Value {
    let ApprovalDecision::Answer(given) = decision else {
        return json!({"outcome": {"outcome": "cancelled"}});
    };
    let mut answers = serde_json::Map::new();
    for (i, q) in questions.iter().enumerate() {
        let Some(text) = q["question"].as_str() else { continue };
        let answer = match given.get(text) {
            Some(Value::String(s)) => s.trim().to_string(),
            Some(Value::Array(items)) => items.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "),
            _ => continue,
        };
        if !answer.is_empty() {
            answers.insert(i.to_string(), Value::String(answer));
        }
    }
    if answers.is_empty() {
        return json!({"outcome": {"outcome": "cancelled"}});
    }
    json!({"outcome": outcome_for(&ApprovalDecision::Allow, options), "answers": answers})
}

pub(crate) fn approval_request(provider: &str, sid: i64, params: &Value) -> ApprovalRequest {
    let call = &params["toolCall"];
    let title = call["title"].as_str().unwrap_or_default().trim().to_string();
    let kind = call["kind"].as_str().unwrap_or_default();
    let tool_name = if title.is_empty() { kind.to_string() } else { title.clone() };
    let call_id = call["toolCallId"].as_str().unwrap_or_default();
    // kimi 2.8.1 实测：权限请求不带 rawInput，要做的事写在 content 的文字块里
    //（「Requesting approval to Writing hello.txt」）。卡片说明优先用它，没有再退回标题。
    let detail = call["content"]
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|b| b["content"]["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .filter(|t| !t.trim().is_empty());
    ApprovalRequest {
        session_id: sid,
        request_id: format!("{}{sid}-{call_id}-{}", super::REQUEST_PREFIX, crate::now_ms()),
        provider: provider.to_string(),
        tool_name: if tool_name.is_empty() { "tool".into() } else { tool_name },
        description: detail.or((!title.is_empty()).then_some(title)),
        input: call
            .get("rawInput")
            .map(Value::to_string)
            .unwrap_or_else(|| "{}".into()),
        permission_suggestions: Vec::new(),
        pre_tool_use: false,
    }
}

/// 审批卡的决定 → ACP 的 outcome。按 option 的 kind 选，选不到就回 cancelled（agent 视作取消）。
pub(crate) fn outcome_for(decision: &ApprovalDecision, options: &[Value]) -> Value {
    let wanted: &[&str] = match decision {
        ApprovalDecision::Allow | ApprovalDecision::Answer(_) => &["allow_once", "allow_always"],
        ApprovalDecision::AllowWithPermissions(_) => &["allow_always", "allow_once"],
        ApprovalDecision::Deny | ApprovalDecision::DenyWith(_) => &["reject_once", "reject_always"],
        ApprovalDecision::Pass => &[],
    };
    wanted
        .iter()
        .find_map(|kind| options.iter().find(|o| o["kind"] == *kind))
        .and_then(|o| o["optionId"].as_str())
        .map(|id| json!({"outcome": "selected", "optionId": id}))
        .unwrap_or_else(|| json!({"outcome": "cancelled"}))
}

/// 提问卡：和 Claude 的 AskUserQuestion 同一形状（`{questions:[{question, header, options, multiSelect}]}`），
/// 前端的提问表单直接渲染，答案按问题原文回来（`ApprovalDecision::Answer`）。
fn question_card(provider: &str, sid: i64, call_id: &str, questions: Vec<Value>) -> ApprovalRequest {
    ApprovalRequest {
        session_id: sid,
        request_id: format!("{QUESTION_PREFIX}{sid}-{call_id}-{}", crate::now_ms()),
        provider: provider.to_string(),
        tool_name: "AskUserQuestion".into(),
        description: None,
        input: serde_json::to_string_pretty(&json!({"questions": questions})).unwrap_or_else(|_| "{}".into()),
        permission_suggestions: Vec::new(),
        pre_tool_use: true,
    }
}

/// toolCallId 以 `interaction_` 开头的权限请求是 Antigravity 的提问：标题是问题，选项名是答案。
fn interaction_question(provider: &str, sid: i64, params: &Value) -> Option<ApprovalRequest> {
    let call = &params["toolCall"];
    let call_id = call["toolCallId"].as_str().filter(|id| id.starts_with("interaction_"))?;
    let question = call["title"]
        .as_str()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or("Question");
    let options: Vec<Value> = params["options"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .filter_map(|o| o["name"].as_str())
        .map(|label| json!({"label": label}))
        .collect();
    Some(question_card(
        provider,
        sid,
        call_id,
        vec![json!({"question": question, "header": null, "multiSelect": false, "options": options})],
    ))
}

/// Antigravity 只认它给的某一个选项，不收自由文字（Orca 同样只接受一个给定选项）；其他情况回 cancelled。
fn interaction_outcome(decision: &ApprovalDecision, options: &[Value]) -> Value {
    let ApprovalDecision::Answer(answers) = decision else {
        return json!({"outcome": "cancelled"});
    };
    answers
        .values()
        .next()
        .and_then(Value::as_str)
        .and_then(|answer| options.iter().find(|o| o["name"] == answer.trim()))
        .and_then(|o| o["optionId"].as_str())
        .map(|id| json!({"outcome": "selected", "optionId": id}))
        .unwrap_or_else(|| json!({"outcome": "cancelled"}))
}

/// `elicitation/create` 的 form 模式 → 提问卡，作答后回 `{action:"accept", content}`；撤回或跳过回
/// `{action:"cancel"}`，拒绝回 `{action:"decline"}`。表单看不懂时回 -32602
/// `Unsupported ACP elicitation form`。
fn ask_form(
    session: &AcpSession,
    key: &str,
    provider: &str,
    sid: i64,
    params: &Value,
) -> Result<Value, (i64, String)> {
    let form = parse_form(params).map_err(|e| (-32602, e))?;
    let call_id = params["toolCallId"].as_str().unwrap_or("form");
    let card = question_card(provider, sid, call_id, form.questions());
    let decision = hold(session, key, &card);
    Ok(form.reply(&decision))
}

#[derive(Debug)]
enum FieldKind {
    /// 自由输入。
    Text,
    /// 是 / 否。
    Bool,
    /// 选项（`value`, 显示名, 说明）；`multi` = 数组字段可多选；`other` = 选项里有 `other`，自由文字记作它。
    Choice { choices: Vec<(String, String, Option<String>)>, multi: bool, other: bool },
}

#[derive(Debug)]
struct FormField {
    key: String,
    /// 卡片上的问题原文，也是答案的键：同一表单里各不相同。
    question: String,
    header: Option<String>,
    kind: FieldKind,
    /// 写自由文字的配套字段（`<key>_other`、`<key>__other`、`<key>_custom`）。
    other_key: Option<String>,
}

#[derive(Debug)]
struct Form {
    fields: Vec<FormField>,
}

const OTHER_SUFFIXES: [&str; 3] = ["__other", "_custom", "_other"];
const OTHER_CHOICE: &str = "other";
const YES: &str = "Yes";
const NO: &str = "No";

/// 键按自然顺序排（`q2` 在 `q10` 前）：serde_json 的对象不保留原顺序，表单里的题号是唯一可靠的次序。
fn natural_key(key: &str) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut digits = String::new();
    for c in key.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
        } else {
            if !digits.is_empty() {
                out.push((std::mem::take(&mut text), digits.parse().unwrap_or(u64::MAX)));
                digits.clear();
            }
            text.push(c);
        }
    }
    out.push((text, digits.parse().unwrap_or(0)));
    out
}

fn plain_text_field(p: &Value) -> bool {
    p["type"] == "string" && p.get("enum").is_none() && p.get("oneOf").is_none() && p.get("format").is_none()
}

fn parse_form(params: &Value) -> Result<Form, String> {
    const UNSUPPORTED: &str = "Unsupported ACP elicitation form";
    if params.get("mode").is_some_and(|m| m != "form") {
        return Err(UNSUPPORTED.into());
    }
    let schema = &params["requestedSchema"];
    let properties = schema["properties"].as_object().ok_or(UNSUPPORTED)?;
    let required: Vec<&str> = schema["required"]
        .as_array()
        .map(|r| r.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mut message = params["message"].as_str().unwrap_or_default().trim();
    // Antigravity 的表单消息只是个数（「The agent has 2 questions.」），每个字段的标题才是问题。
    if message.starts_with("The agent has ") && (message.ends_with(" questions.") || message.ends_with(" a question.")) {
        message = "";
    }
    let choice_list = |p: &Value| -> Option<Vec<(String, String, Option<String>)>> {
        let one_of = if p["type"] == "array" { &p["items"]["anyOf"] } else { &p["oneOf"] };
        if let Some(list) = one_of.as_array() {
            return Some(
                list.iter()
                    .filter_map(|c| {
                        let value = c["const"].as_str()?.to_string();
                        let label = c["title"].as_str().filter(|t| !t.is_empty()).unwrap_or(&value).to_string();
                        Some((value, label, c["description"].as_str().map(str::to_string)))
                    })
                    .collect(),
            );
        }
        let values = if p["type"] == "array" { &p["items"]["enum"] } else { &p["enum"] };
        values.as_array().map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(|v| (v.to_string(), v.to_string(), None))
                .collect()
        })
    };
    // 先认出配套的自由文字字段，它们不单独成题。
    let mut other_keys: HashMap<String, String> = HashMap::new();
    for (key, p) in properties {
        if choice_list(p).is_none() {
            continue;
        }
        if let Some(other) = OTHER_SUFFIXES
            .iter()
            .map(|s| format!("{key}{s}"))
            .find(|k| properties.get(k).is_some_and(plain_text_field) && !required.contains(&k.as_str()))
        {
            other_keys.insert(key.clone(), other);
        }
    }
    let companions: Vec<&String> = other_keys.values().collect();
    let mut keys: Vec<&String> = properties.keys().filter(|k| !companions.contains(k)).collect();
    keys.sort_by_key(|k| natural_key(k));
    if keys.is_empty() {
        return Err(UNSUPPORTED.into());
    }
    let mut seen = std::collections::HashSet::new();
    let mut fields = Vec::new();
    for (index, key) in keys.into_iter().enumerate() {
        let p = &properties[key.as_str()];
        let other_key = other_keys.get(key).cloned();
        let kind = match p["type"].as_str() {
            Some("boolean") => FieldKind::Bool,
            Some("string") | Some("array") => match choice_list(p) {
                Some(mut choices) => {
                    let other = other_key.is_some() && choices.iter().any(|c| c.0 == OTHER_CHOICE);
                    if other {
                        choices.retain(|c| c.0 != OTHER_CHOICE);
                    }
                    if choices.is_empty() && other_key.is_none() {
                        return Err(UNSUPPORTED.into());
                    }
                    FieldKind::Choice { choices, multi: p["type"] == "array", other }
                }
                None if p["type"] == "array" => return Err(UNSUPPORTED.into()),
                None => FieldKind::Text,
            },
            _ => return Err(UNSUPPORTED.into()),
        };
        let own: Vec<&str> = ["title", "description"]
            .iter()
            .filter_map(|k| p[*k].as_str().map(str::trim).filter(|t| !t.is_empty()))
            .collect();
        // 表单消息是共同的背景：只放在第一题（或没有自己文字的题）前面。
        let mut parts: Vec<&str> = Vec::new();
        if !message.is_empty() && (index == 0 || own.is_empty()) {
            parts.push(message);
        }
        for t in own {
            if !parts.contains(&t) {
                parts.push(t);
            }
        }
        let mut question = parts.join("\n\n");
        if question.is_empty() {
            question = key.clone();
        }
        // 答案按问题原文对回字段：同文的题加上字段名区分。
        if !seen.insert(question.clone()) {
            question = format!("{question}（{key}）");
            seen.insert(question.clone());
        }
        fields.push(FormField {
            key: key.clone(),
            question,
            header: p["title"].as_str().map(str::to_string),
            kind,
            other_key,
        });
    }
    Ok(Form { fields })
}

impl Form {
    fn questions(&self) -> Vec<Value> {
        self.fields
            .iter()
            .map(|f| {
                let (options, multi) = match &f.kind {
                    FieldKind::Text => (Vec::new(), false),
                    FieldKind::Bool => (vec![json!({"label": YES}), json!({"label": NO})], false),
                    FieldKind::Choice { choices, multi, .. } => (
                        choices
                            .iter()
                            .map(|(_, label, desc)| json!({"label": label, "description": desc}))
                            .collect(),
                        *multi,
                    ),
                };
                json!({"question": f.question, "header": f.header, "multiSelect": multi, "options": options})
            })
            .collect()
    }

    /// 提问卡的决定 → elicitation 的回包。卡片把每题答案拼成一个字符串：选中的选项名（多选用 ", " 连），
    /// 自由文字接在后面。这里按选项名拆回取值，剩下的文字写进配套字段，没有配套字段就原样作为取值。
    fn reply(&self, decision: &ApprovalDecision) -> Value {
        let answers = match decision {
            ApprovalDecision::Answer(answers) => answers,
            ApprovalDecision::Deny | ApprovalDecision::DenyWith(_) => return json!({"action": "decline"}),
            _ => return json!({"action": "cancel"}),
        };
        let mut content = Map::new();
        for f in &self.fields {
            let Some(answer) = answers.get(&f.question).and_then(Value::as_str).map(str::trim) else {
                continue;
            };
            match &f.kind {
                FieldKind::Text => {
                    content.insert(f.key.clone(), json!(answer));
                }
                FieldKind::Bool => {
                    if answer == YES || answer == NO {
                        content.insert(f.key.clone(), json!(answer == YES));
                    }
                }
                FieldKind::Choice { choices, multi, other } => {
                    let value_of = |part: &str| choices.iter().find(|c| c.1 == part).map(|c| c.0.clone());
                    let (mut values, rest): (Vec<String>, Vec<&str>) = if let Some(v) = value_of(answer) {
                        (vec![v], Vec::new())
                    } else if *multi {
                        let mut values = Vec::new();
                        let mut rest = Vec::new();
                        for part in answer.split(", ") {
                            match value_of(part.trim()) {
                                Some(v) => values.push(v),
                                None => rest.push(part),
                            }
                        }
                        (values, rest)
                    } else {
                        // 单选：前面是选项名、后面跟了补充文字的，拆开。
                        match choices.iter().find(|c| answer.starts_with(&format!("{}, ", c.1))) {
                            Some(c) => (vec![c.0.clone()], vec![&answer[c.1.len() + 2..]]),
                            None => (Vec::new(), vec![answer]),
                        }
                    };
                    let custom = rest.join(", ");
                    let custom = custom.trim();
                    if !custom.is_empty() {
                        match &f.other_key {
                            Some(other_key) => {
                                content.insert(other_key.clone(), json!(custom));
                                if *other {
                                    values.push(OTHER_CHOICE.into());
                                }
                            }
                            None if *multi || values.is_empty() => values.push(custom.to_string()),
                            None => {}
                        }
                    }
                    if *multi {
                        content.insert(f.key.clone(), json!(values));
                    } else if let Some(v) = values.into_iter().next() {
                        content.insert(f.key.clone(), json!(v));
                    }
                }
            }
        }
        json!({"action": "accept", "content": content})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn busy() -> Result<Value, AcpError> {
        Err(AcpError::Rpc { code: -32600, message: "Invalid request: another turn is already in progress".into(), data: None })
    }

    /// 中断 Kimi 自己开的回合后紧接着发下一句（Ctrl+Enter 中断并发送、排队面板「插话」），或收掉自发回合
    /// 后它又开了一轮：Kimi 还没退出那一轮，`session/prompt` 被拒。要等它停下再发，不能当失败回合报出去。
    #[test]
    fn busy_prompt_is_resent_until_agent_takes_it() {
        let calls = std::cell::Cell::new(0);
        let send = || {
            calls.set(calls.get() + 1);
            if calls.get() < 4 { busy() } else { Ok(json!({"stopReason": "end_turn"})) }
        };
        let result = send_prompt(send, true, || true, |_| {});
        assert_eq!(result.ok().and_then(|v| v["stopReason"].as_str().map(str::to_string)).as_deref(), Some("end_turn"));
        assert_eq!(calls.get(), 4);
    }

    #[test]
    fn busy_prompt_gives_up_on_stop_other_dialects_and_other_errors() {
        let calls = std::cell::Cell::new(0);
        let calls = &calls;
        let count = |r: fn() -> Result<Value, AcpError>| {
            move || {
                calls.set(calls.get() + 1);
                r()
            }
        };
        // 用户点了停止（回合不再等着被接下）：不再重发。
        assert!(send_prompt(count(busy), true, || false, |_| {}).is_err_and(|e| turn_busy(&e)));
        assert_eq!(calls.replace(0), 1);
        // 不会自己开回合的家：原样报出。
        assert!(send_prompt(count(busy), false, || true, |_| {}).is_err());
        assert_eq!(calls.replace(0), 1);
        // 别的错误不重发。
        fn other() -> Result<Value, AcpError> {
            Err(AcpError::Rpc { code: -32603, message: "Internal error".into(), data: None })
        }
        assert!(send_prompt(count(other), true, || true, |_| {}).is_err());
        assert_eq!(calls.replace(0), 1);
        // 一直被拒：到点放弃，照常报出。
        assert!(send_prompt(count(busy), true, || true, |_| {}).is_err_and(|e| turn_busy(&e)));
        assert!(calls.get() > 1);
    }

    /// Kimi 自己开的回合以失败结束（模型返回 503）：transcript 只有 `turn.ended reason:"failed"`，没有
    /// `completed_at`。也要凭它收掉 agent 回合（按失败），不然会话一直「运行中」、排着的话一直等着。
    #[test]
    fn failed_self_turn_is_settled_from_kimi_wire() {
        let dir = std::env::temp_dir().join(format!("meowo-selfturn-{}-{}", std::process::id(), crate::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let wire = dir.join("wire.jsonl");
        std::fs::write(
            &wire,
            concat!(
                r#"{"type":"turn.prompt","agentId":"main","origin":{"kind":"task"},"time":1794802680000}"#, "\n",
                r#"{"type":"turn.ended","agentId":"main","turnId":4,"reason":"failed","error":{"code":"provider.api_error","message":"Service Unavailable","details":{"statusCode":503},"retryable":true},"time":1794802690000}"#, "\n",
            ),
        )
        .unwrap();
        let spec = crate::agent_transcript("kimi").expect("kimi 有 transcript 分析");
        let info = meowo_agent::TranscriptCache::new().analyze(spec, wire.to_str().unwrap());
        let _ = std::fs::remove_dir_all(&dir);

        let mut journal = super::super::acp_journal::AcpJournal::new(super::super::acp_dialect::of(meowo_agent::acp::AcpDialect::Kimi));
        let chunk = json!({"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "后台任务跑完了，接着看"}}});
        journal.on_update(&chunk, 1794802681000);
        assert!(journal.in_self_turn());
        let (at, state) = self_turn_end(&info).expect("失败结束的自发回合也要能收");
        assert_eq!((at, state), (1794802690000, JournalTurnState::Failed));
        let outs = journal.on_agent_idle(at, state, info.error.as_ref().map(|e| e.raw.as_str()));
        assert!(outs.iter().any(|o| matches!(&o.body, meowo_protocol::journal::JournalBody::Status { text, .. } if text == "Service Unavailable")));
        assert!(matches!(outs.last().unwrap().body, meowo_protocol::journal::JournalBody::Turn { state: JournalTurnState::Failed, .. }));
        assert!(!journal.in_self_turn(), "收完不再挡着排队的话");
    }

    /// 切模型超时后换回原来的：当前值已经说不准，必须重写一次，不能当成没变化直接发。
    #[test]
    fn going_back_after_a_timed_out_switch_is_written_again() {
        let mut config = vec![json!({"id": "model", "category": "model", "currentValue": "a",
            "options": [{"value": "a", "name": "A"}, {"value": "b", "name": "B"}]})];
        let back = HashMap::from([("model".to_string(), "a".to_string())]);
        assert!(pending_writes(&config, &Value::Null, &back, None, false).unwrap().is_empty());
        forget_option(&mut config, "model");
        let writes = pending_writes(&config, &Value::Null, &back, None, false).unwrap();
        assert_eq!(writes, vec![(Write::Config { id: "model".into(), value: "a".into() }, Setting::Model)]);
    }

    /// 对话界面宿主：cwd 是虚拟工作区的中枢目录时，new/load/resume/fork 都带 additionalDirectories；
    /// 其余目录不带（redteam-1 验收 3）。
    #[test]
    fn session_params_carry_workspace_dirs_only_for_workspaces() {
        let base = std::env::temp_dir().join(format!("meowo-acpws-{}-{}", std::process::id(), crate::now_ms()));
        let root = base.join("workspaces");
        let a = base.join("front");
        std::fs::create_dir_all(&a).unwrap();
        crate::workspace::set_test_root(Some(root.clone()));
        let a_s = a.to_string_lossy().into_owned();
        let ws = crate::workspace::create_in(&root, "w", std::slice::from_ref(&a_s), 1).unwrap();
        let p = session_params(&ws.hub, Some("s1"));
        assert_eq!(p["additionalDirectories"], json!([a_s]));
        assert_eq!((p["cwd"].as_str(), p["sessionId"].as_str()), (Some(ws.hub.as_str()), Some("s1")));
        assert!(session_params(&a_s, None).get("additionalDirectories").is_none());
        crate::workspace::set_test_root(None);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn surface_follows_launch_then_agent_then_global_default() {
        let mut settings = crate::settings::Settings::default();
        // 老用户什么都没选：默认对话（2026-12-04 改，原先缺席 = 终端）。
        assert_eq!(surface_of(&settings, "claude", None), "chat");
        settings.agent_default_ui = "terminal".into();
        assert_eq!(surface_of(&settings, "claude", None), "terminal");
        // 这家单独选的压过全局默认，认不出的值当没选。
        settings.agent_ui.insert("claude".into(), "chat".into());
        settings.agent_ui.insert("codex".into(), "bogus".into());
        assert_eq!(surface_of(&settings, "claude", None), "chat");
        assert_eq!(surface_of(&settings, "codex", None), "terminal");
        // 新建时临时选的压过一切。
        assert_eq!(surface_of(&settings, "claude", Some("terminal")), "terminal");
        assert_eq!(surface_of(&settings, "claude", Some("weird")), "chat");
    }

    #[test]
    fn selections_are_written_by_config_category() {
        // OpenCode 1.19.5、Kimi 2.8.1 的配置项（agents/probes/）。
        let config = vec![
            json!({"id": "model", "category": "model", "currentValue": "a", "options": [{"value": "a"}, {"value": "b"}]}),
            json!({"id": "thinking", "category": "thought_level", "currentValue": "high", "options": [{"value": "off"}, {"value": "high"}]}),
            json!({"id": "mode", "category": "mode", "currentValue": "build", "options": [{"value": "build"}, {"value": "plan"}]}),
        ];
        let picked = HashMap::from([
            ("model".to_string(), "b".to_string()),
            ("effort".to_string(), "high".to_string()),
            ("agent".to_string(), "plan".to_string()),
        ]);
        let writes: Vec<_> = pending_writes(&config, &Value::Null, &picked, Some("agent"), false).unwrap().into_iter().map(|(w, _)| w).collect();
        assert_eq!(writes, [
            Write::Config { id: "model".into(), value: "b".into() },
            Write::Config { id: "mode".into(), value: "plan".into() },
        ]);
        // 没声明计划选项的家（Kimi、Antigravity 的 mode 是权限档）不写计划；Agent 没报的值不写。
        let odd = HashMap::from([("model".to_string(), "zzz".to_string()), ("agent".to_string(), "plan".to_string())]);
        assert!(pending_writes(&config, &Value::Null, &odd, None, false).is_none());
    }

    #[test]
    fn relay_gateway_writes_the_exact_offered_variant() {
        let state = json!({"currentModelId":"gemini-4-neon-high","availableModels":[
            {"modelId":"gemini-4-neon-high"},{"modelId":"gemini-4-neon-low"}
        ]});
        let mut picked = HashMap::from([("model".into(),"gemini-4-neon".into()),("effort".into(),"low".into())]);
        assert_eq!(pending_writes(&[], &state, &picked, None, true).unwrap()[0].0, Write::Model("gemini-4-neon-low".into()));
        picked.insert("effort".into(), "ultra".into());
        assert!(pending_writes(&[], &state, &picked, None, true).unwrap().is_empty());
    }

    #[test]
    fn antigravity_variant_resolution_is_not_limited_to_gateway_accounts() {
        let state = json!({"currentModelId":"gemini-4-neon-high","availableModels":[
            {"modelId":"gemini-4-neon-high"},{"modelId":"gemini-4-neon-low"}
        ]});
        let picked = HashMap::from([
            ("model".to_string(), "gemini-4-neon".to_string()),
            ("effort".to_string(), "low".to_string()),
        ]);
        let writes = pending_writes(&[], &state, &picked, None, true).unwrap();
        assert_eq!(writes, [(Write::Model("gemini-4-neon-low".into()), Setting::Model)]);
    }

    #[test]
    fn antigravity_config_options_use_base_model_and_split_catalog_variant() {
        // agy 1.6.4/1.6.5 官方账号 session/new 同时返回 base id 的 configOptions 与 variant id 的 availableModels。
        let config = vec![
            json!({"id":"model","category":"model","type":"select","currentValue":"gemini-4-neon",
                "options":[{"value":"gemini-4-neon","name":"Gemini Neon"},{"value":"gemini-helium","name":"Gemini Helium"}]}),
            json!({"id":"thought_level","category":"thought_level","type":"select","currentValue":"high",
                "options":[{"value":"low"},{"value":"medium"},{"value":"high"},{"value":"xhigh"}]}),
        ];
        let state = json!({"currentModelId":"gemini-4-neon-high","availableModels":[
            {"modelId":"gemini-4-neon-high"},{"modelId":"gemini-helium-high"},{"modelId":"gemini-helium-xhigh"}
        ]});
        // 场景 1（会话 4836）：已选基础型号 + 思考档，不得拼成完整型号再去查 configOptions。
        let base_pick = HashMap::from([
            ("model".to_string(), "gemini-helium".to_string()),
            ("effort".to_string(), "xhigh".to_string()),
        ]);
        assert_eq!(
            pending_writes(&config, &state, &base_pick, None, true).unwrap(),
            [
                (Write::Config { id: "model".into(), value: "gemini-helium".into() }, Setting::Model),
                (Write::Config { id: "thought_level".into(), value: "xhigh".into() }, Setting::Effort),
            ]
        );
        // 场景 2（会话 4837）：新建页 `agy models` 存的是完整型号，按 configOptions 拆回基础型号 + 思考档。
        let variant_pick = HashMap::from([("model".to_string(), "gemini-helium-xhigh".to_string())]);
        assert_eq!(
            pending_writes(&config, &state, &variant_pick, None, true).unwrap(),
            [
                (Write::Config { id: "model".into(), value: "gemini-helium".into() }, Setting::Model),
                (Write::Config { id: "thought_level".into(), value: "xhigh".into() }, Setting::Effort),
            ]
        );
        // 场景 3：完整型号之上用户另改了思考档，显式 effort 优先于型号后缀。
        let override_effort = HashMap::from([
            ("model".to_string(), "gemini-helium-xhigh".to_string()),
            ("effort".to_string(), "low".to_string()),
        ]);
        assert_eq!(
            pending_writes(&config, &state, &override_effort, None, true).unwrap(),
            [
                (Write::Config { id: "model".into(), value: "gemini-helium".into() }, Setting::Model),
                (Write::Config { id: "thought_level".into(), value: "low".into() }, Setting::Effort),
            ]
        );
        // 场景 4：真正不存在的模型仍返回 None，不能静默放行。
        let unknown = HashMap::from([("model".to_string(), "no-such-model-xhigh".to_string())]);
        assert!(pending_writes(&config, &state, &unknown, None, true).is_none());
    }

    #[test]
    fn model_falls_back_to_set_model_without_a_model_config() {
        let state = json!({"availableModels": [{"modelId": "g1"}, {"modelId": "g2"}], "currentModelId": "g1"});
        let picked = HashMap::from([("model".to_string(), "g2".to_string())]);
        let writes: Vec<_> = pending_writes(&[], &state, &picked, None, false).unwrap().into_iter().map(|(w, _)| w).collect();
        assert_eq!(writes, [Write::Model("g2".into())]);
    }

    #[test]
    fn fork_capability_is_read_from_initialize() {
        // Kimi 2.8.1、OpenCode 1.19.5 报了 fork，Antigravity 没报（agents/probes/）。
        assert!(fork_supported(&json!({"agentCapabilities": {"sessionCapabilities": {"fork": {}}}})));
        assert!(!fork_supported(&json!({"agentCapabilities": {"sessionCapabilities": {"resume": {}}}})));
    }

    #[test]
    fn withheld_commands_are_refused_only_as_a_whole_command() {
        assert_eq!(withheld_command("/logout", &["logout"]), Some("logout"));
        assert_eq!(withheld_command("/LOGOUT now", &["logout"]), Some("LOGOUT"));
        assert_eq!(withheld_command("please /logout", &["logout"]), None);
        assert_eq!(withheld_command("/compact", &["logout"]), None);
    }

    /// kimi 2.8.1 `session/new` 回包的真实形状（2026-12-01 探针）：mode 同时出现在 configOptions 与 modes 里。
    fn kimi_opened() -> Value {
        json!({
            "sessionId": "s",
            "modes": {"currentModeId": "default", "availableModes": [{"id": "default"}, {"id": "plan"}, {"id": "auto"}, {"id": "yolo"}]},
            "configOptions": [
                {"type": "select", "id": "model", "category": "model", "currentValue": "m", "options": [{"value": "m", "name": "M"}]},
                {"type": "select", "id": "mode", "category": "mode", "currentValue": "default", "options": [
                    {"value": "default", "name": "Default"}, {"value": "auto", "name": "Auto"}, {"value": "yolo", "name": "YOLO"}
                ]}
            ]
        })
    }

    #[test]
    fn mode_write_prefers_config_option_and_fails_when_missing() {
        assert_eq!(plan_mode_write(&kimi_opened(), "yolo"), Ok(ModeWrite::ConfigOption("mode".into())));
        assert_eq!(plan_mode_write(&kimi_opened(), "accept-edits"), Err(()), "这一版没有的档：失败，不退回默认档");
        // 没有 mode 配置项：按 availableModes 核对后走 set_mode。
        let modes_only = json!({"sessionId": "s", "modes": {"availableModes": [{"id": "default"}, {"id": "auto"}]}});
        assert_eq!(plan_mode_write(&modes_only, "auto"), Ok(ModeWrite::SetMode));
        assert_eq!(plan_mode_write(&modes_only, "yolo"), Err(()));
        // 什么都没列：照写，以返回结果为准。
        assert_eq!(plan_mode_write(&json!({"sessionId": "s"}), "auto"), Ok(ModeWrite::SetMode));
        // 分组的选项也认。
        let grouped = json!({"configOptions": [{"id": "perm", "category": "mode", "options": [{"group": "g", "options": [{"value": "auto"}]}]}]});
        assert_eq!(plan_mode_write(&grouped, "auto"), Ok(ModeWrite::ConfigOption("perm".into())));
    }

    #[test]
    fn config_option_write_is_confirmed_by_current_value() {
        let reply = json!({"configOptions": [{"id": "mode", "currentValue": "yolo"}]});
        assert!(config_confirmed(&reply, "mode", "yolo"));
        assert!(!config_confirmed(&reply, "mode", "auto"));
        assert!(!config_confirmed(&json!({}), "mode", "yolo"), "回包没带当前值：确认不了");
    }

    #[test]
    fn undeclared_tiers_fall_back_to_ask_never_wider() {
        let agent = |id: &str| meowo_agent::registry::by_id(id).unwrap().acp().unwrap();
        let kimi = agent("kimi");
        assert_eq!(wanted_mode(kimi, AcpTier::AcceptEdits), Some("default"), "kimi 没有接受编辑档：按请求批准");
        assert_eq!(wanted_mode(kimi, AcpTier::Auto), Some("yolo"));
        assert_eq!(wanted_mode(kimi, AcpTier::FullAccess), Some("auto"));
        // OpenCode 没有任何 mode：请求批准照 CLI 默认会问，完全访问由宿主逐条允许，都不写。
        let opencode = agent("opencode");
        assert_eq!(wanted_mode(opencode, AcpTier::Ask), None);
        assert_eq!(wanted_mode(opencode, AcpTier::FullAccess), None);
        assert_eq!(wanted_mode(opencode, AcpTier::Auto), None);
    }

    #[test]
    fn prompt_failures_are_classified() {
        let rpc = |code: i64, message: &str, data: Option<Value>| AcpError::Rpc { code, message: message.into(), data };
        assert_eq!(prompt_failure_kind(&rpc(-32000, "Authentication required", None)), Kind::Auth);
        // OpenCode 1.x 实录（Orca fixture opencode-v1-provider-error.jsonl）。
        let provider = rpc(-32603, "Internal error: CAPTURE_PROVIDER_400", Some(json!({"service": "session", "errorName": "APIError"})));
        assert_eq!(prompt_failure_kind(&provider), Kind::Provider);
        assert_eq!(error_words(&provider), "Internal error: CAPTURE_PROVIDER_400");
        let local = rpc(-32603, "Internal error", Some(json!({"errorName": "session.busy"})));
        assert_eq!(prompt_failure_kind(&local), Kind::Other);
        // data 是原话时用它。
        let worded = rpc(-32603, "Internal error", Some(json!({"details": "401 Unauthorized"})));
        assert_eq!(error_words(&worded), "401 Unauthorized");
        assert_eq!(prompt_failure_kind(&worded), Kind::Auth);
        assert_eq!(prompt_failure_kind(&AcpError::Timeout), Kind::Other);
    }

    #[test]
    fn startup_errors_carry_stderr_tail() {
        let e = AcpError::Rpc { code: -32603, message: "boom".into(), data: None };
        let got = startup_error("Kimi", "握手失败", &e, "line1\nfatal: config broken");
        assert_eq!(got.kind, Kind::Other);
        assert!(got.message.starts_with("Kimi 握手失败"));
        assert_eq!(got.detail.as_deref(), Some("boom\nline1\nfatal: config broken"));
        let auth = startup_error("Kimi", "建会话失败", &AcpError::Rpc { code: -32000, message: "Authentication required".into(), data: Some(json!("no auth method id provided")) }, "");
        assert_eq!(auth.kind, Kind::Auth);
        assert!(auth.message.contains("没登录"));
        assert_eq!(auth.detail.as_deref(), Some("no auth method id provided"));
        let text = auth.into_text();
        assert!(text.contains("在终端里登录") && !text.contains("no auth method"), "{text}");
        assert!(StartError::plain("x").into_text() == "x");
    }

    #[test]
    fn stderr_tail_keeps_only_the_last_bytes() {
        let data: Vec<u8> = (0..10_000u32).flat_map(|i| format!("{i}\n").into_bytes()).collect();
        let tail = StderrTail::follow(std::io::Cursor::new(data));
        let text = tail.settled_text(Duration::from_secs(5));
        assert!(text.len() <= STDERR_TAIL_BYTES);
        assert!(text.ends_with("9999"));
        assert!(!text.contains("\n10\n"));
    }

    #[test]
    fn reopen_prefers_resume_then_load() {
        let kimi = json!({"agentCapabilities": {"loadSession": true, "sessionCapabilities": {"resume": {}, "list": {}}}});
        assert_eq!(reopen_methods(&kimi), ["session/resume", "session/load"]);
        assert_eq!(reopen_methods(&json!({"agentCapabilities": {"loadSession": true}})), ["session/load"]);
        assert!(reopen_methods(&json!({"agentCapabilities": {}})).is_empty());
    }

    #[test]
    fn reopen_starts_new_only_for_missing_unexchanged_sessions() {
        let missing = AcpError::Rpc { code: -32002, message: "Resource not found".into(), data: None };
        assert_eq!(reopen_verdict(&missing, "s1", || false), ReopenVerdict::StartNew);
        assert_eq!(reopen_verdict(&missing, "s1", || true), ReopenVerdict::Fail, "交换过回合：报没能恢复，不悄悄新开");
        // kimi 2.8.1 的「不认识这个 id」。
        let kimi = AcpError::Rpc { code: -32602, message: "Invalid params: Unknown sessionId: s1".into(), data: Some(json!({"sessionId": "s1"})) };
        assert_eq!(reopen_verdict(&kimi, "s1", || false), ReopenVerdict::StartNew);
        let other_params = AcpError::Rpc { code: -32602, message: "bad cwd".into(), data: None };
        assert_eq!(reopen_verdict(&other_params, "s1", || panic!("不该查回合")), ReopenVerdict::Fail);
        let auth = AcpError::Rpc { code: -32000, message: "Authentication required".into(), data: None };
        assert_eq!(reopen_verdict(&auth, "s1", || false), ReopenVerdict::Fail);
        assert_eq!(reopen_verdict(&AcpError::Timeout, "s1", || false), ReopenVerdict::Fail);
    }

    fn answer(pairs: &[(&str, &str)]) -> ApprovalDecision {
        ApprovalDecision::Answer(pairs.iter().map(|(k, v)| (k.to_string(), json!(v))).collect())
    }

    fn questions_of(card: &ApprovalRequest) -> Vec<Value> {
        serde_json::from_str::<Value>(&card.input).unwrap()["questions"].as_array().unwrap().clone()
    }

    #[test]
    fn kimi_form_becomes_a_question_card() {
        // kimi 2.8.1 实录（2026-12-01 探针）。
        let params = json!({"sessionId": "s", "toolCallId": "0:call_x", "mode": "form", "message": "Which color do you prefer?",
            "requestedSchema": {"type": "object", "properties": {"q0": {"type": "string", "title": "Which color do you prefer?",
                "oneOf": [{"const": "Red", "title": "Red"}, {"const": "Blue", "title": "Blue"}]}}, "required": ["q0"]}});
        let form = parse_form(&params).unwrap();
        let card = question_card("kimi", 3, "0:call_x", form.questions());
        assert!(card.request_id.starts_with(QUESTION_PREFIX) && !card.request_id.starts_with(crate::acp::REQUEST_PREFIX));
        assert_eq!(card.tool_name, "AskUserQuestion");
        let qs = questions_of(&card);
        assert_eq!(qs.len(), 1);
        assert_eq!(qs[0]["question"], "Which color do you prefer?", "消息与标题相同只出现一次");
        assert_eq!(qs[0]["options"][1]["label"], "Blue");
        assert_eq!(
            form.reply(&answer(&[("Which color do you prefer?", "Blue")])),
            json!({"action": "accept", "content": {"q0": "Blue"}})
        );
        assert_eq!(form.reply(&ApprovalDecision::Pass), json!({"action": "cancel"}), "中断撤卡：取消");
        assert_eq!(form.reply(&ApprovalDecision::Deny), json!({"action": "decline"}));
    }

    #[test]
    fn form_fields_map_to_options_free_text_and_back() {
        let params = json!({"mode": "form", "message": "The agent has 4 questions.", "requestedSchema": {"properties": {
            "q10": {"type": "string", "title": "Anything else?"},
            "q2": {"type": "array", "title": "Features", "items": {"enum": ["auth", "billing"]}},
            "q1": {"type": "string", "title": "Region", "enum": ["us", "eu"]},
            "q3": {"type": "boolean", "title": "Ship it?"},
            "q4": {"type": "string", "title": "Color", "oneOf": [{"const": "c1", "title": "Blue"}, {"const": "other", "title": "Other"}]},
            "q4_other": {"type": "string", "title": "Color: other"}
        }, "required": ["q1"]}});
        let form = parse_form(&params).unwrap();
        let qs = form.questions();
        let texts: Vec<&str> = qs.iter().map(|q| q["question"].as_str().unwrap()).collect();
        // 题号按自然顺序；Antigravity 式的「N questions」消息不当题面；配套字段不单独成题。
        assert_eq!(texts, ["Region", "Features", "Ship it?", "Color", "Anything else?"]);
        assert_eq!(qs[1]["multiSelect"], true);
        assert_eq!(qs[2]["options"][0]["label"], "Yes");
        assert_eq!(qs[3]["options"].as_array().unwrap().len(), 1, "other 选项改成自由输入");
        assert!(qs[4]["options"].as_array().unwrap().is_empty());
        let got = form.reply(&answer(&[
            ("Region", "eu"),
            ("Features", "auth, billing, audit"),
            ("Ship it?", "No"),
            ("Color", "Green please"),
            ("Anything else?", "nope"),
        ]));
        assert_eq!(got["action"], "accept");
        assert_eq!(
            got["content"],
            json!({"q1": "eu", "q2": ["auth", "billing", "audit"], "q3": false, "q4": "other", "q4_other": "Green please", "q10": "nope"})
        );
    }

    #[test]
    fn antigravity_form_uses_titles_and_other_companion() {
        // agy 1.5 实录（2026-12-01 探针）：消息只有个数，选项值是序号，自由文字写进 q1_other。
        let params = json!({"toolCallId": "call_1", "mode": "form", "message": "The agent has a question.", "requestedSchema": {"type": "object", "properties": {
            "q1": {"type": "string", "title": "Which color do you prefer?", "oneOf": [{"const": "1", "title": "Red"}, {"const": "2", "title": "Blue"}]},
            "q1_other": {"type": "string", "title": "Other", "description": "Optional free-form answer to: Which color do you prefer?"}}}});
        let form = parse_form(&params).unwrap();
        let qs = form.questions();
        assert_eq!(qs.len(), 1);
        assert_eq!(qs[0]["question"], "Which color do you prefer?");
        let q = "Which color do you prefer?";
        assert_eq!(form.reply(&answer(&[(q, "Blue")]))["content"], json!({"q1": "2"}));
        assert_eq!(form.reply(&answer(&[(q, "Green")]))["content"], json!({"q1_other": "Green"}));
        assert_eq!(form.reply(&answer(&[(q, "Red, but darker")]))["content"], json!({"q1": "1", "q1_other": "but darker"}));
    }

    #[test]
    fn unsupported_forms_are_refused() {
        assert!(parse_form(&json!({"mode": "url", "url": "https://x"})).is_err());
        assert!(parse_form(&json!({"mode": "form", "requestedSchema": {"properties": {}}})).is_err());
        assert!(parse_form(&json!({"mode": "form", "requestedSchema": {"properties": {"n": {"type": "number"}}}})).is_err());
    }

    #[test]
    fn ask_user_question_permission_becomes_a_question_with_indexed_answers() {
        // qwen 0.29.1 实录的形状（隔离环境 + 本地假服务）。
        let questions = json!([
            {"question": "Which language should I use?", "header": "Lang", "multiSelect": false,
             "options": [{"label": "Rust", "description": "systems"}, {"label": "Go", "description": "services"}]},
            {"question": "Which parts?", "header": "Parts", "multiSelect": true,
             "options": [{"label": "api"}, {"label": "ui"}]}
        ]);
        let params = json!({
            "options": [{"optionId": "proceed_once", "name": "Submit", "kind": "allow_once"},
                        {"optionId": "cancel", "name": "Cancel", "kind": "reject_once"}],
            "toolCall": {"toolCallId": "call_552ddd", "title": "Ask user 2 questions", "kind": "think",
                         "rawInput": {"questions": questions},
                         "_meta": {"toolName": "ask_user_question", "qwenInteractionKind": "user_question"}}
        });
        let (card, qs) = tool_questions("qwen-code", 4, &params).unwrap();
        assert_eq!(card.tool_name, "AskUserQuestion");
        assert!(card.request_id.starts_with(QUESTION_PREFIX));
        let input: Value = serde_json::from_str(&card.input).unwrap();
        assert_eq!(input["questions"], questions);
        let options = params["options"].as_array().unwrap();

        let mut given = serde_json::Map::new();
        given.insert("Which language should I use?".into(), json!("Rust"));
        given.insert("Which parts?".into(), json!("api, ui"));
        assert_eq!(
            tool_questions_reply(&ApprovalDecision::Answer(given), &qs, options),
            json!({"outcome": {"outcome": "selected", "optionId": "proceed_once"}, "answers": {"0": "Rust", "1": "api, ui"}})
        );
        // 跳过、拒绝、空答案都不能「提交」：否则模型拿空答案继续做。
        for d in [ApprovalDecision::Pass, ApprovalDecision::Deny, ApprovalDecision::Allow, ApprovalDecision::Answer(serde_json::Map::new())] {
            assert_eq!(tool_questions_reply(&d, &qs, options), json!({"outcome": {"outcome": "cancelled"}}));
        }
        // 普通权限请求不受影响。
        assert!(tool_questions("qwen-code", 4, &json!({"toolCall": {"toolCallId": "c", "_meta": {"toolName": "write_file"}}})).is_none());
    }

    #[test]
    fn antigravity_interaction_request_is_a_question_not_an_approval() {
        let params = json!({"toolCall": {"toolCallId": "interaction_7", "title": "Which file should I edit?"},
            "options": [{"optionId": "o1", "name": "a.ts", "kind": "allow_once"}, {"optionId": "o2", "name": "b.ts", "kind": "allow_once"}]});
        let card = interaction_question("antigravity", 5, &params).unwrap();
        assert_eq!(card.tool_name, "AskUserQuestion");
        let qs = questions_of(&card);
        assert_eq!(qs[0]["question"], "Which file should I edit?");
        assert_eq!(qs[0]["options"][1]["label"], "b.ts");
        let options = params["options"].as_array().unwrap();
        assert_eq!(
            interaction_outcome(&answer(&[("Which file should I edit?", "b.ts")]), options),
            json!({"outcome": "selected", "optionId": "o2"})
        );
        // 自由文字、撤回、普通的允许都不替用户选。
        assert_eq!(interaction_outcome(&answer(&[("Which file should I edit?", "c.ts")]), options)["outcome"], "cancelled");
        assert_eq!(interaction_outcome(&ApprovalDecision::Pass, options)["outcome"], "cancelled");
        assert_eq!(interaction_outcome(&ApprovalDecision::Allow, options)["outcome"], "cancelled");
        // 普通权限请求不是提问。
        assert!(interaction_question("antigravity", 5, &json!({"toolCall": {"toolCallId": "call_1"}})).is_none());
    }

    fn options() -> Vec<Value> {
        vec![
            json!({"optionId": "a1", "kind": "allow_once"}),
            json!({"optionId": "a2", "kind": "allow_always"}),
            json!({"optionId": "r1", "kind": "reject_once"}),
        ]
    }

    #[test]
    fn decisions_map_to_option_kinds() {
        let o = options();
        assert_eq!(outcome_for(&ApprovalDecision::Allow, &o)["optionId"], "a1");
        assert_eq!(outcome_for(&ApprovalDecision::AllowWithPermissions(vec![]), &o)["optionId"], "a2");
        assert_eq!(outcome_for(&ApprovalDecision::Deny, &o)["optionId"], "r1");
        assert_eq!(outcome_for(&ApprovalDecision::DenyWith("x".into()), &o)["optionId"], "r1");
        // 没人答、超时：取消，不替用户做选择。
        assert_eq!(outcome_for(&ApprovalDecision::Pass, &o), json!({"outcome": "cancelled"}));
        // 没有拒绝选项时拒绝也不能误选成允许。
        assert_eq!(
            outcome_for(&ApprovalDecision::Deny, &o[..2]),
            json!({"outcome": "cancelled"})
        );
    }

    /// 真机：本机装了 kimi 时手动跑 `cargo test -p meowo-app --lib acp::session::tests::real_kimi -- --ignored --nocapture`。
    /// 验证握手、切到询问档后真的发权限请求、拒绝后回合正常结束，以及会话落在 kimi 自己的存储里。
    #[test]
    #[ignore]
    fn real_kimi_permission_round_trip() {
        let exe = which_kimi().expect("本机没装 kimi");
        let dir = std::env::temp_dir().join(format!("meowo-acp-real-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let spec = meowo_agent::registry::by_id("kimi").unwrap().acp().unwrap();
        let mut child = Command::new(&exe)
            .args(spec.args)
            .envs(spec.env.iter().copied())
            .current_dir(&dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let peer = Peer::start(
            Box::new(child.stdout.take().unwrap()),
            Box::new(child.stdin.take().unwrap()),
            move |m| {
                let _ = tx.send(m);
            },
        );
        peer.request("initialize", json!({"protocolVersion": 1, "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false}}), Some(SETUP_TIMEOUT)).unwrap();
        let created = peer.request("session/new", json!({"cwd": dir.to_string_lossy(), "mcpServers": []}), Some(SETUP_TIMEOUT)).unwrap();
        let acp_id = created["sessionId"].as_str().unwrap().to_string();
        peer.request("session/set_mode", json!({"sessionId": acp_id, "modeId": spec.modes.ask}), Some(SETUP_TIMEOUT)).unwrap();
        let p2 = peer.clone();
        let answering = std::thread::spawn(move || {
            let mut asked = None;
            while let Ok(m) = rx.recv() {
                if let Incoming::Request { id, method, params } = m {
                    if method == "session/request_permission" {
                        let req = approval_request("kimi", 1, &params);
                        eprintln!("权限请求：{} / {} / {}", req.tool_name, req.input, params);
                        let outcome = outcome_for(&ApprovalDecision::Deny, params["options"].as_array().unwrap());
                        p2.respond(id, Ok(json!({"outcome": outcome}))).unwrap();
                        asked = Some(req);
                    }
                } else if let Incoming::Closed = m {
                    break;
                }
            }
            asked
        });
        let done = peer.request(
            "session/prompt",
            json!({"sessionId": acp_id, "prompt": [{"type": "text", "text": "Create a file named hello.txt containing hi in the current directory. Use your file write tool, do not ask me first."}]}),
            Some(Duration::from_secs(240)),
        ).unwrap();
        eprintln!("回合结束：{done}");
        let _ = child.kill();
        let _ = child.wait();
        drop(peer);
        let asked = answering.join().unwrap();
        assert!(asked.is_some(), "询问档下写文件应当发权限请求");
        assert!(!dir.join("hello.txt").exists(), "拒绝后不应写出文件");
        assert!(acp_id.starts_with("session_"));
    }

    /// 真机：`cargo test -p meowo-app --lib acp::session::tests::real_kimi_mode_question_reopen -- --ignored --nocapture`。
    /// 走宿主同一套函数：权限档经 configOptions 写入并核对；表单提问按提问卡的答案回给 kimi，它收到了答案；
    /// 结束进程后在新进程里按声明的能力接上原会话；不存在的 id 判成「新开」。
    #[test]
    #[ignore]
    fn real_kimi_mode_question_reopen() {
        let exe = which_kimi().expect("本机没装 kimi");
        let dir = std::env::temp_dir().join(format!("meowo-acp-reopen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let spec = meowo_agent::registry::by_id("kimi").unwrap().acp().unwrap();
        let cwd = dir.to_string_lossy().to_string();
        let open = |rx_tx: std::sync::mpsc::Sender<Incoming>| {
            let mut child = Command::new(&exe)
                .args(spec.args)
                .envs(spec.env.iter().copied())
                .current_dir(&dir)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let stderr = StderrTail::follow(child.stderr.take().unwrap());
            let peer = Peer::start(Box::new(child.stdout.take().unwrap()), Box::new(child.stdin.take().unwrap()), move |m| {
                let _ = rx_tx.send(m);
            });
            let init = peer
                .request("initialize", json!({"protocolVersion": 1, "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false, "elicitation": {"form": {}}}}), Some(SETUP_TIMEOUT))
                .unwrap();
            (child, peer, init, stderr)
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let (mut child, peer, _, _) = open(tx);
        let created = peer.request("session/new", json!({"cwd": cwd, "mcpServers": []}), Some(SETUP_TIMEOUT)).unwrap();
        let acp_id = created["sessionId"].as_str().unwrap().to_string();
        apply_permission_mode(&peer, spec, "Kimi", &acp_id, &created, Some(AcpTier::Auto)).expect("替我批准档应能写入并确认");
        let wrong = json!({"configOptions": [{"id": "mode", "category": "mode", "options": [{"value": "default"}]}]});
        assert_eq!(
            apply_permission_mode(&peer, spec, "Kimi", &acp_id, &wrong, Some(AcpTier::Auto)).unwrap_err(),
            "Kimi 这一版没有『替我批准』档"
        );
        let p2 = peer.clone();
        let answering = std::thread::spawn(move || {
            let mut card = None;
            while let Ok(m) = rx.recv() {
                if let Incoming::Request { id, method, params } = m {
                    if method == "elicitation/create" {
                        let form = parse_form(&params).unwrap();
                        let qs = form.questions();
                        eprintln!("提问：{}", serde_json::to_string(&qs).unwrap());
                        let q = qs[0]["question"].as_str().unwrap().to_string();
                        let pick = qs[0]["options"].as_array().unwrap().last().unwrap()["label"].as_str().unwrap().to_string();
                        let reply = form.reply(&ApprovalDecision::Answer([(q, json!(pick.clone()))].into_iter().collect()));
                        eprintln!("回答：{reply}");
                        p2.respond(id, Ok(reply)).unwrap();
                        card = Some(pick);
                    } else {
                        p2.respond(id, Ok(json!({"outcome": {"outcome": "cancelled"}}))).unwrap();
                    }
                } else if let Incoming::Closed = m {
                    break;
                }
            }
            card
        });
        let done = peer.request(
            "session/prompt",
            json!({"sessionId": acp_id, "prompt": [{"type": "text", "text": "Use your question tool to ask me which color I prefer, with options Red and Blue. After I answer, reply with only the color I picked."}]}),
            Some(Duration::from_secs(240)),
        );
        eprintln!("回合结束：{done:?}");
        let _ = child.kill();
        let _ = child.wait();
        let picked = answering.join().unwrap().expect("应当收到表单提问");
        assert_eq!(picked, "Blue");
        // 新进程接上原会话。
        let (tx, _rx) = std::sync::mpsc::channel();
        let (mut child, peer, init, _) = open(tx);
        let method = reopen_methods(&init)[0];
        let reopened = peer.request(method, json!({"sessionId": acp_id, "cwd": cwd, "mcpServers": []}), Some(SETUP_TIMEOUT));
        eprintln!("{method} → {:?}", reopened.as_ref().map(|v| v.get("modes").cloned()));
        assert!(reopened.is_ok());
        let missing = peer
            .request(method, json!({"sessionId": "session_meowo_missing", "cwd": cwd, "mcpServers": []}), Some(SETUP_TIMEOUT))
            .unwrap_err();
        eprintln!("不存在的 id → {missing:?}");
        assert_eq!(reopen_verdict(&missing, "session_meowo_missing", || false), ReopenVerdict::StartNew);
        let _ = child.kill();
        let _ = child.wait();
    }

    fn which_kimi() -> Option<std::path::PathBuf> {
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path).find_map(|d| {
            ["kimi.exe", "kimi"].iter().map(|n| d.join(n)).find(|p| p.is_file())
        })
    }

    #[test]
    fn permission_request_becomes_a_card() {
        let req = approval_request(
            "kimi",
            7,
            &json!({"toolCall": {"toolCallId": "c1", "title": "Run `ls`", "kind": "execute", "rawInput": {"command": "ls"}}}),
        );
        assert!(req.request_id.starts_with(crate::acp::REQUEST_PREFIX));
        assert!(req.request_id.len() >= 8);
        assert_eq!(req.tool_name, "Run `ls`");
        assert_eq!(req.description.as_deref(), Some("Run `ls`"));
        assert_eq!(req.input, r#"{"command":"ls"}"#);
        assert_eq!(req.session_id, 7);
        // kimi 2.8.1 的真实形状：没有 rawInput，说明在 content 里。
        let req = approval_request(
            "kimi",
            7,
            &json!({"toolCall": {"toolCallId": "0:c", "title": "Write", "content": [{"type": "content", "content": {"type": "text", "text": "Requesting approval to Writing hello.txt"}}]}}),
        );
        assert_eq!(req.tool_name, "Write");
        assert_eq!(req.description.as_deref(), Some("Requesting approval to Writing hello.txt"));
        assert_eq!(req.input, "{}");
    }

    /// 对话会话挂 Meowo MCP 的 token：新开的先记负数占位（不会撞上真实会话行），启动途中失败（kill，
    /// abort 也走它）立即吊销，不留下一张还能用的凭据（2026-12-08 Kimi 对话会话拿不到浏览器工具的修复）。
    /// 真机：用当前 Kimi 账号的官方登录调 `chat_title`，和对话窗起标题走同一个函数。
    /// `cargo test -p meowo-app --lib kimi_chat_title_live -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn kimi_chat_title_live() {
        let inst = crate::account::installation_for_profile(meowo_agent::id::KIMI, None).expect("本机要装有 kimi");
        let ports = crate::ports::HostPorts::for_agent(meowo_agent::id::KIMI);
        let title = meowo_agent::plugins::kimi::account::generate_chat_title(
            &inst,
            &ports.as_ports(),
            "user: 帮我看看为什么 meowo 的会话标题在创建后不会随着 agent 总结而更新",
        );
        eprintln!("Kimi 起的标题：{title:?}");
        assert!(title.is_some());
    }

    #[test]
    fn mcp_token_is_placeholder_owned_and_revoked_on_failed_launch() {
        let broker = crate::pty::PtyBroker::default();
        assert!(issue_mcp_token(&broker, None).is_none(), "端点没起来（无头）时不挂 MCP");
        broker.set_endpoint_for_test("127.0.0.1:9".parse().unwrap());
        let (endpoint, token) = issue_mcp_token(&broker, None).expect("有端点就签发");
        assert_eq!(endpoint, "127.0.0.1:9");
        assert!(broker.chat_token_owner(&token).is_some_and(|owner| owner < i64::MIN / 4));
        // 重新打开沿用原会话行。
        let (_, reopened) = issue_mcp_token(&broker, Some(42)).unwrap();
        assert_eq!(broker.chat_token_owner(&reopened), Some(42));

        let child = if cfg!(windows) {
            Command::new("cmd").args(["/c", "exit"]).spawn()
        } else {
            Command::new("true").spawn()
        }
        .unwrap();
        let spec = meowo_agent::registry::by_id("kimi").and_then(|a| a.acp()).unwrap();
        let mut launched = Launched {
            gateway: None,
            child,
            pid: 0,
            peer: Peer::start(Box::new(std::io::empty()), Box::new(std::io::sink()), |_| {}),
            slot: Arc::default(),
            stderr: StderrTail::default(),
            initialized: Value::Null,
            early_commands: Arc::default(),
            withheld: &[],
            plan_option: None,
            dialect: spec.dialect,
            env: Vec::new(),
            mcp_token: Some(token.clone()),
            broker: broker.clone(),
            provider: "kimi".into(),
        };
        launched.kill();
        assert_eq!(broker.chat_token_owner(&token), None, "启动失败要吊销");
        assert_eq!(broker.chat_token_owner(&reopened), Some(42), "只吊销自己那张");
        // 再收一次（abort 之后又 kill）不出错，也不碰别的 token。
        launched.kill();
        assert_eq!(broker.chat_token_owner(&reopened), Some(42));
    }

    #[test]
    fn session_info_update_adopts_agent_title() {
        let mut adopted = None;
        apply_update(
            1,
            &json!({"update": {"sessionUpdate": "session_info_update", "title": "  \"GUI Pop-up Removal Suggestion\"  "}}),
            |t| adopted = Some(t.to_string()),
        );
        assert_eq!(adopted.as_deref(), Some("GUI Pop-up Removal Suggestion"));

        // 空串、null、缺 title（如 opencode 重试通知）与 OpenCode 占位标题都不采用。
        for ignored in [
            json!({"update": {"sessionUpdate": "session_info_update", "title": "   "}}),
            json!({"update": {"sessionUpdate": "session_info_update", "title": null}}),
            json!({"update": {"sessionUpdate": "session_info_update", "_meta": {"opencode/retry": null}}}),
            json!({"update": {"sessionUpdate": "session_info_update", "title": "New session - 2026-12-12T15:00:00Z"}}),
        ] {
            let mut got = None;
            apply_update(1, &ignored, |t| got = Some(t.to_string()));
            assert_eq!(got, None, "不应采用：{ignored}");
        }
    }
}

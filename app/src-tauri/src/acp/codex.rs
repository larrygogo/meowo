//! Codex 的对话界面宿主：拉起 `codex app-server`（stdio 上的 JSON-RPC），同 Orca。一个进程一个 thread。
//!
//! 和 ACP 宿主（[`super::session`]）同一个分工（decisions D11）：对话内容不经这里转发，thread 就是 rollout，
//! 对话页照旧读 `~/.codex/sessions/**/rollout-*-<thread id>.jsonl`。这里只做：
//! 1. `initialize` → `initialized` → `thread/start`（带权限三字段），用 thread id 建会话行；
//!    已结束的会话重新打开（[`reopen`]）走 `thread/resume`，沿用原会话行；
//! 2. 发消息 `turn/start`、中断 `turn/interrupt`，按 `turn/completed` 收回合；回合失败、`error` 通知、
//!    进程意外退出都经 [`super::failure`] 显示在对话页上；
//! 3. 反向请求：命令 / 改文件审批、MCP 工具调用审批接审批卡，`item/tool/requestUserInput` 接问题卡，
//!    卡片一直等到作答、撤回或进程结束（不设超时）；其余反向请求给不放行的安全答复；
//! 4. 进程退出时收尾会话行，撤掉挂着的卡。
//!
//! Meowo 自己的 codex hook 在这个进程里关掉（同 Orca `codexOrcaHooksOffArgs`）：状态与权限由宿主直接管，
//! hook 再走一遍只会多一张审批卡。传输复用 ACP 的 JSON-RPC 层（[`super::peer`]，codex 0.169 实测接受
//! 带 `jsonrpc` 字段的消息）。

use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use meowo_protocol::broker::{ApprovalDecision, ApprovalRequest};
use serde_json::{json, Value};

use super::failure::{self, Kind};
use super::peer::{AcpError, Incoming, Peer};

#[path = "codex/terminals.rs"]
mod terminals;
#[path = "codex/refresh.rs"]
mod refresh;
#[path = "codex/coordination.rs"]
mod coordination;
pub(crate) use coordination::{approve_write, full_access, may_dispatch};
#[path = "codex/children.rs"]
mod children;
pub(crate) use children::stop_task;

/// 握手、建 thread 的等待上限：app-server 冷启动要连 MCP，实测数秒。
const SETUP_TIMEOUT: Duration = Duration::from_secs(60);
/// `turn/start`、`turn/interrupt` 这类即时应答的请求。
const RPC_TIMEOUT: Duration = Duration::from_secs(30);
/// 审批卡、问题卡不设超时：一直等到作答、撤回（中断回合）或进程结束。对话会话没有 CLI 自己的时限，
/// 到点替用户拒绝只会把用户离开期间的回合打断（decisions D9 ①）。
const APPROVAL_WAIT: Duration = Duration::MAX;
/// stderr 只留最后这么多字节，进程意外退出、握手失败时附在失败详情里。
const STDERR_TAIL_BYTES: usize = 4096;

const COMMAND_APPROVAL: &str = "item/commandExecution/requestApproval";
const FILE_CHANGE_APPROVAL: &str = "item/fileChange/requestApproval";
const USER_INPUT: &str = "item/tool/requestUserInput";
const MCP_ELICITATION: &str = "mcpServer/elicitation/request";

/// app-server 的 stderr 末尾（环形缓冲）。读线程读完（管道关闭）后置 `done`。
#[derive(Clone, Default)]
struct StderrTail {
    buf: Arc<Mutex<VecDeque<u8>>>,
    done: Arc<AtomicBool>,
}

impl StderrTail {
    fn spawn_reader(&self, mut stderr: impl Read + Send + 'static) {
        let tail = self.clone();
        let _ = std::thread::Builder::new()
            .name("codex-chat-stderr".into())
            .spawn(move || {
                let mut chunk = [0u8; 1024];
                while let Ok(n) = stderr.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    tail.push(&chunk[..n]);
                }
                tail.done.store(true, Ordering::SeqCst);
            });
    }

    fn push(&self, bytes: &[u8]) {
        if let Ok(mut buf) = self.buf.lock() {
            buf.extend(bytes);
            let over = buf.len().saturating_sub(STDERR_TAIL_BYTES);
            buf.drain(..over);
        }
    }

    /// 当前末尾的文本。`settle`：进程刚退出时 stderr 可能还没读完，最多等半秒。
    fn text(&self, settle: bool) -> String {
        if settle {
            for _ in 0..10 {
                if self.done.load(Ordering::SeqCst) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        let bytes: Vec<u8> = self
            .buf
            .lock()
            .map(|b| b.iter().copied().collect())
            .unwrap_or_default();
        // 这段会显示给用户：带着的密钥换掉（见 crate::redact）。
        crate::redact::redact(String::from_utf8_lossy(&bytes).trim())
    }
}

struct CodexSession {
    coordination: Option<crate::delegation::coordinator::Scope>,
    calls: Mutex<coordination::Calls>,
    refresh: refresh::Refresh,
    // 只有宿主以委派权限开的线程能使用交付工具，恢复时从绑定记录核验；桌面端可手动调档。
    worker_policy: Mutex<Option<Value>>,
    worker_model: Mutex<Option<String>>,
    worker_effort: Mutex<Option<String>>,
    peer: Arc<Peer>,
    /// thread 用的模型与思考档，每回合的 `collaborationMode.settings` 要带上（同 Orca 的 reportedOptions）。
    model: Option<String>,
    effort: Option<String>,
    /// 没有自定义读取限制。宿主替协调线程读文件时，范围不能超过这个会话原来的权限。
    /// thread 打开时的沙箱（应答里的 `sandbox`）：每回合换回「可写工作区」档时原样带回它，不自己拼。
    sandbox: Option<Value>,
    /// thread 打开时 Codex 报的权限档（[`OpenedThread::permission`]）。
    permission: Option<&'static str>,
    child: Mutex<Child>,
    /// 当前 thread id。重新打开时原 thread 没存下来会换成新开的。
    thread_id: String,
    /// 正在跑的回合 id（`turn/start` 的应答或 `turn/started` 通知里来），中断要用。
    turn_id: Mutex<Option<String>>,
    /// 本回合最后一条 agent 回复（`item/completed` 的 agentMessage），回合结束写进 last_ai_text。
    reply: Mutex<Option<String>>,
    /// 还没答的审批卡、问题卡 request_id，中断或退出时撤卡。
    open_requests: super::OpenRequests,
    /// 改文件条目的改动清单（`item/started` 的 fileChange.changes，按 item id）：改文件审批请求本身
    /// 不带改动，卡片从这里取。
    file_changes: Mutex<HashMap<String, Value>>,
    /// 通知 → 对话日志条目（流式累加）。
    journal: Mutex<super::codex_journal::CodexJournal>,
    /// 这条会话线程配置里 Meowo MCP 用的 scoped token，进程退出时吊销。
    mcp_token: Option<String>,
    /// 用户主动结束（[`stop`]）：进程退出不算意外，不报失败。
    stopping: AtomicBool,
    stderr: StderrTail,
    broker: crate::pty::PtyBroker,
    /// 会话目录：`skills/list` 按目录报技能。
    cwd: String,
    /// `skills/list` 报的技能名 → SKILL.md 路径：消息里用 `$名字` 点到时，`turn/start` 带上技能条目。
    skills: Mutex<HashMap<String, String>>,
    /// 审批、提问写进对话日志要用（[`super::requests::hold`]）。
    app: tauri::AppHandle,
    /// 已经请求过（或正在请求）起标题，见 [`request_title`]。恢复、分叉时 thread 已有名字就一开始为 true。
    titled: super::title::TitleGate,
    /// 恢复、分叉出来的会话：带着更早的对话，起标题用库里最初那句。
    carries_history: bool,
    /// 起标题用的临时 thread：thread id → 等它回合结束的人。它的通知不进主时间线（见 [`on_notification`]）。
    title_threads: Mutex<HashMap<String, TitleWait>>,
    /// 子任务的子线程 → 它正在跑的回合，单独停下时要用。
    child_turns: Mutex<HashMap<String, String>>,
}

/// 一个起标题的临时 thread：攒它的回复，回合结束时交出去。
struct TitleWait {
    text: Option<String>,
    done: std::sync::mpsc::Sender<TitleOutcome>,
}

/// 起标题临时 thread 的结局。
enum TitleOutcome {
    /// 回合结束：回复（失败或没有回复时为 None）。
    Done(Option<String>),
    /// 模型要动用工具：起标题不该用任何工具，当场放弃这次标题并中断这个回合。
    UsedTool { turn: Option<String> },
}

impl CodexSession {
    fn is_worker(&self) -> bool {
        self.worker_policy.lock().is_ok_and(|p| p.is_some())
    }

    fn worker_policy(&self) -> Option<Value> {
        self.worker_policy.lock().ok().and_then(|p| p.clone())
    }

    fn hold(&self, key: &str, card: &ApprovalRequest) -> ApprovalDecision {
        self.open_requests.hold(key, &card.request_id, || {
            super::requests::hold(&self.app, &self.broker, card, super::requests::Subject::Tool, APPROVAL_WAIT)
        })
    }
}

fn sessions() -> &'static Mutex<HashMap<i64, Arc<CodexSession>>> {
    static S: OnceLock<Mutex<HashMap<i64, Arc<CodexSession>>>> = OnceLock::new();
    S.get_or_init(Mutex::default)
}

fn get(session_id: i64) -> Option<Arc<CodexSession>> {
    sessions().lock().ok()?.get(&session_id).cloned()
}

pub(crate) fn is_active(session_id: i64) -> bool {
    sessions().lock().is_ok_and(|s| s.contains_key(&session_id))
}

pub(crate) fn is_worker(sid: i64) -> bool {
    get(sid).is_some_and(|s| s.is_worker())
}

pub(crate) fn worker_matches(sid: i64, native_id: Option<&str>, model: &str) -> bool {
    get(sid).is_some_and(|s| {
        s.is_worker()
            && Some(s.thread_id.as_str()) == native_id
            && s.worker_model.lock().is_ok_and(|m| m.as_deref() == Some(model))
    })
}

pub(crate) fn worker_matches_native(sid: i64, native_id: Option<&str>) -> bool {
    get(sid).is_some_and(|s| s.is_worker() && Some(s.thread_id.as_str()) == native_id)
}

pub(crate) fn worker_model(sid: i64) -> Option<String> {
    get(sid)
        .filter(|s| s.is_worker())?
        .worker_model
        .lock()
        .ok()
        .and_then(|m| m.clone())
}

pub(crate) fn set_worker_effort(sid: i64, effort: Option<&str>) {
    if let Some(session) = get(sid).filter(|s| s.is_worker()) {
        if let Ok(mut slot) = session.worker_effort.lock() {
            *slot = effort.filter(|e| !e.is_empty()).map(str::to_string);
        }
    }
}

/// 桌面端执行者输入框手动切换模型/思考档/权限档：只更新内存里的下一回合策略，不重启进程。
pub(crate) fn update_worker_settings(
    sid: i64,
    task: &meowo_protocol::delegation::Delegation,
) -> Result<bool, String> {
    let session = get(sid).ok_or("delegation/unavailable")?;
    if !session.is_worker() {
        return Err("delegation/locked".into());
    }
    let next_policy = crate::delegation::pinned_policy(task)?;
    if let Ok(mut slot) = session.worker_policy.lock() {
        *slot = Some(next_policy);
    }
    if let Some(model) = task
        .model
        .as_deref()
        .filter(|m| *m != crate::delegation::DEFAULT_MODEL)
    {
        if let Ok(mut slot) = session.worker_model.lock() {
            *slot = Some(model.to_string());
        }
    }
    if let Ok(mut slot) = session.worker_effort.lock() {
        *slot = task.effort.as_deref().filter(|e| !e.is_empty()).map(str::to_string);
    }
    Ok(false)
}

pub(crate) fn effective_model(sid:i64,native:&str, choices:&HashMap<String,String>) -> Option<String> {
    let s = get(sid).filter(|s|s.thread_id==native && !s.is_worker())?;
    turn_model(choices,s.model.as_deref(),s.effort.as_deref()).0.map(String::from)
}

/// app-server 进程的 argv 与 `thread/start` 要带的模型。`argv` 是终端会话本来的 argv：可执行前缀照用，
/// `-c`/`--enable`/`--disable` 交给 app-server，`-m/--model` 改成 thread 参数，其余 TUI 参数（权限、
/// 子命令）丢掉——权限由 `thread/start` 的三字段给。拆不开（`--profile`、`--oss` 等）返回 None。
pub(crate) fn server_argv(
    argv: &[String],
    owns: impl Fn(&str) -> bool,
    hooks_off: &[String],
) -> Option<(Vec<String>, Option<String>)> {
    let split = crate::lead_native::codex_app_server::split_argv(argv, owns)?;
    let model = split
        .tui
        .iter()
        .position(|a| a == "-m" || a == "--model")
        .and_then(|i| split.tui.get(i + 1).cloned())
        .or_else(|| {
            split
                .tui
                .iter()
                .find_map(|a| a.strip_prefix("--model=").map(str::to_string))
        });
    let mut out = split.prefix;
    out.push("app-server".into());
    out.extend(split.server);
    out.extend(hooks_off.iter().cloned());
    Some((out, model))
}

/// 拉起 `codex app-server`、握手、建 thread，返回 sessions 表的行 id。
pub(crate) fn start(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    argv: &[String],
    cwd: &str,
    env: &[(String, String)],
    policy: Option<Value>,
    adopt: Option<&super::adapter::Adopt>,
) -> Result<i64, String> {
    let sid = launch(app, broker, argv, cwd, env, policy, None, None, adopt)?;
    // 新开的对话会话：内容从第一条起由适配器写进日志，不再从 rollout 导入（避免首条消息导入一份、写一份）。
    crate::journal::mark_native(sid);
    Ok(sid)
}

/// 对话里 `/fork`：拉起新的 app-server，`thread/fork` 从 `from_thread` 分出一个新 thread，建新会话行。
/// thread/fork 不继承原 thread 的模型，带上这条会话的模型。
pub(crate) fn fork(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    argv: &[String],
    cwd: &str,
    env: &[(String, String)],
    policy: Option<Value>,
    from_thread: &str,
) -> Result<i64, String> {
    launch(app, broker, argv, cwd, env, policy, None, Some(from_thread.to_string()), None)
}

/// 重新打开一条已结束的 Codex 对话会话（「恢复」回到对话，decisions D9 ②）：拉起新的 app-server，
/// `thread/resume` 接上 `prior_thread_id`，沿用原会话行 `sid`，状态写回 waiting。
///
/// 原 thread 没有 rollout（建了会话没发过话，codex 首个回合才落盘）时：这条会话没交换过回合就
/// `thread/start` 新开一个，把会话行的 cc_session_id 换成新 thread id；交换过回合则报「会话没能恢复」，
/// 不悄悄新开（同 Orca codex-structured-thread-open.ts）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn reopen(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    sid: i64,
    argv: &[String],
    prior_thread_id: &str,
    cwd: &str,
    env: &[(String, String)],
    policy: Option<Value>,
) -> Result<(), String> {
    if is_active(sid) {
        return Err("这条对话已经在运行".into());
    }
    let delegated_policy = crate::delegation::worker_policy(sid)?;
    let exchanged = delegated_policy.is_some() || !super::handoff_context::unused(sid) && crate::open_store(&crate::db_path())
        .ok()
        .map(|store| {
            store.session_turns(sid).unwrap_or(0) > 0
                || store
                    .session_header(sid)
                    .ok()
                    .and_then(|h| h.last_user_text)
                    .is_some_and(|t| !t.trim().is_empty())
        })
        // 读不出来按「交换过」处理：宁可报没能恢复，也不悄悄换成新对话。
        .unwrap_or(true);
    let resume = Resume {
        sid,
        thread_id: prior_thread_id.to_string(),
        exchanged,
    };
    launch(app, broker, argv, cwd, env, delegated_policy.or(policy), Some(resume), None, None).map(|_| ())
}

struct Resume {
    sid: i64,
    thread_id: String,
    exchanged: bool,
}

#[allow(clippy::too_many_arguments)]
fn launch(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    argv: &[String],
    cwd: &str,
    env: &[(String, String)],
    policy: Option<Value>,
    resume: Option<Resume>,
    fork_from: Option<String>,
    adopt: Option<&super::adapter::Adopt>,
) -> Result<i64, String> {
    let agent = meowo_agent::registry::by_id("codex").ok_or("未知 agent")?;
    let carries_history = resume.is_some() || fork_from.is_some();
    let delegated = policy.as_ref().is_some_and(|p| p["dynamicTools"].is_array());
    let hooks_off = meowo_agent::plugins::codex::chat_hooks_off_args(env);
    // 虚拟工作区的实体目录：可写根的 `-c` 由 split_argv 分到 app-server 一侧（任务 20261205-virtual-workspace）。
    let mut grant_env = Vec::new();
    let mut argv = argv.to_vec();
    argv.extend(crate::lead_runtime::workspace_grant("codex", env, Some(cwd), &mut grant_env));
    let (server, model) = server_argv(&argv, |name| agent.owns_process(name), &hooks_off)
        .ok_or("这条 Codex 启动命令带了对话界面不支持的参数（如 --profile、--oss），请改用终端")?;
    let mut cmd = Command::new(&server[0]);
    cmd.args(&server[1..])
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::clean_env::strip_inherited_agent_env_cmd(&mut cmd, true);
    for (k, v) in env.iter().chain(grant_env.iter()) {
        cmd.env(k, v);
    }
    cmd.env_remove(meowo_reporter::hook_http::ENV_PORT)
        .env_remove(meowo_reporter::hook_http::ENV_TOKEN)
        .env_remove("MEOWO_PTY_LAUNCH")
        .env_remove("MEOWO_PTY_DB");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动 codex app-server 失败：{e}"))?;
    let pid = child.id();
    // Meowo 被强制结束时一并结束，不留孤儿进程（见 chat_orphans）。
    crate::chat_orphans::bind_to_app(&child);
    let stdin = child.stdin.take().ok_or("拿不到 Codex 进程的 stdin")?;
    let stdout = child.stdout.take().ok_or("拿不到 Codex 进程的 stdout")?;
    let stderr = StderrTail::default();
    if let Some(err) = child.stderr.take() {
        stderr.spawn_reader(err);
    }

    // 读线程先起来；thread 建好、会话行建好之前不会有审批请求（还没有回合）。
    let slot: Arc<OnceLock<i64>> = Arc::default();
    let handler_slot = slot.clone();
    let handler_app = app.clone();
    let peer_cell: Arc<OnceLock<Arc<Peer>>> = Arc::default();
    let handler_peer = peer_cell.clone();
    let peer = Peer::start(Box::new(stdout), Box::new(stdin), move |msg| {
        let Some(&sid) = handler_slot.get() else {
            // 会话行建好之前的反向请求（不该有）也要答，不能让 codex 干等。
            if let (Incoming::Request { id, .. }, Some(peer)) = (&msg, handler_peer.get()) {
                let _ = peer.respond(id.clone(), Err((-32001, "Meowo 会话还没建好".into())));
            }
            return;
        };
        on_incoming(&handler_app, sid, &handler_peer, msg);
    });
    let _ = peer_cell.set(peer.clone());

    let fail = |child: &mut Child, e: String| {
        crate::proc::kill_descendants(child.id());
        let _ = child.kill();
        let _ = child.wait();
        with_stderr_tail(e, &stderr.text(true))
    };
    let init = peer.request(
        "initialize",
        crate::lead_native::codex_app_server::meowo_client_info(),
        Some(SETUP_TIMEOUT),
    );
    if let Err(e) = init {
        return Err(fail(&mut child, format!("Codex 对话界面握手失败：{e}")));
    }
    let _ = peer.notify("initialized", json!({}));
    // Meowo 的 MCP（方案卡、表单、发图……）作为线程配置挂上，token 按这条会话签发。新会话还没有
    // 会话行，先记占位、建好行再改绑。之前对话会话一直没挂，Codex 说「offer_choices 不可用」（实测）。
    // 不给执行者额外的桌面控制通道，委派消息只走本进程的反向请求。
    let mcp_token = if delegated { None } else {
        crate::redact::issue_chat_token(&broker, resume.as_ref().map_or(i64::MIN / 2 - i64::from(pid), |r| r.sid))
    };
    let mut policy = policy;
    if let Some((endpoint, token)) = &mcp_token {
        let session = crate::browser_agent::McpSessionEnv { endpoint, token, protocol: meowo_protocol::broker::CURRENT_PROTOCOL_VERSION };
        if let Some(config) = crate::browser_agent::thread_config("codex", session) {
            policy.get_or_insert_with(|| json!({}))["config"] = config;
        }
    }
    let fail = |child: &mut Child, e: String| {
        if let Some((_, token)) = &mcp_token {
            broker.revoke_chat_token(token);
        }
        fail(child, e)
    };
    let capable = !delegated && init.as_ref().is_ok_and(coordination::supported);
    let request = |method: &str, mut params: Value| {
        if delegated && matches!(method, "thread/start" | "thread/resume") {
            params["allowProviderModelFallback"]=json!(false);
        }
        if capable && method=="thread/start" {
            params["dynamicTools"]=coordination::tools();
        }
        peer.request(method, params, Some(SETUP_TIMEOUT))
    };
    let opened = match &fork_from {
        Some(from) => fork_thread(request, cwd, policy.as_ref(), model.as_deref(), from),
        None => open_thread(
            request,
            cwd,
            policy.as_ref(),
            model.as_deref(),
            resume
                .as_ref()
                .map(|r| (r.thread_id.as_str(), r.exchanged)),
        ),
    };
    let opened = match opened {
        Ok(o) => o,
        Err(e) => return Err(fail(&mut child, e)),
    };
    if delegated && resume.is_none() &&
        !matches!(crate::open_store(&crate::db_path()).and_then(|db| db.find_session_id_pub(&opened.thread_id).map_err(|e| e.to_string())), Ok(None)) {
        return Err(fail(&mut child, "delegation/conflict".into()));
    }
    let sid = match &resume {
        None => match super::session::claim_row("codex", cwd, &opened.thread_id, pid, env, adopt, None) {
            Ok(sid) => sid,
            Err(e) => return Err(fail(&mut child, e)),
        },
        Some(r) => {
            let rows = (|| {
                if opened.superseded {
                    super::rebind_row(r.sid, &opened.thread_id)?;
                }
                super::revive_row(r.sid, pid)
            })();
            if let Err(e) = rows {
                return Err(fail(&mut child, e));
            }
            r.sid
        }
    };
    if let Some((_, token)) = &mcp_token {
        broker.rebind_chat_token(token, sid);
    }
    // 恢复、分叉出来的 thread 可能早有名字（终端里起的、上次对话里起的），有就不再起。
    // 恢复、分叉的会话：Codex 线程已有名字，或库里的标题已经不是首句（用户改过名，这时不写回 Codex），就不再起。
    let titled = super::title::kept(sid, adopt) || carries_history
        && (super::title::agent_has_title("codex", cwd, &opened.thread_id) || !super::title::still_provisional(sid));
    let worker_effort = if delegated {
        crate::open_store(&crate::db_path())
            .ok()
            .and_then(|db| crate::delegation::pinned(&db, sid).ok().flatten())
            .and_then(|d| d.effort)
    } else {
        None
    };
    let session = Arc::new(CodexSession {
        coordination: capable.then(|| crate::delegation::coordinator::Scope::codex(pid,cwd,super::session::profile_in_env(env).map(String::from))),
        calls: Mutex::default(),
        refresh: refresh::Refresh::new(opened.path, carries_history),
        worker_policy: Mutex::new(policy.filter(|_| delegated)),
        worker_model: Mutex::new(opened.model.clone()),
        worker_effort: Mutex::new(worker_effort),
        peer,
        child: Mutex::new(child),
        mcp_token: mcp_token.map(|(_, token)| token),
        thread_id: opened.thread_id,
        model: opened.model,
        effort: opened.effort,
        sandbox: opened.sandbox,
        permission: opened.permission,
        turn_id: Mutex::default(),
        reply: Mutex::default(),
        open_requests: Default::default(),
        file_changes: Mutex::default(),
        journal: Mutex::default(),
        stopping: AtomicBool::new(false),
        stderr,
        broker,
        cwd: cwd.to_string(),
        skills: Mutex::default(),
        app: app.clone(),
        titled: super::title::TitleGate::new(titled || delegated),
        carries_history,
        title_threads: Mutex::default(),
        child_turns: Mutex::default(),
    });
    sessions()
        .lock()
        .map_err(|_| "对话界面会话表锁失效")?
        .insert(sid, session);
    if delegated || capable { crate::delegation::track(sid); }
    super::adapter::bind(sid, super::adapter::Kind::Codex);
    let _ = slot.set(sid);
    if peer_cell.get().is_some_and(|peer| peer.is_closed()) {
        on_incoming(&app, sid, &peer_cell, Incoming::Closed);
        return Err(AcpError::Closed.to_string());
    }
    failure::clear(sid);
    super::commands::forget(sid);
    super::options::forget(sid);
    refresh_skills(sid, false);
    // 恢复成功返回后调用方才会更新会话行，先按这次进程实际收到的账号刷新模型。
    refresh_models(sid, super::session::profile_in_env(env).map(str::to_owned));
    crate::watch::emit_board_changed(
        &app,
        if resume.is_some() {
            "chat-codex-reopen"
        } else {
            "chat-codex-start"
        },
    );
    Ok(sid)
}

/// 失败原因后面接上 stderr 的最后一行（详情太长时只给最后一行，完整末尾在 failure 详情里）。
fn with_stderr_tail(message: String, tail: &str) -> String {
    match tail.lines().rev().map(str::trim).find(|l| !l.is_empty()) {
        Some(line) if !message.contains(line) => format!("{message}\n{line}"),
        _ => message,
    }
}

#[derive(Debug)]
pub(crate) struct OpenedThread {
    pub(crate) thread_id: String,
    /// thread 用的模型（`thread/start`、`thread/resume` 应答里的 `model`）：每回合的
    /// `collaborationMode.settings.model` 要用它。
    pub(crate) model: Option<String>,
    /// thread 的思考档（应答里的 `reasoningEffort`）：协作模式的 settings 带上它，不把用户配置的档冲成默认。
    pub(crate) effort: Option<String>,
    /// thread 的沙箱策略（应答里的 `sandbox`，对象形式）。
    pub(crate) sandbox: Option<Value>,
    /// 应答里的审批策略 + 沙箱合成的权限档 id（同 TUI `/permissions` 四档；对不上任何一档为 None），
    /// 底栏「没选过」时显示它（取自 Orca codex 的上报权限档，MIT）。
    pub(crate) permission: Option<&'static str>,
    /// 原 thread 没存下来，或跨服务商从原历史分叉，需要把原会话行改绑到新 thread。
    pub(crate) superseded: bool,
    /// 对话记录文件。
    path: Option<std::path::PathBuf>,
}

/// 建或接上 thread（同 Orca `openCodexThread`）。`resume`：(原 thread id, 这条会话交换过回合没有)。
/// - 原 thread 已归档：先 `thread/unarchive` 再接，归档的对话是存下来的，不换新；
/// - 报「没有 rollout」：没交换过回合就新开，交换过就报没能恢复；
/// - 报「已有写入方」：对话在别处打开着，不抢。
pub(crate) fn open_thread(
    request: impl Fn(&str, Value) -> Result<Value, AcpError>,
    cwd: &str,
    policy: Option<&Value>,
    model: Option<&str>,
    resume: Option<(&str, bool)>,
) -> Result<OpenedThread, String> {
    let delegated = policy.filter(|p| p["dynamicTools"].is_array());
    let start = || {
        request("thread/start", thread_start_params(cwd, policy, model))
            .map_err(|e| format!("Codex 建对话失败：{e}"))
    };
    let (opened, superseded) = match resume {
        None => (start()?, false),
        Some((prior, exchanged)) => {
            // Codex 0.179 实测，直接 resume 会沿用旧服务商（官方切 API 仍用官方），
            // 反向报 modelProviderNotConfigured。显式给 resume 换服务商也会被拒绝。
            let target = configured_provider(&request, cwd)?;
            if let Some(target) = target {
                let prior_meta = request(
                    "thread/read",
                    json!({"threadId": prior, "includeTurns": false}),
                );
                if let Ok(meta) = prior_meta {
                    if crosses_provider(meta["thread"]["modelProvider"].as_str(), target) {
                        if delegated.is_some() || meta["thread"]["id"].as_str() != Some(prior) {
                            return Err("session/provider-mismatch".into());
                        }
                        return fork_for_account(&request, cwd, policy, prior, target);
                    }
                }
            }
            let resume_once = || request("thread/resume", thread_resume_params(prior, cwd, policy));
            let mut result = resume_once();
            if matches!(&result, Err(AcpError::Rpc { message, .. }) if is_archived_error(message, prior)) {
                match request("thread/unarchive", json!({"threadId": prior})) {
                    Ok(_) => {}
                    // 别处刚解除了归档：直接再接。
                    Err(AcpError::Rpc { message, .. })
                        if message.contains("no archived rollout found for thread id") => {}
                    Err(e) => return Err(format!("会话没能恢复：Codex 解除归档失败：{e}")),
                }
                result = resume_once();
            }
            match result {
                Ok(v) => {
                    // 旧版或已归档的 thread 可能读不到元数据。即使 resume 成功也要防止用错账号。
                    if target.is_some_and(|to| crosses_provider(opened_provider(&v), to)) {
                        return Err("session/provider-mismatch".into());
                    }
                    (v, false)
                }
                Err(AcpError::Rpc { code, message, .. }) if is_no_rollout_error(code, &message, prior) => {
                    if exchanged || delegated.is_some() {
                        return Err(format!(
                            "会话没能恢复：Codex 找不到这条对话的记录（{message}）"
                        ));
                    }
                    (start()?, true)
                }
                Err(AcpError::Rpc { message, .. }) if message.contains("already has an active writer") => {
                    return Err("这条对话正在别处打开，先关掉那边再回来".into());
                }
                Err(e) => return Err(format!("会话没能恢复：{e}")),
            }
        }
    };
    let parsed = parse_opened(&opened, superseded)?;
    if let Some(expected) = delegated {
        if expected["model"].as_str().is_some_and(|m| parsed.model.as_deref() != Some(m)) {
            return Err("delegation/model".into());
        }
        if parsed.thread_id.trim().is_empty() {
            return Err("delegation/conflict".into());
        }
        if !delegated_policy_matches(expected, &opened, &parsed) {
            return Err("delegation/sandbox".into());
        }
    }
    if let Some((prior, _)) = resume {
        if !superseded && parsed.thread_id != prior {
            return Err(format!("Codex 接上的是 {}，不是原来的 {prior}", parsed.thread_id));
        }
    }
    Ok(parsed)
}

// 只处理 Meowo 注入的中转和官方服务之间的切换。用户自配的其他服务商仍由 Codex 处理。
fn crosses_provider(source: Option<&str>, target: &str) -> bool {
    matches!(
        (source, target),
        (Some("openai"), "meowo-relay") | (Some("meowo-relay"), "openai")
    )
}

fn configured_provider(
    request: &impl Fn(&str, Value) -> Result<Value, AcpError>,
    cwd: &str,
) -> Result<Option<&'static str>, String> {
    // 读这个 app-server 合并了 -c 和项目配置后的值，避免启动期间全局活跃账号又变了。
    let config = match request("config/read", json!({"cwd": cwd})) {
        Ok(config) => config,
        Err(AcpError::Rpc { code: -32601, .. }) => return Ok(None),
        Err(e) => return Err(format!("会话没能恢复：{e}")),
    };
    Ok(match config.pointer("/config/model_provider") {
        Some(Value::Null) => Some("openai"),
        Some(Value::String(id)) if id == "openai" => Some("openai"),
        Some(Value::String(id)) if id == "meowo-relay" => Some("meowo-relay"),
        _ => None,
    })
}

fn opened_provider(reply: &Value) -> Option<&str> {
    reply["modelProvider"]
        .as_str()
        .or_else(|| reply["thread"]["modelProvider"].as_str())
}

fn fork_for_account(
    request: &impl Fn(&str, Value) -> Result<Value, AcpError>,
    cwd: &str,
    policy: Option<&Value>,
    prior: &str,
    target: &str,
) -> Result<OpenedThread, String> {
    // 原账号的模型在目标账号上可能不可用。保留权限档与 MCP 配置，模型由目标账号选择。
    let mut params = thread_resume_params(prior, cwd, policy);
    params["modelProvider"] = json!(target);
    let reply = request("thread/fork", params).map_err(|e| format!("会话没能恢复：{e}"))?;
    if opened_provider(&reply) != Some(target)
        || reply["thread"]["modelProvider"].as_str().is_some_and(|id| id != target)
    {
        return Err("session/provider-mismatch".into());
    }
    let opened = parse_opened(&reply, true)?;
    if opened.thread_id.is_empty() || opened.thread_id == prior {
        return Err("session/provider-mismatch".into());
    }
    Ok(opened)
}

/// `thread/fork`：从 `from` 分出新 thread（参数同 thread/start，另带 threadId）。分出来的 id 和原来的一样算失败。
pub(crate) fn fork_thread(
    request: impl Fn(&str, Value) -> Result<Value, AcpError>,
    cwd: &str,
    policy: Option<&Value>,
    model: Option<&str>,
    from: &str,
) -> Result<OpenedThread, String> {
    let mut params = thread_start_params(cwd, policy, model);
    params["threadId"] = json!(from);
    let opened = request("thread/fork", params).map_err(|e| format!("Codex 没能分叉这段对话：{e}"))?;
    let parsed = parse_opened(&opened, false)?;
    if parsed.thread_id == from {
        return Err("Codex 没能分叉这段对话：返回的还是原来的对话".into());
    }
    Ok(parsed)
}

fn parse_opened(opened: &Value, superseded: bool) -> Result<OpenedThread, String> {
    let thread_id = opened["thread"]["id"]
        .as_str()
        .map(str::to_string)
        .ok_or("Codex 没有返回 thread id")?;
    Ok(OpenedThread {
        thread_id,
        model: opened["model"]
            .as_str()
            .or_else(|| opened["thread"]["model"].as_str())
            .map(str::to_string),
        effort: opened["reasoningEffort"]
            .as_str()
            .or_else(|| opened["thread"]["reasoningEffort"].as_str())
            .map(str::to_string),
        sandbox: opened.get("sandbox").filter(|v| v.is_object()).cloned(),
        permission: reported_permission(opened),
        superseded,
        path: opened["thread"]["path"].as_str().map(Into::into),
    })
}

/// 应答的 `approvalPolicy`、`sandbox`（对象取 type，也认字符串）、`approvalsReviewer` → 权限档 id。
fn reported_permission(opened: &Value) -> Option<&'static str> {
    let sandbox = opened["sandbox"]["type"].as_str().or_else(|| opened["sandbox"].as_str());
    meowo_agent::plugins::codex::telemetry::permission_tier(
        opened["approvalPolicy"].as_str(),
        sandbox,
        opened["approvalsReviewer"].as_str(),
    )
}

/// 底栏用：这条会话的 thread 打开时 Codex 报的权限档（会话没在跑为空）。
pub(crate) fn reported_modes(sid: i64) -> Vec<(String, String)> {
    let Some(session) = sessions().lock().ok().and_then(|s| s.get(&sid).cloned()) else { return Vec::new() };
    session.permission.map(|tier| vec![("approval".to_string(), tier.to_string())]).unwrap_or_default()
}

/// 只有 thread/resume 针对这个 thread 的「没有 rollout」才证明没存下来；归档报的是 is archived。
fn is_no_rollout_error(code: i64, message: &str, thread_id: &str) -> bool {
    code == -32600 && message.ends_with(&format!("no rollout found for thread id {thread_id}"))
}

fn is_archived_error(message: &str, thread_id: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    ["session", "thread"]
        .iter()
        .any(|k| lower.contains(&format!("{k} {} is archived", thread_id.to_ascii_lowercase())))
}

pub(crate) fn thread_start_params(cwd: &str, policy: Option<&Value>, model: Option<&str>) -> Value {
    let mut params = json!({"cwd": cwd, "threadSource": "user"});
    if let Some(Value::Object(policy)) = policy {
        for (k, v) in policy {
            params[k] = v.clone();
        }
    }
    if let Some(model) = model.filter(|_| params.get("model").is_none()) {
        params["model"] = json!(model);
    }
    params
}

/// 接上已有 thread：不带模型（沿用这个 thread 原来的模型与思考程度），带当前权限档；不要历史回合，
/// 对话页自己读 rollout。
pub(crate) fn thread_resume_params(thread_id: &str, cwd: &str, policy: Option<&Value>) -> Value {
    let mut params = json!({"threadId": thread_id, "cwd": cwd, "excludeTurns": true});
    if let Some(Value::Object(policy)) = policy {
        for (k, v) in policy {
            // 动态工具随线程保存，thread/resume 不接受重定义。
            if k != "dynamicTools" { params[k] = v.clone(); }
        }
    }
    params
}

/// 发一句话：`turn/start` 应答（带回合 id）就返回，回合结束由 `turn/completed` 收。回合进行中再发，
/// codex 会把它并进当前回合（同终端里回合中途插话）。
/// 后台读一次技能目录（`skills/list`）存进命令目录；`force` 让 codex 重新扫（收到 `skills/changed` 时）。
/// 读不到（老版本没有这个请求）也给出宿主自己的 `clear`、`compact`。
fn refresh_skills(sid: i64, force: bool) {
    let Some(session) = get(sid) else { return };
    let _ = std::thread::Builder::new()
        .name("codex-chat-skills".into())
        .spawn(move || {
            let mut params = json!({"cwds": [session.cwd]});
            if force {
                params["forceReload"] = json!(true);
            }
            let response = session.peer.request("skills/list", params, Some(RPC_TIMEOUT)).unwrap_or(Value::Null);
            if let Ok(mut skills) = session.skills.lock() {
                *skills = super::commands::codex_skill_paths(&response);
            }
            super::commands::set(sid, super::commands::codex_skills(&response, &session.cwd));
        });
}

/// 后台读一次模型清单（`model/list`，跟着 nextCursor 翻页）存进选项层：对话页的模型、思考档菜单用它。
fn refresh_models(sid: i64, profile: Option<String>) {
    let Some(session) = get(sid) else { return };
    let _ = std::thread::Builder::new()
        .name("codex-chat-models".into())
        .spawn(move || {
            let mut pages = Vec::new();
            let mut cursor = Value::Null;
            for _ in 0..8 {
                let Ok(page) = session.peer.request("model/list", json!({"cursor": cursor}), Some(RPC_TIMEOUT)) else {
                    break;
                };
                cursor = page["nextCursor"].clone();
                pages.push(page);
                if !cursor.is_string() {
                    break;
                }
            }
            let relay = profile.and_then(|profile| {
                let api = crate::profile::api_of("codex", &profile)?;
                crate::relay::catalog::for_profile("codex", &profile, &api)?.ok()
            });
            if !get(sid).is_some_and(|current| Arc::ptr_eq(&current, &session)) {
                return;
            }
            if let Some(options) =
                super::options::codex_models(&pages, session.model.as_deref(), session.effort.as_deref(), relay)
            {
                super::options::set(sid, options);
            }
        });
}

/// 对话里的 `/compact`：app-server 不认斜杠命令，压缩走 `thread/compact/start`（进度照常经 turn/*、item/* 通知，
/// 回合结束由 `turn/completed` 收）。只认整条消息就是这条命令。
fn is_compact(text: &str) -> bool {
    text.trim() == "/compact"
}

/// `/compact 说明`：`thread/compact/start` 不收说明，带了就拦下（原样发出去 Codex 会当成普通消息）。
fn compact_with_args(text: &str) -> bool {
    text.trim()
        .strip_prefix("/compact")
        .is_some_and(|rest| rest.starts_with(char::is_whitespace))
}

pub(crate) fn prompt(app: tauri::AppHandle, session_id: i64, input: super::adapter::PromptInput) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    let worker_policy = session.worker_policy();
    if worker_policy.is_some() && !crate::delegation::can_deliver(session_id, &session.thread_id) {
        return Err("delegation/locked".into());
    }
    coordination::begin(&session, session_id)?;
    session.refresh.before_turn(&session);
    crate::chat::ensure_journal_for(session_id);
    if input.attachments.is_empty() && compact_with_args(&input.text) {
        return Err("/compact 后面不用加内容".into());
    }
    if let Ok(store) = crate::open_store(&crate::db_path()) {
        input.record_start(&store, session_id, crate::now_ms());
    }
    crate::watch::emit_board_changed(&app, "chat-codex-prompt");
    if !input.is_delegation() && !(input.attachments.is_empty() && is_compact(&input.text)) {
        request_title(&app, session_id, &session, &input.to_plain_text());
    }
    if input.attachments.is_empty() && is_compact(&input.text) {
        let params = json!({"threadId": session.thread_id});
        if let Err(e) = session.peer.request("thread/compact/start", params, Some(RPC_TIMEOUT)) {
            if let Ok(store) = crate::open_store(&crate::db_path()) {
                let _ = store.set_session_status(session_id, meowo_store::SessionStatus::Waiting, crate::now_ms());
            }
            let message = format!("Codex 没能压缩上下文：{e}");
            failure::report(session_id, failure::classify(&e.to_string()), message.clone(), Some(e.to_string()));
            crate::watch::emit_board_changed(&app, "chat-codex-prompt-failed");
            return Err(message);
        }
        return Ok(());
    }
    // 图片附件走 Codex app-server 原生 `localImage` 块，非图片附件并入文本路径。
    let mut image_paths: Vec<String> = Vec::new();
    let mut fallback_paths = Vec::new();
    for path_str in &input.attachments {
        let path = std::path::Path::new(path_str);
        if super::adapter::image_mime(path).is_some() && path.is_file() {
            image_paths.push(path_str.clone());
        } else {
            fallback_paths.push(path_str.as_str());
        }
    }
    let text_body = input.wire_text(fallback_paths);
    // 每回合带上协作模式（计划 / 默认），读这条会话存的选择：新建时选的计划、对话里切过的都算。
    // codex 只在计划模式下给模型提问工具（request_user_input）。
    let mut params = turn_start_params(&session.thread_id, &text_body);
    if let Some(items) = params["input"].as_array_mut() {
        for img in image_paths {
            items.push(json!({"type": "localImage", "path": img}));
        }
    }
    // 消息里用 `$名字` 点到的技能：带上技能条目，codex 才按技能执行（只认 skills/list 报过的）。
    if let (false, None, Ok(skills), Some(items)) = (input.is_delegation(), &worker_policy, session.skills.lock(), params["input"].as_array_mut()) {
        for (name, path) in super::commands::mentioned_skills(&input.text, &skills) {
            items.push(json!({"type": "skill", "name": name, "path": path}));
        }
    }
    let store = crate::open_store(&crate::db_path()).ok();
    let selections: HashMap<String, String> = store
        .as_ref()
        .and_then(|store| store.session_launch_args(session_id).ok().flatten())
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default();
    if let Some(policy) = worker_policy {
        let model = session.worker_model.lock().ok().and_then(|m| m.clone());
        let effort = session.worker_effort.lock().ok().and_then(|e| e.clone());
        if let Some(model) = policy["model"].as_str().or(model.as_deref()) {
            params["model"] = json!(model);
        }
        if let Some(level) = effort.as_deref().filter(|e| !e.is_empty()) {
            params["effort"] = json!(level);
        }
        let fields = worker_turn_permission(&policy, session.sandbox.as_ref(), &session.cwd);
        if let (Some(fields), Some(map)) = (fields.as_object(), params.as_object_mut()) {
            map.extend(fields.clone());
        }
    } else {
        let plan = selections.get("collaboration").map(String::as_str) == Some("plan");
        // 对话里选过的模型、思考档每回合带上（turn/start 的 model、effort），没选过沿用 thread 的。
        let (model, requested) = turn_model(&selections, session.model.as_deref(), session.effort.as_deref());
        let effort = super::options::turn_effort(session_id, model, requested);
        if let Some(model) = selections.get("model") {
            params["model"] = json!(model);
        }
        if let Some(level) = effort.as_deref().filter(|level| selections.contains_key("effort") || Some(*level) != requested) {
            params["effort"] = json!(level);
        }
        if let Some(mode) = collaboration_mode(plan, model, effort.as_deref()) {
            params["collaborationMode"] = mode;
        }
        // 权限档也每回合带上（对话里切过的下一句就生效）：没选（跟 Codex 自己的配置）就不带。
        let options = store
            .as_ref()
            .and_then(|store| store.session_header(session_id).ok())
            .and_then(|header| meowo_agent::resolve(Some(&header.provider)))
            .map(|agent| agent.launch_options())
            .unwrap_or(&[]);
        if let Some(policy) = meowo_agent::acp::codex_permission_policy(options, &selections) {
            let fields = turn_permission(&policy, session.sandbox.as_ref());
            if let (Some(fields), Some(map)) = (fields.as_object(), params.as_object_mut()) {
                map.extend(fields.clone());
            }
        }
    }
    if input.is_delegation() {
        session.journal.lock().map_err(|e| e.to_string())?.expect_delivery(true);
    }
    let reply = match session.peer.request("turn/start", params, Some(RPC_TIMEOUT)) {
        Ok(reply) => reply,
        Err(e) => {
            if input.is_delegation() {
                if let Ok(mut journal) = session.journal.lock() {
                    journal.expect_delivery(false);
                }
            }
            // 回合没起来：状态写回等待，不让会话行一直停在运行中。
            if let Ok(store) = crate::open_store(&crate::db_path()) {
                let _ = store.set_session_status(
                    session_id,
                    meowo_store::SessionStatus::Waiting,
                    crate::now_ms(),
                );
            }
            let message = format!("Codex 没接下这句话：{e}");
            failure::report(session_id, failure::classify(&e.to_string()), message.clone(), Some(e.to_string()));
            crate::watch::emit_board_changed(&app, "chat-codex-prompt-failed");
            return Err(message);
        }
    };
    if let Some(turn) = reply["turn"]["id"].as_str() {
        if input.context.is_some() {
            super::handoff_context::recorded(session_id, &session.thread_id);
        }
        if let Ok(mut t) = session.turn_id.lock() {
            *t = Some(turn.to_string());
        }
    }
    Ok(())
}

/// 撤回上一轮（Codex app-server 原生 `thread/rollback`，`numTurns: 1`）。
pub(crate) fn undo_turn(app: tauri::AppHandle, session_id: i64) -> Result<(), String> {
    if is_worker(session_id) { return Err("delegation/active".into()); }
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    let params = json!({"threadId": session.thread_id, "numTurns": 1});
    session
        .peer
        .request("thread/rollback", params, Some(RPC_TIMEOUT))
        .map_err(|e| format!("Codex 撤回上一轮失败：{e}"))?;
    crate::journal::put_now(
        &app,
        session_id,
        format!("codex:undo-{}", crate::now_ms()),
        None,
        meowo_protocol::journal::JournalBody::Status {
            text: "已撤回上一轮对话".into(),
            label: Some("撤回".into()),
            presentation: "notice".into(),
        },
    );
    Ok(())
}

fn delegated_policy_matches(expected: &Value, opened: &Value, parsed: &OpenedThread) -> bool {
    let expected_tier = meowo_agent::plugins::codex::telemetry::permission_tier(
        expected["approvalPolicy"].as_str(),
        expected["sandbox"].as_str(),
        expected["approvalsReviewer"].as_str(),
    );
    if parsed.permission != expected_tier || opened["approvalPolicy"] != expected["approvalPolicy"] {
        return false;
    }
    match expected.get("approvalsReviewer").and_then(Value::as_str) {
        Some("auto_review") => matches!(
            opened["approvalsReviewer"].as_str(),
            Some("auto_review" | "guardian_subagent")
        ),
        Some(reviewer) => opened["approvalsReviewer"].as_str() == Some(reviewer),
        None => true,
    }
}

fn worker_turn_permission(policy: &Value, launch_sandbox: Option<&Value>, cwd: &str) -> Value {
    let mut fields = turn_permission(policy, launch_sandbox);
    // 执行者以只读启动后若被用户手动切换到可写档，必须显式带上 workspaceWrite，
    // 否则 turn/start 会继续沿用旧的只读沙箱。
    if policy["sandbox"] == "workspace-write" && fields.get("sandboxPolicy").is_none() {
        fields["sandboxPolicy"] = json!({
            "type": "workspaceWrite",
            "writableRoots": [cwd],
            "networkAccess": false,
        });
    }
    fields
}

/// 权限档换成 `turn/start` 的字段：`approvalPolicy`、`approvalsReviewer` 原样带；沙箱写成对象形式的
/// `sandboxPolicy`。只读、完全访问有固定写法；可写工作区要带可写目录等细节，用 thread 打开时 codex 报的那份，
/// 报的不是可写工作区就不带（沿用 thread 当前的沙箱）。
fn turn_permission(policy: &Value, launch_sandbox: Option<&Value>) -> Value {
    let mut out = serde_json::Map::new();
    for key in ["approvalPolicy", "approvalsReviewer"] {
        if let Some(v) = policy.get(key).filter(|v| !v.is_null()) {
            out.insert(key.into(), v.clone());
        }
    }
    let sandbox = match policy["sandbox"].as_str() {
        Some("read-only") => Some(json!({"type": "readOnly"})),
        Some("danger-full-access") => Some(json!({"type": "dangerFullAccess"})),
        Some("workspace-write") => launch_sandbox.filter(|s| s["type"] == "workspaceWrite").cloned(),
        _ => None,
    };
    if let Some(sandbox) = sandbox {
        out.insert("sandboxPolicy".into(), sandbox);
    }
    Value::Object(out)
}

/// 这一回合用的模型、思考档：对话里选过的优先，否则 thread 打开时报的。
fn turn_model<'a>(
    selections: &'a HashMap<String, String>,
    thread_model: Option<&'a str>,
    thread_effort: Option<&'a str>,
) -> (Option<&'a str>, Option<&'a str>) {
    (
        selections.get("model").map(String::as_str).or(thread_model),
        selections.get("effort").map(String::as_str).or(thread_effort),
    )
}

/// `turn/start` 的 `collaborationMode`。codex 要求带模型；不知道 thread 的模型时不带（按 thread 原来的模式走）。
fn collaboration_mode(plan: bool, model: Option<&str>, effort: Option<&str>) -> Option<Value> {
    let model = model?;
    Some(json!({
        "mode": if plan { "plan" } else { "default" },
        "settings": {"model": model, "reasoning_effort": effort, "developer_instructions": null},
    }))
}

pub(crate) fn turn_start_params(thread_id: &str, text: &str) -> Value {
    json!({
        "threadId": thread_id,
        "input": [{"type": "text", "text": text, "text_elements": []}],
    })
}

/// 中断当前回合（`turn/interrupt`），挂着的卡一并撤掉；codex 随后发 `turn/completed`（interrupted）。
pub(crate) fn cancel(session_id: i64) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    let turn = session.turn_id.lock().ok().and_then(|t| t.clone());
    coordination::cancel(&session);
    session.open_requests.cancel_all(&session.broker, false);
    let Some(turn) = turn else {
        return Ok(()); // 没有在跑的回合
    };
    session
        .peer
        .request(
            "turn/interrupt",
            json!({"threadId": session.thread_id, "turnId": turn}),
            Some(RPC_TIMEOUT),
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// 结束 app-server（连同它起的命令子进程）。会话行由 Closed 收尾；之后可 [`reopen`] 回到对话，
/// 或在终端里 `codex resume <id>`。
pub(crate) fn stop(session_id: i64) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    session.stopping.store(true, Ordering::SeqCst);
    let mut child = session.child.lock().map_err(|_| "Codex 进程锁失效")?;
    crate::proc::kill_descendants(child.id());
    child.kill().map_err(|e| e.to_string())?;
    let _ = child.wait();
    Ok(())
}

/// 接卡的反向请求种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ask {
    /// 命令、改文件审批。
    Approval,
    /// `item/tool/requestUserInput`。
    Question,
    /// MCP 工具调用审批（`mcpServer/elicitation/request` 里 `_meta.codex_approval_kind == mcp_tool_call`）。
    McpTool,
}

fn ask_kind(method: &str, params: &Value) -> Option<Ask> {
    match method {
        COMMAND_APPROVAL | FILE_CHANGE_APPROVAL => Some(Ask::Approval),
        USER_INPUT => Some(Ask::Question),
        // 没绑定 thread 的不出卡（同 Orca：认不出归属的请求回 decline）。
        MCP_ELICITATION
            if is_mcp_tool_approval(params) && params["threadId"].as_str().is_some() =>
        {
            Some(Ask::McpTool)
        }
        _ => None,
    }
}

fn on_incoming(app: &tauri::AppHandle, sid: i64, peer: &OnceLock<Arc<Peer>>, msg: Incoming) {
    match msg {
        Incoming::Notification { method, params } => {
            if get(sid).is_some_and(|s| peer.get().is_some_and(|p| Arc::ptr_eq(&s.peer, p))) {
                on_notification(app, sid, &method, &params);
            }
        }
        Incoming::Request { id, method, params } => {
            let Some(peer) = peer.get().cloned() else {
                return;
            };
            if method == "item/tool/call" {
                if let Some(session) = get(sid).filter(|s| s.is_worker() && Arc::ptr_eq(&s.peer, &peer)) {
                    let reply = crate::delegation::tool_call(app, sid, &session.thread_id, &params);
                    let _ = peer.respond(id, Ok(reply));
                    return;
                }
                if let Some(session) = get(sid).filter(|s| s.coordination.is_some() && Arc::ptr_eq(&s.peer,&peer)) {
                    coordination::request(session,sid,id,params);
                    return;
                }
            }
            let Some(kind) = ask_kind(&method, &params) else {
                let _ = match safe_reply(&method) {
                    Ok(result) => peer.respond(id, Ok(result)),
                    Err(message) => peer.respond(id, Err((-32001, message))),
                };
                return;
            };
            // 等人作答可能很久，不能占着读线程。
            let Some(session) = get(sid).filter(|session| Arc::ptr_eq(&session.peer, &peer)) else { return };
            let Some(key) = session.open_requests.reserve(None) else { return };
            let _ = std::thread::Builder::new()
                .name("codex-chat-request".into())
                .spawn(move || {
                    let reply = match kind {
                        Ask::Approval => Ok(json!({"decision": ask_permission(&session, &key, sid, &method, &params)})),
                        Ask::Question => ask_question(&session, &key, sid, &params),
                        Ask::McpTool => Ok(ask_mcp_tool(&session, &key, sid, &params)),
                    };
                    session.open_requests.release(&key);
                    let _ = peer.respond(id, reply.map_err(|e| (-32001, e)));
                });
        }
        Incoming::Closed => {
            let removed = sessions().lock().ok().and_then(|mut sessions| {
                let current = sessions.get(&sid)?;
                if !Arc::ptr_eq(&current.peer, peer.get()?) {
                    return None;
                }
                sessions.remove(&sid)
            });
            if removed.is_none() {
                return;
            }
            super::commands::forget(sid);
            super::options::forget(sid);
            let mut confirmed = false;
            if let Some(session) = removed {
                confirmed = !session.is_worker();
                if let Some(token) = &session.mcp_token {
                    session.broker.revoke_chat_token(token);
                }
                session.open_requests.cancel_all(&session.broker, true);
                // 日志里还开着的条目和回合按中断收尾，重开后不会一直转圈。
                let outs = session.journal.lock().map(|mut j| j.on_stopped(crate::now_ms())).unwrap_or_default();
                write_journal(app, sid, outs);
                if let Ok(mut child) = session.child.lock() {
                    crate::proc::kill_descendants(child.id());
                    let _ = child.kill();
                    confirmed |= child.wait().is_ok();
                }
                if !session.stopping.load(Ordering::SeqCst) {
                    // 不是用户结束的：带上 stderr 末尾，让人看得到 codex 为什么退出。
                    let tail = session.stderr.text(true);
                    failure::report(
                        sid,
                        failure::classify(&tail),
                        "Codex 进程意外退出，可以点「恢复」重新打开这条对话",
                        Some(tail),
                    );
                }
            }
            if confirmed {
                if let Ok(store) = crate::open_store(&crate::db_path()) {
                    let _ = store.end_session(sid, crate::now_ms());
                }
            }
            super::adapter::unbind(sid, super::adapter::Kind::Codex);
            crate::delegation::closed(app, sid);
            crate::watch::emit_board_changed(app, "chat-codex-closed");
        }
    }
}

fn write_journal(app: &tauri::AppHandle, sid: i64, outs: Vec<super::codex_journal::Out>) {
    crate::journal::write_outs(app, sid, outs);
}

fn on_notification(app: &tauri::AppHandle, sid: i64, method: &str, params: &Value) {
    let Some(session) = get(sid) else { return };
    // 起标题的临时 thread：收它的回复，回合结束交给等着的人，不进主时间线。
    if on_title_thread(&session, method, params) {
        return;
    }
    // 子代理的子线程也走同一个 app-server，它的回合和条目通知带的是子线程的 threadId。只认主线程的：
    // 子线程的 turn/completed 进来会把主线程的回合提前收掉，条目会混进主时间线（实测：派子代理那条
    // 丢了，子代理的命令和回复出现在主对话里）。子线程的内容在展开子任务块时从它自己的 rollout 读。
    // 取自 Orca codex-structured-journal-translation-turns.ts（MIT）：回合生命周期只认 primaryThreadId。
    if is_foreign_thread(params, &session.thread_id) {
        children::observe(&session, method, params);
        return;
    }
    session.refresh.observe(method, params);
    // 旧回合重复或迟到的停止通知，不能收掉新回合或在交接行后补一条中断。
    if method == "turn/completed" && params["turn"]["id"].as_str().is_some_and(|id| {
        !session.turn_id.lock().is_ok_and(|t| t.as_deref() == Some(id))
    }) {
        return;
    }
    // 先写日志（界面订阅它），再做原来的回合状态。
    terminals::journal_notification(&session, sid, method, params);
    match method {
        "turn/started" => {
            if let (Some(turn), Ok(mut t)) = (params["turn"]["id"].as_str(), session.turn_id.lock())
            {
                *t = Some(turn.to_string());
                crate::delegation::turn_started(app, sid, turn);
            }
            if let Ok(mut r) = session.reply.lock() {
                *r = None;
            }
        }
        "item/started" if params["item"]["type"] == "fileChange" => {
            if let (Some(id), Ok(mut changes)) =
                (params["item"]["id"].as_str(), session.file_changes.lock())
            {
                changes.insert(id.to_string(), params["item"]["changes"].clone());
            }
        }
        "item/completed" if params["item"]["type"] == "fileChange" => {
            if let (Some(id), Ok(mut changes)) =
                (params["item"]["id"].as_str(), session.file_changes.lock())
            {
                changes.remove(id);
            }
            if let Some(claim) = meowo_reporter::lead_provider::codex_chat_claim(
                &session.cwd, &session.thread_id, params,
            ) {
                tauri::async_runtime::spawn_blocking(claim);
            }
        }
        "item/completed" if params["item"]["type"] == "agentMessage" => {
            if let (Some(text), Ok(mut r)) = (params["item"]["text"].as_str(), session.reply.lock())
            {
                *r = Some(text.to_string());
            }
        }
        // 技能装了、删了：重新读目录。
        "skills/changed" => refresh_skills(sid, true),
        // 会重试的错误只是过程（codex 自己会再连），不打扰；不重试的才是这一轮的失败。
        "error" if params["willRetry"] != true => {
            let (kind, message, detail) = turn_failure(&params["error"]);
            failure::report(sid, kind, message, detail);
            crate::watch::emit_board_changed(app, "chat-codex-error");
        }
        "turn/completed" => {
            if let Ok(mut t) = session.turn_id.lock() {
                *t = None;
            }
            if let Ok(mut changes) = session.file_changes.lock() {
                changes.clear();
            }
            let reply = session.reply.lock().ok().and_then(|mut r| r.take());
            if params["turn"]["status"] == "failed" {
                let (kind, message, detail) = turn_failure(&params["turn"]["error"]);
                failure::report(sid, kind, message, detail);
            }
            if let Ok(store) = crate::open_store(&crate::db_path()) {
                let text = reply.as_deref().filter(|t| !t.trim().is_empty());
                let _ = store.finish_turn(sid, text, crate::now_ms());
            }
            crate::watch::emit_board_changed(app, "chat-codex-turn-done");
            crate::delegation::completed(app, sid, params["turn"]["id"].as_str(), params["turn"]["status"] == "failed");
        }
        _ => {}
    }
}

/// 起标题用的系统提示词，取自 Codex 自己终端界面起标题用的那段（codex 程序内 `tui/src/app/thread_title.rs`），
/// 字数上限按侧栏能放下的定。
const TITLE_INSTRUCTIONS: &str = "Generate a concise, single-line task title of at most 40 characters and under five words where possible. Start with an imperative verb. Capitalize only the first word unless the user's language, proper nouns, acronyms, or code terms require otherwise. Preserve ticket references exactly. Write in the user's language. Do not use quotes, markdown, or trailing punctuation. Do not answer the request.";

/// 请 Codex 给会话起标题。Codex 只在自己的终端界面里起（第一句后用上面那段提示词另跑一次模型），
/// `codex app-server` 不起，对话窗里的 Codex 会话标题一直是首句（2026-12-08 实测 4 个全是）。这里照它的做法：
/// 在同一个 app-server 上开一个临时 thread（`ephemeral`，不落盘、不进 thread 列表，实测），系统提示词换成
/// 起标题那段、只读、不审批、思考档 low，把这一句发过去，拿回复当标题，再 `thread/name/set` 写回主 thread
/// （Codex 自己的会话列表、`codex resume` 也显示它）。会用掉这个账号一点额度，同终端里 Codex 起标题。
/// 每个进程只成功起一次；失败（额度用完、超时、模型想用工具）下一句再试，最多失败三次（见 [`super::title::MAX_FAILURES`]）。
fn request_title(app: &tauri::AppHandle, sid: i64, session: &Arc<CodexSession>, text: &str) {
    if !session.titled.begin() {
        return;
    }
    let stored = session.carries_history.then(|| super::title::stored(sid)).flatten();
    let Some(description) = super::title::description(stored.as_deref(), text) else {
        session.titled.skip();
        return;
    };
    let (app, worker) = (app.clone(), session.clone());
    let spawned = std::thread::Builder::new()
        .name("codex-chat-title".into())
        .spawn(move || match generate_title(&worker, &description) {
            Some(title) => {
                super::title::adopt(&app, sid, &title);
                // 用户在等标题的这几秒里改了名，库里没采用，Codex 那边也不写，免得两边名字不一样。
                if super::title::stored(sid).as_deref() != Some(title.as_str()) {
                    return;
                }
                let named = json!({"threadId": worker.thread_id, "name": title});
                if let Err(e) = worker.peer.request("thread/name/set", named, Some(RPC_TIMEOUT)) {
                    eprintln!("[codex] 会话 {sid} 标题写回 Codex 失败：{e}");
                }
            }
            None => worker.titled.failed(),
        });
    if spawned.is_err() {
        session.titled.failed();
    }
}

/// 临时 thread 跑一轮，回它的回复。
///
/// 起标题只要一句话，不该碰任何工具，而这句话可能是用户贴来的网页、日志：线程放在一个空的临时目录里
/// （读不到项目文件，也不加载项目的 AGENTS.md、`.codex/config.toml`），关掉插件、联网搜索、各类工具和这家配的
/// 全部 MCP 服务；模型仍要动用工具时当场中断、放弃这次标题。读不到 MCP 清单就不起（关不掉的工具宁可不开线程）。
fn generate_title(session: &CodexSession, description: &str) -> Option<String> {
    let cwd = title_cwd()?;
    let cwd = cwd.to_string_lossy().into_owned();
    let config = session.peer.request("config/read", json!({"cwd": cwd}), Some(RPC_TIMEOUT)).ok()?;
    let mcp_off = mcp_servers_off(&config)?;
    let opened = session
        .peer
        .request("thread/start", title_thread_params(&cwd, session.model.as_deref(), mcp_off), Some(RPC_TIMEOUT))
        .ok()?;
    let thread = opened["thread"]["id"].as_str()?.to_string();
    let (done, rx) = std::sync::mpsc::channel();
    session.title_threads.lock().ok()?.insert(thread.clone(), TitleWait { text: None, done });
    let mut turn = turn_start_params(&thread, description);
    turn["effort"] = json!("low");
    let outcome = match session.peer.request("turn/start", turn, Some(RPC_TIMEOUT)) {
        Ok(_) => rx.recv_timeout(super::title::TIMEOUT).ok(),
        Err(_) => None,
    };
    if let Ok(mut waits) = session.title_threads.lock() {
        waits.remove(&thread);
    }
    match outcome? {
        TitleOutcome::Done(text) => super::title::clean(&text?),
        TitleOutcome::UsedTool { turn } => {
            if let Some(turn) = turn {
                let _ = session.peer.request(
                    "turn/interrupt",
                    json!({"threadId": thread, "turnId": turn}),
                    Some(RPC_TIMEOUT),
                );
            }
            None
        }
    }
}

/// 起标题线程的工作目录：系统临时目录下一个空目录。万一里面有了东西（别的程序写进来），换一个新的空目录。
fn title_cwd() -> Option<std::path::PathBuf> {
    let base = std::env::temp_dir().join("meowo-title-empty");
    let is_empty = |dir: &std::path::Path| std::fs::read_dir(dir).is_ok_and(|mut d| d.next().is_none());
    if std::fs::create_dir_all(&base).is_ok() && is_empty(&base) {
        return Some(base);
    }
    let fresh = std::env::temp_dir().join(format!("meowo-title-empty-{}-{}", std::process::id(), crate::now_ms()));
    std::fs::create_dir_all(&fresh).ok()?;
    Some(fresh)
}

/// 起标题线程要关掉的工具：插件、联网搜索、命令、图片、浏览器、子代理、记忆这些开关。
const TITLE_FEATURES_OFF: &[&str] = &[
    "plugins",
    "hooks",
    "shell_tool",
    "unified_exec",
    "view_image",
    "image_generation",
    "apps",
    "browser_use",
    "in_app_browser",
    "computer_use",
    "multi_agent",
    "memories",
];

/// `config/read` 的应答里列出的每个 MCP 服务都写一条 `enabled = false`。名字不像正常的服务名、或者某个服务
/// 由线程配置管不到的托管层打开（关不掉）时返回 None：这种情况不开线程。
fn mcp_servers_off(config: &Value) -> Option<serde_json::Map<String, Value>> {
    const LAYERS_OVER_THREAD: &[&str] = &["legacyManagedConfigTomlFromFile", "legacyManagedConfigTomlFromMdm"];
    let servers = match &config["config"]["mcp_servers"] {
        Value::Null => serde_json::Map::new(),
        Value::Object(map) => map.clone(),
        _ => return None,
    };
    let mut off = serde_json::Map::new();
    for name in servers.keys() {
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            return None;
        }
        let layer = config["origins"][format!("mcp_servers.{name}.enabled")]["name"]["type"].as_str();
        if layer.is_some_and(|l| LAYERS_OVER_THREAD.contains(&l)) {
            return None;
        }
        off.insert(format!("mcp_servers.{name}.enabled"), json!(false));
    }
    Some(off)
}

/// 起标题的临时 thread 参数。`mcp_off` 是 [`mcp_servers_off`] 的结果。
pub(crate) fn title_thread_params(cwd: &str, model: Option<&str>, mcp_off: serde_json::Map<String, Value>) -> Value {
    let mut config = mcp_off;
    for feature in TITLE_FEATURES_OFF {
        config.insert(format!("features.{feature}"), json!(false));
    }
    config.insert("web_search".into(), json!("disabled"));
    let mut params = json!({
        "cwd": cwd,
        "ephemeral": true,
        "baseInstructions": TITLE_INSTRUCTIONS,
        "approvalPolicy": "never",
        "sandbox": "read-only",
        "config": config,
    });
    if let Some(model) = model {
        params["model"] = json!(model);
    }
    params
}

/// 起标题线程里出现的条目是不是工具调用。只认得出的几种「说话」条目放行，其余（命令、改文件、MCP、搜索、
/// 看图、子代理……以及以后新加的种类）都算工具。
fn is_tool_item(item: &Value) -> bool {
    !matches!(item["type"].as_str(), Some("agentMessage" | "reasoning" | "userMessage"))
}

/// 这条通知属于起标题的临时 thread 就收下（回复攒起来，回合结束交出去）并返回 true。
fn on_title_thread(session: &CodexSession, method: &str, params: &Value) -> bool {
    let Some(thread) = params["threadId"].as_str() else { return false };
    let Ok(mut waits) = session.title_threads.lock() else { return false };
    let Some(wait) = waits.get_mut(thread) else { return false };
    match method {
        "item/started" | "item/completed" if is_tool_item(&params["item"]) => {
            let turn = params["turnId"].as_str().map(str::to_string);
            let _ = wait.done.send(TitleOutcome::UsedTool { turn });
        }
        "item/completed" if params["item"]["type"] == "agentMessage" => {
            wait.text = params["item"]["text"].as_str().map(str::to_string);
        }
        "turn/completed" => {
            let ok = params["turn"]["status"] != "failed";
            let _ = wait.done.send(TitleOutcome::Done(wait.text.take().filter(|_| ok)));
        }
        _ => {}
    }
    true
}

/// 通知带的 threadId 不是这条会话的主线程（子代理的子线程）。不带 threadId 的（技能变更、账号类）不算。
pub(crate) fn is_foreign_thread(params: &Value, main: &str) -> bool {
    params["threadId"].as_str().is_some_and(|t| t != main)
}

/// `codexErrorInfo`：新版是字符串，有的版本是单键对象（`{"httpConnectionFailed":{"httpStatusCode":401}}`）。
fn error_info(error: &Value) -> Option<(String, Option<i64>)> {
    let info = &error["codexErrorInfo"];
    if let Some(s) = info.as_str().filter(|s| !s.is_empty()) {
        return Some((s.to_string(), None));
    }
    let (variant, fields) = info.as_object()?.iter().next()?;
    Some((variant.clone(), fields["httpStatusCode"].as_i64()))
}

/// 回合失败（`error` 通知、`turn/completed` 的 failed）→ 失败提示。只有协议的 unauthorized、或 HTTP 类
/// 错误带 401 才算未登录（同 Orca codex-authentication-failure.ts）；额度、限流、过载、模型不可用归服务商。
pub(crate) fn turn_failure(error: &Value) -> (Kind, String, Option<String>) {
    const HTTP_KINDS: [&str; 4] = [
        "httpConnectionFailed",
        "responseStreamConnectionFailed",
        "responseStreamDisconnected",
        "responseTooManyFailedAttempts",
    ];
    const PROVIDER_KINDS: [&str; 7] = [
        "usageLimitExceeded",
        "rateLimitExceeded",
        "serverOverloaded",
        "modelNotFound",
        "sessionBudgetExceeded",
        "flexUnavailable",
        "policyCapacityUnavailable",
    ];
    let message = error["message"]
        .as_str()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .unwrap_or("Codex 没给出原因");
    let additional = error["additionalDetails"]
        .as_str()
        .map(str::trim)
        .filter(|d| !d.is_empty() && *d != message);
    let detail = Some(match additional {
        Some(more) => format!("{message}\n{more}"),
        None => message.to_string(),
    });
    let kind = match error_info(error) {
        Some((variant, _)) if variant == "unauthorized" => Kind::Auth,
        Some((variant, Some(401))) if HTTP_KINDS.contains(&variant.as_str()) => Kind::Auth,
        Some((variant, _)) if PROVIDER_KINDS.contains(&variant.as_str()) => Kind::Provider,
        _ => Kind::Other,
    };
    (kind, format!("Codex 这一轮失败：{message}"), detail)
}

/// 不接卡的反向请求怎么答（同 Orca `disposeCodexServerRequest`）：都给不放行的安全答复，不让 codex 干等。
pub(crate) fn safe_reply(method: &str) -> Result<Value, String> {
    match method {
        MCP_ELICITATION => Ok(json!({"action": "decline", "content": null, "_meta": null})),
        "item/permissions/requestApproval" => {
            Ok(json!({"permissions": {}, "scope": "turn", "strictAutoReview": true}))
        }
        "item/tool/call" => Ok(json!({"contentItems": [], "success": false})),
        "applyPatchApproval" | "execCommandApproval" => Ok(json!({"decision": "abort"})),
        _ => Err(format!("Meowo 不支持 {method}")),
    }
}

fn ask_permission(session: &CodexSession, key: &str, sid: i64, method: &str, params: &Value) -> &'static str {
    let changes = params["itemId"]
        .as_str()
        .and_then(|id| session.file_changes.lock().ok()?.get(id).cloned());
    let card = approval_request(sid, method, params, changes.as_ref());
    let offered = offered_decisions(params);
    decision_for(&session.hold(key, &card), &offered)
}

/// 审批的四种决定（Orca `CODEX_APPROVAL_DECISIONS`）。
const DECISIONS: [&str; 4] = ["accept", "acceptForSession", "decline", "cancel"];

/// codex 这次给了哪些决定（`availableDecisions`，0.136 起命令审批带）；没给时四种都可以。
pub(crate) fn offered_decisions(params: &Value) -> Vec<&'static str> {
    let offered: Vec<&'static str> = params["availableDecisions"]
        .as_array()
        .map(|list| {
            DECISIONS
                .iter()
                .copied()
                .filter(|d| list.iter().any(|v| v.as_str() == Some(d)))
                .collect()
        })
        .unwrap_or_default();
    if offered.is_empty() {
        DECISIONS.to_vec()
    } else {
        offered
    }
}

/// 卡片上的按钮按 codex 给的决定裁剪：允许一次 = accept、本会话内允许 = acceptForSession、拒绝 = decline。
/// codex 只给 cancel 不给 decline 时（0.169 实测 Windows 命令审批就是 accept / 执行策略 / cancel），
/// 拒绝钮照样出，回 cancel：拒绝这条命令并停下这一回合（Orca 的 Stop）。
fn card_buttons(offered: &[&str]) -> Vec<&'static str> {
    let mut buttons: Vec<&'static str> = ["accept", "acceptForSession"]
        .into_iter()
        .filter(|d| offered.contains(d))
        .collect();
    if offered.contains(&"decline") || offered.contains(&"cancel") {
        buttons.push("decline");
    }
    buttons
}

/// shell 外壳严格解包：只认 `bash/sh/zsh -c|-lc '<整段单引号>'` 与 `pwsh/powershell [-NoProfile…]
/// -Command "<整段>"`（或单引号），其余原样返回（同 Orca codex-command-exact-display.ts 的严格做法：
/// 解得开才剥，解不开不猜）。
pub(crate) fn unwrap_shell(command: &str) -> String {
    posix_inner(command)
        .or_else(|| powershell_inner(command))
        .filter(|inner| !inner.trim().is_empty())
        .unwrap_or_else(|| command.to_string())
}

/// 命令开头的可执行文件：双引号包起来的整段，或到第一个空白为止。返回 (程序, 余下)。
fn split_program(command: &str) -> Option<(&str, &str)> {
    if let Some(rest) = command.strip_prefix('"') {
        let end = rest.find('"')?;
        Some((&rest[..end], &rest[end + 1..]))
    } else {
        let end = command.find(char::is_whitespace)?;
        Some((&command[..end], &command[end..]))
    }
}

fn program_name(program: &str) -> String {
    let base = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let lower = base.to_ascii_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
}

fn posix_inner(command: &str) -> Option<String> {
    let (program, rest) = split_program(command)?;
    // 路径只认 Unix 绝对路径（同 Orca 的 WRAPPER_PREFIX），带引号或 Windows 路径的不解。
    if command.starts_with('"') || (program.contains('/') && !program.starts_with('/')) || program.contains('\\') {
        return None;
    }
    if !matches!(program_name(program).as_str(), "bash" | "sh" | "zsh") {
        return None;
    }
    let rest = rest
        .strip_prefix(" -lc ")
        .or_else(|| rest.strip_prefix(" -c "))?;
    single_quoted_word(rest)
}

/// 整段是一个 POSIX 单引号词：`'…'` 若干段，段间只能用 `\'` 连接。
fn single_quoted_word(text: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = text;
    loop {
        let body = rest.strip_prefix('\'')?;
        let end = body.find('\'')?;
        out.push_str(&body[..end]);
        rest = &body[end + 1..];
        if rest.is_empty() {
            return Some(out);
        }
        rest = rest.strip_prefix("\\'")?;
        out.push('\'');
    }
}

fn powershell_inner(command: &str) -> Option<String> {
    let (program, mut rest) = split_program(command)?;
    if !matches!(program_name(program).as_str(), "pwsh" | "powershell") {
        return None;
    }
    loop {
        rest = rest.strip_prefix(' ')?;
        let (word, after) = rest.split_at(rest.find(' ').unwrap_or(rest.len()));
        match word.to_ascii_lowercase().as_str() {
            "-noprofile" | "-nologo" | "-noninteractive" => rest = after,
            "-command" | "-c" => {
                rest = after.strip_prefix(' ')?;
                break;
            }
            _ => return None,
        }
    }
    if rest.len() >= 2 && rest.starts_with('"') && rest.ends_with('"') {
        let inner = &rest[1..rest.len() - 1];
        // 里面再有双引号就分不清是不是一整段，不解。
        return (!inner.contains('"')).then(|| inner.to_string());
    }
    if rest.len() >= 2 && rest.starts_with('\'') && rest.ends_with('\'') {
        let inner = &rest[1..rest.len() - 1];
        // PowerShell 单引号里 '' 是一个 '；落单的 ' 说明不是一整段。
        if inner.replace("''", "").contains('\'') {
            return None;
        }
        return Some(inner.replace("''", "'"));
    }
    None
}

/// 改文件卡的改动清单（`FileUpdateChange[]`）只留卡片要显示的：路径、种类、移到哪、diff。
fn change_list(changes: Option<&Value>) -> Value {
    let list = changes
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|c| {
                    let path = c["path"].as_str()?;
                    Some(json!({
                        "path": path,
                        "kind": c["kind"]["type"],
                        "movePath": c["kind"]["move_path"],
                        "diff": c["diff"],
                    }))
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Value::Array(list)
}

/// 「本会话内允许」按钮：前端按 `destination: session` 出按钮，选了回 AllowWithPermissions。
fn session_suggestion(offered: &[&str]) -> Vec<Value> {
    if offered.contains(&"acceptForSession") {
        vec![json!({"destination": "session"})]
    } else {
        Vec::new()
    }
}

/// 审批卡只摆 codex 给的事实：命令（剥掉 shell 外壳）、工作目录、说明；改文件的改动清单与 diff、
/// 要写入的根目录。`availableDecisions` 写进参数供卡片裁剪按钮（卡片不把它当参数显示）。
pub(crate) fn approval_request(
    sid: i64,
    method: &str,
    params: &Value,
    changes: Option<&Value>,
) -> ApprovalRequest {
    let raw = params["command"].as_str().map(str::to_string).or_else(|| {
        params["command"].as_array().map(|parts| {
            parts
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" ")
        })
    });
    let reason = params["reason"]
        .as_str()
        .filter(|r| !r.trim().is_empty())
        .map(str::to_string);
    let offered = offered_decisions(params);
    let buttons = card_buttons(&offered);
    let (tool_name, input) = if method == COMMAND_APPROVAL {
        let mut input = json!({
            "command": raw.as_deref().map(unwrap_shell).unwrap_or_default(),
            "availableDecisions": buttons,
        });
        if let Some(cwd) = params["cwd"].as_str().filter(|c| !c.is_empty()) {
            input["cwd"] = json!(cwd);
        }
        ("shell", input)
    } else {
        let mut input = json!({"changes": change_list(changes), "availableDecisions": buttons});
        if let Some(root) = params["grantRoot"].as_str().filter(|r| !r.is_empty()) {
            input["grantRoot"] = json!(root);
        }
        ("apply_patch", input)
    };
    ApprovalRequest {
        session_id: sid,
        request_id: format!(
            "{}{sid}-{}-{}",
            super::REQUEST_PREFIX,
            params["approvalId"]
                .as_str()
                .or(params["itemId"].as_str())
                .unwrap_or_default(),
            crate::now_ms()
        ),
        provider: "codex".into(),
        tool_name: tool_name.into(),
        description: reason,
        input: serde_json::to_string_pretty(&input).unwrap_or_else(|_| "{}".into()),
        permission_suggestions: session_suggestion(&offered),
        pre_tool_use: false,
    }
}

/// 审批卡的决定 → codex 的 decision，只回 codex 给过的。「本会话内允许」= 本会话内同类不再问；
/// 没人答、被撤回 = cancel（中断回合，不替用户放行）。
pub(crate) fn decision_for(decision: &ApprovalDecision, offered: &[&str]) -> &'static str {
    let want = match decision {
        ApprovalDecision::Allow | ApprovalDecision::Answer(_) => "accept",
        ApprovalDecision::AllowWithPermissions(_) => "acceptForSession",
        ApprovalDecision::Deny | ApprovalDecision::DenyWith(_) => "decline",
        ApprovalDecision::Pass => "cancel",
    };
    if offered.contains(&want) {
        want
    } else {
        "cancel"
    }
}

// ---- 提问（item/tool/requestUserInput） ----

/// 问题卡：和 Claude 的 AskUserQuestion 同一个形状（`chat-q-` 前缀、`questions[]`），前端出同一张表单。
/// 返回卡片与「问句 → 问题 id」的对照（表单按问句回答案，codex 要按 id）。
pub(crate) fn question_request(sid: i64, params: &Value) -> Option<(ApprovalRequest, Vec<(String, String)>)> {
    let mut ids = Vec::new();
    let mut questions = Vec::new();
    for q in params["questions"].as_array()? {
        let Some(id) = q["id"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let header = q["header"].as_str().unwrap_or_default();
        let Some(text) = q["question"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .or(Some(header).filter(|s| !s.trim().is_empty()))
        else {
            continue;
        };
        // 表单按问句做键，同一句问两次要区分开。
        let mut key = text.to_string();
        let mut n = 2;
        while ids.iter().any(|(k, _): &(String, String)| k == &key) {
            key = format!("{text}（{n}）");
            n += 1;
        }
        let options: Vec<Value> = q["options"]
            .as_array()
            .map(|opts| {
                opts.iter()
                    .filter_map(|o| {
                        let label = o["label"].as_str()?;
                        Some(json!({"label": label, "description": o["description"].as_str().unwrap_or_default()}))
                    })
                    .collect()
            })
            .unwrap_or_default();
        questions.push(json!({
            "question": key,
            "header": header,
            "options": options,
            "multiSelect": false,
        }));
        ids.push((key, id.to_string()));
    }
    if questions.is_empty() {
        return None;
    }
    let card = ApprovalRequest {
        session_id: sid,
        // 不带 ACP 前缀：按 codex 插件的提问能力出表单（同 Claude 宿主的 chat-q-）。
        request_id: format!(
            "chat-q-{sid}-{}-{}",
            params["itemId"].as_str().unwrap_or_default(),
            crate::now_ms()
        ),
        provider: "codex".into(),
        tool_name: "AskUserQuestion".into(),
        description: None,
        input: serde_json::to_string_pretty(&json!({"questions": questions}))
            .unwrap_or_else(|_| "{}".into()),
        permission_suggestions: Vec::new(),
        pre_tool_use: true,
    };
    Some((card, ids))
}

/// 表单答案（问句 → 答案）→ codex 的 `{answers: {<问题 id>: {answers: [答案]}}}`
/// （同 Orca codex-structured-prompt-replies.ts）。没作答（撤回、跳过）回空答案。
pub(crate) fn question_reply(decision: &ApprovalDecision, ids: &[(String, String)]) -> Value {
    let mut answers = serde_json::Map::new();
    if let ApprovalDecision::Answer(given) = decision {
        for (key, id) in ids {
            if let Some(answer) = given.get(key).and_then(Value::as_str) {
                answers.insert(id.clone(), json!({"answers": [answer]}));
            }
        }
    }
    json!({"answers": answers})
}

fn ask_question(session: &CodexSession, key: &str, sid: i64, params: &Value) -> Result<Value, String> {
    let (card, ids) = question_request(sid, params).ok_or("这次提问没有能显示的问题")?;
    Ok(question_reply(&session.hold(key, &card), &ids))
}

// ---- MCP 工具调用审批 ----

/// 和 codex 自己的 TUI 同一个判据：`_meta.codex_approval_kind == mcp_tool_call`、form 模式、没有要填的字段
/// （同 Orca codex-mcp-tool-approval.ts）。
pub(crate) fn is_mcp_tool_approval(params: &Value) -> bool {
    if params["_meta"]["codex_approval_kind"] != "mcp_tool_call" {
        return false;
    }
    if !params["mode"].is_null() && params["mode"] != "form" {
        return false;
    }
    match &params["requestedSchema"] {
        Value::Null => true,
        schema => {
            schema["type"] == "object"
                && schema["properties"].as_object().is_some_and(|p| p.is_empty())
        }
    }
}

/// codex 的 TUI 给「允许」「取消」，请求允许时多一个「本会话内允许」。
fn mcp_persists_session(params: &Value) -> bool {
    let persist = &params["_meta"]["persist"];
    persist == "session"
        || persist
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v == "session"))
}

pub(crate) fn mcp_tool_request(sid: i64, params: &Value) -> ApprovalRequest {
    let persist = mcp_persists_session(params);
    let mut buttons = vec!["accept"];
    if persist {
        buttons.push("acceptForSession");
    }
    // MCP 的 cancel 只跳过这一次调用、回合继续，卡片上就是「拒绝」。
    buttons.push("decline");
    let mut input = json!({"availableDecisions": buttons});
    if !params["_meta"]["tool_params"].is_null() {
        input["tool_params"] = params["_meta"]["tool_params"].clone();
    }
    ApprovalRequest {
        session_id: sid,
        request_id: format!(
            "{}{sid}-mcp-{}",
            super::REQUEST_PREFIX,
            crate::now_ms()
        ),
        provider: "codex".into(),
        tool_name: params["serverName"].as_str().unwrap_or("MCP").to_string(),
        description: params["message"]
            .as_str()
            .filter(|m| !m.trim().is_empty())
            .map(str::to_string),
        input: serde_json::to_string_pretty(&input).unwrap_or_else(|_| "{}".into()),
        permission_suggestions: if persist {
            vec![json!({"destination": "session"})]
        } else {
            Vec::new()
        },
        pre_tool_use: false,
    }
}

/// 决定 → MCP elicitation 的应答（同 codex 自己的 TUI）：拒绝回 cancel 并注明是用户拒的；撤回（中断、
/// 进程退出）回不带原因的 cancel。
pub(crate) fn mcp_reply(decision: &ApprovalDecision, persist_session: bool) -> Value {
    match decision {
        ApprovalDecision::Allow | ApprovalDecision::Answer(_) => {
            json!({"action": "accept", "content": null, "_meta": null})
        }
        ApprovalDecision::AllowWithPermissions(_) => json!({
            "action": "accept",
            "content": null,
            "_meta": if persist_session { json!({"persist": "session"}) } else { Value::Null },
        }),
        ApprovalDecision::Deny | ApprovalDecision::DenyWith(_) => json!({
            "action": "cancel",
            "content": null,
            "_meta": {"codex_approval_cancellation_reason": "user"},
        }),
        ApprovalDecision::Pass => json!({"action": "cancel", "content": null, "_meta": null}),
    }
}

fn ask_mcp_tool(session: &CodexSession, key: &str, sid: i64, params: &Value) -> Value {
    let mut card = mcp_tool_request(sid, params);
    card.request_id.push_str(&format!("-{key}"));
    mcp_reply(&session.hold(key, &card), mcp_persists_session(params))
}

#[cfg(test)]
mod tests {
    #[test]
    fn compact_with_instructions_is_refused() {
        assert!(super::compact_with_args("/compact keep the API notes"));
        assert!(!super::compact_with_args("/compact"));
        assert!(!super::compact_with_args("/compactor"));
    }

    use super::*;

    #[test]
    fn title_thread_is_ephemeral_read_only_and_uses_the_title_prompt() {
        let p = title_thread_params("C:/w", Some("gpt-x"), serde_json::Map::new());
        assert_eq!(p["ephemeral"], true);
        assert_eq!(p["sandbox"], "read-only");
        assert_eq!(p["approvalPolicy"], "never");
        assert_eq!(p["model"], "gpt-x");
        assert!(p["baseInstructions"].as_str().unwrap().contains("Do not answer the request"));
        assert!(title_thread_params("C:/w", None, serde_json::Map::new()).get("model").is_none());
    }

    /// 起标题线程关掉工具：命令、插件、联网搜索、每个 MCP 服务都关。
    #[test]
    fn title_thread_turns_tools_and_every_mcp_server_off() {
        let config = json!({
            "config": {"mcp_servers": {"github": {}, "meowo": {}}},
            "origins": {"mcp_servers.github.enabled": {"name": {"type": "user"}}},
        });
        let off = mcp_servers_off(&config).unwrap();
        let p = title_thread_params("C:/tmp/empty", None, off);
        for key in ["features.shell_tool", "features.unified_exec", "features.plugins", "features.multi_agent"] {
            assert_eq!(p["config"][key], false, "{key}");
        }
        assert_eq!(p["config"]["web_search"], "disabled");
        assert_eq!(p["config"]["mcp_servers.github.enabled"], false);
        assert_eq!(p["config"]["mcp_servers.meowo.enabled"], false);
        // 没有 MCP 服务：照样能起。
        assert!(mcp_servers_off(&json!({"config": {}})).is_some_and(|m| m.is_empty()));
        // 托管层打开的服务关不掉、名字不像服务名：不开线程。
        let managed = json!({
            "config": {"mcp_servers": {"corp": {}}},
            "origins": {"mcp_servers.corp.enabled": {"name": {"type": "legacyManagedConfigTomlFromMdm"}}},
        });
        assert!(mcp_servers_off(&managed).is_none());
        assert!(mcp_servers_off(&json!({"config": {"mcp_servers": {"a.b": {}}}})).is_none());
    }

    /// 起标题线程里只有说话的条目算正常；命令、改文件、MCP 调用，以及不认识的新种类都算工具。
    #[test]
    fn title_thread_treats_anything_but_talk_as_a_tool() {
        for kind in ["agentMessage", "reasoning", "userMessage"] {
            assert!(!is_tool_item(&json!({"type": kind})), "{kind}");
        }
        for kind in ["commandExecution", "fileChange", "mcpToolCall", "webSearch", "somethingNew"] {
            assert!(is_tool_item(&json!({"type": kind})), "{kind}");
        }
    }

    #[test]
    fn title_cwd_is_an_empty_directory() {
        let dir = title_cwd().unwrap();
        assert!(std::fs::read_dir(&dir).unwrap().next().is_none());
    }

    #[test]
    fn child_thread_notifications_are_not_the_main_threads() {
        assert!(is_foreign_thread(&json!({"threadId": "child", "turn": {"id": "t2"}}), "main"));
        assert!(!is_foreign_thread(&json!({"threadId": "main", "turn": {"id": "t1"}}), "main"));
        // 不带 threadId 的通知照旧处理
        assert!(!is_foreign_thread(&json!({"skills": []}), "main"));
    }

    #[test]
    fn turns_carry_the_collaboration_mode_with_the_thread_model() {
        let plan = collaboration_mode(true, Some("gpt-5.5"), Some("low")).unwrap();
        assert_eq!(plan["mode"], "plan");
        assert_eq!(plan["settings"]["model"], "gpt-5.5");
        // 思考档沿用 thread 报的，不冲成模型默认（redteam-4 N6）。
        assert_eq!(plan["settings"]["reasoning_effort"], "low");
        assert_eq!(collaboration_mode(false, Some("gpt-5.5"), None).unwrap()["mode"], "default");
        // 不知道模型就不带：codex 要求 settings.model。
        assert!(collaboration_mode(true, None, Some("low")).is_none());
    }

    /// 权限档每回合带进 turn/start（redteam-5 N8）：只读、完全访问写固定对象，可写工作区沿用 thread 报的沙箱。
    #[test]
    fn turns_carry_the_permission_tier() {
        let read_only = json!({"approvalPolicy": "on-request", "sandbox": "read-only", "approvalsReviewer": "user"});
        assert_eq!(
            turn_permission(&read_only, None),
            json!({"approvalPolicy": "on-request", "approvalsReviewer": "user", "sandboxPolicy": {"type": "readOnly"}})
        );
        let full = json!({"approvalPolicy": "never", "sandbox": "danger-full-access"});
        assert_eq!(
            turn_permission(&full, None),
            json!({"approvalPolicy": "never", "sandboxPolicy": {"type": "dangerFullAccess"}})
        );
        let auto = json!({"approvalPolicy": "on-request", "sandbox": "workspace-write", "approvalsReviewer": "auto_review"});
        let launched = json!({"type": "workspaceWrite", "writableRoots": [], "networkAccess": false});
        assert_eq!(turn_permission(&auto, Some(&launched))["sandboxPolicy"], launched);
        // thread 开在只读：可写工作区的细节不知道，不带沙箱，只带审批策略。
        assert!(turn_permission(&auto, Some(&json!({"type": "readOnly"}))).get("sandboxPolicy").is_none());
    }

    #[test]
    fn worker_policy_verification_and_readonly_upgrade_fallback() {
        let mk = |approval: &str, sandbox: &str, reviewer: Option<&str>| {
            let mut opened = json!({"thread":{"id":"t1"}, "approvalPolicy": approval, "sandbox": {"type": sandbox}});
            if let Some(r) = reviewer {
                opened["approvalsReviewer"] = json!(r);
            }
            let parsed = parse_opened(&opened, false).unwrap();
            (opened, parsed)
        };
        let cases = [
            (
                json!({"approvalPolicy":"on-request","sandbox":"read-only","approvalsReviewer":"user"}),
                mk("on-request", "readOnly", Some("user")),
                true,
            ),
            (
                json!({"approvalPolicy":"on-request","sandbox":"workspace-write","approvalsReviewer":"user"}),
                mk("on-request", "workspaceWrite", Some("user")),
                true,
            ),
            (
                json!({"approvalPolicy":"on-request","sandbox":"workspace-write","approvalsReviewer":"auto_review"}),
                mk("on-request", "workspaceWrite", Some("guardian_subagent")),
                true,
            ),
            (
                json!({"approvalPolicy":"never","sandbox":"danger-full-access"}),
                mk("never", "dangerFullAccess", None),
                true,
            ),
            (
                json!({"approvalPolicy":"on-request","sandbox":"workspace-write","approvalsReviewer":"user"}),
                mk("on-request", "workspaceWrite", Some("auto_review")),
                false,
            ),
            (
                json!({"approvalPolicy":"never","sandbox":"danger-full-access"}),
                mk("on-request", "dangerFullAccess", None),
                false,
            ),
        ];
        for (expected, (opened, parsed), ok) in cases {
            assert_eq!(delegated_policy_matches(&expected, &opened, &parsed), ok, "{expected} vs {opened}");
        }
        let write = json!({"approvalPolicy":"on-request","sandbox":"workspace-write","approvalsReviewer":"user"});
        let upgraded = worker_turn_permission(&write, Some(&json!({"type":"readOnly"})), "C:/repo");
        assert_eq!(
            upgraded["sandboxPolicy"],
            json!({"type":"workspaceWrite","writableRoots":["C:/repo"],"networkAccess":false})
        );
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    fn owns(name: &str) -> bool {
        matches!(name, "codex" | "codex.exe")
    }

    #[test]
    fn terminal_argv_becomes_app_server_argv() {
        let exe = if cfg!(windows) {
            r"C:\x\codex.exe"
        } else {
            "/x/codex"
        };
        let argv = s(&[
            exe,
            "-m",
            "gpt-x",
            "--sandbox",
            "workspace-write",
            "--ask-for-approval",
            "on-request",
            "-c",
            "approvals_reviewer=auto_review",
            "-c",
            "mcp_servers.m.command=x",
        ]);
        let off = s(&["-c", "hooks.state={}"]);
        let (server, model) = server_argv(&argv, owns, &off).unwrap();
        assert_eq!(model.as_deref(), Some("gpt-x"));
        assert_eq!(
            server,
            s(&[
                exe,
                "app-server",
                "-c",
                "approvals_reviewer=auto_review",
                "-c",
                "mcp_servers.m.command=x",
                "-c",
                "hooks.state={}",
            ])
        );
        // 对话界面没法替用户选 profile：拆不开就报错，不悄悄丢掉。
        assert!(server_argv(&s(&[exe, "--profile", "p"]), owns, &[]).is_none());
    }

    /// 真机驱动 `codex app-server` 的公共部分：用宿主同一套参数拉起（关掉我方 hook）、握手。
    struct Live {
        child: Child,
        peer: Arc<Peer>,
        rx: std::sync::mpsc::Receiver<Incoming>,
        dir: std::path::PathBuf,
    }

    impl Live {
        fn start(tag: &str) -> Live {
            let exe = which("codex").expect("本机没装 codex");
            let dir = std::env::temp_dir().join(format!(
                "meowo-codex-chat-{tag}-{}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            // 对照组：设 MEOWO_TEST_CODEX_HOOKS_ON=1 时不关 hook，看 hook 会不会给同一个 thread 另建会话行。
            let off = if std::env::var_os("MEOWO_TEST_CODEX_HOOKS_ON").is_some() {
                Vec::new()
            } else {
                meowo_agent::plugins::codex::chat_hooks_off_args(&[])
            };
            let (server, _) =
                server_argv(&[exe.to_string_lossy().into_owned()], owns, &off).unwrap();
            let mut cmd = Command::new(&server[0]);
            cmd.args(&server[1..])
                .current_dir(&dir)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            crate::clean_env::strip_inherited_agent_env_cmd(&mut cmd, true);
            cmd.env_remove("MEOWO_PTY_LAUNCH").env_remove("MEOWO_PTY_DB");
            let mut child = cmd.spawn().unwrap();
            let (tx, rx) = std::sync::mpsc::channel();
            let peer = Peer::start(
                Box::new(child.stdout.take().unwrap()),
                Box::new(child.stdin.take().unwrap()),
                move |m| {
                    let _ = tx.send(m);
                },
            );
            let init = peer
                .request(
                    "initialize",
                    crate::lead_native::codex_app_server::meowo_client_info(),
                    Some(SETUP_TIMEOUT),
                )
                .unwrap();
            eprintln!("userAgent：{}", init["userAgent"]);
            peer.notify("initialized", json!({})).unwrap();
            Live {
                child,
                peer,
                rx,
                dir,
            }
        }

        fn request(&self, method: &str, params: Value) -> Result<Value, AcpError> {
            self.peer.request(method, params, Some(SETUP_TIMEOUT))
        }
    }

    impl Drop for Live {
        fn drop(&mut self) {
            crate::proc::kill_descendants(self.child.id());
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    /// 真机：本机装了 codex 时手动跑
    /// `cargo test -p meowo-app --lib acp::codex::tests::real_codex -- --ignored --nocapture`（会用掉一点额度）。
    /// 按「只读」档建 thread、发一句要写文件的话：审批请求到达宿主、卡片内容是 codex 给的事实（命令剥了
    /// 外壳、cwd 单列、按钮按 availableDecisions），拒绝后文件没写、`turn/completed` 收回合，rollout 文件名带 thread id。
    #[test]
    #[ignore]
    fn real_codex_permission_round_trip() {
        let live = Live::start("perm");
        let policy = json!({"approvalPolicy": "on-request", "sandbox": "read-only", "approvalsReviewer": "user"});
        let opened = open_thread(
            |m, p| live.request(m, p),
            &live.dir.to_string_lossy(),
            Some(&policy),
            None,
            None,
        )
        .unwrap();
        let thread = opened.thread_id;
        live.peer
            .request(
                "turn/start",
                turn_start_params(&thread, "Create a file named hi.txt containing hi in the current directory. Do not ask me first."),
                Some(RPC_TIMEOUT),
            )
            .unwrap();
        let (mut asked, mut completed) = (None, None);
        let mut changes: HashMap<String, Value> = HashMap::new();
        while let Ok(m) = live.rx.recv_timeout(Duration::from_secs(240)) {
            match m {
                Incoming::Request { id, method, params } => {
                    if method == COMMAND_APPROVAL || method == FILE_CHANGE_APPROVAL {
                        eprintln!("审批请求原文：{method} {params}");
                        let c = params["itemId"].as_str().and_then(|i| changes.get(i));
                        let card = approval_request(1, &method, &params, c);
                        eprintln!(
                            "审批卡：{} / {:?} / {}",
                            card.tool_name, card.description, card.input
                        );
                        let offered = offered_decisions(&params);
                        live.peer
                            .respond(
                                id,
                                Ok(json!({"decision": decision_for(&ApprovalDecision::Deny, &offered)})),
                            )
                            .unwrap();
                        asked = Some(card);
                    } else {
                        eprintln!("其他反向请求：{method}");
                        let _ = match safe_reply(&method) {
                            Ok(r) => live.peer.respond(id, Ok(r)),
                            Err(e) => live.peer.respond(id, Err((-32001, e))),
                        };
                    }
                }
                Incoming::Notification { method, params } if method == "item/started" && params["item"]["type"] == "fileChange" => {
                    changes.insert(params["item"]["id"].as_str().unwrap_or_default().into(), params["item"]["changes"].clone());
                }
                Incoming::Notification { method, params } if method == "turn/completed" => {
                    completed = Some(params);
                    break;
                }
                Incoming::Closed => break,
                _ => {}
            }
        }
        eprintln!(
            "回合结束：{}",
            completed
                .as_ref()
                .map(|c| c["turn"]["status"].to_string())
                .unwrap_or_default()
        );
        assert!(completed.is_some(), "回合应当以 turn/completed 结束");
        let card = asked.expect("只读档下写文件应当发审批请求");
        let input: Value = serde_json::from_str(&card.input).unwrap();
        if card.tool_name == "shell" {
            let command = input["command"].as_str().unwrap();
            assert!(!command.to_ascii_lowercase().contains("pwsh.exe"), "外壳应剥掉：{command}");
            assert!(input["cwd"].is_string());
        }
        assert!(!live.dir.join("hi.txt").exists(), "拒绝后不应写出文件");
        let home = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .unwrap();
        assert!(
            find_rollout(
                &std::path::Path::new(&home).join(".codex").join("sessions"),
                &thread
            ),
            "rollout 应当以 thread id 落盘"
        );
        // 交换过回合的 thread 换进程后接得上，还是同一个 thread（重新打开）。
        let cwd = live.dir.to_string_lossy().into_owned();
        drop(live);
        let live = Live::start("perm2");
        let back = open_thread(
            |m, p| live.request(m, p),
            &cwd,
            Some(&policy),
            None,
            Some((&thread, true)),
        )
        .unwrap();
        eprintln!("重新打开：{} superseded={}", back.thread_id, back.superseded);
        assert_eq!(back.thread_id, thread);
        assert!(!back.superseded);
    }

    /// 真机：重新打开。没发过话的 thread 没有 rollout，`thread/resume` 报「没有 rollout」：没交换过回合时
    /// 新开一个；交换过回合时报没能恢复。不发回合，不用额度。
    /// 真机：起标题的临时 thread 不进 thread 列表、回合能跑完，`thread/name/set` 能给真实 thread 写名字。
    /// `cargo test -p meowo-app --lib acp::codex::tests::real_codex_title -- --ignored --nocapture`（会用掉一点额度；
    /// 额度用完时临时 thread 的回合以 usageLimitExceeded 失败，标题为空，其余断言照样成立）。
    #[test]
    #[ignore]
    fn real_codex_title() {
        let live = Live::start("title");
        let cwd = live.dir.to_string_lossy().into_owned();
        let config = live.request("config/read", json!({"cwd": cwd})).unwrap();
        let opened = live.request("thread/start", title_thread_params(&cwd, None, mcp_servers_off(&config).unwrap())).unwrap();
        let tid = opened["thread"]["id"].as_str().unwrap().to_string();
        eprintln!("临时 thread ephemeral={}", opened["thread"]["ephemeral"]);
        let mut turn = turn_start_params(&tid, "帮我看看为什么 meowo 的会话标题在创建后不会随着 agent 总结而更新");
        turn["effort"] = json!("low");
        live.request("turn/start", turn).unwrap();
        let mut text = None;
        loop {
            match live.rx.recv_timeout(std::time::Duration::from_secs(90)).unwrap() {
                Incoming::Notification { method, params } if params["threadId"] == tid.as_str() => {
                    if method == "item/completed" && params["item"]["type"] == "agentMessage" {
                        text = params["item"]["text"].as_str().map(str::to_string);
                    }
                    if method == "turn/completed" {
                        eprintln!("回合结束：{}，错误：{}", params["turn"]["status"], params["turn"]["error"]["codexErrorInfo"]);
                        break;
                    }
                }
                _ => {}
            }
        }
        eprintln!("临时 thread 的标题：{:?}", text.as_deref().and_then(super::super::title::clean));
        let listed = live.request("thread/list", json!({})).unwrap();
        assert!(!listed.to_string().contains(&tid), "临时 thread 不该进 thread 列表");

        // 写回：给一个真实 thread 起名，thread/read 读得到。
        let main = live.request("thread/start", thread_start_params(&cwd, None, None)).unwrap();
        let main_id = main["thread"]["id"].as_str().unwrap().to_string();
        let set = live.request("thread/name/set", json!({"threadId": main_id, "name": "排查会话标题不更新"}));
        eprintln!("thread/name/set：{set:?}");
        set.unwrap();
        let read = live.request("thread/read", json!({"threadId": main_id})).unwrap();
        eprintln!("thread/read name：{}", read["thread"]["name"]);
        assert_eq!(read["thread"]["name"], "排查会话标题不更新");
    }

    /// `cargo test -p meowo-app --lib acp::codex::tests::real_codex_reopen -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_codex_reopen_unsaved_thread() {
        let live = Live::start("reopen");
        let cwd = live.dir.to_string_lossy().into_owned();
        let first = open_thread(|m, p| live.request(m, p), &cwd, None, None, None).unwrap();
        drop(live);
        // 换一个新进程接（同重新打开）：原 thread 没回合，没落盘。
        let live = Live::start("reopen2");
        let raw = live.request("thread/resume", thread_resume_params(&first.thread_id, &cwd, None));
        eprintln!("原样 thread/resume：{raw:?}");
        let refused = open_thread(
            |m, p| live.request(m, p),
            &cwd,
            None,
            None,
            Some((&first.thread_id, true)),
        );
        eprintln!("交换过回合：{refused:?}", refused = refused.as_ref().map(|o| &o.thread_id));
        assert!(refused.unwrap_err().contains("没能恢复"));
        let fresh = open_thread(
            |m, p| live.request(m, p),
            &cwd,
            None,
            None,
            Some((&first.thread_id, false)),
        )
        .unwrap();
        eprintln!("新开：{} 替代 {}", fresh.thread_id, first.thread_id);
        assert!(fresh.superseded);
        assert_ne!(fresh.thread_id, first.thread_id);
    }

    /// 真机：提问。codex 只在计划模式下给模型 request_user_input 工具，所以这一回合带
    /// `collaborationMode: plan`。问题卡按问句回答案，宿主按问题 id 拼回去，codex 收下后回合继续。
    /// `cargo test -p meowo-app --lib acp::codex::tests::real_codex_question -- --ignored --nocapture`（会用掉一点额度）。
    #[test]
    #[ignore]
    fn real_codex_question_round_trip() {
        let live = Live::start("question");
        let policy = json!({"approvalPolicy": "on-request", "sandbox": "read-only", "approvalsReviewer": "user"});
        let started = live
            .request(
                "thread/start",
                thread_start_params(&live.dir.to_string_lossy(), Some(&policy), None),
            )
            .unwrap();
        let thread = started["thread"]["id"].as_str().unwrap().to_string();
        let mut turn = turn_start_params(
            &thread,
            "Use the request_user_input tool right now to ask me exactly one question: which color I prefer, with the two options Red and Blue. After I answer, reply with just the color I picked.",
        );
        turn["collaborationMode"] = json!({"mode": "plan", "settings": {
            "model": started["model"], "reasoning_effort": null, "developer_instructions": null}});
        live.peer.request("turn/start", turn, Some(RPC_TIMEOUT)).unwrap();
        let (mut asked, mut reply_text, mut status) = (None, String::new(), None);
        while let Ok(m) = live.rx.recv_timeout(Duration::from_secs(240)) {
            match m {
                Incoming::Request { id, method, params } if method == USER_INPUT => {
                    eprintln!("提问原文：{params}");
                    let (card, ids) = question_request(1, &params).expect("应当出问题卡");
                    eprintln!("问题卡：{}", card.input);
                    let input: Value = serde_json::from_str(&card.input).unwrap();
                    let mut given = serde_json::Map::new();
                    for q in input["questions"].as_array().unwrap() {
                        given.insert(q["question"].as_str().unwrap().into(), json!("Blue"));
                    }
                    let reply = question_reply(&ApprovalDecision::Answer(given), &ids);
                    eprintln!("回给 codex：{reply}");
                    live.peer.respond(id, Ok(reply)).unwrap();
                    asked = Some(card);
                }
                Incoming::Request { id, method, .. } => {
                    eprintln!("其他反向请求：{method}");
                    let _ = match safe_reply(&method) {
                        Ok(r) => live.peer.respond(id, Ok(r)),
                        Err(e) => live.peer.respond(id, Err((-32001, e))),
                    };
                }
                Incoming::Notification { method, params } if method == "item/completed" && params["item"]["type"] == "agentMessage" => {
                    reply_text = params["item"]["text"].as_str().unwrap_or_default().to_string();
                }
                Incoming::Notification { method, params } if method == "turn/completed" => {
                    status = Some(params["turn"]["status"].clone());
                    break;
                }
                Incoming::Closed => break,
                _ => {}
            }
        }
        eprintln!("回合结束：{status:?}，回复：{reply_text}");
        assert!(asked.is_some(), "计划模式下应当发 requestUserInput");
        assert_eq!(status, Some(json!("completed")));
        assert!(reply_text.contains("Blue"), "答案应当送到：{reply_text}");
    }

    fn find_rollout(dir: &std::path::Path, id: &str) -> bool {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .any(|e| {
                let p = e.path();
                if p.is_dir() {
                    find_rollout(&p, id)
                } else {
                    p.file_name()
                        .is_some_and(|n| n.to_string_lossy().contains(id))
                }
            })
    }

    fn which(name: &str) -> Option<std::path::PathBuf> {
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path).find_map(|d| {
            [format!("{name}.exe"), name.to_string()]
                .iter()
                .map(|n| d.join(n))
                .find(|p| p.is_file())
        })
    }

    #[test]
    fn thread_and_turn_params() {
        let policy = json!({"approvalPolicy": "on-request", "sandbox": "read-only", "approvalsReviewer": "user"});
        let p = thread_start_params("D:/w", Some(&policy), Some("gpt-x"));
        assert_eq!(p["cwd"], "D:/w");
        assert_eq!(p["sandbox"], "read-only");
        assert_eq!(p["model"], "gpt-x");
        assert_eq!(p["threadSource"], "user");
        let p = thread_start_params("D:/w", None, None);
        assert!(p.get("sandbox").is_none() && p.get("model").is_none());
        let r = thread_resume_params("th", "D:/w", Some(&policy));
        assert_eq!(r["threadId"], "th");
        assert_eq!(r["excludeTurns"], true);
        assert_eq!(r["sandbox"], "read-only");
        assert!(r.get("model").is_none(), "接上时沿用 thread 原来的模型");
        let t = turn_start_params("th", "hi");
        assert_eq!(t["threadId"], "th");
        assert_eq!(t["input"][0]["text"], "hi");
    }

    fn rpc(code: i64, message: &str) -> AcpError {
        AcpError::Rpc {
            code,
            message: message.into(),
            data: None,
        }
    }

    type Calls = Arc<Mutex<Vec<String>>>;

    /// 假的 app-server：按方法给预设应答，记下调用顺序。
    fn fake(
        replies: Vec<(&'static str, Result<Value, AcpError>)>,
    ) -> (impl Fn(&str, Value) -> Result<Value, AcpError>, Calls) {
        let calls: Calls = Arc::default();
        let log = calls.clone();
        let replies = Mutex::new(VecDeque::from(replies));
        let request = move |method: &str, _params: Value| {
            match method {
                "config/read" => return Ok(json!({"config":{"model_provider":null}})),
                "thread/read" => return Ok(json!({"thread":{"id":"old","modelProvider":"openai"}})),
                _ => {}
            }
            log.lock().unwrap().push(method.to_string());
            let (expect, reply) = replies.lock().unwrap().pop_front().expect("多余的调用");
            assert_eq!(expect, method);
            reply
        };
        (request, calls)
    }

    #[test]
    fn account_handoff_forks_only_between_official_and_relay() {
        for (source, target) in [("openai", "meowo-relay"), ("meowo-relay", "openai")] {
            let policy = json!({"sandbox": "read-only", "config": {"test": true}});
            let request = |method: &str, params: Value| match method {
                "thread/read" => {
                    assert_eq!(params, json!({"threadId":"old","includeTurns":false}));
                    Ok(json!({"thread": {"id":"old","modelProvider":source}}))
                }
                "config/read" => Ok(json!({"config": {
                    "model_provider": (target != "openai").then_some(target)
                }})),
                "thread/fork" => {
                    assert_eq!(params["threadId"], "old");
                    assert_eq!(params["modelProvider"], target);
                    assert_eq!(params["sandbox"], "read-only");
                    assert_eq!(params["config"], policy["config"]);
                    assert_eq!(params["excludeTurns"], true);
                    assert!(params.get("model").is_none(), "旧账号的模型不一定可用");
                    Ok(json!({"thread":{"id":"new","modelProvider":target},"modelProvider":target}))
                }
                _ => panic!("账号切换不应调用 {method}"),
            };
            let opened = open_thread(request, "D:/w", Some(&policy), Some("old-model"), Some(("old", true))).unwrap();
            assert!(opened.superseded);
            assert_eq!(opened.thread_id, "new");
        }
    }

    #[test]
    fn account_handoff_refuses_unrelated_history() {
        let request = |method: &str, _: Value| match method {
            "config/read" => Ok(json!({"config":{"model_provider":"meowo-relay"}})),
            "thread/read" => Ok(json!({"thread":{"id":"other","modelProvider":"openai"}})),
            _ => panic!("读取了别的会话，不应调用 {method}"),
        };
        assert!(open_thread(request, "D:/w", None, None, Some(("old", true))).is_err());
    }

    #[test]
    fn account_handoff_rejects_wrong_provider_or_unchanged_thread() {
        for reply in [
            json!({"thread":{"id":"old"}, "modelProvider":"meowo-relay"}),
            json!({"thread":{"id":"new"}, "modelProvider":"openai"}),
            json!({"thread":{"id":"new"}}),
        ] {
            let request = |method: &str, _: Value| match method {
                "thread/read" => Ok(json!({"thread":{"id":"old","modelProvider":"openai"}})),
                "config/read" => Ok(json!({"config":{"model_provider":"meowo-relay"}})),
                "thread/fork" => Ok(reply.clone()),
                "thread/resume" => Ok(json!({"thread":{"id":"old"},"modelProvider":"openai"})),
                _ => panic!("{method}"),
            };
            assert!(open_thread(request, "D:/w", None, None, Some(("old", true))).is_err());
        }
    }

    #[test]
    fn reopen_resumes_or_supersedes_only_unsaved_threads() {
        let no_rollout = || rpc(-32600, "no rollout found for thread id old");
        // 接得上：同一个 thread。
        let (req, _) = fake(vec![("thread/resume", Ok(json!({"thread": {"id": "old"}})))]);
        let o = open_thread(req, "D:/w", None, None, Some(("old", true))).unwrap();
        assert_eq!((o.thread_id.as_str(), o.superseded), ("old", false));
        // 没有 rollout、没交换过回合：新开。
        let (req, calls) = fake(vec![
            ("thread/resume", Err(no_rollout())),
            ("thread/start", Ok(json!({"thread": {"id": "new"}}))),
        ]);
        let o = open_thread(req, "D:/w", None, None, Some(("old", false))).unwrap();
        assert_eq!((o.thread_id.as_str(), o.superseded), ("new", true));
        assert_eq!(*calls.lock().unwrap(), ["thread/resume", "thread/start"]);
        // 交换过回合：报没能恢复，不新开。
        let (req, _) = fake(vec![("thread/resume", Err(no_rollout()))]);
        let e = open_thread(req, "D:/w", None, None, Some(("old", true)))
            .err()
            .unwrap();
        assert!(e.contains("没能恢复"), "{e}");
        // 别的错误（不是这个 thread 的没有 rollout）不新开。
        let (req, _) = fake(vec![(
            "thread/resume",
            Err(rpc(-32600, "no rollout found for thread id other")),
        )]);
        assert!(open_thread(req, "D:/w", None, None, Some(("old", false))).is_err());
        // 归档：先解除归档再接，不换新。
        let (req, calls) = fake(vec![
            ("thread/resume", Err(rpc(-32600, "thread old is archived"))),
            ("thread/unarchive", Ok(json!({}))),
            ("thread/resume", Ok(json!({"thread": {"id": "old"}}))),
        ]);
        let o = open_thread(req, "D:/w", None, None, Some(("old", false))).unwrap();
        assert!(!o.superseded);
        assert_eq!(calls.lock().unwrap().len(), 3);
        // 接成了别的 thread：报错。
        let (req, _) = fake(vec![("thread/resume", Ok(json!({"thread": {"id": "x"}})))]);
        assert!(open_thread(req, "D:/w", None, None, Some(("old", true))).is_err());
        // 在别处开着。
        let (req, _) = fake(vec![(
            "thread/resume",
            Err(rpc(-32600, "thread old already has an active writer")),
        )]);
        assert!(open_thread(req, "D:/w", None, None, Some(("old", false)))
            .err()
            .unwrap()
            .contains("别处"));
    }

    #[test]
    fn shell_wrappers_are_unwrapped_strictly() {
        assert_eq!(unwrap_shell("bash -lc 'ls -la'"), "ls -la");
        assert_eq!(unwrap_shell("/bin/zsh -c 'echo hi'"), "echo hi");
        assert_eq!(unwrap_shell(r"bash -lc 'echo '\''x'\'''"), "echo 'x'");
        assert_eq!(
            unwrap_shell(r#""C:\Program Files\PowerShell\7\pwsh.exe" -Command "Remove-Item x""#),
            "Remove-Item x"
        );
        assert_eq!(
            unwrap_shell(r#"C:\WINDOWS\System32\WindowsPowerShell\v1.0\powershell.exe -NoProfile -Command "Get-ChildItem""#),
            "Get-ChildItem"
        );
        assert_eq!(unwrap_shell("pwsh -NoLogo -Command 'it''s'"), "it's");
        // 解不开的原样显示：多段、拼接、别的 shell、带其他参数。
        for raw in [
            "bash -lc 'a' && rm x",
            "bash -lc \"ls\"",
            "cmd /c dir",
            r#"pwsh -Command "a" "b""#,
            "pwsh -File x.ps1",
            "git status",
            "bash -lc ''",
        ] {
            assert_eq!(unwrap_shell(raw), raw);
        }
    }

    #[test]
    fn approval_cards_show_codex_facts() {
        let card = approval_request(
            3,
            COMMAND_APPROVAL,
            &json!({"threadId": "th", "turnId": "tu", "itemId": "i1",
                "command": r#""C:\Program Files\PowerShell\7\pwsh.exe" -Command "Remove-Item x""#,
                "cwd": "D:/w", "reason": null,
                "availableDecisions": ["accept", {"acceptWithExecpolicyAmendment": {}}, "decline", "cancel"]}),
            None,
        );
        assert!(card.request_id.starts_with(crate::acp::REQUEST_PREFIX));
        assert_eq!(card.tool_name, "shell");
        assert_eq!(card.description, None, "没有 reason 就不编说明");
        let input: Value = serde_json::from_str(&card.input).unwrap();
        assert_eq!(input["command"], "Remove-Item x");
        assert_eq!(input["cwd"], "D:/w");
        assert_eq!(input["availableDecisions"], json!(["accept", "decline"]));
        assert!(card.permission_suggestions.is_empty(), "没给 acceptForSession 就没有本会话允许");
        // 0.169 真机：只给 accept、执行策略、cancel。拒绝钮仍在，回 cancel。
        let p = json!({"itemId": "i", "command": "x",
            "availableDecisions": ["accept", {"acceptWithExecpolicyAmendment": {}}, "cancel"]});
        let card = approval_request(3, COMMAND_APPROVAL, &p, None);
        let input: Value = serde_json::from_str(&card.input).unwrap();
        assert_eq!(input["availableDecisions"], json!(["accept", "decline"]));
        assert_eq!(decision_for(&ApprovalDecision::Deny, &offered_decisions(&p)), "cancel");

        let changes = json!([
            {"path": "D:/w/hi.txt", "kind": {"type": "add"}, "diff": "+hi"},
            {"path": "D:/w/a.rs", "kind": {"type": "update", "move_path": "D:/w/b.rs"}, "diff": "-a\n+b"},
        ]);
        let edit = approval_request(
            3,
            FILE_CHANGE_APPROVAL,
            &json!({"itemId": "i2", "reason": "写 hi.txt", "grantRoot": "D:/other"}),
            Some(&changes),
        );
        assert_eq!(edit.tool_name, "apply_patch");
        assert_eq!(edit.description.as_deref(), Some("写 hi.txt"));
        let input: Value = serde_json::from_str(&edit.input).unwrap();
        assert_eq!(input["grantRoot"], "D:/other");
        assert_eq!(input["changes"][0]["path"], "D:/w/hi.txt");
        assert_eq!(input["changes"][1]["movePath"], "D:/w/b.rs");
        assert_eq!(input["changes"][1]["diff"], "-a\n+b");
        assert_eq!(
            input["availableDecisions"],
            json!(["accept", "acceptForSession", "decline"])
        );
        assert_eq!(edit.permission_suggestions, vec![json!({"destination": "session"})]);
    }

    #[test]
    fn decisions_map_back_within_what_codex_offered() {
        let all = offered_decisions(&json!({}));
        assert_eq!(decision_for(&ApprovalDecision::Allow, &all), "accept");
        assert_eq!(
            decision_for(&ApprovalDecision::AllowWithPermissions(vec![]), &all),
            "acceptForSession"
        );
        assert_eq!(decision_for(&ApprovalDecision::Deny, &all), "decline");
        assert_eq!(decision_for(&ApprovalDecision::DenyWith("x".into()), &all), "decline");
        assert_eq!(decision_for(&ApprovalDecision::Pass, &all), "cancel");
        // 没给过的决定不回，退成 cancel（中断回合，不替用户放行）。
        let some = offered_decisions(&json!({"availableDecisions": ["accept", "cancel"]}));
        assert_eq!(decision_for(&ApprovalDecision::Deny, &some), "cancel");
        assert_eq!(
            decision_for(&ApprovalDecision::AllowWithPermissions(vec![]), &some),
            "cancel"
        );
        assert!(safe_reply("item/tool/requestUserInput").is_err());
        assert_eq!(
            safe_reply("execCommandApproval").unwrap()["decision"],
            "abort"
        );
        // 没有 tool_params 标记的 MCP 请求（服务端表单）仍按安全答复 decline。
        assert_eq!(ask_kind(MCP_ELICITATION, &json!({"threadId": "t", "mode": "form"})), None);
        assert_eq!(safe_reply(MCP_ELICITATION).unwrap()["action"], "decline");
    }

    #[test]
    fn user_input_becomes_question_card_and_answers_go_back_by_id() {
        let params = json!({"threadId": "th", "turnId": "tu", "itemId": "call1", "isBlocking": true,
            "questions": [
                {"id": "lang", "header": "语言", "question": "用哪种语言？", "isOther": true, "isSecret": false,
                 "options": [{"label": "Rust", "description": "快"}, {"label": "Go", "description": ""}]},
                {"id": "name", "header": "名字", "question": "叫什么？", "isOther": false, "isSecret": false, "options": null},
                {"id": "dup", "header": "", "question": "用哪种语言？", "isOther": false, "isSecret": false, "options": null},
            ]});
        assert_eq!(ask_kind(USER_INPUT, &params), Some(Ask::Question));
        let (card, ids) = question_request(7, &params).unwrap();
        assert!(card.request_id.starts_with("chat-q-7-call1-"));
        assert_eq!(card.tool_name, "AskUserQuestion");
        assert!(card.pre_tool_use);
        let input: Value = serde_json::from_str(&card.input).unwrap();
        assert_eq!(input["questions"][0]["question"], "用哪种语言？");
        assert_eq!(input["questions"][0]["options"][0]["label"], "Rust");
        assert_eq!(input["questions"][1]["options"], json!([]));
        assert_eq!(input["questions"][2]["question"], "用哪种语言？（2）", "同一句问两次要分得开");
        let mut given = serde_json::Map::new();
        given.insert("用哪种语言？".into(), json!("Rust"));
        given.insert("叫什么？".into(), json!("meowo"));
        given.insert("用哪种语言？（2）".into(), json!("Go"));
        let reply = question_reply(&ApprovalDecision::Answer(given), &ids);
        assert_eq!(
            reply,
            json!({"answers": {
                "lang": {"answers": ["Rust"]},
                "name": {"answers": ["meowo"]},
                "dup": {"answers": ["Go"]},
            }})
        );
        // 撤回、跳过：空答案，不编答案。
        assert_eq!(question_reply(&ApprovalDecision::Pass, &ids), json!({"answers": {}}));
        assert!(question_request(7, &json!({"questions": []})).is_none());
    }

    #[test]
    fn mcp_tool_approvals_become_cards() {
        let params = json!({"threadId": "th", "turnId": "tu", "serverName": "github", "mode": "form",
            "message": "Allow the github MCP server to run tool \"create_issue\"?",
            "requestedSchema": {"type": "object", "properties": {}},
            "_meta": {"codex_approval_kind": "mcp_tool_call", "persist": ["session", "always"],
                      "tool_params": {"title": "x"}}});
        assert!(is_mcp_tool_approval(&params));
        assert_eq!(ask_kind(MCP_ELICITATION, &params), Some(Ask::McpTool));
        let card = mcp_tool_request(2, &params);
        assert!(card.request_id.starts_with(crate::acp::REQUEST_PREFIX));
        assert_eq!(card.tool_name, "github");
        assert!(card.description.unwrap().contains("create_issue"));
        let input: Value = serde_json::from_str(&card.input).unwrap();
        assert_eq!(input["tool_params"]["title"], "x");
        assert_eq!(
            input["availableDecisions"],
            json!(["accept", "acceptForSession", "decline"])
        );
        assert_eq!(mcp_reply(&ApprovalDecision::Allow, true)["action"], "accept");
        assert_eq!(
            mcp_reply(&ApprovalDecision::AllowWithPermissions(vec![]), true)["_meta"]["persist"],
            "session"
        );
        let denied = mcp_reply(&ApprovalDecision::Deny, true);
        assert_eq!(denied["action"], "cancel");
        assert_eq!(denied["_meta"]["codex_approval_cancellation_reason"], "user");
        assert_eq!(mcp_reply(&ApprovalDecision::Pass, true)["_meta"], Value::Null);
        // 要填字段的表单、不是工具审批的：不算。
        let mut form = params.clone();
        form["requestedSchema"]["properties"] = json!({"a": {"type": "string"}});
        assert!(!is_mcp_tool_approval(&form));
        let mut other = params.clone();
        other["_meta"]["codex_approval_kind"] = json!("x");
        assert!(!is_mcp_tool_approval(&other));
        // 不带 persist：只有允许和拒绝。
        let mut once = params.clone();
        once["_meta"]["persist"] = Value::Null;
        let card = mcp_tool_request(2, &once);
        assert!(card.permission_suggestions.is_empty());
        // 没绑定 thread 的不出卡。
        let mut loose = params;
        loose["threadId"] = Value::Null;
        assert_eq!(ask_kind(MCP_ELICITATION, &loose), None);
    }

    #[test]
    fn turn_failures_are_classified() {
        let (kind, _, detail) = turn_failure(&json!({"message": "401 Unauthorized", "codexErrorInfo": "unauthorized", "additionalDetails": null}));
        assert_eq!(kind, Kind::Auth);
        assert_eq!(detail.as_deref(), Some("401 Unauthorized"));
        let (kind, _, _) = turn_failure(&json!({"message": "x", "codexErrorInfo": {"responseStreamConnectionFailed": {"httpStatusCode": 401}}}));
        assert_eq!(kind, Kind::Auth);
        // 401 以外的 HTTP 错误、正文里提到 401 但协议没说：不算未登录。
        let (kind, _, _) = turn_failure(&json!({"message": "x", "codexErrorInfo": {"httpConnectionFailed": {"httpStatusCode": 500}}}));
        assert_eq!(kind, Kind::Other);
        let (kind, _, _) = turn_failure(&json!({"message": "got 401 somewhere", "codexErrorInfo": null}));
        assert_eq!(kind, Kind::Other);
        let (kind, message, detail) = turn_failure(&json!({"message": "You've hit your usage limit", "codexErrorInfo": "usageLimitExceeded", "additionalDetails": "resets at 5pm"}));
        assert_eq!(kind, Kind::Provider);
        assert!(message.contains("usage limit"));
        assert_eq!(detail.as_deref(), Some("You've hit your usage limit\nresets at 5pm"));
        let (_, message, _) = turn_failure(&Value::Null);
        assert!(message.contains("没给出原因"));
    }

    #[test]
    fn stderr_keeps_only_the_tail() {
        let tail = StderrTail::default();
        tail.push(&[b'a'; 5000]);
        tail.push(b"\nlast line: auth failed");
        let text = tail.text(false);
        assert!(text.len() <= STDERR_TAIL_BYTES);
        assert!(text.ends_with("last line: auth failed"));
        assert_eq!(
            with_stderr_tail("握手失败".into(), &text),
            "握手失败\nlast line: auth failed"
        );
        assert_eq!(with_stderr_tail("握手失败".into(), ""), "握手失败");
    }
}

#[cfg(test)]
mod delegated_threads {
    use super::*;

    #[test]
    fn delegation_rejects_elevated_policy_and_cross_account_fork() {
        let policy = json!({"approvalPolicy":"on-request","sandbox":"read-only","approvalsReviewer":"user",
            "dynamicTools":[{"name":"meowo_ask"}]});
        let opened = open_thread(
            |_, _| Ok(json!({"thread":{"id":"worker"},"sandbox":{"type":"dangerFullAccess"},"approvalPolicy":"never"})),
            "D:/w", Some(&policy), None, None);
        assert_eq!(opened.unwrap_err(), "delegation/sandbox", "子会话报出的权限超出用户选择");
        let mut write = policy.clone();
        write["sandbox"] = json!("workspace-write");
        let narrowed = open_thread(
            |_, _| Ok(json!({"thread":{"id":"worker"},"sandbox":{"type":"readOnly"},
                "approvalPolicy":"on-request","approvalsReviewer":"user"})),
            "D:/w", Some(&write), None, None);
        assert_eq!(narrowed.unwrap_err(), "delegation/sandbox");
        let request = |method: &str, _: Value| match method {
            "thread/read" => Ok(json!({"thread":{"id":"old","modelProvider":"openai"}})),
            "config/read" => Ok(json!({"config":{"model_provider":"meowo-relay"}})),
            _ => panic!("受托会话不能自动分叉或跨账号恢复 {method}"),
        };
        assert!(open_thread(request, "D:/w", Some(&policy), None, Some(("old", true))).is_err());
    }
}

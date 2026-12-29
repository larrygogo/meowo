//! Claude 的对话界面宿主：拉起 `claude -p --input-format stream-json --output-format stream-json`，
//! 在 stdio 上说 Agent SDK 同款的控制协议（协议形状取自 Orca 的 Agent SDK 驱动层，MIT）。一个进程一个会话。
//!
//! 和 ACP 宿主（[`super::session`]）同一个分工（decisions D11）：对话内容不经这里转发，对话页照旧读
//! `~/.claude/projects/<cwd>/<id>.jsonl`。这里只做：
//! 1. 用 `--session-id` 预先定下 Claude 的会话 id，建会话行（`cc_session_id` 就是它，transcript 文件名
//!    也是它；hook 上报落到同一行，左侧只有一行）；
//! 2. 发消息（`type: user`）、中断（控制请求 `interrupt`），按 `result` 收回合；
//! 3. 权限请求（控制请求 `can_use_tool`，`--permission-prompt-tool stdio` 打开）接现有审批卡；
//! 4. 进程退出时收尾会话行，撤掉挂着的卡。
//!
//! 协议形状（2.1.333 实测）：
//! - 宿主 → CLI：`{"type":"control_request","request_id":…,"request":{"subtype":"initialize"|"interrupt"}}`、
//!   `{"type":"user","message":{"role":"user","content":[…]},"parent_tool_use_id":null,"session_id":…}`、
//!   `{"type":"control_response","response":{"subtype":"success","request_id":…,"response":{"behavior":…}}}`；
//! - CLI → 宿主：`system`/`assistant`/`user`/`result` 消息，`control_request`（`can_use_tool`）、
//!   `control_cancel_request`、`control_response`。

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use meowo_protocol::broker::{ApprovalDecision, ApprovalRequest};
use serde_json::{json, Value};

use super::unapplied::Setting;

mod coordinator;
mod dispatch;
mod tasks;
mod worker;
pub(crate) use worker::full_access;

pub(crate) use dispatch::{
    approve_write, effective_model, may_dispatch, worker_matches, worker_matches_native,
    worker_needs_restart,
};
pub(crate) use tasks::stop_task;

/// 握手的等待上限：claude 冷启动要跑 SessionStart hook、连 MCP，实测数秒。
const SETUP_TIMEOUT: Duration = Duration::from_secs(60);
/// 权限卡等人作答的上限，与 hook 审批同一口径。
/// 审批卡不设时限：一直等到作答、撤回（中断、退出）或进程结束。用户离开一会儿回来，卡还在、回合没被打断。
const APPROVAL_TIMEOUT: Duration = Duration::MAX;
/// 单行上限：超长行整行丢弃，防止对端写坏把内存吃光（同 ACP 传输层）。
const MAX_LINE: usize = 16 * 1024 * 1024;
/// 启动失败时报给用户的 stderr 尾巴长度。
const STDERR_TAIL: usize = 2000;

/// 宿主自己占用的参数：用户在设置里填的启动参数、启动选项翻出来的参数里有这些就丢掉（清单取自 Orca
/// `claude-structured-launch-args.ts` 的 OWNED_FLAGS，MIT）。权限档由 [`meowo_agent::acp::claude_permission_args`]
/// 按档另给；唯一保留的是计划模式 `--permission-mode plan`（它不是权限档，单独一栏）。
const OWNED_FLAGS: &[&str] = &[
    "print",
    "input-format",
    "output-format",
    "json-schema",
    "verbose",
    "resume",
    "continue",
    "session-id",
    "fork-session",
    "resume-session-at",
    "no-session-persistence",
    "permission-mode",
    "dangerously-skip-permissions",
    "allow-dangerously-skip-permissions",
    "permission-prompt-tool",
    "permission-prompts",
    "replay-user-messages",
    "include-partial-messages",
];

struct ClaudeSession {
    coordinator: Option<coordinator::Channel>,
    stdin: Mutex<ChildStdin>,
    child: Mutex<Child>,
    /// Claude 自己的会话 id（`--session-id`），也是 transcript 文件名。
    claude_session_id: String,
    /// 宿主发出的控制请求（initialize、interrupt）在等的应答。
    pending: Mutex<HashMap<String, Sender<Value>>>,
    next_id: AtomicU64,
    /// 还没答的权限请求：CLI 的控制请求 id → 审批表里的 request_id。中断、CLI 撤销或退出时撤卡。
    open_requests: super::OpenRequests,
    broker: crate::pty::PtyBroker,
    /// stderr 的尾巴：启动失败（未登录、参数不认）时拿它说清原因。
    stderr_tail: Arc<Mutex<String>>,
    /// 完全访问：除提问外的权限请求直接允许，不弹卡。对话里收紧权限时随 [`set_permission_mode`] 清掉。
    full_access: std::sync::atomic::AtomicBool,
    /// 是用户（或在终端继续）主动结束的：进程退出时不当成意外报错。
    stopping: std::sync::atomic::AtomicBool,
    /// 用户点了中断，这一轮的 `result` 不算失败（CLI 会带 errors 收场）。
    interrupted: std::sync::atomic::AtomicBool,
    /// 已经写给 Claude 的模型、思考档（`model`、`effort`）：存档里选的和它不同，下一条消息前再写。
    applied: Mutex<HashMap<String, String>>,
    /// stdout 消息 → 对话日志条目的翻译层（对话页读日志，不再读 transcript）。
    journal: Mutex<super::claude_journal::ClaudeJournal>,
    app: tauri::AppHandle,
    /// 握手时 CLI 声明了 `interrupt_cancel_queued_v1`：中断能一并撤下排队的话（见 [`cancel`]）。
    cancel_queued_supported: std::sync::atomic::AtomicBool,
    /// CLI 当前的权限模式（`default`、`acceptEdits`、`plan`…）：握手回复的 `current_permission_mode`、
    /// 每回合 `system/init` 的 `permissionMode`、切档成功后更新。底栏按它显示（以前从 transcript 读）。
    permission_mode: Mutex<Option<String>>,
    /// 会话打开时的权限模式（握手回复的 `current_permission_mode`）：批准计划后切回它。
    opened_mode: Mutex<Option<String>>,
    /// 这条会话挂 Meowo MCP（面板浏览器、发图、方案卡……）用的 scoped token，进程退出时吊销。
    mcp_token: Option<String>,
    /// 已经请求过（或正在请求）Claude 起标题，见 [`request_title`]。恢复、分叉时 transcript 已有标题就一开始为 true。
    titled: super::title::TitleGate,
    /// 恢复、分叉出来的会话：带着更早的对话，起标题用库里最初那句，不用这次新说的一句。
    carries_history: bool,
}

impl ClaudeSession {
    fn write(&self, msg: &Value) -> Result<(), String> {
        let mut line = serde_json::to_vec(msg).map_err(|e| e.to_string())?;
        line.push(b'\n');
        let mut w = self
            .stdin
            .lock()
            .map_err(|_| "Claude 进程的 stdin 锁失效")?;
        w.write_all(&line)
            .and_then(|_| w.flush())
            .map_err(|e| format!("写入 Claude 进程失败：{e}"))
    }

    /// 发一个控制请求；`wait` 为 Some 时等应答（返回 response 字段），否则不等。
    fn control(&self, request: Value, wait: Option<Duration>) -> Result<Value, String> {
        let id = format!("meowo-{}", self.next_id.fetch_add(1, Ordering::Relaxed));
        let rx = wait.map(|_| {
            let (tx, rx) = channel();
            if let Ok(mut p) = self.pending.lock() {
                p.insert(id.clone(), tx);
            }
            rx
        });
        self.write(&json!({"type": "control_request", "request_id": id, "request": request}))?;
        let (Some(rx), Some(wait)) = (rx, wait) else {
            return Ok(Value::Null);
        };
        let got = rx.recv_timeout(wait);
        if let Ok(mut p) = self.pending.lock() {
            p.remove(&id);
        }
        let response = got.map_err(|e| match e {
            std::sync::mpsc::RecvTimeoutError::Timeout => "Claude 没有应答".to_string(),
            std::sync::mpsc::RecvTimeoutError::Disconnected => self.exit_reason(),
        })?;
        if response["subtype"] == "error" {
            return Err(format!(
                "Claude 拒绝了请求：{}",
                response["error"].as_str().unwrap_or_default()
            ));
        }
        Ok(response["response"].clone())
    }

    /// 计划批准了：Claude 自己不会离开计划模式（Orca 的 claude-plan-approval-mode.ts 记的行为，MIT），
    /// 在回「允许」之前写 `set_permission_mode`，不等应答，切不成也不影响这次批准。存档里的计划开关一并关掉，
    /// 底栏跟着变回来。
    fn leave_plan(self: &Arc<Self>, sid: i64) {
        let mut stored = crate::session_settings::stored_selections_of(sid);
        let picked = stored.get("permission").cloned();
        let target = mode_after_plan(
            picked.as_deref(),
            self.opened_mode.lock().ok().and_then(|m| m.clone()).as_deref(),
            self.full_access.load(Ordering::SeqCst),
        );
        if target == "bypassPermissions" {
            // 切回 bypass 要等 Claude 应答成功才记：设置禁用 bypass 时 Claude 回错误（2.1.340 实测），先记下就会按
            //「完全访问」代批，安全全靠 CLI 碰巧随后发一条 status 纠正（做空 redteam-1 P4）。切不成时模式停在计划，
            // 请求照旧交给人。在旁线程等：这次批准不等它。
            let session = self.clone();
            let _ = std::thread::Builder::new().name("claude-leave-plan".into()).spawn(move || {
                let reply = session.control(
                    json!({"subtype": "set_permission_mode", "mode": "bypassPermissions"}),
                    Some(Duration::from_secs(10)),
                );
                if reply.is_ok() {
                    session.note_permission_mode(Some("bypassPermissions"));
                }
            });
        } else {
            // 其余几档不会让宿主代批：不等应答，先记好让底栏马上变回来。
            let _ = self.control(json!({"subtype": "set_permission_mode", "mode": target}), None);
            self.note_permission_mode(Some(&target));
        }
        if stored.get("work").map(String::as_str) == Some("plan") {
            stored.insert("work".into(), "default".into());
            if let (Ok(store), Ok(json)) = (crate::open_store(&crate::db_path()), serde_json::to_string(&stored)) {
                let _ = store.set_session_launch_args(sid, &json);
            }
        }
    }

    /// Claude 报告的模式说明完全访问没生效（设置关掉了 bypass，CLI 降级运行）：只处理一次，停止代批，
    /// 切到「请求批准」，并在对话里插一行原因。不落到「替我批准」：那档由 Claude 的分类器放行，用户既没选它，
    /// 也看不到卡片（做空 redteam-1 P3）；被拒之后每一步都让用户看见，用户想放宽可以自己在底栏改。
    /// 要等 Claude 应答，不能在读线程里做（应答也由读线程收）。
    fn settle_refused_full_access(self: &Arc<Self>, sid: i64, reported: Option<&str>) {
        if !full_access_refused(self.full_access.load(Ordering::SeqCst), reported) {
            return;
        }
        if self.full_access.compare_exchange(true, false, Ordering::SeqCst, Ordering::SeqCst).is_err() {
            return;
        }
        let session = self.clone();
        let _ = std::thread::Builder::new().name("claude-full-access-refused".into()).spawn(move || {
            let applied = session
                .control(json!({"subtype": "set_permission_mode", "mode": "default"}), Some(Duration::from_secs(10)))
                .is_ok();
            if applied {
                session.note_permission_mode(Some("default"));
            }
            let text = if applied {
                "Claude 的设置不允许完全访问，这个会话改用「请求批准」。".to_string()
            } else {
                "Claude 的设置不允许完全访问，这个会话里的操作会先问你。".to_string()
            };
            crate::journal::put_now(
                &session.app,
                sid,
                format!("full-access-refused-{}", crate::now_ms()),
                crate::journal::open_turn(sid).as_deref(),
                meowo_protocol::journal::JournalBody::Status { text, label: None, presentation: "notice".into() },
            );
        });
    }

    fn note_permission_mode(&self, mode: Option<&str>) {
        if let (Some(mode), Ok(mut slot)) = (mode.filter(|m| !m.is_empty()), self.permission_mode.lock()) {
            *slot = Some(mode.to_string());
        }
    }

    fn exit_reason(&self) -> String {
        let tail = self
            .stderr_tail
            .lock()
            .map(|t| t.trim().to_string())
            .unwrap_or_default();
        if tail.is_empty() {
            "Claude 进程已退出".into()
        } else {
            format!("Claude 进程已退出：{tail}")
        }
    }

}

fn sessions() -> &'static Mutex<HashMap<i64, Arc<ClaudeSession>>> {
    static S: OnceLock<Mutex<HashMap<i64, Arc<ClaudeSession>>>> = OnceLock::new();
    S.get_or_init(Mutex::default)
}

fn get(session_id: i64) -> Option<Arc<ClaudeSession>> {
    sessions().lock().ok()?.get(&session_id).cloned()
}

/// 随机 UUID v4（`--session-id` 只收 UUID）。
fn new_uuid() -> Result<String, String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| e.to_string())?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    ))
}

/// 去掉宿主占用的参数（取自 Orca `claudeStructuredLaunchArgs`，MIT）：`--flag value…`、`--flag=value`、短参数
/// `-p/-r/-c` 都认；值 = 紧跟着的不以 `-` 开头的词。计划模式 `--permission-mode plan` 保留。
pub(crate) fn strip_owned_args(args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let (raw, inline) = match arg.split_once('=') {
            Some((f, v)) => (f, Some(v)),
            None => (arg.as_str(), None),
        };
        let flag = match raw {
            "-p" => Some("print"),
            "-r" => Some("resume"),
            "-c" => Some("continue"),
            f => f.strip_prefix("--"),
        };
        let mut end = i + 1;
        if inline.is_none() {
            while end < args.len() && !args[end].starts_with('-') {
                end += 1;
            }
        }
        let owned = flag.is_some_and(|f| OWNED_FLAGS.contains(&f));
        let value = inline.or_else(|| args.get(i + 1).filter(|_| end > i + 1).map(String::as_str));
        let plan = flag == Some("permission-mode") && value == Some("plan");
        if !owned || plan {
            out.extend(args[i..end].iter().cloned());
        }
        i = end;
    }
    out
}

/// 拼出 stream-json 会话的参数（不含程序本身）：权限档参数在前，用户与启动选项的参数在后（计划模式的
/// `--permission-mode plan` 排在权限档后面，后者覆盖前者），最后是协议参数与预定的会话 id。
pub(crate) fn launch_args(
    tail: &[String],
    tier: Option<meowo_agent::acp::AcpTier>,
    session_id: &str,
) -> Vec<String> {
    let mut args: Vec<String> = meowo_agent::acp::claude_permission_args(tier)
        .iter()
        .map(|s| s.to_string())
        .collect();
    args.extend(strip_owned_args(tail));
    args.extend(
        [
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            // 逐字输出：正文、思考以 stream_event 增量到达，写进日志后界面逐段变长。
            "--include-partial-messages",
            // CLI 接收一句话时回显它：插话并进当前回合还是另起回合，按回显定。
            "--replay-user-messages",
            "--permission-prompt-tool",
            "stdio",
            "--session-id",
            session_id,
        ]
        .iter()
        .map(|s| s.to_string()),
    );
    args
}

/// 拉起 claude、建会话行、握手，返回 sessions 表的行 id。`argv` 是终端会话本来要用的 argv（程序 +
/// 用户启动参数 + 启动选项 + 中转），宿主去掉它占用的参数后沿用其余的（模型、`--add-dir` 等）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn start(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    argv: &[String],
    cwd: &str,
    env: &[(String, String)],
    tier: Option<meowo_agent::acp::AcpTier>,
    selections: &HashMap<String, String>,
    adopt: Option<&super::adapter::Adopt>,
) -> Result<i64, String> {
    let claude_id = new_uuid()?;
    spawn(app, broker, argv, cwd, env, tier, &claude_id, Reopen::No, selections, adopt)
}

/// 重新打开已结束的对话会话（恢复回到对话）：沿用原会话行与会话 id。transcript 在就 `--resume`，
/// 不在（没发过消息就结束）就 `--session-id <同一 id>` 新开（`--resume` 没文件必败、`--session-id`
/// 撞上已有文件也会失败，两者按文件在不在二选一）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn reopen(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    sid: i64,
    argv: &[String],
    claude_id: &str,
    cwd: &str,
    env: &[(String, String)],
    tier: Option<meowo_agent::acp::AcpTier>,
    selections: &HashMap<String, String>,
) -> Result<(), String> {
    let worker = selections.contains_key("meowo.worker");
    let saved = meowo_agent::by_id("claude")
        .and_then(|agent| {
            let spec = agent.telemetry()?.transcript()?;
            if !worker {
                return spec.resolve_transcript_path(None, Some(cwd), claude_id);
            }
            // 执行者的全局回退可能找到另一个账号的旧副本。只认实际启动目录下的记录。
            let mut installation = match super::session::profile_in_env(env) {
                Some(id) => crate::profile::installation_of(agent.id(), id)?,
                None => agent.resolve()?,
            };
            if let Some((_, dir)) = env.iter().rev().find(|(k, _)| k.eq_ignore_ascii_case("CLAUDE_CONFIG_DIR")) {
                installation.data_dir = dir.into();
            }
            spec.resolve_transcript_for_installation(&installation, Some(cwd), claude_id)
        })
        .is_some();
    if worker && !saved {
        return Err("delegation/resume_failed".into());
    }
    spawn(app, broker, argv, cwd, env, tier, claude_id, Reopen::Row { sid, saved }, selections, None).map(|_| ())
}

/// 对话里 `/fork`：`--resume <原会话> --fork-session --session-id <新 id>` 起一个新的对话进程，
/// 带着原会话的上下文、写进新的会话文件，建新会话行（Claude 2.1.334 认这组参数）。
pub(crate) fn fork(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    argv: &[String],
    cwd: &str,
    env: &[(String, String)],
    tier: Option<meowo_agent::acp::AcpTier>,
    from_claude_id: &str,
) -> Result<i64, String> {
    let claude_id = new_uuid()?;
    spawn(app, broker, argv, cwd, env, tier, &claude_id, Reopen::Fork { from: from_claude_id }, &HashMap::new(), None)
}

#[derive(Clone, Copy)]
enum Reopen<'a> {
    No,
    Row { sid: i64, saved: bool },
    Fork { from: &'a str },
}

#[allow(clippy::too_many_arguments)]
fn spawn(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    argv: &[String],
    cwd: &str,
    env: &[(String, String)],
    tier: Option<meowo_agent::acp::AcpTier>,
    claude_id: &str,
    reopen: Reopen<'_>,
    selections: &HashMap<String, String>,
    adopt: Option<&super::adapter::Adopt>,
) -> Result<i64, String> {
    let exe = argv.first().ok_or("找不到启动命令")?;
    let claude_id = claude_id.to_string();
    let mut worker = worker::Worker::from_options(selections)?;
    if let (Some(worker), Reopen::Row { sid, .. }) = (worker.as_mut(), &reopen) {
        if let Ok(db) = crate::open_store(&crate::db_path()) {
            if let Some(task) = crate::delegation::pinned(&db, *sid)? {
                worker.write = task.workspace_write;
                worker.explicit_mode = task.permission_mode;
                worker.effort = task.effort;
                worker.model = task
                    .model
                    .filter(|m| m != crate::delegation::DEFAULT_MODEL);
            }
        }
    }
    if let Some(worker) = worker.as_mut().filter(|w| w.model.is_none()) {
        worker.model = coordinator::configured_model(env);
    }
    let restricted = worker.is_some() || crate::delegation::coordinator::marked(selections);
    let mut args = if restricted {
        let args = coordinator::args(&argv[1..], &claude_id, worker.as_ref());
        coordinator::check_account(cwd, &args, env)?;
        args
    } else {
        launch_args(&argv[1..], tier, &claude_id)
    };
    match reopen {
        // 末尾是 `--session-id <id>`：有 transcript 时换成 `--resume <id>` 接着原会话。
        Reopen::Row { saved: true, .. } => {
            let n = args.len();
            args[n - 2] = "--resume".into();
        }
        Reopen::Fork { from } => {
            let n = args.len();
            args.truncate(n - 2);
            args.extend(["--resume", from, "--fork-session", "--session-id", &claude_id].map(String::from));
        }
        _ => {}
    }
    // Meowo 的 MCP（面板浏览器、发图、方案卡、表单……）：和终端会话同一份 --mcp-config 与免审批清单，
    // 会话凭据走环境变量交给 reporter 的 MCP 服务。之前对话会话一直没挂，Claude 说「这个会话操作不了
    // Meowo 的面板浏览器」（2026-12-04 用户实拍）；Codex 的对话会话早已按线程配置挂上（codex.rs）。
    // 新会话这时还没有会话行，token 先记占位，建好行再改绑；回合（工具调用）只会在那之后开始。
    let placeholder = match reopen {
        Reopen::Row { sid, .. } => sid,
        _ => i64::MIN / 2 - i64::from(std::process::id()) - (crate::now_ms() & 0xFFFF_FFFF),
    };
    let mcp_token = if restricted { None } else { crate::redact::issue_chat_token(&broker, placeholder) };
    if let Some((endpoint, token)) = &mcp_token {
        args.extend(crate::browser_agent::launch_args(
            "claude",
            Some(crate::browser_agent::McpSessionEnv {
                endpoint,
                token,
                protocol: meowo_protocol::broker::CURRENT_PROTOCOL_VERSION,
            }),
        ));
    }
    // 虚拟工作区的实体目录（任务 20261205-virtual-workspace）：与托管终端同一套 --add-dir 与环境变量。
    // 执行者也要：它的 cwd 是工作区的说明目录，不登记项目目录就读不到仓库。
    let mut grant_env = Vec::new();
    if !restricted || worker.is_some() {
        args.extend(crate::lead_runtime::workspace_grant("claude", env, Some(cwd), &mut grant_env));
    }
    if !restricted {
        let memory = crate::memory_scope::launch_args("claude", env, Some(cwd), &args);
        args.extend(memory);
        if cfg!(windows) { dispatch::append(&mut args); }
    }
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // 外层会话的标记不能漏给它：继承 CLAUDE_CODE_CHILD_SESSION 时 claude 不落 transcript。
    crate::clean_env::strip_inherited_agent_env_cmd(&mut cmd, true);
    for (k, v) in env.iter().chain(grant_env.iter()) {
        cmd.env(k, v);
    }
    if restricted {
        cmd.env("ENABLE_TOOL_SEARCH", "false");
        // 执行者的回合结束就要交代结果，不能留命令在后台继续改文件。
        cmd.env("CLAUDE_CODE_DISABLE_BACKGROUND_TASKS", "1");
    }
    // 托管终端的通道不给它：没有终端可认领，状态由这里直接写。
    cmd.env_remove(meowo_reporter::hook_http::ENV_PORT)
        .env_remove(meowo_reporter::hook_http::ENV_TOKEN)
        .env_remove("MEOWO_PTY_LAUNCH")
        .env_remove("MEOWO_PTY_DB")
        .env(meowo_agent::acp::CHAT_HOST_ENV, "1")
        .env(meowo_reporter::dispatch::PROMPT_OWNER, &claude_id);
    if let Some((endpoint, token)) = &mcp_token {
        cmd.env("MEOWO_PTY_ENDPOINT", endpoint)
            .env("MEOWO_PTY_TOKEN", token)
            .env(
                "MEOWO_PTY_PROTOCOL",
                meowo_protocol::broker::CURRENT_PROTOCOL_VERSION.to_string(),
            );
    } else {
        cmd.env_remove("MEOWO_PTY_ENDPOINT").env_remove("MEOWO_PTY_TOKEN");
    }
    let revoke = |broker: &crate::pty::PtyBroker| {
        if let Some((_, token)) = &mcp_token {
            broker.revoke_chat_token(token);
        }
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            revoke(&broker);
            return Err(format!("启动 {exe} 失败：{e}"));
        }
    };
    let pid = child.id();
    // Meowo 被强制结束时一并结束，不留孤儿进程（见 chat_orphans）。
    crate::chat_orphans::bind_to_app(&child);
    let stdin = child.stdin.take().ok_or("拿不到 Claude 进程的 stdin")?;
    let stdout = child.stdout.take().ok_or("拿不到 Claude 进程的 stdout")?;
    let stderr = child.stderr.take().ok_or("拿不到 Claude 进程的 stderr")?;
    let stderr_tail: Arc<Mutex<String>> = Arc::default();
    spawn_stderr_tail(stderr, stderr_tail.clone());

    // 会话 id 是我们定的，先建行再开读：hook 上报（SessionStart 等）按同一个 id 落到这一行。
    // 重新打开时沿用原行，只换 pid、回到等待。
    let row = match reopen {
        Reopen::No | Reopen::Fork { .. } => super::session::claim_row("claude", cwd, &claude_id, pid, env, adopt, None),
        Reopen::Row { sid, .. } => super::revive_row(sid, pid).map(|_| sid),
    };
    let sid = match row {
        Ok(sid) => sid,
        Err(e) => {
            let _ = child.kill();
            revoke(&broker);
            return Err(e);
        }
    };
    if let Some((_, token)) = &mcp_token {
        broker.rebind_chat_token(token, sid);
    }
    let worker_effort = worker.as_ref().and_then(|w| w.effort.clone());
    let expected_mode = worker
        .as_ref()
        .map_or("dontAsk", |w| worker::effective_mode(w.write, w.explicit_mode.as_deref()));
    let coordinator = if let Some(worker) = worker {
        Some(coordinator::Channel::new(None, Some(worker), true))
    } else if restricted || cfg!(windows) {
        let scope = crate::delegation::coordinator::Scope::bind(
            sid, pid, cwd, super::session::profile_in_env(env), selections, matches!(reopen, Reopen::No),
        ).inspect_err(|_| {
            let _ = child.kill();
            let _ = child.wait();
            if let Ok(store) = crate::open_store(&crate::db_path()) {
                let _ = store.end_session(sid, crate::now_ms());
            }
        })?;
        Some(coordinator::Channel::new(Some(scope), None, restricted))
    } else {
        None
    };
    // 恢复、分叉出来的会话可能早就有标题（终端里起的、上次对话里起的、分叉时随内容带过来的），有就不再起。
    let titled = super::title::kept(sid, adopt) || (!matches!(reopen, Reopen::No) && transcript_has_title(cwd, &claude_id));
    let session = Arc::new(ClaudeSession {
        coordinator,
        stdin: Mutex::new(stdin),
        child: Mutex::new(child),
        claude_session_id: claude_id,
        pending: Mutex::default(),
        next_id: AtomicU64::new(1),
        open_requests: Default::default(),
        broker: broker.clone(),
        stderr_tail,
        full_access: std::sync::atomic::AtomicBool::new(!restricted && tier == Some(meowo_agent::acp::AcpTier::FullAccess)),
        stopping: Default::default(),
        interrupted: Default::default(),
        applied: Mutex::new(launched_model(argv)),
        journal: Mutex::default(),
        app: app.clone(),
        cancel_queued_supported: Default::default(),
        permission_mode: Mutex::default(),
        opened_mode: Mutex::default(),
        mcp_token: mcp_token.as_ref().map(|(_, token)| token.clone()),
        titled: super::title::TitleGate::new(titled),
        carries_history: !matches!(reopen, Reopen::No),
    });
    // 新开的会话：内容从第一条起由这里写进日志，不从 transcript 导入。恢复的、分叉出来的不标：
    // 它们带着旧内容，第一次打开或发消息前从 transcript 导入一次。
    if matches!(reopen, Reopen::No) {
        crate::journal::mark_native(sid);
    }
    sessions()
        .lock()
        .map_err(|_| "对话界面会话表锁失效")?
        .insert(sid, session.clone());
    super::adapter::bind(sid, super::adapter::Kind::Claude);
    // 让首次派发也和普通输入共用同一会话的队列锁。
    if session.coordinator.is_some() {
        crate::delegation::track(sid);
    }
    spawn_reader(app.clone(), sid, session.clone(), Box::new(stdout));

    // 握手：确认 CLI 起来了、认得这套协议。失败时进程退出由读线程收尾会话行。
    // 回复里带这次会话能用的命令目录（含用户自己的命令和技能），不花一个回合就有。
    super::commands::forget(sid);
    super::options::forget(sid);
    let mut initialize = json!({"subtype": "initialize", "hooks": null});
    if session.coordinator.is_some() {
        initialize["sdkMcpServers"] = json!(["lead"]);
    }
    match session.control(initialize, Some(SETUP_TIMEOUT)) {
        Ok(response) => {
            if restricted && response["current_permission_mode"] != expected_mode {
                let _ = stop(sid);
                return Err("delegation/unsupported".into());
            }
            if let Some(channel) = &session.coordinator {
                if let Err(error) = dispatch::ready(&session, channel) {
                    let _ = stop(sid);
                    return Err(error);
                }
            }
            if let Some(effort) = worker_effort.as_deref().filter(|e| !e.is_empty()) {
                let written = session
                    .control(
                        json!({"subtype": "apply_flag_settings", "settings": {"effortLevel": effort}}),
                        Some(SETTING_TIMEOUT),
                    )
                    .is_ok();
                if let Ok(mut applied) = session.applied.lock() {
                    let effort = effort.to_string();
                    record_write(&mut applied, "effort", Some(&effort), written);
                }
            }
            let atomic = response["capabilities"]
                .as_array()
                .is_some_and(|c| c.iter().any(|v| v == "interrupt_cancel_queued_v1"));
            session.cancel_queued_supported.store(atomic, Ordering::Relaxed);
            session.note_permission_mode(response["current_permission_mode"].as_str());
            session.settle_refused_full_access(sid, response["current_permission_mode"].as_str());
            if let Ok(mut opened) = session.opened_mode.lock() {
                *opened = response["current_permission_mode"].as_str().map(String::from);
            }
            if let Some(list) = super::commands::claude_initialize(&response) {
                super::commands::set(sid, list);
            }
            // Claude 接中转时仍报官方清单，用握手补齐能力，保留中转实际能路由的 id。
            let launched = session.applied.lock().ok().and_then(|a| a.get("model").cloned());
            let agent = meowo_agent::id::CLAUDE.as_str();
            let relay = env.iter()
                .find(|(name, _)| name == crate::profile::PROFILE_ENV)
                .and_then(|(_, profile)| {
                    let api = crate::profile::api_of(agent, profile)?;
                    let models = crate::relay::catalog::for_profile(agent, profile, &api)?.ok()?;
                    Some((api.model, models))
                });
            let (current, models) = match relay {
                Some((default, models)) => (launched.or_else(|| (!default.is_empty()).then_some(default)), Some(models)),
                None => (launched, None),
            };
            if let Some(options) = super::options::claude_models(&response, models, current) {
                super::options::set(sid, options);
            }
        }
        Err(e) => {
            let _ = stop(sid);
            return Err(format!("Claude 对话界面启动失败：{e}"));
        }
    }
    crate::watch::emit_board_changed(&app, "chat-claude-start");
    Ok(sid)
}

fn spawn_stderr_tail(stderr: std::process::ChildStderr, tail: Arc<Mutex<String>>) {
    let _ = std::thread::Builder::new()
        .name("claude-chat-stderr".into())
        .spawn(move || {
            let mut reader = BufReader::new(stderr);
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) > 0 {
                if let Ok(mut t) = tail.lock() {
                    // 启动失败时这段会显示给用户：带着的密钥先换掉（见 crate::redact）。
                    t.push_str(&crate::redact::redact(&line));
                    if t.len() > STDERR_TAIL {
                        let mut cut = t.len() - STDERR_TAIL;
                        while !t.is_char_boundary(cut) {
                            cut += 1;
                        }
                        t.drain(..cut);
                    }
                }
                line.clear();
            }
        });
}

fn spawn_reader(
    app: tauri::AppHandle,
    sid: i64,
    session: Arc<ClaudeSession>,
    stdout: Box<dyn Read + Send>,
) {
    let _ = std::thread::Builder::new()
        .name("claude-chat-reader".into())
        .spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = Vec::new();
            loop {
                line.clear();
                match reader
                    .by_ref()
                    .take(MAX_LINE as u64 + 1)
                    .read_until(b'\n', &mut line)
                {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                if line.len() > MAX_LINE {
                    let mut rest = Vec::new();
                    if reader.read_until(b'\n', &mut rest).is_err() {
                        break;
                    }
                    continue;
                }
                let Ok(msg) = serde_json::from_slice::<Value>(&line) else {
                    continue;
                };
                on_message(&app, sid, &session, msg);
            }
            on_closed(&app, sid, &session);
        });
}

fn on_message(app: &tauri::AppHandle, sid: i64, session: &Arc<ClaudeSession>, msg: Value) {
    if let Some(channel) = &session.coordinator {
        if msg["type"] == "control_request" {
            let request = &msg["request"];
            let worker_asks = channel.worker.is_some() && request["subtype"] == "can_use_tool";
            if (channel.restricted && !worker_asks) || request["subtype"] == "mcp_message" {
                coordinator::handle(sid, session, channel, &msg);
                return;
            }
        }
        if !channel.observe(sid, session, &msg) {
            channel.cancel();
            if let Ok(mut child) = session.child.lock() {
                let _ = child.kill();
            }
            return;
        }
    }
    if msg["type"] == "result"
        && (msg["session_id"] != session.claude_session_id || !get(sid).is_some_and(|s| Arc::ptr_eq(&s, session)))
    {
        return;
    }
    let outs = session.journal.lock().map(|mut j| j.on(&msg, crate::now_ms())).unwrap_or_default();
    crate::journal::write_outs(app, sid, outs);
    // 后台任务的结局通知：上一个进程派出、被打断后续上的子任务，结局挂在续跑那次调用下，适配器内存里对不上原委派。
    // 稍等会话文件落盘，再去补回日志里已中断的那条（chat::reconcile_delegations；没有已中断的委派时立刻返回）。
    if msg["type"] == "system" && msg["subtype"] == "task_notification" {
        let app = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(2));
            crate::chat::reconcile_delegations(&app, sid);
        });
    }
    match msg["type"].as_str().unwrap_or_default() {
        "control_response" => {
            let response = &msg["response"];
            let id = response["request_id"].as_str().unwrap_or_default();
            if let Some(tx) = session.pending.lock().ok().and_then(|mut p| p.remove(id)) {
                let _ = tx.send(response.clone());
            }
        }
        "control_request" => {
            let request_id = msg["request_id"].as_str().unwrap_or_default().to_string();
            let request = msg["request"].clone();
            if request["subtype"] != "can_use_tool" {
                // 没声明过的能力（hook 回调、SDK MCP 等）一律回错误，不让 CLI 干等。
                let subtype = request["subtype"].as_str().unwrap_or_default();
                let _ = session.write(&json!({"type": "control_response", "response": {
                    "subtype": "error", "request_id": request_id, "error": format!("Meowo 不支持 {subtype}"),
                }}));
                return;
            }
            // 请求到达这一刻 Claude 报告的权限模式：完全访问只在这一刻确实是 bypassPermissions 时代批。
            // stdout 按顺序读，此前的 system/init、切档应答都已记进 permission_mode。
            let mode_at_request = session.permission_mode.lock().ok().and_then(|m| m.clone());
            // 等人作答可能要几分钟，不能占着读线程。
            let session = session.clone();
            let Some(key) = session.open_requests.reserve(Some(request_id.clone())) else { return };
            let _ = std::thread::Builder::new()
                .name("claude-chat-permission".into())
                .spawn(move || {
                    let response = ask_permission(&session, sid, &key, &request, mode_at_request.as_deref());
                    session.open_requests.release(&key);
                    let _ = session.write(&json!({"type": "control_response", "response": {
                        "subtype": "success", "request_id": request_id, "response": response,
                    }}));
                });
        }
        // CLI 自己撤回了还没答的权限请求（回合被中断等）：卡片随之消失。
        "control_cancel_request" => {
            let id = msg["request_id"].as_str().unwrap_or_default();
            session.open_requests.cancel_key(&session.broker, id);
        }
        // 一个回合结束（含被中断、出错）：回到等待，最后一句回复写进 last_ai_text。
        // 出错的回合（is_error、subtype=error_*）在输入框上方说清原因，不让失败无声。
        "result" => {
            // 用户自己点的中断不是失败，不在输入框上方报错。
            let interrupted = session.interrupted.swap(false, std::sync::atomic::Ordering::Relaxed);
            if let Some(text) = result_error(&msg).filter(|_| !interrupted) {
                super::failure::report(sid, super::failure::classify(&text), "这一轮没有完成", Some(text));
            }
            if let Ok(store) = crate::open_store(&crate::db_path()) {
                let text = msg["result"].as_str().filter(|t| !t.trim().is_empty());
                let _ = store.finish_turn(sid, text, crate::now_ms());
            }
            crate::watch::emit_board_changed(app, "chat-claude-turn-done");
            if let Some(channel) = session.coordinator.as_ref().filter(|c| c.worker.is_some()) {
                channel.completed(app, sid, interrupted || result_error(&msg).is_some());
            } else {
                crate::delegation::turn_done(app, sid, &msg["user_message_uuids"]);
            }
        }
        // 第一回合开始时的 init 与之后的 commands_changed：命令目录以它为准（分得清命令和技能）。
        "system" => {
            session.note_permission_mode(msg["permissionMode"].as_str());
            session.settle_refused_full_access(sid, msg["permissionMode"].as_str());
            let known = super::commands::get(sid);
            if let Some(list) = super::commands::claude_system(&msg, known.as_deref()) {
                super::commands::set(sid, list);
            }
        }
        _ => {}
    }
}

fn on_closed(app: &tauri::AppHandle, sid: i64, session: &Arc<ClaudeSession>) {
    if let Ok(mut s) = sessions().lock() {
        if !s.get(&sid).is_some_and(|current| Arc::ptr_eq(current, session)) {
            return;
        }
        s.remove(&sid);
    } else {
        return;
    }
    super::commands::forget(sid);
    super::options::forget(sid);
    // 还在等应答的控制请求立即失败（drop 发送端），挂着的卡撤掉。
    if let Ok(mut p) = session.pending.lock() {
        p.clear();
    }
    session.open_requests.cancel_all(&session.broker, true);
    if let Some(token) = &session.mcp_token {
        session.broker.revoke_chat_token(token);
    }
    if let Ok(mut child) = session.child.lock() {
        crate::proc::kill_descendants(child.id());
        let _ = child.kill();
        let _ = child.wait();
    }
    let outs = session.journal.lock().map(|mut j| j.on_closed(crate::now_ms())).unwrap_or_default();
    crate::journal::write_outs(app, sid, outs);
    // 不是用户结束的：进程意外退出（崩溃、未登录、被杀），附上 stderr 末尾说清原因。
    if !session.stopping.load(std::sync::atomic::Ordering::Relaxed) {
        let tail = session.stderr_tail.lock().map(|t| t.clone()).unwrap_or_default();
        let kind = super::failure::classify(&tail);
        super::failure::report(sid, kind, "Claude 进程意外退出", Some(tail));
    }
    if let Ok(store) = crate::open_store(&crate::db_path()) {
        let _ = store.end_session(sid, crate::now_ms());
    }
    super::adapter::unbind(sid, super::adapter::Kind::Claude);
    crate::delegation::closed(app, sid);
    crate::watch::emit_board_changed(app, "chat-claude-closed");
}

/// 发一句话：写进 stdin 就返回，回合结束由 `result` 消息收。支持原生图片多模态附件。
pub(crate) fn prompt(app: tauri::AppHandle, session_id: i64, input: super::adapter::PromptInput) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    // 老会话（改动前开的、恢复的、分叉的）先从 transcript 导入一次，免得新回合先占了日志、旧内容再也导不进来。
    crate::chat::ensure_journal_for(session_id);
    let worker = session.coordinator.as_ref().is_some_and(|c| c.worker.is_some());
    if worker {
        if !input.is_delegation() || !crate::delegation::can_deliver(session_id, &session.claude_session_id) {
            return Err("delegation/locked".into());
        }
    } else if session.coordinator.as_ref().is_none_or(|channel| !channel.restricted) {
        apply_selections(&session, session_id)?;
    }
    let uuid = new_uuid()?;
    let mut journal = session.journal.lock().map_err(|error| error.to_string())?;
    if let Some(channel) = &session.coordinator {
        channel.begin(session_id, &session, &uuid)?;
    }
    if let Ok(store) = crate::open_store(&crate::db_path()) {
        input.record_start(&store, session_id, crate::now_ms());
    }
    crate::watch::emit_board_changed(&app, "chat-claude-prompt");
    session.interrupted.store(false, std::sync::atomic::Ordering::Relaxed);
    if input.is_delegation() && !worker {
        crate::delegation::track_receipt(session_id, &uuid);
    }
    session.write(&user_message_input(&session.claude_session_id, &uuid, &input))?;
    // 写进去了才记：写失败（进程刚退出）这句由调用方退回排队，日志里不留一句没发出的话。
    let outs = if input.is_delegation() {
        journal.begin_delivery(&uuid, crate::now_ms())
    } else {
        journal.begin_prompt(&input.to_plain_text(), &uuid, crate::now_ms())
    };
    drop(journal);
    crate::journal::write_outs(&app, session_id, outs);
    if !input.is_delegation() && !session.coordinator.as_ref().is_some_and(|channel| channel.restricted) {
        request_title(&app, session_id, &session, &input.to_plain_text());
    }
    Ok(())
}

/// 请 Claude 给会话起标题。终端里的 Claude 首句后自己起（transcript 里的 `ai-title`），SDK 模式
/// （`-p --input-format stream-json`）不起，要宿主发 `generate_session_title`（Agent SDK 的
/// `generateSessionTitle`），见 [`super::title`]。`persist` 让 Claude 把标题写进 transcript：恢复、
/// 换到终端继续时还在，侧栏读 transcript 也读得到。
/// 每个进程只起一次（终端 Claude 的标题也从不再变）；失败（老 CLI 不认、超时）清标记，下一句再试。
fn request_title(app: &tauri::AppHandle, sid: i64, session: &Arc<ClaudeSession>, text: &str) {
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
        .name("claude-chat-title".into())
        .spawn(move || {
            let title = worker
                .control(title_request(&description), Some(super::title::TIMEOUT))
                .ok()
                .and_then(|r| title_of(&r));
            match title {
                Some(title) => super::title::adopt(&app, sid, &title),
                None => worker.titled.failed(),
            }
        });
    if spawned.is_err() {
        session.titled.failed();
    }
}

/// 起标题的控制请求（CLI 2.1.339 实测：回 `{"title":"…"}`，persist 时 transcript 多一行 `ai-title`）。
fn title_request(description: &str) -> Value {
    json!({"subtype": "generate_session_title", "description": description, "persist": true})
}

/// 应答里的标题；空白当没有。
fn title_of(response: &Value) -> Option<String> {
    response["title"].as_str().and_then(super::title::clean)
}

/// transcript 里已经有标题（`ai-title` 或改名留下的 `custom-title`）。
fn transcript_has_title(cwd: &str, claude_id: &str) -> bool {
    super::title::agent_has_title("claude", cwd, claude_id)
}

/// 启动参数里的 `--model`：进程起来时就是这个模型，存档里选的相同就不必再写。
fn launched_model(argv: &[String]) -> HashMap<String, String> {
    argv.iter().enumerate().rev().find_map(|(i, arg)| {
        if arg == "--model" { argv.get(i+1).map(String::as_str) } else { arg.strip_prefix("--model=") }
    })
        .filter(|model| !model.is_empty() && !model.starts_with('-'))
        .map(|model| HashMap::from([("model".to_string(), model.into())]))
        .unwrap_or_default()
}

/// 存档里选的模型、思考档与已写给 Claude 的不同：发消息前用控制请求写过去（`set_model`、
/// `apply_flag_settings{effortLevel}`，Claude 2.1.334 实测，agents/probes/claude-set-model-effort.jsonl）。
/// 模型写不进去就返回错误、这句话不发（规则见 [`super::unapplied`]）；选择留着，下一句再试。
fn apply_selections(session: &ClaudeSession, sid: i64) -> Result<(), String> {
    let mut selections = crate::session_settings::stored_selections_of(sid);
    match super::options::turn_effort(sid, selections.get("model").map(String::as_str), selections.get("effort").map(String::as_str)) {
        Some(level) => { selections.insert("effort".into(), level); }
        None => { selections.remove("effort"); }
    }
    let applied = session.applied.lock().map(|a| a.clone()).unwrap_or_default();
    let writes = claude_writes(&selections, &applied).into_iter().map(|(key, request, setting)| (setting, (key, request)));
    super::unapplied::write_all(
        writes,
        |(key, request)| {
            let written = session.control(request, Some(SETTING_TIMEOUT)).map(|_| ());
            if let Ok(mut applied) = session.applied.lock() {
                record_write(&mut applied, key, selections.get(key), written.is_ok());
            }
            written
        },
        |e| super::unapplied::report_effort(sid, "Claude", &e),
    )
    .map_err(|(setting, e)| super::unapplied::refusal(setting, &e))
}

/// `set_model` 会先向服务商发一次校验请求（2.1.353 实测），慢的中转要好几秒；没等到就不发这句话，所以放宽。
const SETTING_TIMEOUT: Duration = Duration::from_secs(30);

/// 记下写给 Claude 的值。没成功的一律忘掉旧值：超时的那次可能稍后才生效，还当成旧值的话，用户换回原来的
/// 模型时会以为没有变化、不再写，消息就发给了刚才那个模型。
fn record_write(applied: &mut HashMap<String, String>, key: &str, value: Option<&String>, written: bool) {
    match value.filter(|_| written) {
        Some(value) => { applied.insert(key.to_string(), value.clone()); }
        None => { applied.remove(key); }
    }
}

/// 要写的控制请求：(存档键, 请求, 是哪一项设置)。
pub(crate) fn claude_writes(
    selections: &HashMap<String, String>,
    applied: &HashMap<String, String>,
) -> Vec<(&'static str, Value, Setting)> {
    let mut out = Vec::new();
    let changed = |key: &str| selections.get(key).filter(|v| applied.get(key) != Some(*v));
    if let Some(model) = changed("model") {
        out.push(("model", json!({"subtype": "set_model", "model": model}), Setting::Model));
    }
    // Claude Code 2.1.352 实测 set_model 会沿用上次写入的档位，显式发 null 才恢复模型默认值。
    let effort = selections.get("effort");
    if effort != applied.get("effort") {
        out.push(("effort", json!({"subtype": "apply_flag_settings", "settings": {"effortLevel": effort}}), Setting::Effort));
    }
    out
}

#[cfg(test)]
mod option_tests {
    use super::*;

    #[test]
    fn relay_review_clears_previous_effort_after_model_change() {
        let applied = HashMap::from([("model".into(), "opus".into()), ("effort".into(), "low".into())]);
        let next = HashMap::from([("model".into(), "sonnet".into())]);
        let writes = claude_writes(&next, &applied);
        assert_eq!(writes.len(), 2);
        assert_eq!(writes[0].1["subtype"], "set_model");
        assert_eq!(writes[1].1, json!({"subtype":"apply_flag_settings","settings":{"effortLevel": null}}));
        assert!(claude_writes(&next, &next).is_empty());
    }

    #[test]
    fn only_changed_selections_become_control_requests() {
        let picked = HashMap::from([("model".to_string(), "sonnet".to_string()), ("effort".to_string(), "low".to_string())]);
        let applied = HashMap::from([("model".to_string(), "sonnet".to_string())]);
        let writes = claude_writes(&picked, &applied);
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].1, json!({"subtype": "apply_flag_settings", "settings": {"effortLevel": "low"}}));
        assert_eq!(launched_model(&["claude".into(), "--model".into(), "opus".into()]).get("model").map(String::as_str), Some("opus"));
    }

    #[test]
    fn going_back_to_the_old_model_after_a_failed_switch_is_written_again() {
        let old = HashMap::from([("model".to_string(), "opus".to_string())]);
        let mut applied = old.clone();
        record_write(&mut applied, "model", Some(&"sonnet".to_string()), false);
        assert_eq!(claude_writes(&old, &applied)[0].1["model"], "opus");
        record_write(&mut applied, "model", old.get("model"), true);
        assert!(claude_writes(&old, &applied).is_empty());
    }

    #[test]
    fn title_reply_is_read_from_the_control_response() {
        assert_eq!(title_of(&json!({"title": "  排查标题  "})).as_deref(), Some("排查标题"));
        assert_eq!(title_of(&json!({"title": " "})), None);
        assert_eq!(title_of(&json!({})), None);
    }

    #[test]
    fn user_message_input_encodes_images_and_falls_back_non_images() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("demo.png");
        let txt = dir.path().join("notes.txt");
        std::fs::write(&png, b"\x89PNG\r\n").unwrap();
        std::fs::write(&txt, b"hello").unwrap();
        let msg = user_message_input(
            "sess-1",
            "u-1",
            &crate::acp::adapter::PromptInput::user(
                "describe this".into(),
                vec![png.to_string_lossy().into_owned(), txt.to_string_lossy().into_owned()],
            ),
        );
        let content = msg["message"]["content"].as_array().unwrap();
        assert_eq!(content.len(), 2);
        assert_eq!(content[0]["type"], "text");
        assert!(content[0]["text"].as_str().unwrap().contains("describe this"));
        assert!(content[0]["text"].as_str().unwrap().contains("notes.txt"));
        assert_eq!(content[1]["type"], "image");
        assert_eq!(content[1]["source"]["type"], "base64");
        assert_eq!(content[1]["source"]["media_type"], "image/png");
    }

    /// 真机探针：用对话宿主同一套参数拉起本机 claude，发一句话再发起标题请求，确认回了标题、
    /// transcript 里有了标题（[`transcript_has_title`] 认得出）。会花一次很小的模型调用。
    /// 跑法：`CLAUDE_CONFIG_DIR=<已登录的配置目录> cargo test -p meowo-app --lib probe_generate_session_title -- --ignored`
    #[test]
    #[ignore]
    fn probe_generate_session_title() {
        let cwd = std::env::temp_dir().join(format!("meowo-title-probe-{}", std::process::id()));
        std::fs::create_dir_all(&cwd).unwrap();
        let id = new_uuid().unwrap();
        let mut args = launch_args(&["--model".into(), "haiku".into()], None, &id);
        args.retain(|a| a != "--permission-prompt-tool" && a != "stdio");
        let mut cmd = Command::new("claude");
        cmd.args(&args).current_dir(&cwd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        crate::clean_env::strip_inherited_agent_env_cmd(&mut cmd, true);
        let mut child = cmd.spawn().expect("本机要装有 claude");
        let mut stdin = child.stdin.take().unwrap();
        let (tx, rx) = channel::<Value>();
        let stdout = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Ok(v) = serde_json::from_str::<Value>(&line) {
                    let _ = tx.send(v);
                }
            }
        });
        let mut send = |v: Value| writeln!(stdin, "{v}").and_then(|_| stdin.flush()).unwrap();
        let wait = |pred: &dyn Fn(&Value) -> bool| loop {
            let v = rx.recv_timeout(Duration::from_secs(120)).expect("claude 没有应答");
            if pred(&v) {
                return v;
            }
        };
        send(json!({"type": "control_request", "request_id": "i", "request": {"subtype": "initialize", "hooks": null}}));
        wait(&|v| v["type"] == "control_response");
        let text = "帮我查一下为什么会话标题创建后不随总结更新，只回 OK";
        send(user_message(&id, &new_uuid().unwrap(), text));
        send(json!({"type": "control_request", "request_id": "t", "request": title_request(text)}));
        let reply = wait(&|v| v["type"] == "control_response" && v["response"]["request_id"] == "t");
        let title = title_of(&reply["response"]["response"]);
        wait(&|v| v["type"] == "result");
        let _ = child.kill();
        let _ = child.wait();
        let persisted = transcript_has_title(cwd.to_str().unwrap(), &id);
        let _ = std::fs::remove_dir_all(&cwd);
        eprintln!("标题：{title:?}，transcript 有标题：{persisted}");
        assert!(title.is_some(), "应答：{reply}");
        assert!(persisted);
    }
}

/// `uuid` 由宿主定：CLI 接收这句时原样回显（`--replay-user-messages`），日志据此定它属于哪个回合。
#[cfg(test)]
pub(crate) fn user_message(claude_session_id: &str, uuid: &str, text: &str) -> Value {
    user_message_input(claude_session_id, uuid, &super::adapter::PromptInput::plain(text.to_string()))
}

/// 组装 Claude stream-json `user` 帧：图片附件编为 Anthropic base64 `image` 块直传模型，
/// 非图片或读取失败回退为路径文本，保证零丢失。
pub(crate) fn user_message_input(
    claude_session_id: &str,
    uuid: &str,
    input: &super::adapter::PromptInput,
) -> Value {
    use base64::Engine as _;
    let mut blocks: Vec<Value> = Vec::new();
    let mut fallback_paths: Vec<&str> = Vec::new();
    for path_str in &input.attachments {
        let path = std::path::Path::new(path_str);
        if let Some(mime) = super::adapter::image_mime(path) {
            if let Ok(bytes) = std::fs::read(path) {
                let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
                blocks.push(json!({
                    "type": "image",
                    "source": {
                        "type": "base64",
                        "media_type": mime,
                        "data": encoded,
                    }
                }));
                continue;
            }
        }
        fallback_paths.push(path_str.as_str());
    }
    let text = input.wire_text(fallback_paths);
    if !text.is_empty() || blocks.is_empty() {
        blocks.insert(0, json!({"type": "text", "text": text}));
    }
    json!({
        "type": "user",
        "uuid": uuid,
        "message": {"role": "user", "content": blocks},
        "parent_tool_use_id": null,
        "session_id": claude_session_id,
    })
}

/// 中断当前回合：控制请求 `interrupt`，挂着的卡一并撤掉（CLI 随后发 `result` 收回合）。
///
/// 回合中插的话 CLI 还没接收的，中断后它会接着跑（2.1.335 实测，停止了却又开始回答）。所以按 `cancelClaudeTurn`（取自 Orca，MIT）的做法：CLI 声明了 `interrupt_cancel_queued_v1` 就让 interrupt 一并撤下（回执 `cancelled`），
/// 否则按回执里的 `still_queued` 逐条 `cancel_async_message`。撤下来的从时间线收掉、原文退回排队（同 D9，
/// 停止后先不发，用户可以改了再发）。等回执要时间，放到后台线程，停止按钮立即返回。
pub(crate) fn cancel(session_id: i64) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    if let Some(channel) = &session.coordinator {
        channel.cancel();
    }
    session.interrupted.store(true, std::sync::atomic::Ordering::Relaxed);
    if let Ok(mut j) = session.journal.lock() {
        j.on_cancel();
    }
    session.open_requests.cancel_all(&session.broker, false);
    let wait = Some(Duration::from_secs(5));
    let atomic = session.cancel_queued_supported.load(Ordering::Relaxed);
    let mut request = json!({"subtype": "interrupt"});
    if atomic {
        request["cancel_queued"] = json!(true);
    }
    let rx = {
        let (tx, rx) = channel();
        let session = session.clone();
        std::thread::Builder::new()
            .name("claude-chat-interrupt".into())
            .spawn(move || {
                let receipt = session.control(request, wait);
                let _ = tx.send(receipt.is_ok());
                let Ok(receipt) = receipt else { return };
                let strings = |v: &Value| -> Vec<String> {
                    v.as_array().map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default()
                };
                let withdrawn: Vec<String> = if atomic {
                    strings(&receipt["cancelled"])
                } else {
                    strings(&receipt["still_queued"])
                        .into_iter()
                        .filter(|uuid| {
                            session
                                .control(json!({"subtype": "cancel_async_message", "message_uuid": uuid}), wait)
                                .is_ok_and(|r| r["cancelled"].as_bool() == Some(true))
                        })
                        .collect()
                };
                if withdrawn.is_empty() {
                    return;
                }
                let (outs, texts) = session.journal.lock().map(|mut j| j.take_dropped(&withdrawn)).unwrap_or_default();
                crate::journal::write_outs(&session.app, session_id, outs);
                crate::prompt_queue::hold_front(&session.app, session_id, texts);
                // 退回的先扣着，不让排队在回合结束后又自动发出去（停止就是不要它跑）。
                crate::prompt_queue::pause(&session.app, session_id);
            })
            .map_err(|e| e.to_string())?;
        rx
    };
    // 写不进去（进程刚退出）照实报错；写进去了就返回，回执在后台处理。
    match rx.recv_timeout(Duration::from_millis(200)) {
        Ok(false) => Err("Claude 没有接受中断".into()),
        _ => Ok(()),
    }
}

/// 桌面端执行者输入框手动调整模型/思考档/权限档；返回 `true` 表示工具集变化或热切失败，
/// 需由调用方在空闲时关闭进程，下次发消息或恢复时按数据库记录重开。
pub(crate) fn update_worker_settings(
    sid: i64,
    task: &meowo_protocol::delegation::Delegation,
) -> Result<bool, String> {
    let session = get(sid).ok_or("delegation/unavailable")?;
    let channel = session.coordinator.as_ref().ok_or("delegation/locked")?;
    if channel.worker.is_none() {
        return Err("delegation/locked".into());
    }
    let eff_mode = worker::effective_mode(task.workspace_write, task.permission_mode.as_deref());
    let target_write = worker::effective_write(task.workspace_write, task.permission_mode.as_deref());
    let target_model = task
        .model
        .as_deref()
        .filter(|m| *m != crate::delegation::DEFAULT_MODEL);
    let mode_needs_restart = target_write != channel.launched_write
        || (eff_mode == "bypassPermissions" && channel.launched_mode != "bypassPermissions");
    if task.state == meowo_protocol::delegation::DelegationState::Running {
        let current_model = channel.model.lock().ok().and_then(|m| m.clone());
        let model_changed = target_model.is_some_and(|m| current_model.as_deref() != Some(m));
        if mode_needs_restart || model_changed || task.permission_mode.as_deref() != channel.worker_explicit_mode() {
            channel.restart_pending.store(true, Ordering::SeqCst);
        }
        return Ok(false);
    }
    if mode_needs_restart {
        channel.restart_pending.store(true, Ordering::SeqCst);
        return Ok(true);
    }
    if let Some(model) = target_model {
        let current_model = channel.model.lock().ok().and_then(|m| m.clone());
        if current_model.as_deref() != Some(model) {
            if session
                .control(json!({"subtype": "set_model", "model": model}), Some(SETTING_TIMEOUT))
                .is_err()
            {
                channel.restart_pending.store(true, Ordering::SeqCst);
                return Ok(true);
            }
            let resolved = dispatch::resolved(&session);
            let pinned = worker::concrete_model(model);
            if resolved.is_none() || pinned.is_some_and(|p| resolved.as_deref() != Some(p)) {
                channel.restart_pending.store(true, Ordering::SeqCst);
                return Ok(true);
            }
            if let Ok(mut known) = channel.model.lock() {
                *known = resolved;
            }
            if let Ok(mut applied) = session.applied.lock() {
                let model = model.to_string();
                record_write(&mut applied, "model", Some(&model), true);
            }
        }
    }
    if let Some(valid_mode) = task.permission_mode.as_deref().and_then(worker::valid_explicit_mode) {
        if channel.worker_explicit_mode() != Some(valid_mode) {
            channel.begin_worker_mode_switch(valid_mode);
            let switched = session
                .control(
                    json!({"subtype": "set_permission_mode", "mode": valid_mode}),
                    Some(Duration::from_secs(10)),
                )
                .is_ok();
            if switched {
                channel.finish_worker_mode_switch(Some(valid_mode));
                session.note_permission_mode(Some(valid_mode));
            } else {
                channel.finish_worker_mode_switch(None);
                channel.restart_pending.store(true, Ordering::SeqCst);
                return Ok(true);
            }
        }
    }
    let next_effort = task.effort.as_deref().filter(|e| !e.is_empty()).map(str::to_string);
    let current_effort = session.applied.lock().ok().and_then(|a| a.get("effort").cloned());
    if next_effort != current_effort {
        let written = session
            .control(
                json!({"subtype": "apply_flag_settings", "settings": {"effortLevel": next_effort}}),
                Some(SETTING_TIMEOUT),
            )
            .is_ok();
        if let Ok(mut applied) = session.applied.lock() {
            record_write(&mut applied, "effort", next_effort.as_ref(), written);
        }
    }
    channel.restart_pending.store(false, Ordering::SeqCst);
    Ok(false)
}

/// 会话进行中改权限模式（`default`、`acceptEdits`、`auto`、`plan`）：控制请求 `set_permission_mode`，
/// 对话里切档。等 CLI 应答，失败报错。
pub(crate) fn set_permission_mode(session_id: i64, mode: &str) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    if session.coordinator.as_ref().is_some_and(|channel| channel.restricted) {
        return Err("delegation/locked".into());
    }
    session.control(
        json!({"subtype": "set_permission_mode", "mode": mode}),
        Some(Duration::from_secs(10)),
    )?;
    // 切进来的都不是完全访问（进完全访问要启动参数，下次打开生效）：宿主不再替用户答权限请求。
    session.full_access.store(false, Ordering::SeqCst);
    session.note_permission_mode(Some(mode));
    Ok(())
}

/// 底栏的模式值：CLI 当前的权限模式（维度 `permission`，同终端会话从 transcript 的 permissionMode 读）。
pub(crate) fn reported_modes(sid: i64) -> Vec<(String, String)> {
    let Some(session) = get(sid) else { return Vec::new() };
    let mode = session.permission_mode.lock().ok().and_then(|m| m.clone());
    mode.map(|m| vec![("permission".to_string(), m)]).unwrap_or_default()
}

/// 结束 Claude 进程。会话行由读线程收尾成 ended；之后「恢复」在终端里 `claude --resume <id>`。
pub(crate) fn stop(session_id: i64) -> Result<(), String> {
    let session = get(session_id).ok_or("对话界面会话已结束")?;
    session.stopping.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut child = session.child.lock().map_err(|_| "Claude 进程锁失效")?;
    crate::proc::kill_descendants(child.id());
    child.kill().map_err(|e| e.to_string())?;
    let _ = child.wait();
    Ok(())
}

/// 一个 `can_use_tool` 走现有审批卡，返回控制应答里的 `response`（`behavior` allow/deny）。
fn ask_permission(
    session: &Arc<ClaudeSession>,
    sid: i64,
    control_id: &str,
    request: &Value,
    mode_at_request: Option<&str>,
) -> Value {
    if let Some((channel, worker)) = session.coordinator.as_ref().and_then(|c| Some((c, c.worker.as_ref()?))) {
        return worker::permit(session, worker, channel, sid, control_id, request);
    }
    if full_access_answers(session.full_access.load(Ordering::SeqCst), mode_at_request, request) {
        return permission_response(&ApprovalDecision::Allow, &request["input"]);
    }
    let card = approval_request(sid, request);
    // 计划审批（ExitPlanMode）：卡片标明是计划，带计划正文。
    let plan = (request["tool_name"].as_str() == Some("ExitPlanMode"))
        .then(|| request["input"]["plan"].as_str().unwrap_or_default().to_string());
    let subject = plan.clone().map_or(super::requests::Subject::Tool, super::requests::Subject::Plan);
    let decision = session.open_requests.hold(control_id, &card.request_id, || {
        super::requests::hold(&session.app, &session.broker, &card, subject, APPROVAL_TIMEOUT)
    });
    if plan.is_some() && matches!(decision, ApprovalDecision::Allow | ApprovalDecision::AllowWithPermissions(_)) {
        session.leave_plan(sid);
    }
    permission_response(&decision, &request["input"])
}

/// 提问和计划批准要的是用户的回答，不是一次授权：完全访问也不替用户答。
const USER_ANSWERED_TOOLS: &[&str] = &["AskUserQuestion", "ExitPlanMode"];

/// 这个权限请求能不能由完全访问直接允许。三条同时成立才行：
/// - 用户选的是完全访问（且会话里没有收紧过）；
/// - 请求到达那一刻 Claude 自己报告的模式是 `bypassPermissions`。Claude 的设置关掉 bypass（托管设置
///   `permissions.disableBypassPermissionsMode`）时 CLI 会降级运行并照常发请求，宿主不能替它把关掉的门打开；
///   计划模式里发来的请求同理，只有写计划文件例外（见 [`writes_plan_file`]）；
/// - 不是提问、计划批准，也没有带 `requires_user_interaction`（这类卡片本身就是让人回答的地方）。
fn full_access_answers(full_access: bool, mode_at_request: Option<&str>, request: &Value) -> bool {
    let tool = request["tool_name"].as_str().unwrap_or_default();
    let needs_user = USER_ANSWERED_TOOLS.contains(&tool)
        || request["requires_user_interaction"].as_bool() == Some(true)
        || request["requiresUserInteraction"].as_bool() == Some(true);
    let mode_ok = match mode_at_request {
        Some("bypassPermissions") => true,
        Some("plan") => writes_plan_file(request),
        _ => false,
    };
    full_access && mode_ok && !needs_user
}

/// 计划模式里写计划文件（Claude 配置目录下 `plans/<名字>.md`）。SDK 模式下 Claude 写它也要发权限请求
///（2.1.340 实测：完全访问的会话里模型自己进计划模式，写计划文件弹了一张审批卡），而计划模式只许写这一个文件，
/// 完全访问的用户不该为它点一次。只认 Write/Edit、`.md`、直接上级目录叫 `plans`；别的写入照旧交给人。
fn writes_plan_file(request: &Value) -> bool {
    let tool = request["tool_name"].as_str().unwrap_or_default();
    let Some(path) = request["input"]["file_path"].as_str() else { return false };
    // 两种分隔符都认，不靠 std::path：macOS 上它不把 `\` 当分隔符（CI macOS 实测）。
    let mut parts = path.rsplit(['/', '\\']);
    let (Some(name), Some(dir)) = (parts.next(), parts.next()) else { return false };
    matches!(tool, "Write" | "Edit") && name.to_ascii_lowercase().ends_with(".md") && name.len() > 3 && dir == "plans"
}

/// 用户选了完全访问，Claude 却报告了别的模式（不算计划模式：完全访问 + 计划栏启动时先在计划里）。
fn full_access_refused(full_access: bool, reported: Option<&str>) -> bool {
    full_access && reported.is_some_and(|m| !m.is_empty() && m != "bypassPermissions" && m != "plan")
}

/// 批准计划后要切回的权限模式：存档里选的权限档（会话里能切的那几档），否则会话打开时的模式，
/// 打开时就在计划里则回到 `default`（每次改动都问）。规则取自 Orca 的 claudePlanApprovalMode（MIT）。
fn mode_after_plan(picked: Option<&str>, opened: Option<&str>, full_access: bool) -> String {
    const LIVE: &[&str] = &["default", "acceptEdits", "auto", "dontAsk"];
    // 带着完全访问启动的进程：计划批准后回到 bypassPermissions（进程带了启动参数，切得回去）。
    if full_access {
        return "bypassPermissions".to_string();
    }
    picked
        .filter(|m| LIVE.contains(m))
        .or(opened.filter(|m| LIVE.contains(m)))
        .unwrap_or("default")
        .to_string()
}

pub(crate) fn approval_request(sid: i64, request: &Value) -> ApprovalRequest {
    let tool = request["tool_name"].as_str().unwrap_or("Tool");
    let question = tool == "AskUserQuestion";
    let input = &request["input"];
    // 卡片只写 Claude 自己报的事实：说明、为什么要问（decision_reason）、要碰的路径（blocked_path）。
    // 不从命令文本里猜路径。
    let mut description = ["description", "title"]
        .iter()
        .find_map(|k| request[k].as_str())
        .or_else(|| input["description"].as_str())
        .or_else(|| request["decision_reason"].as_str())
        .filter(|d| !d.trim().is_empty())
        .map(str::to_string);
    if let Some(path) = request["blocked_path"].as_str().filter(|p| !p.trim().is_empty()) {
        let line = format!("需要访问：{path}");
        description = Some(match description {
            Some(d) => format!("{d}\n{line}"),
            None => line,
        });
    }
    ApprovalRequest {
        session_id: sid,
        // 普通权限请求带 ACP 前缀：运行时作答据此放行（pty.rs runtime_request_kind）。提问不带，按
        // Claude 插件的提问能力出表单。
        request_id: format!(
            "{}{sid}-{}-{}",
            if question {
                "chat-q-"
            } else {
                super::REQUEST_PREFIX
            },
            request["tool_use_id"].as_str().unwrap_or_default(),
            crate::now_ms()
        ),
        provider: "claude".into(),
        tool_name: tool.to_string(),
        description,
        input: serde_json::to_string_pretty(input).unwrap_or_else(|_| "{}".into()),
        permission_suggestions: request["permission_suggestions"]
            .as_array()
            .cloned()
            .unwrap_or_default(),
        pre_tool_use: question,
    }
}

/// `result` 消息是不是出错收场，是就返回给用户看的原话。中断（error_during_execution 且用户点了中断）
/// 也会走到这里，但那时 CLI 不带 is_error，只有 subtype；只把带 is_error 或 errors 的当失败。
pub(crate) fn result_error(msg: &Value) -> Option<String> {
    // `[ede_diagnostic] …` 是 CLI 的内部诊断行（回合以 tool_use 收场等），不是给用户看的原因。
    let errors: Vec<&str> = msg["errors"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter(|e| !e.trim_start().starts_with("[ede_diagnostic]"))
                .collect()
        })
        .unwrap_or_default();
    if msg["is_error"].as_bool() != Some(true) && errors.is_empty() {
        return None;
    }
    let text = if errors.is_empty() {
        msg["result"].as_str().unwrap_or_default().to_string()
    } else {
        errors.join("\n")
    };
    let text = text.trim().to_string();
    Some(if text.is_empty() {
        msg["subtype"].as_str().unwrap_or("error").to_string()
    } else {
        text
    })
}

/// 审批卡的决定 → `can_use_tool` 的应答。允许时把原参数原样交回（`updatedInput` 必填）；提问的答案
/// 并进 `answers`（与 hook 代答同一形状）；没人答、被撤回按拒绝回，不替用户放行。
pub(crate) fn permission_response(decision: &ApprovalDecision, input: &Value) -> Value {
    let input = if input.is_object() {
        input.clone()
    } else {
        json!({})
    };
    match decision {
        ApprovalDecision::Allow => json!({"behavior": "allow", "updatedInput": input}),
        ApprovalDecision::AllowWithPermissions(perms) => {
            json!({"behavior": "allow", "updatedInput": input, "updatedPermissions": perms})
        }
        ApprovalDecision::Answer(answers) => {
            let mut input = input;
            input["answers"] = Value::Object(answers.clone());
            json!({"behavior": "allow", "updatedInput": input})
        }
        ApprovalDecision::Deny | ApprovalDecision::DenyWith(_) => {
            json!({"behavior": "deny", "message": decision.message_for_model().unwrap_or_default()})
        }
        ApprovalDecision::Pass => {
            json!({"behavior": "deny", "message": "No answer in Meowo.", "interrupt": true})
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_access_answers_only_in_bypass_and_never_user_answers() {
        let bash = json!({"tool_name": "Bash", "input": {"command": "ls"}});
        assert!(full_access_answers(true, Some("bypassPermissions"), &bash));
        // 用户没选完全访问，或请求到达时 Claude 不在 bypass（设置关掉了 bypass 被降级、计划模式里）：交给人。
        assert!(!full_access_answers(false, Some("bypassPermissions"), &bash));
        assert!(!full_access_answers(true, Some("default"), &bash));
        assert!(!full_access_answers(true, Some("plan"), &bash));
        // 计划模式里只放行写计划文件；写别的文件、或没选完全访问，照旧交给人。
        let plan_file = json!({"tool_name": "Write", "input": {"file_path": "C:\\Users\\u\\.claude\\plans\\quiet-candle.md", "content": "x"}});
        assert!(full_access_answers(true, Some("plan"), &plan_file));
        assert!(!full_access_answers(false, Some("plan"), &plan_file));
        assert!(!full_access_answers(true, Some("default"), &plan_file));
        let other = json!({"tool_name": "Write", "input": {"file_path": "C:\\repo\\hello.txt", "content": "x"}});
        assert!(!full_access_answers(true, Some("plan"), &other));
        let unix_plan = json!({"tool_name": "Edit", "input": {"file_path": "/Users/u/.claude/plans/quiet-candle.md"}});
        assert!(full_access_answers(true, Some("plan"), &unix_plan));
        let not_md = json!({"tool_name": "Write", "input": {"file_path": "/home/u/.claude/plans/run.sh"}});
        assert!(!full_access_answers(true, Some("plan"), &not_md));
        let bash_plans = json!({"tool_name": "Bash", "input": {"command": "rm -rf /", "file_path": "/x/plans/a.md"}});
        assert!(!full_access_answers(true, Some("plan"), &bash_plans));
        assert!(!full_access_answers(true, None, &bash));
        // 提问、计划批准、要求用户交互的请求：完全访问也交给人。
        for tool in ["AskUserQuestion", "ExitPlanMode"] {
            assert!(!full_access_answers(true, Some("bypassPermissions"), &json!({"tool_name": tool})), "{tool}");
        }
        let interactive = json!({"tool_name": "mcp__x__login", "requires_user_interaction": true});
        assert!(!full_access_answers(true, Some("bypassPermissions"), &interactive));
    }

    #[test]
    fn full_access_refusal_is_any_reported_mode_but_bypass_or_plan() {
        assert!(full_access_refused(true, Some("default")));
        assert!(full_access_refused(true, Some("acceptEdits")));
        assert!(!full_access_refused(true, Some("bypassPermissions")));
        assert!(!full_access_refused(true, Some("plan")));
        assert!(!full_access_refused(true, None));
        assert!(!full_access_refused(false, Some("default")));
    }

    #[test]
    fn plan_approval_in_full_access_returns_to_bypass() {
        assert_eq!(mode_after_plan(Some("bypassPermissions"), Some("plan"), true), "bypassPermissions");
    }

    #[test]
    fn plan_approval_returns_to_the_picked_or_opened_mode() {
        assert_eq!(mode_after_plan(Some("acceptEdits"), Some("default"), false), "acceptEdits");
        // 存档里是「使用自己的设置」：按打开时的模式。
        assert_eq!(mode_after_plan(Some("own"), Some("auto"), false), "auto");
        // 打开时就在计划里、也没选过：回到每次改动都问。
        assert_eq!(mode_after_plan(None, Some("plan"), false), "default");
        assert_eq!(mode_after_plan(None, None, false), "default");
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn owned_flags_are_stripped_and_plan_kept() {
        let tail = s(&[
            "--model",
            "opus",
            "--permission-mode",
            "default",
            "--add-dir",
            "D:/x",
            "-p",
            "--dangerously-skip-permissions",
            "--resume=abc",
            "--permission-mode",
            "plan",
            "--verbose",
        ]);
        assert_eq!(
            strip_owned_args(&tail),
            s(&[
                "--model",
                "opus",
                "--add-dir",
                "D:/x",
                "--permission-mode",
                "plan"
            ])
        );
    }

    #[test]
    fn launch_args_put_tier_first_and_protocol_last() {
        use meowo_agent::acp::AcpTier;
        let args = launch_args(&s(&["--model", "opus"]), Some(AcpTier::FullAccess), "id-1");
        assert_eq!(
            &args[..3],
            s(&["--dangerously-skip-permissions", "--model", "opus"]).as_slice()
        );
        assert!(args
            .windows(2)
            .any(|w| w == ["--input-format", "stream-json"]));
        assert!(args
            .windows(2)
            .any(|w| w == ["--permission-prompt-tool", "stdio"]));
        assert_eq!(
            &args[args.len() - 2..],
            s(&["--session-id", "id-1"]).as_slice()
        );
        // 跟 Claude 自己的设置：不传权限参数。
        let own = launch_args(&[], None, "id-2");
        assert!(!own
            .iter()
            .any(|a| a.contains("permission-mode") || a.contains("dangerously")));
    }

    /// 真机：本机装了 claude 时手动跑
    /// `cargo test -p meowo-app --lib acp::claude::tests::real_claude -- --ignored --nocapture`（会用掉一点订阅额度）。
    /// 用宿主同一套参数拉起、握手、询问档下发一句要写文件的话：权限请求到达宿主、拒绝后文件没写、
    /// `result` 收回合，transcript 文件名就是预定的会话 id。
    #[test]
    #[ignore]
    fn real_claude_permission_round_trip() {
        use meowo_agent::acp::AcpTier;
        let dir =
            std::env::temp_dir().join(format!("meowo-claude-chat-real-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let id = new_uuid().unwrap();
        let mut cmd = Command::new(which("claude").expect("本机没装 claude"));
        cmd.args(launch_args(&[], Some(AcpTier::Ask), &id))
            .current_dir(&dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        crate::clean_env::strip_inherited_agent_env_cmd(&mut cmd, true);
        cmd.env_remove("MEOWO_PTY_LAUNCH")
            .env_remove("MEOWO_PTY_DB");
        let mut child = cmd.spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let mut send = move |v: Value| {
            writeln!(stdin, "{v}").unwrap();
            stdin.flush().unwrap();
        };
        let (tx, rx) = channel::<Value>();
        let stdout = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Ok(v) = serde_json::from_str::<Value>(&line) {
                    let _ = tx.send(v);
                }
            }
        });
        send(
            json!({"type": "control_request", "request_id": "init", "request": {"subtype": "initialize", "hooks": null}}),
        );
        send(user_message(
            &id,
            "00000000-0000-4000-8000-000000000001",
            "Create file hi.txt containing hi. Use the Write tool, do not ask me.",
        ));
        let (mut asked, mut inited, mut result, mut hooks) = (None, false, None, Vec::new());
        while let Ok(m) = rx.recv_timeout(Duration::from_secs(180)) {
            match m["type"].as_str().unwrap_or_default() {
                "control_response" if m["response"]["request_id"] == "init" => inited = true,
                "control_request" if m["request"]["subtype"] == "can_use_tool" => {
                    let card = approval_request(1, &m["request"]);
                    eprintln!("权限请求：{} / {:?}", card.tool_name, card.description);
                    let response =
                        permission_response(&ApprovalDecision::Deny, &m["request"]["input"]);
                    send(
                        json!({"type": "control_response", "response": {"subtype": "success", "request_id": m["request_id"], "response": response}}),
                    );
                    asked = Some(card);
                }
                "system" if m["subtype"] == "hook_started" => {
                    hooks.push(m["hook_event"].as_str().unwrap_or_default().to_string())
                }
                "result" => {
                    result = Some(m);
                    break;
                }
                _ => {}
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        eprintln!("触发的 hook：{hooks:?}");
        eprintln!(
            "回合结束：{}",
            result
                .as_ref()
                .map(|r| r["subtype"].to_string())
                .unwrap_or_default()
        );
        assert!(inited, "initialize 应当有应答");
        assert!(result.is_some(), "回合应当以 result 结束");
        assert!(asked.is_some(), "询问档下写文件应当发权限请求");
        assert!(!dir.join("hi.txt").exists(), "拒绝后不应写出文件");
        assert!(
            !hooks.iter().any(|h| h == "PermissionRequest"),
            "权限请求不应再走 hook 审批（会双弹卡）"
        );
        let home = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .unwrap();
        let found = std::fs::read_dir(std::path::Path::new(&home).join(".claude").join("projects"))
            .unwrap()
            .filter_map(Result::ok)
            .any(|d| d.path().join(format!("{id}.jsonl")).is_file());
        assert!(found, "transcript 应当以预定的会话 id 落盘");
    }

    fn which(name: &str) -> Option<std::path::PathBuf> {
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path).find_map(|d| {
            [
                format!("{name}.exe"),
                format!("{name}.cmd"),
                name.to_string(),
            ]
            .iter()
            .map(|n| d.join(n))
            .find(|p| p.is_file())
        })
    }

    #[test]
    fn errored_results_are_reported() {
        assert_eq!(result_error(&json!({"type":"result","subtype":"success","is_error":false,"result":"ok"})), None);
        assert_eq!(
            result_error(&json!({"type":"result","subtype":"success","is_error":true,"result":"Invalid API key · Please run /login"})).as_deref(),
            Some("Invalid API key · Please run /login")
        );
        assert_eq!(
            result_error(&json!({"type":"result","subtype":"error_during_execution","errors":["[ede_diagnostic] result_type=user stop_reason=tool_use"]})),
            None
        );
        assert_eq!(
            result_error(&json!({"type":"result","subtype":"error_during_execution","errors":["boom"]})).as_deref(),
            Some("boom")
        );
    }

    #[test]
    fn cards_show_what_claude_reported() {
        let card = approval_request(
            1,
            &json!({"tool_name":"Read","input":{"file_path":"C:/x"},"decision_reason":"outside the workspace","blocked_path":"C:/x"}),
        );
        assert_eq!(card.description.as_deref(), Some("outside the workspace\n需要访问：C:/x"));
    }

    #[test]
    fn uuid_is_v4_shaped() {
        let id = new_uuid().unwrap();
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
        assert_ne!(id, new_uuid().unwrap());
    }

    /// 2.1.333 实测的 `can_use_tool` 形状变成审批卡。
    #[test]
    fn can_use_tool_becomes_a_card_and_decisions_map_back() {
        let request = json!({"subtype": "can_use_tool", "tool_name": "Write", "display_name": "Write",
            "input": {"file_path": "hi.txt", "content": "hi"}, "description": "hi.txt",
            "permission_suggestions": [{"type": "setMode", "mode": "acceptEdits", "destination": "session"}],
            "tool_use_id": "toolu_1"});
        let card = approval_request(9, &request);
        assert!(card.request_id.starts_with(crate::acp::REQUEST_PREFIX));
        assert_eq!(card.tool_name, "Write");
        assert_eq!(card.description.as_deref(), Some("hi.txt"));
        assert_eq!(card.permission_suggestions.len(), 1);
        assert!(!card.pre_tool_use);
        let input = &request["input"];
        assert_eq!(
            permission_response(&ApprovalDecision::Allow, input)["updatedInput"]["content"],
            "hi"
        );
        assert_eq!(
            permission_response(&ApprovalDecision::Deny, input)["behavior"],
            "deny"
        );
        let perms = vec![json!({"type": "setMode", "mode": "acceptEdits"})];
        assert_eq!(
            permission_response(&ApprovalDecision::AllowWithPermissions(perms), input)
                ["updatedPermissions"][0]["mode"],
            "acceptEdits"
        );
        // 没人答：拒绝，不放行。
        assert_eq!(
            permission_response(&ApprovalDecision::Pass, input)["behavior"],
            "deny"
        );
        // 提问：出表单，答案并进 updatedInput。
        let q = approval_request(
            9,
            &json!({"tool_name": "AskUserQuestion", "input": {"questions": []}}),
        );
        assert!(q.pre_tool_use && !q.request_id.starts_with(crate::acp::REQUEST_PREFIX));
        let mut answers = serde_json::Map::new();
        answers.insert("Q?".into(), json!("A"));
        let r = permission_response(
            &ApprovalDecision::Answer(answers),
            &json!({"questions": []}),
        );
        assert_eq!(r["updatedInput"]["answers"]["Q?"], "A");
    }
}

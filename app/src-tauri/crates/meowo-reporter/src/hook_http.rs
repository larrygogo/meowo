//! hook 事件经本地 HTTP 交给 App 处理（照 Orca 的 agent-hooks server，见 decisions D4）。
//!
//! 形态：hook 命令仍是 meowo-reporter（各家配置文件不变）。reporter 读 stdin、做完只有 hook 子进程
//! 本地才做得了的事（负载改写、找会话本体 pid、kimi 读图拦截、审批长连接），把**落库**这一步
//! POST 给 App：`POST /hook`，头 `X-Meowo-Hook-Token`，JSON 体。App 在自己进程里串行执行原来的
//! `dispatch`（同一份库函数），事件不再各开一个进程各自抢库。
//!
//! 端点发现（照 Orca）：托管终端里有 `MEOWO_HOOK_PORT` / `MEOWO_HOOK_TOKEN`；App 重启后这两个值
//! 作废，再读端点文件 `<库目录>/agent-hooks/endpoint.json`（安装版每次启动重写，老终端据此重新找到
//! App）。
//!
//! 与 Orca 的两处不同：
//! - App 连不上时就地落库（原来的路径），而不是丢掉或写 spool。回合快照、外部终端会话上板这些
//!   只能当场做的事，事后回放补不回来。
//! - 审批、提问代答仍走 reporter 到 App 的长连接（attach.rs），Windows 上照常阻塞等你作答。
//!
//! 什么时候回退本地落库：没有可用端点；连接被拒；App 明确说没处理（403 token 不对、409 库不一致、
//! 400 解析不了）。请求一旦发出、却等不到回包，就**不**再本地处理——App 可能已经落库，再落一次会
//! 重复开回合、重复拍快照。

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const ENV_PORT: &str = "MEOWO_HOOK_PORT";
pub const ENV_TOKEN: &str = "MEOWO_HOOK_TOKEN";
pub const HEADER_TOKEN: &str = "x-meowo-hook-token";
pub const PATH: &str = "/hook";
/// 请求体上限（照 Orca `request-body.ts`）。
pub const MAX_BODY: usize = 1_000_000;

const CONNECT_TIMEOUT: Duration = Duration::from_millis(300);
/// 等 App 处理完的上限。reporter 的看门狗是 4 秒（timing.rs），这里留出余量给本地收尾。
const REPLY_TIMEOUT: Duration = Duration::from_millis(3000);

/// reporter 发给 App 的请求。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookRequest {
    pub provider: String,
    /// 已经过插件改写（normalize_hook_payload）的负载原文。
    pub payload: String,
    /// reporter 自己要写的库。与 App 的库不同（测试、探针用 `MEOWO_DB` 指开了临时库）时 App 拒收。
    pub db: String,
    /// `MEOWO_PROFILE`：只有 hook 子进程的环境里有。
    pub profile: Option<String>,
    /// 只关联同一次恢复；旧版 reporter 没有此字段。
    pub resume_token: Option<String>,
    /// 会话本体 pid：只能沿 hook 子进程的父链找。
    pub owner_pid: Option<u32>,
}

/// App 的回包。
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookReply {
    pub session_id: Option<i64>,
    /// 要写到 agent 控制台的标签标题（App 写不了，由 reporter 写）。
    pub tab_title: Option<String>,
    /// 落库出错时的错误文本（审批桥等后续步骤照做，与本地路径一致）。
    pub error: Option<String>,
}

#[derive(Debug)]
pub enum Outcome {
    /// App 处理完了。
    Handled(HookReply),
    /// App 没有处理（不在、拒收）：本地落库。
    Unreachable,
    /// 请求发出后没等到回包：App 可能已处理，本地不再落库。
    Lost,
}

/// Lead 终端答复（lead/reply.rs）：leader 经 Meowo 在托管终端里按回车时，App 当场判定并写答复
/// （`lead::answer_typed_line`），把要告诉 agent 的话按「会话 + 这一行」存着；UserPromptSubmit hook
/// 拿 prompt 原文来取。这个接口**只读**：agent 也拿得到 token，调它最多取走一句话，写不了答复。
pub const LEAD_REPLY_PATH: &str = "/lead/reply";

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeadReplyRequest {
    /// CLI 的会话 id（Claude Code 的 session_id）。
    pub session: String,
    pub cwd: Option<String>,
    /// hook 收到的用户输入原文，用来找 App 在回车时存下的那句话。
    pub prompt: String,
    pub db: String,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeadReplyResponse {
    /// App 在 leader 按回车时为这句话记过答复。
    pub verified: bool,
    /// 记答复的结果，原样作为 hook 的 additionalContext 交给 agent。
    pub context: Option<String>,
}

#[derive(Debug)]
pub enum LeadReplyOutcome {
    Done(LeadReplyResponse),
    /// App 不在或拒收：没有任何东西被写。
    Unreachable,
    /// 发出后没等到回包：App 可能已经写了答复。
    Lost,
}

/// 向 App 取回回车时记答复的结果。端点发现与 [`post`] 相同。
pub fn post_lead_reply(req: &LeadReplyRequest, db: &Path) -> LeadReplyOutcome {
    let Ok(body) = serde_json::to_string(req) else {
        return LeadReplyOutcome::Unreachable;
    };
    let env = env_candidate();
    let file = file_candidate(db).filter(|c| Some(c) != env.as_ref());
    for (port, token) in env.into_iter().chain(file) {
        match send_to(port, &token, LEAD_REPLY_PATH, &body) {
            Attempt::Reply(reply) => return LeadReplyOutcome::Done(reply),
            Attempt::NotProcessed => {}
            Attempt::Lost => return LeadReplyOutcome::Lost,
        }
    }
    LeadReplyOutcome::Unreachable
}

/// App 侧：`take` 取走这个看板会话为这句话存下的结果（App 回车时写答复后存的）。
pub fn serve_lead_reply(db: &Path, body: &str, take: impl FnOnce(i64, &str) -> Option<String>) -> (u16, String) {
    let Ok(req) = serde_json::from_str::<LeadReplyRequest>(body) else {
        return (400, "{}".into());
    };
    if !same_db(&req.db, db) {
        return (409, "{}".into());
    }
    let Ok(store) = meowo_store::Store::open(db) else {
        return (424, "{}".into());
    };
    let board = store.find_session_id_pub(&req.session).ok().flatten();
    drop(store);
    let context = board.and_then(|sid| take(sid, &req.prompt));
    let reply = LeadReplyResponse { verified: context.is_some(), context };
    (200, serde_json::to_string(&reply).unwrap_or_else(|_| "{}".into()))
}

/// 端点文件的内容。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Endpoint {
    pub port: u16,
    pub token: String,
    /// 写文件的 App 用的库：与 reporter 的库不同就不用它。
    pub db: String,
    pub pid: u32,
    /// 写文件的 App 的可执行文件名（如 `meowo-app.exe`）。reporter 拿它核对 pid 没被别的进程复用；
    /// 旧版 App 写的文件没有这一项，就只看 pid 活没活。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exe: Option<String>,
}

/// 端点文件位置：库旁边的 `agent-hooks/endpoint.json`。
pub fn endpoint_path(db: &Path) -> Option<PathBuf> {
    Some(db.parent()?.join("agent-hooks").join("endpoint.json"))
}

/// App 启动时写端点文件（临时文件 + 改名）。停止时不删：旧文件只会连不上、退回本地，删了反而
/// 可能误删另一个刚启动的实例写的（与 Orca 相同）。
pub fn write_endpoint(db: &Path, ep: &Endpoint) -> std::io::Result<()> {
    let path = endpoint_path(db).ok_or_else(|| std::io::Error::other("库路径没有父目录"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec(ep).map_err(std::io::Error::other)?)?;
    std::fs::rename(&tmp, &path)
}

fn read_endpoint(db: &Path) -> Option<Endpoint> {
    let text = std::fs::read_to_string(endpoint_path(db)?).ok()?;
    let ep: Endpoint = serde_json::from_str(&text).ok()?;
    same_db(&ep.db, db).then_some(ep)
}

fn same_db(a: &str, b: &Path) -> bool {
    let norm = |p: &Path| {
        std::fs::canonicalize(p)
            .unwrap_or_else(|_| p.to_path_buf())
            .to_string_lossy()
            .to_lowercase()
    };
    norm(Path::new(a)) == norm(b)
}

/// 环境变量里的端点（自己所在托管终端的 App）。
fn env_candidate() -> Option<(u16, String)> {
    let port = std::env::var(ENV_PORT).ok()?.trim().parse::<u16>().ok()?;
    let token = std::env::var(ENV_TOKEN).ok().filter(|t| !t.is_empty())?;
    Some((port, token))
}

/// 端点文件里的端点（App 重启后的新端口；外部终端只有这一条路）。
///
/// App 退出后端点文件还在（停止时不删，见 write_endpoint）。Windows 上连已关闭的回环端口要等满
/// CONNECT_TIMEOUT，每个 hook 白白多 0.3 秒（redteam-1 实测 0.011s→0.325s）；先看写文件的 App
/// 进程还在不在。
fn file_candidate(db: &Path) -> Option<(u16, String)> {
    read_endpoint(db)
        .filter(|ep| pid_alive(ep.pid, ep.exe.as_deref()))
        .map(|ep| (ep.port, ep.token))
}

/// 写端点文件的 App 进程是否还活着。跑在 hook 热路径上：Windows 只开一次进程句柄查退出码
/// （sysinfo 刷新单个 pid 也要十几毫秒，redteam-2 N2 实测每个 hook 因此 11ms→26ms）。
#[cfg(windows)]
fn pid_alive(pid: u32, exe: Option<&str>) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    if pid == 0 {
        return false;
    }
    // SAFETY: 句柄只在本函数内使用，用完即关；OpenProcess 失败返回空句柄。
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut code = 0u32;
        let alive = GetExitCodeProcess(h, &mut code) != 0 && code == STILL_ACTIVE as u32;
        // pid 被 Windows 复用给了别的进程（App 早退了）：看映像名，不是 Meowo 就当它不在，
        // 免得白等 CONNECT_TIMEOUT（redteam-2 的情况 C）。
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let named = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0;
        CloseHandle(h);
        let ours = match (exe, named) {
            (Some(want), true) => same_exe(&String::from_utf16_lossy(&buf[..len as usize]), want),
            _ => true,
        };
        alive && ours
    }
}

/// 非 Windows：sysinfo 只刷新这一个 pid，再比进程名（pid 被别的程序复用时当它不在）。
#[cfg(not(windows))]
fn pid_alive(pid: u32, exe: Option<&str>) -> bool {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    if pid == 0 {
        return false;
    }
    let mut sys = System::new();
    let target = Pid::from_u32(pid);
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[target]),
        true,
        ProcessRefreshKind::new(),
    );
    let Some(proc_) = sys.process(target) else {
        return false;
    };
    match exe {
        Some(want) => same_exe(&proc_.name().to_string_lossy(), want),
        None => true,
    }
}

/// 进程映像路径的文件名与端点文件记下的是否相同（不分大小写）。
#[cfg_attr(not(windows), allow(dead_code))]
fn same_exe(image: &str, want: &str) -> bool {
    let name = image.rsplit(['\\', '/']).next().unwrap_or(image);
    name.eq_ignore_ascii_case(want)
}

/// 把事件交给 App。先试环境变量里的端点；它没处理（连不上、App 重启过）才去读端点文件——
/// 常态下（托管终端、App 在听）一次连接就结束，不读文件也不查进程。
pub fn post(req: &HookRequest, db: &Path) -> Outcome {
    let body = match serde_json::to_string(req) {
        Ok(b) => b,
        Err(_) => return Outcome::Unreachable,
    };
    let env = env_candidate();
    if let Some((port, token)) = &env {
        match send(*port, token, &body) {
            Attempt::Reply(reply) => return Outcome::Handled(reply),
            Attempt::NotProcessed => {}
            Attempt::Lost => return Outcome::Lost,
        }
    }
    if let Some((port, token)) = file_candidate(db).filter(|c| Some(c) != env.as_ref()) {
        match send(port, &token, &body) {
            Attempt::Reply(reply) => return Outcome::Handled(reply),
            Attempt::NotProcessed => {}
            Attempt::Lost => return Outcome::Lost,
        }
    }
    Outcome::Unreachable
}

enum Attempt<T = HookReply> {
    Reply(T),
    NotProcessed,
    Lost,
}

fn send(port: u16, token: &str, body: &str) -> Attempt {
    send_to(port, token, PATH, body)
}

fn send_to<T: serde::de::DeserializeOwned>(port: u16, token: &str, path: &str, body: &str) -> Attempt<T> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) else {
        return Attempt::NotProcessed;
    };
    let _ = stream.set_write_timeout(Some(CONNECT_TIMEOUT * 3));
    let _ = stream.set_read_timeout(Some(REPLY_TIMEOUT));
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\n{HEADER_TOKEN}: {token}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    // 写不出去说明对端没在收（端口被别的进程占着、刚关闭）：没处理，可以回退。
    if stream.write_all(head.as_bytes()).is_err() || stream.write_all(body.as_bytes()).is_err() {
        return Attempt::NotProcessed;
    }
    let mut raw = Vec::new();
    if stream.take(MAX_BODY as u64).read_to_end(&mut raw).is_err() && raw.is_empty() {
        return Attempt::Lost;
    }
    parse_response_as(&raw)
}

#[cfg(test)]
fn parse_response(raw: &[u8]) -> Attempt {
    parse_response_as(raw)
}

fn parse_response_as<T: serde::de::DeserializeOwned>(raw: &[u8]) -> Attempt<T> {
    let text = String::from_utf8_lossy(raw);
    let Some((head, body)) = text.split_once("\r\n\r\n") else {
        return if raw.is_empty() { Attempt::Lost } else { Attempt::NotProcessed };
    };
    let status: u16 = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    match status {
        200 => serde_json::from_str(body).map_or(Attempt::Lost, Attempt::Reply),
        // 4xx：App 明确没处理（token、库、请求体）。503 同理：按语义是「服务暂不可用、没处理」，
        // 旧版 App 打不开库时回的就是它（redteam-1 D1：曾被当成「不确定」丢掉事件）。
        400..=499 | 503 => Attempt::NotProcessed,
        // 5xx 或认不出：可能处理了一半，按「不确定」不重复落库。
        _ => Attempt::Lost,
    }
}

/// App 侧的处理（HTTP 层之外的全部逻辑）：返回 (HTTP 状态码, 回包 JSON)。调用方负责串行执行。
pub fn serve(db: &Path, body: &str, now_ms: i64) -> (u16, String) {
    let Ok(req) = serde_json::from_str::<HookRequest>(body) else {
        return (400, "{}".into());
    };
    if !same_db(&req.db, db) {
        return (409, "{}".into());
    }
    let Ok(ev) = crate::hook::HookEvent::parse(&req.payload) else {
        return (400, "{}".into());
    };
    let store = match meowo_store::Store::open(db) {
        Ok(s) => s,
        // 库打不开时 App 什么也没写：回 4xx 让 reporter 退回本地落库（5xx 会被当成「可能处理了一半」
        // 而不重试，事件就丢了，redteam-1 D1）。424 = 依赖（库）失败。
        Err(_) => return (424, "{}".into()),
    };
    let (result, tab_title) = crate::dispatch::dispatch_remote(
        &store,
        &ev,
        now_ms,
        &req.provider,
        req.profile.clone().filter(|_| req.resume_token.is_none()),
        req.owner_pid,
    );
    if result.is_ok() {
        if let Some(token) = req.resume_token.as_deref() {
            crate::resume::observe(&store, token, &ev, &req.provider, req.profile.as_deref());
        }
    }
    let reply = HookReply {
        session_id: store.find_session_id_pub(&ev.session_id).ok().flatten(),
        tab_title,
        error: result.err().map(|e| e.to_string()),
    };
    (200, serde_json::to_string(&reply).unwrap_or_else(|_| "{}".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_status_decides_fallback() {
        assert!(matches!(
            parse_response(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{\"sessionId\":7}"),
            Attempt::Reply(HookReply { session_id: Some(7), .. })
        ));
        assert!(matches!(parse_response(b"HTTP/1.1 403 Forbidden\r\n\r\n"), Attempt::NotProcessed));
        assert!(matches!(parse_response(b"HTTP/1.1 409 Conflict\r\n\r\n{}"), Attempt::NotProcessed));
        assert!(matches!(parse_response(b"HTTP/1.1 503 Service Unavailable\r\n\r\n{}"), Attempt::NotProcessed));
        assert!(matches!(parse_response(b"HTTP/1.1 500 Oops\r\n\r\n{}"), Attempt::Lost));
        assert!(matches!(parse_response(b""), Attempt::Lost));
    }

    /// redteam-1 D1：库打不开时必须回 4xx，reporter 才会退回本地落库，事件不丢。
    #[test]
    fn unopenable_db_is_a_client_error_so_reporter_falls_back() {
        let dir = std::env::temp_dir().join(format!("meowo-hook-noopen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // 库路径是个目录：Store::open 必然失败。
        let db = dir.join("board.db");
        std::fs::create_dir_all(&db).unwrap();
        let req = HookRequest {
            provider: "codex".into(),
            payload: r#"{"hook_event_name":"SessionStart","session_id":"s","cwd":"/tmp"}"#.into(),
            db: db.to_string_lossy().into(),
            profile: None,
            resume_token: None,
            owner_pid: None,
        };
        let (code, _) = serve(&db, &serde_json::to_string(&req).unwrap(), 0);
        assert!((400..500).contains(&code), "got {code}");
        let raw = format!("HTTP/1.1 {code} X\r\n\r\n{{}}");
        assert!(matches!(parse_response(raw.as_bytes()), Attempt::NotProcessed));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// redteam-1 D2：App 已退出、端点文件还在时不去连它（否则每个 hook 白等 0.3 秒）。
    #[test]
    fn endpoint_of_dead_app_is_skipped() {
        let dir = std::env::temp_dir().join(format!("meowo-hook-dead-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("board.db");
        std::fs::write(&db, b"").unwrap();
        let live = Endpoint { port: 4242, token: "t".into(), db: db.to_string_lossy().into(), pid: std::process::id(), exe: None };
        write_endpoint(&db, &live).unwrap();
        assert!(read_endpoint(&db).filter(|ep| pid_alive(ep.pid, ep.exe.as_deref())).is_some());
        // 一个已退出进程的 pid：起一个子进程、等它结束。
        let mut child = if cfg!(windows) {
            std::process::Command::new("cmd").args(["/c", "exit"]).spawn().unwrap()
        } else {
            std::process::Command::new("true").spawn().unwrap()
        };
        let dead = child.id();
        child.wait().unwrap();
        write_endpoint(&db, &Endpoint { pid: dead, ..live }).unwrap();
        assert!(read_endpoint(&db).filter(|ep| pid_alive(ep.pid, ep.exe.as_deref())).is_none());
        // pid 活着、但已被别的程序复用（映像名对不上）：当它不在。名字对得上（不分大小写）才算。
        if cfg!(windows) {
            let me = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().into_owned();
            assert!(!pid_alive(std::process::id(), Some("meowo-app.exe")));
            assert!(pid_alive(std::process::id(), Some(&me.to_uppercase())));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nothing_listening_means_unreachable() {
        // 绑定后立即释放，拿一个此刻没人听的端口。释放到连接之间，并行跑的其他测试可能恰好
        // 绑到同一个端口（macOS CI 上出现过），于是换端口重试几次：只要有一次走到「连不上」
        // 就算数。若 send 把「连接被拒」错判成别的结果，每次都会失败，照样能抓到。
        let unreachable = (0..5).any(|_| {
            let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
            matches!(send(port, "t", "{}"), Attempt::NotProcessed)
        });
        assert!(unreachable, "连不上的端口应判为未处理（NotProcessed）");
    }

    #[test]
    fn endpoint_file_round_trips_and_ignores_other_db() {
        let dir = std::env::temp_dir().join(format!("meowo-hook-ep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("board.db");
        std::fs::write(&db, b"").unwrap();
        let ep = Endpoint { port: 4242, token: "tok".into(), db: db.to_string_lossy().into(), pid: 1, exe: None };
        write_endpoint(&db, &ep).unwrap();
        assert_eq!(read_endpoint(&db), Some(ep));
        let other = dir.join("other.db");
        std::fs::write(&other, b"").unwrap();
        let foreign = Endpoint { port: 1, token: "x".into(), db: other.to_string_lossy().into(), pid: 1, exe: None };
        write_endpoint(&db, &foreign).unwrap();
        assert_eq!(read_endpoint(&db), None);
    }
}

//! App 内的 hook 事件服务（照 Orca `src/main/agent-hooks/server`，设计见 decisions D4）。
//!
//! 只听 127.0.0.1、端口由系统分配、每次启动新 token。reporter 把落库这一步 POST 过来
//! （`meowo_reporter::hook_http`），这里执行原来的 dispatch。同一会话的事件串行处理，不再各开一个进程
//! 抢同一行（记忆「hook 盖戳时序竞态」的一类问题因此少了一个来源）；不同会话并行——dispatch 里有
//! git 回合快照，全局一把锁会让一个大仓库的快照拖住所有会话的 hook，审批请求也跟着排队（redteam-1 D8）。
//! 多会话并发写库与原来各 reporter 进程并行写一样，由库的忙等处理。
//!
//! 端口和 token 两条路给到 hook：
//! - 托管终端拉起时注入 `MEOWO_HOOK_PORT` / `MEOWO_HOOK_TOKEN`（pty.rs）；
//! - 安装版启动时写端点文件 `~/.meowo/agent-hooks/endpoint.json`，App 重启后老终端、外部终端
//!   据此找到新端口。dev 版不写：dev 与安装版共用 `~/.meowo`，抢同一个文件会让安装版收不到。
//!   设 `MEOWO_DEV_HOOK_ENDPOINT=1` 时 dev 版也写，用来真机验证「重启后重新发现」（会暂时抢走安装版的
//!   外部终端 hook，测完删掉 endpoint.json 或重启安装版即恢复）。
//!
//! token 用的是全权 token 而不是 PTY 那套按会话签发的 scoped token：这里能做的事（写看板库）
//! 任何以用户身份运行的进程本来就能直接写库做到，按会话收窄没有意义；审批这类要收窄的仍走
//! attach broker 的 scoped token。

use std::path::PathBuf;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::Router;
use meowo_reporter::hook_http;

#[derive(Debug, Clone)]
pub struct HookServer {
    pub port: u16,
    pub token: String,
}

static CURRENT: OnceLock<HookServer> = OnceLock::new();
/// 按会话串行：键是 `provider/会话 id`，同一会话同一时刻只处理一个事件。
static SESSION_LOCKS: Mutex<Option<HashMap<String, Arc<Mutex<()>>>>> = Mutex::new(None);

/// 取这个事件所属会话的锁。负载里读不到会话 id 的事件共用一把（少见，按原来的全局串行处理）。
fn session_lock(body: &str) -> Arc<Mutex<()>> {
    let key = session_key(body);
    let mut map = SESSION_LOCKS.lock().unwrap_or_else(|p| p.into_inner());
    let map = map.get_or_insert_with(HashMap::new);
    // 只留还有人拿着的锁，防止会话多了之后表一直长（Arc 计数为 1＝只剩表自己引用）。
    if map.len() > 256 {
        map.retain(|_, lock| Arc::strong_count(lock) > 1);
    }
    map.entry(key).or_default().clone()
}

fn session_key(body: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let provider = v["provider"].as_str().unwrap_or("");
    let session = v["payload"]
        .as_str()
        .and_then(|p| serde_json::from_str::<serde_json::Value>(p).ok())
        .and_then(|p| p["session_id"].as_str().map(str::to_owned))
        .unwrap_or_default();
    format!("{provider}/{session}")
}

/// 当前服务的端口与 token（还没起来或起失败时为 None，托管终端就不注入，hook 走端点文件或本地）。
pub fn current() -> Option<&'static HookServer> {
    CURRENT.get()
}

/// 注入托管终端的环境变量。
pub fn pty_env() -> Vec<(String, String)> {
    current()
        .map(|s| {
            vec![
                (hook_http::ENV_PORT.to_string(), s.port.to_string()),
                (hook_http::ENV_TOKEN.to_string(), s.token.clone()),
            ]
        })
        .unwrap_or_default()
}

#[derive(Clone)]
struct Ctx {
    token: String,
    db: PathBuf,
}

async fn handle(State(ctx): State<Ctx>, headers: HeaderMap, body: String) -> (StatusCode, String) {
    let ok = headers
        .get(hook_http::HEADER_TOKEN)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|t| t == ctx.token);
    if !ok {
        return (StatusCode::FORBIDDEN, "{}".into());
    }
    let db = ctx.db.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        let lock = session_lock(&body);
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        // Stop 自带的在途后台清单只在这里看得到（落库不存它），先记下来给状态判定对账。
        crate::bg_inventory::record_hook_request(&body, crate::now_ms());
        let out = hook_http::serve(&db, &body, crate::now_ms());
        // bot：每轮结束对一次记忆账（agent 删掉的行写回）。落库之后做，不影响 hook 的回复。
        crate::bots::on_turn_end(&body);
        if cfg!(debug_assertions) {
            log_handled(&body, out.0);
        }
        out
    })
    .await;
    match res {
        Ok((code, json)) => (
            StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            json,
        ),
        // 处理线程崩了：不确定写了多少，按 5xx 回，reporter 不再重复落库。
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "{}".into()),
    }
}

/// dev 版每处理一个 hook 打一行（哪家、哪个事件、回包状态码），排查「hook 到底走没走 App」用。
fn log_handled(body: &str, code: u16) {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let provider = v["provider"].as_str().unwrap_or("?");
    let event = v["payload"]
        .as_str()
        .and_then(|p| serde_json::from_str::<serde_json::Value>(p).ok())
        .and_then(|p| p["hook_event_name"].as_str().map(str::to_owned))
        .unwrap_or_else(|| "?".into());
    eprintln!("[hook-server] POST {} {provider} {event} → {code}", hook_http::PATH);
}

/// Lead 终端答复：hook 取回 leader 按回车时 App 已经写好的答复结果（typed_input）。只读：
/// token 同 `/hook`，agent 的 Bash 也拿得到，所以这里不能有写答复的能力。
async fn lead_reply(State(ctx): State<Ctx>, headers: HeaderMap, body: String) -> (StatusCode, String) {
    let ok = headers
        .get(hook_http::HEADER_TOKEN)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|t| t == ctx.token);
    if !ok {
        return (StatusCode::FORBIDDEN, "{}".into());
    }
    let db = ctx.db.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        hook_http::serve_lead_reply(&db, &body, crate::typed_input::take)
    })
    .await;
    match res {
        Ok((code, json)) => (
            StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            json,
        ),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "{}".into()),
    }
}

fn router(ctx: Ctx) -> Router {
    Router::new()
        .route(hook_http::PATH, post(handle))
        .route(hook_http::LEAD_REPLY_PATH, post(lead_reply))
        .layer(DefaultBodyLimit::max(hook_http::MAX_BODY))
        .with_state(ctx)
}

/// 应用启动时调用一次。同步绑定端口（之后拉起的托管终端立刻能拿到），服务本身在异步运行时里跑。
pub fn start() {
    if CURRENT.get().is_some() {
        return;
    }
    let token = match crate::remote::generate_token() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("[hook-server] 生成 token 失败，hook 走本地落库：{e}");
            return;
        }
    };
    let std_listener = match std::net::TcpListener::bind("127.0.0.1:0") {
        Ok(l) => l,
        Err(e) => {
            eprintln!("[hook-server] 绑定端口失败，hook 走本地落库：{e}");
            return;
        }
    };
    let port = match std_listener.local_addr() {
        Ok(a) => a.port(),
        Err(e) => {
            eprintln!("[hook-server] 读不到端口：{e}");
            return;
        }
    };
    if std_listener.set_nonblocking(true).is_err() {
        return;
    }
    let db = crate::db_path();
    let ctx = Ctx {
        token: token.clone(),
        db: db.clone(),
    };
    let router = router(ctx);
    tauri::async_runtime::spawn(async move {
        let listener = match tokio::net::TcpListener::from_std(std_listener) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("[hook-server] 接管监听失败：{e}");
                return;
            }
        };
        if let Err(e) = axum::serve(listener, router).await {
            eprintln!("[hook-server] 异常退出：{e}");
        }
    });
    let _ = CURRENT.set(HookServer {
        port,
        token: token.clone(),
    });
    let dev_opt_in = std::env::var("MEOWO_DEV_HOOK_ENDPOINT").is_ok_and(|v| v == "1");
    if !cfg!(debug_assertions) || dev_opt_in {
        let ep = hook_http::Endpoint {
            port,
            token,
            db: db.to_string_lossy().into_owned(),
            pid: std::process::id(),
            exe: std::env::current_exe()
                .ok()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())),
        };
        if let Err(e) = hook_http::write_endpoint(&db, &ep) {
            eprintln!("[hook-server] 写端点文件失败（App 重启后老终端将退回本地落库）：{e}");
        }
    }
    eprintln!("[hook-server] 已启动：127.0.0.1:{port}");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(provider: &str, session: &str) -> String {
        let payload = serde_json::json!({"session_id": session, "hook_event_name": "PreToolUse"}).to_string();
        serde_json::json!({"provider": provider, "payload": payload, "db": "x"}).to_string()
    }

    /// 不同会话各用各的锁（一个会话的 git 快照不拖住别的会话），同一会话共用一把。
    #[test]
    fn hooks_serialize_per_session_not_globally() {
        assert_eq!(session_key(&body("claude", "s1")), "claude/s1");
        let a = session_lock(&body("claude", "lock-a"));
        let _held = a.lock().unwrap();
        let b = session_lock(&body("claude", "lock-b"));
        assert!(b.try_lock().is_ok(), "别的会话不该被挡住");
        let a2 = session_lock(&body("claude", "lock-a"));
        assert!(a2.try_lock().is_err(), "同一会话必须串行");
        assert_eq!(session_key("not json"), "/");
    }
    use meowo_reporter::hook_http::{Endpoint, HookRequest, Outcome};

    /// 真起 axum、真监听端口，库指向临时目录：reporter 的 post 经端点文件找到它，事件落进临时库。
    #[test]
    fn reporter_post_goes_through_the_real_router() {
        let dir = std::env::temp_dir().join(format!("meowo-hook-server-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("board.db");
        drop(meowo_store::Store::open(&db).unwrap());

        let std_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = std_listener.local_addr().unwrap().port();
        std_listener.set_nonblocking(true).unwrap();
        let app = router(Ctx { token: "tok".into(), db: db.clone() });
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            rt.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(std_listener).unwrap();
                axum::serve(listener, app).await.unwrap();
            });
        });

        let req = |payload: &str| HookRequest {
            provider: "codex".into(),
            payload: payload.into(),
            db: db.to_string_lossy().into(),
            profile: None,
            owner_pid: None,
        };
        let start = r#"{"hook_event_name":"SessionStart","session_id":"s-axum","cwd":"/tmp/p","source":"startup"}"#;

        // token 不对：App 不处理，reporter 退回本地。
        hook_http::write_endpoint(&db, &Endpoint { port, token: "bad".into(), db: db.to_string_lossy().into(), pid: std::process::id(), exe: None }).unwrap();
        assert!(matches!(hook_http::post(&req(start), &db), Outcome::Unreachable));

        hook_http::write_endpoint(&db, &Endpoint { port, token: "tok".into(), db: db.to_string_lossy().into(), pid: std::process::id(), exe: None }).unwrap();
        let Outcome::Handled(reply) = hook_http::post(&req(start), &db) else {
            panic!("应由 App 处理");
        };
        let store = meowo_store::Store::open(&db).unwrap();
        assert_eq!(reply.session_id, store.find_session_id_pub("s-axum").unwrap());
        assert!(reply.session_id.is_some());

        // Lead 终端答复：App 没在回车时为这句话记过答复就取不到；记过的取一次。
        let lead = hook_http::LeadReplyRequest {
            session: "s-axum".into(),
            cwd: None,
            prompt: "允许".into(),
            db: db.to_string_lossy().into(),
        };
        let verified = || match hook_http::post_lead_reply(&lead, &db) {
            hook_http::LeadReplyOutcome::Done(r) => r.verified,
            other => panic!("应由 App 处理：{other:?}"),
        };
        assert!(!verified(), "agent 自己发的请求：没有对应的输入");
        // 回车时没有挂起的关卡：不写也不存，事后发卡再取也取不到（redteam-2 P1 的重放）。
        crate::typed_input::feed(&db, reply.session_id.unwrap(), "允许", |_| None);
        crate::typed_input::feed(&db, reply.session_id.unwrap(), "\r", |_| Some("允许".into()));
        assert!(!verified());
        crate::typed_input::save_for_test(reply.session_id.unwrap(), "允许", "已记下");
        assert!(verified());
        assert!(!verified(), "只取一次");

        // 超过上限的请求体被 axum 拒掉（4xx），reporter 退回本地。
        let huge = format!(r#"{{"hook_event_name":"Notification","session_id":"s-axum","message":"{}"}}"#, "x".repeat(hook_http::MAX_BODY));
        assert!(matches!(hook_http::post(&req(&huge), &db), Outcome::Unreachable));
    }
}

//! hook 事件经本地 HTTP 交给 App 处理（hook_http.rs）的端到端：客户端 post → 服务端 serve → 落库。
//! HTTP 层用一个最小的 std 服务代替 App 的 axum 路由（那层只做 token 校验与转发）。

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};

use meowo_reporter::hook_http::{self, Endpoint, HookRequest, Outcome};
use meowo_store::Store;

fn temp_db(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("meowo-hookhttp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("board.db");
    drop(Store::open(&db).unwrap());
    db
}

/// 起一个只接一次请求的服务：校验 token，调 serve，回 HTTP 响应。
fn serve_once(db: PathBuf, token: &'static str) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut len = 0usize;
        let mut authed = false;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let l = line.trim_end();
            if l.is_empty() {
                break;
            }
            let lower = l.to_ascii_lowercase();
            if let Some(v) = lower.strip_prefix("content-length:") {
                len = v.trim().parse().unwrap();
            }
            if lower == format!("{}: {token}", hook_http::HEADER_TOKEN) {
                authed = true;
            }
        }
        let mut body = vec![0; len];
        reader.read_exact(&mut body).unwrap();
        let (code, json) = if authed {
            hook_http::serve(&db, &String::from_utf8(body).unwrap(), 1000)
        } else {
            (403, "{}".to_string())
        };
        let mut stream = stream;
        write!(
            stream,
            "HTTP/1.1 {code} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{json}",
            json.len()
        )
        .unwrap();
    });
    port
}

fn publish(db: &Path, port: u16, token: &str) {
    hook_http::write_endpoint(
        db,
        &Endpoint {
            port,
            token: token.into(),
            db: db.to_string_lossy().into(),
            pid: std::process::id(),
            exe: None,
        },
    )
    .unwrap();
}

fn request(db: &Path, payload: &str) -> HookRequest {
    HookRequest {
        provider: "qwen-code".into(),
        payload: payload.into(),
        db: db.to_string_lossy().into(),
        profile: Some("work".into()),
        resume_token: None,
        owner_pid: Some(std::process::id()),
    }
}

const START: &str = r#"{"hook_event_name":"SessionStart","session_id":"qw-1","cwd":"/home/me/proj","source":"startup"}"#;

#[test]
fn app_processes_the_event_with_the_hook_process_context() {
    let db = temp_db("ok");
    let port = serve_once(db.clone(), "tok");
    publish(&db, port, "tok");
    let Outcome::Handled(reply) = hook_http::post(&request(&db, START), &db) else {
        panic!("App 应当处理");
    };
    assert!(reply.error.is_none(), "{:?}", reply.error);
    let store = Store::open(&db).unwrap();
    let sid = store.find_session_id_pub("qw-1").unwrap().expect("会话建在 App 的库里");
    assert_eq!(reply.session_id, Some(sid));
    // 只有 hook 子进程知道的两样东西随请求带过去、落进了库。
    assert_eq!(store.session_profile(sid).unwrap().as_deref(), Some("work"));
    assert_eq!(store.session_pid(sid).unwrap(), Some(i64::from(std::process::id())));
    assert_eq!(store.session_provider(sid).unwrap(), "qwen-code");
}

#[test]
fn wrong_token_or_foreign_db_falls_back_to_local() {
    let db = temp_db("token");
    let port = serve_once(db.clone(), "right");
    publish(&db, port, "wrong");
    assert!(matches!(hook_http::post(&request(&db, START), &db), Outcome::Unreachable));
    assert!(Store::open(&db).unwrap().find_session_id_pub("qw-1").unwrap().is_none());

    // 端点文件属于另一个库：根本不去连。
    let mine = temp_db("mine");
    let theirs = temp_db("theirs");
    let port = serve_once(theirs.clone(), "t");
    hook_http::write_endpoint(
        &mine,
        &Endpoint { port, token: "t".into(), db: theirs.to_string_lossy().into(), pid: 1, exe: None },
    )
    .unwrap();
    assert!(matches!(hook_http::post(&request(&mine, START), &mine), Outcome::Unreachable));
}

#[test]
fn no_endpoint_means_local() {
    let db = temp_db("none");
    assert!(matches!(hook_http::post(&request(&db, START), &db), Outcome::Unreachable));
}

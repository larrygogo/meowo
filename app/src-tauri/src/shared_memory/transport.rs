use super::*;
use meowo_protocol::broker::{read_handshake, BrokerRequest};
use serde_json::json;
use std::{
    io::Write,
    net::TcpListener,
    process::{Command, Stdio},
};

#[test]
#[ignore = "requires cargo build -p meowo-reporter"]
fn two_reporters() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("shared-memory.sqlite");
    let exe = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!("meowo-reporter{}", std::env::consts::EXE_SUFFIX));
    for session in [1, 2] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut process = Command::new(&exe)
            .arg("mcp")
            .current_dir(temp.path())
            .env(
                "MEOWO_PTY_ENDPOINT",
                listener.local_addr().unwrap().to_string(),
            )
            .env("MEOWO_PTY_TOKEN", "fixture")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let call = if session == 1 {
            json!({"name":"memory_save","arguments":{"scope":"project","text":"fixture-486","review":false}})
        } else {
            json!({"name":"session_context","arguments":{"query":"fixture-486"}})
        };
        writeln!(
            process.stdin.take().unwrap(),
            "{}",
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":call})
        )
        .unwrap();
        listener.set_nonblocking(true).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut stream = loop {
            if let Ok((socket, _)) = listener.accept() {
                break socket;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        stream.set_nonblocking(false).unwrap();
        let BrokerRequest::Browser { tool, args, .. } = read_handshake(&mut stream).unwrap() else {
            panic!()
        };
        let db = Connection::open(&path).unwrap();
        init(&db).unwrap();
        let scopes = Scopes {
            workspace: "W".into(),
            project: "A".into(),
        };
        let mut reply = match tool.as_str() {
            "memory_save" => scopes::persist(&db, &scopes, session, &args).unwrap(),
            "session_context" => json!({"text":render(&db,&scopes,&query_text(&args),session)}),
            _ => panic!(),
        };
        reply["ok"] = json!(true);
        write!(stream, "{reply}").unwrap();
        drop(stream);
        let result = process.wait_with_output().unwrap();
        let output = String::from_utf8(result.stdout).unwrap();
        assert!(
            result.status.success()
                && output.contains(if session == 1 {
                    "已记住"
                } else {
                    "fixture-486"
                }),
            "{output}"
        );
    }
}

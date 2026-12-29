//! ACP（Agent Client Protocol）的传输层：stdio 上换行分隔的 JSON-RPC 2.0（照 Orca
//! `src/main/acp/transport/acp-json-rpc-peer.ts`）。
//!
//! 只管收发：请求与应答按 id 配对，通知与对端发来的反向请求（如 `session/request_permission`）
//! 交给调用方的处理函数。不懂任何 ACP 方法的语义，那是 [`super::session`] 的事。
//!
//! 对端断开（进程退出、管道关闭）时，所有还在等应答的请求立即收到 [`AcpError::Closed`]，处理
//! 函数收到 [`Incoming::Closed`]——不让任何一方挂到超时。

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

/// 单行上限：超长行整行丢弃（照 Orca 的超长行处理），防止对端写坏把内存吃光。
const MAX_LINE: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub enum AcpError {
    /// 对端返回的 JSON-RPC 错误。`data` 是错误的附加信息（OpenCode 在里面写 `errorName`，
    /// 别家常写一段 `details` 原话），按错误分类和给用户看的原话都要用到。
    Rpc { code: i64, message: String, data: Option<Value> },
    /// 连接已断（进程退出或管道关闭）。
    Closed,
    /// 等应答超时。
    Timeout,
    /// 写不进对端。
    Io(String),
}

impl std::fmt::Display for AcpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rpc { code, message, .. } => write!(f, "ACP 错误 {code}：{message}"),
            Self::Closed => write!(f, "ACP 连接已断开"),
            Self::Timeout => write!(f, "ACP 请求超时"),
            Self::Io(e) => write!(f, "ACP 写入失败：{e}"),
        }
    }
}

/// 对端主动发来的东西。
#[derive(Debug, Clone)]
pub enum Incoming {
    Notification { method: String, params: Value },
    /// 反向请求：处理完必须用 [`Peer::respond`] 按同一个 id 回复。
    Request { id: Value, method: String, params: Value },
    Closed,
}

type Reply = Result<Value, AcpError>;

/// 已写入管道、等待对端应答的请求句柄。并发插话要先保证请求按先后落进管道，再分别在后台线程等应答。
pub struct PendingRequest {
    id: u64,
    rx: std::sync::mpsc::Receiver<Reply>,
    pending: Arc<Mutex<HashMap<u64, Sender<Reply>>>>,
}

impl PendingRequest {
    pub fn wait(self, timeout: Option<Duration>) -> Reply {
        let got = match timeout {
            Some(t) => self.rx.recv_timeout(t).map_err(|e| match e {
                std::sync::mpsc::RecvTimeoutError::Timeout => AcpError::Timeout,
                std::sync::mpsc::RecvTimeoutError::Disconnected => AcpError::Closed,
            }),
            None => self.rx.recv().map_err(|_| AcpError::Closed),
        };
        if got.is_err() {
            if let Ok(mut p) = self.pending.lock() {
                p.remove(&self.id);
            }
        }
        got?
    }
}

pub struct Peer {
    writer: Mutex<Box<dyn Write + Send>>,
    pending: Arc<Mutex<HashMap<u64, Sender<Reply>>>>,
    next_id: AtomicU64,
    /// 读线程已经读到头（对端退出）。在 [`Incoming::Closed`] 交给处理函数之前置位。
    closed: Arc<AtomicBool>,
}

impl Peer {
    /// 在 `reader` 上起读线程，`on_incoming` 在读线程里被调用（不要在里面阻塞等本连接的应答）。
    pub fn start(
        reader: Box<dyn Read + Send>,
        writer: Box<dyn Write + Send>,
        on_incoming: impl Fn(Incoming) + Send + 'static,
    ) -> Arc<Peer> {
        let pending: Arc<Mutex<HashMap<u64, Sender<Reply>>>> = Arc::default();
        let closed: Arc<AtomicBool> = Arc::default();
        let peer = Arc::new(Peer {
            writer: Mutex::new(writer),
            pending: pending.clone(),
            next_id: AtomicU64::new(1),
            closed: closed.clone(),
        });
        std::thread::Builder::new()
            .name("acp-reader".into())
            .spawn(move || {
                let mut reader = BufReader::new(reader);
                let mut line = Vec::new();
                loop {
                    line.clear();
                    match reader.by_ref().take(MAX_LINE as u64 + 1).read_until(b'\n', &mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                    if line.len() > MAX_LINE {
                        // 吞掉这一行剩下的部分。
                        let mut rest = Vec::new();
                        if reader.read_until(b'\n', &mut rest).is_err() {
                            break;
                        }
                        continue;
                    }
                    let Ok(msg) = serde_json::from_slice::<Value>(&line) else {
                        continue;
                    };
                    route(msg, &pending, &on_incoming);
                }
                closed.store(true, Ordering::Release);
                let waiters: Vec<_> = pending
                    .lock()
                    .map(|mut p| p.drain().map(|(_, tx)| tx).collect())
                    .unwrap_or_default();
                for tx in waiters {
                    let _ = tx.send(Err(AcpError::Closed));
                }
                on_incoming(Incoming::Closed);
            })
            .expect("起 ACP 读线程");
        peer
    }

    /// 对端是否已断开。处理函数在某段时间里不接 Closed（如会话还没挂上）时，事后用它补查。
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    fn write(&self, msg: &Value) -> Result<(), AcpError> {
        let mut line = serde_json::to_vec(msg).map_err(|e| AcpError::Io(e.to_string()))?;
        line.push(b'\n');
        let mut w = self.writer.lock().map_err(|_| AcpError::Closed)?;
        w.write_all(&line)
            .and_then(|_| w.flush())
            .map_err(|e| AcpError::Io(e.to_string()))
    }

    /// 发请求并立即返回等待句柄，不阻塞读线程也不占着发送序锁。
    pub fn send_request(&self, method: &str, params: Value) -> Result<PendingRequest, AcpError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = channel();
        {
            let mut pending = self.pending.lock().map_err(|_| AcpError::Closed)?;
            if self.is_closed() {
                return Err(AcpError::Closed);
            }
            pending.insert(id, tx);
        }
        if let Err(e) = self.write(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})) {
            if let Ok(mut p) = self.pending.lock() {
                p.remove(&id);
            }
            return Err(e);
        }
        Ok(PendingRequest { id, rx, pending: self.pending.clone() })
    }

    /// 发请求并等应答。`timeout` 为 None 时一直等到应答或断开（`session/prompt` 一个回合可能很久）。
    pub fn request(&self, method: &str, params: Value, timeout: Option<Duration>) -> Reply {
        self.send_request(method, params)?.wait(timeout)
    }

    pub fn notify(&self, method: &str, params: Value) -> Result<(), AcpError> {
        self.write(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    /// 回复对端的反向请求。
    pub fn respond(&self, id: Value, result: Result<Value, (i64, String)>) -> Result<(), AcpError> {
        let msg = match result {
            Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
            Err((code, message)) => {
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
            }
        };
        self.write(&msg)
    }
}

fn route(
    msg: Value,
    pending: &Mutex<HashMap<u64, Sender<Reply>>>,
    on_incoming: &impl Fn(Incoming),
) {
    let method = msg.get("method").and_then(Value::as_str).map(str::to_string);
    match (msg.get("id"), method) {
        (Some(id), Some(method)) => on_incoming(Incoming::Request {
            id: id.clone(),
            method,
            params: msg.get("params").cloned().unwrap_or(Value::Null),
        }),
        (None, Some(method)) => on_incoming(Incoming::Notification {
            method,
            params: msg.get("params").cloned().unwrap_or(Value::Null),
        }),
        (Some(id), None) => {
            let Some(id) = id.as_u64() else { return };
            let Some(tx) = pending.lock().ok().and_then(|mut p| p.remove(&id)) else {
                return;
            };
            let reply = match msg.get("error") {
                Some(err) => Err(AcpError::Rpc {
                    code: err.get("code").and_then(Value::as_i64).unwrap_or(0),
                    message: err
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    data: err.get("data").filter(|d| !d.is_null()).cloned(),
                }),
                None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
            };
            let _ = tx.send(reply);
        }
        (None, None) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{pipe, PipeReader, PipeWriter};

    /// 一个假 agent：读请求，按方法回复；`prompt` 先发一条通知和一个反向请求，等到客户端的答复后再应答。
    fn fake_agent(mut from_client: BufReader<PipeReader>, mut to_client: PipeWriter) {
        std::thread::spawn(move || {
            let mut line = String::new();
            let mut prompt_id: Option<Value> = None;
            while from_client.read_line(&mut line).unwrap_or(0) > 0 {
                let msg: Value = serde_json::from_str(&line).unwrap();
                line.clear();
                let out = match msg.get("method").and_then(Value::as_str) {
                    Some("initialize") => json!({"jsonrpc":"2.0","id":msg["id"],"result":{"protocolVersion":1}}),
                    Some("boom") => json!({"jsonrpc":"2.0","id":msg["id"],"error":{"code":-32601,"message":"no","data":{"errorName":"x"}}}),
                    Some("session/prompt") => {
                        prompt_id = Some(msg["id"].clone());
                        writeln!(to_client, "{}", json!({"jsonrpc":"2.0","method":"session/update","params":{"x":1}})).unwrap();
                        json!({"jsonrpc":"2.0","id":"perm-1","method":"session/request_permission","params":{}})
                    }
                    // 客户端对反向请求的答复：拿到后才结束回合。
                    None if msg["id"] == "perm-1" => json!({"jsonrpc":"2.0","id":prompt_id.take().unwrap(),"result":{"stopReason":"end_turn","answer":msg["result"].clone()}}),
                    _ => continue,
                };
                writeln!(to_client, "{out}").unwrap();
            }
        });
    }

    fn connect() -> (Arc<Peer>, std::sync::mpsc::Receiver<Incoming>) {
        let (c_read, a_write) = pipe().unwrap();
        let (a_read, c_write) = pipe().unwrap();
        fake_agent(BufReader::new(a_read), a_write);
        let (tx, rx) = channel();
        let peer = Peer::start(Box::new(c_read), Box::new(c_write), move |m| {
            let _ = tx.send(m);
        });
        (peer, rx)
    }

    #[test]
    fn request_reply_error_notification_and_reverse_request() {
        let (peer, rx) = connect();
        let init = peer.request("initialize", json!({}), Some(Duration::from_secs(5))).unwrap();
        assert_eq!(init["protocolVersion"], 1);
        assert_eq!(
            peer.request("boom", json!({}), Some(Duration::from_secs(5))),
            Err(AcpError::Rpc { code: -32601, message: "no".into(), data: Some(json!({"errorName": "x"})) })
        );
        // 回合进行中对端发来通知和反向请求；在另一个线程里答复反向请求，回合才结束。
        let p2 = peer.clone();
        let answering = std::thread::spawn(move || loop {
            match rx.recv().unwrap() {
                Incoming::Notification { method, .. } => assert_eq!(method, "session/update"),
                Incoming::Request { id, method, .. } => {
                    assert_eq!(method, "session/request_permission");
                    p2.respond(id, Ok(json!({"outcome":"ok"}))).unwrap();
                    return rx;
                }
                Incoming::Closed => panic!("不该断开"),
            }
        });
        let done = peer.request("session/prompt", json!({}), None).unwrap();
        assert_eq!(done["stopReason"], "end_turn");
        assert_eq!(done["answer"]["outcome"], "ok");
        drop(answering.join().unwrap());
    }

    #[test]
    fn closing_fails_pending_requests_immediately() {
        let (c_read, a_write) = pipe().unwrap();
        let (_a_read, c_write) = pipe().unwrap();
        let (tx, rx) = channel();
        let peer = Peer::start(Box::new(c_read), Box::new(c_write), move |m| {
            let _ = tx.send(m);
        });
        let p2 = peer.clone();
        let waiting = std::thread::spawn(move || p2.request("session/prompt", json!({}), None));
        std::thread::sleep(Duration::from_millis(50));
        assert!(!peer.is_closed());
        drop(a_write); // 对端退出
        assert_eq!(waiting.join().unwrap(), Err(AcpError::Closed));
        assert!(peer.is_closed());
        assert!(matches!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), Incoming::Closed));
    }
}

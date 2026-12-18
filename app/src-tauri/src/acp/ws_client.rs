//! 本机明文 `ws://` 客户端（RFC 6455），专供 KAP（`kimi web --port 0 --json`）等本地环回服务。
//!
//! 只连 `127.0.0.1` 的纯文本 WebSocket，不拉 TLS 栈也不新增外部 crate；客户端发送的每一帧按规范
//! 带 4 字节随机掩码（Fastify/`ws` 服务端拒收未掩码的客户端帧），读端支持分片重组与自动回 Pong。

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;

/// RFC 6455 握手魔数。
const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
/// 单条消息最大 32 MiB，防异常大帧打爆内存。
const MAX_MESSAGE_BYTES: usize = 32 * 1024 * 1024;
/// 握手响应头上限。
const MAX_HANDSHAKE_BYTES: usize = 16 * 1024;

/// 写端句柄：可跨线程发送文本帧或关闭连接。
#[derive(Clone)]
pub(crate) struct WsWriter {
    stream: Arc<Mutex<TcpStream>>,
}

impl WsWriter {
    pub(crate) fn send_text(&self, text: &str) -> io::Result<()> {
        self.write_frame(0x1, text.as_bytes())
    }

    pub(crate) fn send_pong(&self, payload: &[u8]) -> io::Result<()> {
        // 控制帧负载上限 125 字节（RFC 6455 §5.5）。
        let end = payload.len().min(125);
        self.write_frame(0xA, &payload[..end])
    }

    /// 发 Close 帧并关闭底层套接字，立刻唤醒阻塞中的读线程。
    pub(crate) fn close(&self) {
        let _ = self.write_frame(0x8, &[]);
        if let Ok(stream) = self.stream.lock() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    fn write_frame(&self, opcode: u8, payload: &[u8]) -> io::Result<()> {
        let mut mask = [0u8; 4];
        getrandom::fill(&mut mask).map_err(|e| io::Error::other(e.to_string()))?;
        let mut frame = Vec::with_capacity(14 + payload.len());
        frame.push(0x80 | (opcode & 0x0F));
        let len = payload.len();
        if len < 126 {
            frame.push(0x80 | (len as u8));
        } else if len <= u16::MAX as usize {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
        frame.extend_from_slice(&mask);
        for (i, &b) in payload.iter().enumerate() {
            frame.push(b ^ mask[i & 3]);
        }
        let mut stream = self.stream.lock().map_err(|_| io::Error::other("ws 写锁中毒"))?;
        stream.write_all(&frame)?;
        stream.flush()
    }
}

/// 读端句柄：由独占的读线程持有，顺序读出完整的文本消息。
pub(crate) struct WsReader {
    stream: TcpStream,
    writer: WsWriter,
}

impl WsReader {
    /// 读下一条完整文本消息；服务端正常关闭或连接断开返回 `Ok(None)`。
    pub(crate) fn read_text(&mut self) -> io::Result<Option<String>> {
        let mut assembled: Option<Vec<u8>> = None;
        loop {
            let Some((fin, opcode, payload)) = self.read_frame()? else {
                return Ok(None);
            };
            match opcode {
                // 控制帧可插在分片中间（RFC 6455 §5.4），立即处理不打断正在拼的消息。
                0x8 => {
                    let _ = self.writer.write_frame(0x8, &[]);
                    return Ok(None);
                }
                0x9 => {
                    let _ = self.writer.send_pong(&payload);
                }
                0xA => {} // Pong：忽略
                0x1 => {
                    if fin {
                        let text = String::from_utf8(payload)
                            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                        return Ok(Some(text));
                    }
                    assembled = Some(payload);
                }
                0x2 => {
                    // KAP 只发文本帧；若意外收到二进制帧则丢弃，不断开连接。
                    assembled = None;
                }
                0x0 => {
                    if let Some(buf) = assembled.as_mut() {
                        if buf.len().saturating_add(payload.len()) > MAX_MESSAGE_BYTES {
                            return Err(io::Error::new(io::ErrorKind::InvalidData, "ws 消息超出长度上限"));
                        }
                        buf.extend_from_slice(&payload);
                        if fin {
                            let bytes = assembled.take().unwrap_or_default();
                            let text = String::from_utf8(bytes)
                                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                            return Ok(Some(text));
                        }
                    }
                }
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("不支持的 ws opcode: {opcode}"),
                    ));
                }
            }
        }
    }

    fn read_frame(&mut self) -> io::Result<Option<(bool, u8, Vec<u8>)>> {
        let mut header = [0u8; 2];
        if !read_exact_or_eof(&mut self.stream, &mut header)? {
            return Ok(None);
        }
        let fin = (header[0] & 0x80) != 0;
        let opcode = header[0] & 0x0F;
        let masked = (header[1] & 0x80) != 0;
        let mut len = (header[1] & 0x7F) as u64;
        if len == 126 {
            let mut ext = [0u8; 2];
            self.stream.read_exact(&mut ext)?;
            len = u16::from_be_bytes(ext) as u64;
        } else if len == 127 {
            let mut ext = [0u8; 8];
            self.stream.read_exact(&mut ext)?;
            len = u64::from_be_bytes(ext);
        }
        if len > MAX_MESSAGE_BYTES as u64 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "ws 帧超出长度上限"));
        }
        let mut mask = [0u8; 4];
        if masked {
            self.stream.read_exact(&mut mask)?;
        }
        let mut payload = vec![0u8; len as usize];
        if !payload.is_empty() {
            self.stream.read_exact(&mut payload)?;
        }
        if masked {
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= mask[i & 3];
            }
        }
        Ok(Some((fin, opcode, payload)))
    }
}

/// 连接到 `ws://host:port/path` 并完成 HTTP Upgrade 握手，返回读写两端。
pub(crate) fn connect(
    ws_url: &str,
    bearer_token: &str,
    timeout: Duration,
) -> Result<(WsReader, WsWriter), String> {
    let parsed = url::Url::parse(ws_url).map_err(|e| format!("无效的 ws 地址：{e}"))?;
    if parsed.scheme() != "ws" {
        return Err(format!("只支持本机 ws:// 协议，收到 {}", parsed.scheme()));
    }
    let host = parsed.host_str().ok_or("ws 地址缺少主机")?;
    let port = parsed.port().unwrap_or(80);
    let addr = format!("{host}:{port}");
    let mut path = parsed.path().to_string();
    if path.is_empty() {
        path.push('/');
    }
    if let Some(q) = parsed.query() {
        path.push('?');
        path.push_str(q);
    }

    let mut stream = TcpStream::connect(&addr).map_err(|e| format!("连接 {addr} 失败：{e}"))?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let mut key_bytes = [0u8; 16];
    getrandom::fill(&mut key_bytes).map_err(|e| e.to_string())?;
    let key = base64::engine::general_purpose::STANDARD.encode(key_bytes);

    let req = format!(
        "GET {path} HTTP/1.1\r\n\
         Host: {addr}\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: {key}\r\n\
         Sec-WebSocket-Version: 13\r\n\
         Authorization: Bearer {bearer_token}\r\n\
         \r\n"
    );
    stream
        .write_all(req.as_bytes())
        .and_then(|_| stream.flush())
        .map_err(|e| format!("发送 ws 握手失败：{e}"))?;

    let head = read_http_head(&mut stream).map_err(|e| format!("读取 ws 握手应答失败：{e}"))?;
    verify_handshake(&head, &key)?;

    // 握手完成后读端转为阻塞长连接等待服务端推送；写端仍保留超时防止卡死。
    let _ = stream.set_read_timeout(None);
    let write_stream = stream.try_clone().map_err(|e| format!("复制 ws 套接字失败：{e}"))?;
    let _ = write_stream.set_write_timeout(Some(Duration::from_secs(15)));
    let writer = WsWriter { stream: Arc::new(Mutex::new(write_stream)) };
    let reader = WsReader { stream, writer: writer.clone() };
    Ok((reader, writer))
}

fn read_exact_or_eof(stream: &mut TcpStream, buf: &mut [u8]) -> io::Result<bool> {
    let mut read = 0;
    while read < buf.len() {
        match stream.read(&mut buf[read..]) {
            Ok(0) if read == 0 => return Ok(false),
            Ok(0) => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "ws 帧头不完整")),
            Ok(n) => read += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

/// 逐字节读到 `\r\n\r\n`，绝不预读后续 WebSocket 帧字节。
fn read_http_head(stream: &mut TcpStream) -> io::Result<String> {
    let mut buf = Vec::with_capacity(512);
    let mut byte = [0u8; 1];
    while buf.len() < MAX_HANDSHAKE_BYTES {
        stream.read_exact(&mut byte)?;
        buf.push(byte[0]);
        if buf.ends_with(b"\r\n\r\n") {
            return Ok(String::from_utf8_lossy(&buf).into_owned());
        }
    }
    Err(io::Error::new(io::ErrorKind::InvalidData, "ws 握手响应头过长"))
}

fn verify_handshake(head: &str, client_key: &str) -> Result<(), String> {
    let mut lines = head.split("\r\n");
    let status = lines.next().unwrap_or_default();
    if !status.contains(" 101 ") {
        return Err(format!("ws 握手被拒：{status}"));
    }
    let expected = accept_key(client_key);
    let accept = lines.find_map(|line| {
        let (k, v) = line.split_once(':')?;
        k.trim().eq_ignore_ascii_case("sec-websocket-accept").then(|| v.trim())
    });
    if accept != Some(expected.as_str()) {
        return Err("ws 握手 Sec-WebSocket-Accept 校验不通过".into());
    }
    Ok(())
}

fn accept_key(client_key: &str) -> String {
    let mut input = Vec::with_capacity(client_key.len() + WS_GUID.len());
    input.extend_from_slice(client_key.as_bytes());
    input.extend_from_slice(WS_GUID.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(sha1(&input))
}

/// RFC 3174 SHA-1，仅用于 WebSocket 握手 `Sec-WebSocket-Accept` 校验。
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDCu32),
                _ => (b ^ c ^ d, 0xCA62C1D6u32),
            };
            let temp = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn rfc6455_accept_key_matches_spec_vector() {
        // RFC 6455 §1.3 标准向量。
        assert_eq!(accept_key("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    fn write_server_frame(stream: &mut TcpStream, fin: bool, opcode: u8, payload: &[u8]) {
        let mut frame = Vec::new();
        frame.push((if fin { 0x80 } else { 0 }) | (opcode & 0x0F));
        if payload.len() < 126 {
            frame.push(payload.len() as u8);
        } else {
            frame.push(126);
            frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
        }
        frame.extend_from_slice(payload);
        stream.write_all(&frame).unwrap();
    }

    fn read_client_frame(stream: &mut TcpStream) -> (u8, Vec<u8>) {
        let mut h = [0u8; 2];
        stream.read_exact(&mut h).unwrap();
        assert_ne!(h[1] & 0x80, 0, "客户端帧必须带掩码");
        let opcode = h[0] & 0x0F;
        let mut len = (h[1] & 0x7F) as usize;
        if len == 126 {
            let mut ext = [0u8; 2];
            stream.read_exact(&mut ext).unwrap();
            len = u16::from_be_bytes(ext) as usize;
        }
        let mut mask = [0u8; 4];
        stream.read_exact(&mut mask).unwrap();
        let mut payload = vec![0u8; len];
        stream.read_exact(&mut payload).unwrap();
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= mask[i & 3];
        }
        (opcode, payload)
    }

    #[test]
    fn handshake_text_fragment_ping_pong_and_close_work() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let head = read_http_head(&mut sock).unwrap();
            assert!(head.contains("Authorization: Bearer secret-tok"));
            let key = head
                .split("\r\n")
                .find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("sec-websocket-key")).map(|(_, v)| v.trim()))
                .unwrap();
            let reply = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
                accept_key(key)
            );
            sock.write_all(reply.as_bytes()).unwrap();

            // 读客户端发出的文本帧
            let (op, data) = read_client_frame(&mut sock);
            assert_eq!(op, 0x1);
            assert_eq!(String::from_utf8(data).unwrap(), "hello-server");

            // 发一条 16-bit 长度帧（200 字节）
            let big = "a".repeat(200);
            write_server_frame(&mut sock, true, 0x1, big.as_bytes());

            // 发分片消息，中间插一个 Ping
            write_server_frame(&mut sock, false, 0x1, b"part1-");
            write_server_frame(&mut sock, true, 0x9, b"hb");
            let (pong_op, pong_data) = read_client_frame(&mut sock);
            assert_eq!(pong_op, 0xA);
            assert_eq!(pong_data, b"hb");
            write_server_frame(&mut sock, true, 0x0, b"part2");

            // 正常关闭
            write_server_frame(&mut sock, true, 0x8, &[]);
        });

        let (mut reader, writer) = connect(&format!("ws://127.0.0.1:{port}/api/v1/ws"), "secret-tok", Duration::from_secs(5)).unwrap();
        writer.send_text("hello-server").unwrap();
        assert_eq!(reader.read_text().unwrap().as_deref(), Some("a".repeat(200).as_str()));
        assert_eq!(reader.read_text().unwrap().as_deref(), Some("part1-part2"));
        assert_eq!(reader.read_text().unwrap(), None);
        server.join().unwrap();
    }
}

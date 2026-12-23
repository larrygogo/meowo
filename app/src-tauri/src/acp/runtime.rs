//! 对话界面宿主的公共进程外壳：各协议适配器（KAP、OpenCode HTTP、ACP 等）共用的
//! 子进程环境装配、stderr 尾缓冲、Meowo MCP scoped token 签发与历史回合查询。
//!
//! 为什么要抽这层：此前 `codex.rs`、`session.rs`、`kimi_kap.rs` 各自复制了同一套
//! `StderrTail`、`issue_mcp_token`、`clean_env` 与 `CREATE_NO_WINDOW` 逻辑，改一处漏三处。

use std::collections::VecDeque;
use std::io::Read;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 提问卡在审批表里的 request_id 前缀（不带 ACP 权限前缀，审批表据此出表单）。
pub(crate) const QUESTION_PREFIX: &str = "chat-q-";
/// stderr 环形缓冲上限。
pub(crate) const STDERR_TAIL_BYTES: usize = 4096;
/// 权限卡、提问卡不设等待上限，一直等到作答、撤回或进程结束（decisions D9）。
pub(crate) const NO_DEADLINE: Duration = Duration::MAX;

/// 子进程 stderr 末尾环形缓冲：后台线程持续排空管道，防止缓冲区写满阻塞子进程。
#[derive(Clone, Default)]
pub(crate) struct StderrTail {
    buf: Arc<Mutex<VecDeque<u8>>>,
    ended: Arc<AtomicBool>,
}

impl StderrTail {
    pub(crate) fn follow(mut reader: impl Read + Send + 'static, thread_name: &str) -> Self {
        let tail = Self::default();
        let sink = tail.clone();
        let spawned = std::thread::Builder::new().name(thread_name.into()).spawn(move || {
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

    pub(crate) fn push(&self, bytes: &[u8]) {
        if let Ok(mut buf) = self.buf.lock() {
            buf.extend(bytes);
            let over = buf.len().saturating_sub(STDERR_TAIL_BYTES);
            buf.drain(..over);
        }
    }

    pub(crate) fn text(&self) -> String {
        let bytes: Vec<u8> = self.buf.lock().map(|b| b.iter().copied().collect()).unwrap_or_default();
        crate::redact::redact(String::from_utf8_lossy(&bytes).trim_start_matches('\u{FFFD}').trim())
    }

    /// 进程刚退出时短等管道读尽，避免最后几行报错滞留在缓冲区里。
    pub(crate) fn settled_text(&self, wait: Duration) -> String {
        let until = Instant::now() + wait;
        while !self.ended.load(Ordering::Acquire) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        self.text()
    }
}

/// 截取末尾最多 `n` 个字符（按 Unicode 标量值截，不切半个中文字符）。
pub(crate) fn tail_chars(text: &str, n: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    chars[chars.len().saturating_sub(n)..].iter().collect()
}

/// 签发这条对话会话的 Meowo MCP scoped token（用于面板浏览器、发图、方案卡等）。
/// 新会话此时尚无数据库行，先用不会撞表的负数占位，注册进会话表时再 `rebind_chat_token`。
pub(crate) fn issue_mcp_token(broker: &crate::pty::PtyBroker, owner: Option<i64>) -> Option<(String, String)> {
    let owner = owner
        .unwrap_or_else(|| i64::MIN / 2 - i64::from(std::process::id()) - (crate::now_ms() & 0xFFFF_FFFF));
    crate::redact::issue_chat_token(broker, owner)
}

/// 为对话子进程统一装配环境：剥离外层继承环境、注入会话 env、关闭托管终端 hook 端点、
/// 注入 `MEOWO_CHAT_HOST=1` 与 Meowo MCP 凭据，并在 Windows 上设 `CREATE_NO_WINDOW`。
pub(crate) fn configure_chat_cmd(
    cmd: &mut Command,
    cwd: &str,
    env: &[(String, String)],
    mcp_token: Option<&(String, String)>,
) {
    cmd.current_dir(cwd);
    crate::clean_env::strip_inherited_agent_env_cmd(cmd, true);
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.env_remove(meowo_reporter::hook_http::ENV_PORT)
        .env_remove(meowo_reporter::hook_http::ENV_TOKEN)
        .env(meowo_agent::acp::CHAT_HOST_ENV, "1");
    match mcp_token {
        Some((endpoint, token)) => {
            cmd.env("MEOWO_PTY_ENDPOINT", endpoint)
                .env("MEOWO_PTY_TOKEN", token)
                .env("MEOWO_PTY_PROTOCOL", meowo_protocol::broker::CURRENT_PROTOCOL_VERSION.to_string());
        }
        None => {
            cmd.env_remove("MEOWO_PTY_ENDPOINT").env_remove("MEOWO_PTY_TOKEN");
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
}

/// 这条会话是否已经交换过回合（发过消息或收过回复）；读不到会话行按交换过算，避免误新开覆盖历史。
pub(crate) fn exchanged_turns(sid: i64) -> bool {
    // 换引擎接过来的对话：前面的回合是别家的，不能算进来。
    if super::handoff_context::unused(sid) {
        return false;
    }
    crate::open_store(&crate::db_path())
        .ok()
        .and_then(|store| store.session_header(sid).ok())
        .is_none_or(|h| h.last_user_text.is_some() || h.last_ai_text.is_some())
}

/// 路径规范化（仅用于跨平台比较两个本地目录是否为同一路径）。
pub(crate) fn norm_path(p: &str) -> String {
    let s = p.replace('\\', "/").trim_end_matches('/').to_string();
    if cfg!(windows) { s.to_ascii_lowercase() } else { s }
}

//! 自建中转（TURN）。共享密钥只留在电脑上，按 coturn `use-auth-secret` 的约定给每次配对
//! 签一份短期凭据：用户名是到期时间，密码是用共享密钥对用户名做的 HMAC-SHA1。
//! 手机拿到的凭据到期即作废，泄露也不能长期白用这台服务器。
use base64::Engine;
use ring::hmac;
use std::time::{SystemTime, UNIX_EPOCH};

const TTL_SECS: u64 = 24 * 3600;

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Relay {
    secret: String,
    host: String,
    port: u16,
}

#[derive(serde::Serialize, PartialEq, Debug)]
pub(crate) struct RelayStatus {
    pub(crate) address: Option<String>,
    pub(crate) enabled: bool,
}

fn host_valid(host: &str) -> bool {
    if let Some(v6) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        return v6.parse::<std::net::Ipv6Addr>().is_ok();
    }
    !host.is_empty()
        && host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

/// 连接串形如 `turn://密钥@地址:端口`，由服务器上的安装脚本输出，用户整行粘贴。
pub(crate) fn parse(link: &str) -> Option<Relay> {
    let rest = link.trim().strip_prefix("turn://")?;
    let (secret, addr) = rest.split_once('@')?;
    if !(16..=128).contains(&secret.len()) || !secret.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let addr = addr.strip_suffix('/').unwrap_or(addr);
    let (host, port) = addr.rsplit_once(':')?;
    let port = port.parse::<u16>().ok().filter(|p| *p > 0)?;
    host_valid(host).then(|| Relay {
        secret: secret.into(),
        host: host.to_ascii_lowercase(),
        port,
    })
}

#[derive(serde::Serialize, PartialEq, Debug)]
pub(crate) struct IceServer {
    urls: Vec<String>,
    username: String,
    credential: String,
}

impl Relay {
    pub(crate) fn address(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    fn ice(&self, now: u64) -> IceServer {
        let username = format!("{}:meowo", now + TTL_SECS);
        let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, self.secret.as_bytes());
        let credential =
            base64::engine::general_purpose::STANDARD.encode(hmac::sign(&key, username.as_bytes()));
        let base = format!("turn:{}", self.address());
        // UDP 最快；所在网络封 UDP 时退到 TCP。
        IceServer {
            urls: vec![
                format!("{base}?transport=udp"),
                format!("{base}?transport=tcp"),
            ],
            username,
            credential,
        }
    }
}

async fn configured() -> Option<Relay> {
    let link = tauri::async_runtime::spawn_blocking(|| {
        let settings = crate::settings::load_settings();
        if settings.remote_direct_relay_enabled {
            Some(settings.remote_direct_relay)
        } else {
            None
        }
    })
    .await
    .ok()?;
    parse(link.as_deref()?)
}

/// 只给常驻主窗：它负责应答手机，并把凭据经加密信令转交给手机。
#[tauri::command]
pub(crate) async fn direct_relay(window: tauri::WebviewWindow) -> Option<IceServer> {
    if window.label() != "main" {
        return None;
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    Some(configured().await?.ice(now))
}

/// 设置页只显示地址，密钥不回到任何窗口。
#[tauri::command]
pub(crate) async fn direct_relay_address() -> Option<String> {
    tauri::async_runtime::spawn_blocking(|| {
        parse(&crate::settings::load_settings().remote_direct_relay).map(|relay| relay.address())
    })
    .await
    .ok()
    .flatten()
}

/// 设置页读取地址和开关状态，永远不返回连接串里的密钥。
#[tauri::command]
pub(crate) async fn direct_relay_status() -> RelayStatus {
    tauri::async_runtime::spawn_blocking(|| {
        let settings = crate::settings::load_settings();
        let relay = parse(&settings.remote_direct_relay);
        RelayStatus {
            address: relay.as_ref().map(Relay::address),
            enabled: settings.remote_direct_relay_enabled && relay.is_some(),
        }
    })
    .await
    .unwrap_or(RelayStatus { address: None, enabled: false })
}

/// 把完整连接串复制到系统剪贴板。密钥只从本地设置文件到剪贴板，不回到 WebView。
#[tauri::command]
pub(crate) async fn copy_direct_relay(window: tauri::WebviewWindow) -> Result<(), String> {
    if window.label() != "main" {
        return Err("direct/relay_window".into());
    }
    tauri::async_runtime::spawn_blocking(|| {
        let link = crate::settings::load_settings().remote_direct_relay;
        if parse(&link).is_none() {
            return Err("direct/relay_invalid".into());
        }
        let mut clipboard =
            arboard::Clipboard::new().map_err(|e| format!("direct/relay_clipboard: {e}"))?;
        clipboard
            .set_text(link)
            .map_err(|e| format!("direct/relay_clipboard: {e}"))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn set_direct_relay(app: tauri::AppHandle, link: String) -> Result<(), String> {
    let link = link.trim().to_string();
    if !link.is_empty() && parse(&link).is_none() {
        return Err("direct/relay_invalid".into());
    }
    crate::settings::patch_settings(app, move |s| {
        s.remote_direct_relay = link.clone();
        s.remote_direct_relay_enabled = !link.is_empty();
    })
    .await
}

#[tauri::command]
pub(crate) async fn set_direct_relay_enabled(
    app: tauri::AppHandle,
    enabled: bool,
) -> Result<(), String> {
    let valid = tauri::async_runtime::spawn_blocking(|| {
        parse(&crate::settings::load_settings().remote_direct_relay).is_some()
    })
    .await
    .map_err(|e| e.to_string())?;
    if enabled && !valid {
        return Err("direct/relay_invalid".into());
    }
    crate::settings::patch_settings(app, move |s| s.remote_direct_relay_enabled = enabled).await
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn parses_only_complete_links() {
        let relay = parse(&format!(" turn://{SECRET}@Relay.Example.com:3478/ ")).unwrap();
        assert_eq!(relay.address(), "relay.example.com:3478");
        assert_eq!(
            parse(&format!("turn://{SECRET}@[2001:db8::1]:3478"))
                .unwrap()
                .address(),
            "[2001:db8::1]:3478"
        );
        for bad in [
            format!("turns://{SECRET}@a.com:3478"),
            format!("turn://{SECRET}@a.com"),
            format!("turn://{SECRET}@a.com:0"),
            format!("turn://{SECRET}@a.com:70000"),
            format!("turn://{SECRET}@-a.com:3478"),
            format!("turn://{SECRET}@[nothex]:3478"),
            "turn://short@a.com:3478".into(),
            format!("turn://{SECRET}!@a.com:3478"),
            format!("turn://{SECRET}@a.com:3478@b.com:3478"),
        ] {
            assert!(parse(&bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn signs_coturn_rest_credentials() {
        let relay = parse(&format!("turn://{SECRET}@203.0.113.5:3478")).unwrap();
        let ice = relay.ice(1_700_000_000);
        assert_eq!(ice.username, "1700086400:meowo");
        assert_eq!(
            ice.urls,
            [
                "turn:203.0.113.5:3478?transport=udp",
                "turn:203.0.113.5:3478?transport=tcp"
            ]
        );
        // 与 Python hmac/hashlib 独立算出的值一致。
        assert_eq!(ice.credential, "LUCO6PefVM5RMfqXwpqWZQ8bOVM=");
        assert!(!ice.credential.contains(SECRET));
    }
}

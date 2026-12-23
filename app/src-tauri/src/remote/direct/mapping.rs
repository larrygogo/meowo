//! RFC 6886。只给喵呜新建的 UDP 套接字申请短租约；网关由本机路由决定。
mod ice;

use crate::remote::{generate_token, token_matches, RemoteRuntime, RuntimeInner};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tauri::Manager;
use tokio::net::UdpSocket;
use tokio::time::timeout;

const LIFETIME: u32 = 120;

#[cfg(windows)]
fn gateway() -> Option<SocketAddr> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetBestRoute, MIB_IPFORWARDROW};
    let mut row = std::mem::MaybeUninit::<MIB_IPFORWARDROW>::uninit();
    let target = u32::from_ne_bytes([162, 159, 207, 0]);
    // SAFETY: GetBestRoute 成功时写满一行。Win32 的 IP 地址以网络字节序存放。
    let row = unsafe {
        if GetBestRoute(target, 0, row.as_mut_ptr()) != 0 {
            return None;
        }
        row.assume_init()
    };
    let router = Ipv4Addr::from(row.dwForwardNextHop.to_ne_bytes());
    router
        .is_private()
        .then(|| SocketAddr::from((router, 5351)))
}

#[cfg(not(windows))]
fn gateway() -> Option<SocketAddr> {
    None
}

fn public_address(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_documentation()
        || a == 0
        || a >= 224
        || (a == 100 && (64..128).contains(&b))
        || (a == 198 && (b == 18 || b == 19))
        || (a == 192 && b == 0 && c == 0))
}

fn lease_request(internal: u16, external: u16, seconds: u32) -> [u8; 12] {
    let mut bytes = [0u8; 12];
    bytes[1] = 1;
    bytes[4..6].copy_from_slice(&internal.to_be_bytes());
    if seconds > 0 {
        bytes[6..8].copy_from_slice(&external.to_be_bytes());
        bytes[8..].copy_from_slice(&seconds.to_be_bytes());
    }
    bytes
}

// 家用路由器通常数毫秒应答，超时后交回普通 ICE，避免拖慢不支持映射的网络。
async fn exchange<const N: usize>(socket: &UdpSocket, packet: &[u8]) -> Option<[u8; N]> {
    for wait in [250, 500] {
        socket.send(packet).await.ok()?;
        let mut reply = [0u8; 32];
        let Ok(result) = timeout(Duration::from_millis(wait), socket.recv(&mut reply)).await else {
            continue;
        };
        if result.ok()? == N && reply[..4] == [0, 128 + packet[1], 0, 0] {
            return reply[..N].try_into().ok();
        }
    }
    None
}

struct Control {
    socket: UdpSocket,
    internal: u16,
}

impl Control {
    async fn request(&self, external: u16, seconds: u32) -> Option<(u16, u32)> {
        let packet = lease_request(self.internal, external, seconds);
        let reply = exchange::<16>(&self.socket, &packet).await?;
        if reply[8..10] != packet[4..6] {
            return None;
        }
        Some((
            u16::from_be_bytes([reply[10], reply[11]]),
            u32::from_be_bytes(reply[12..].try_into().ok()?),
        ))
    }

    fn release_now(&self) {
        // 退出时事件循环可能已停止。这里直接尝试发一份删除请求，异常退出由短租期兜底。
        let _ = self.socket.try_send(&lease_request(self.internal, 0, 0));
    }
}

struct Lease {
    data: UdpSocket,
    control: Arc<Control>,
    public: Ipv4Addr,
    external: u16,
    renew_after: Duration,
}

impl Lease {
    async fn open(router: SocketAddr) -> Option<Self> {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await.ok()?;
        socket.connect(router).await.ok()?;
        let local = socket.local_addr().ok()?.ip();
        let reply = exchange::<12>(&socket, &[0, 0]).await?;
        let public = Ipv4Addr::new(reply[8], reply[9], reply[10], reply[11]);
        if !public_address(public) {
            return None;
        }
        let data = UdpSocket::bind((local, 0)).await.ok()?;
        let internal = data.local_addr().ok()?.port();
        if internal < 1024 {
            return None;
        }
        let control = Arc::new(Control { socket, internal });
        if let Some((external, seconds)) = control.request(internal, LIFETIME).await {
            if external >= 1024 && (10..=LIFETIME).contains(&seconds) {
                return Some(Self {
                    data,
                    control,
                    public,
                    external,
                    renew_after: Duration::from_secs(u64::from(seconds) / 2),
                });
            }
        }
        // 可能只是网关的应答丢失。始终指明本次的非零内部端口。
        control.release_now();
        None
    }

    async fn renew(&self) -> Option<Duration> {
        let (port, seconds) = self.control.request(self.external, LIFETIME).await?;
        (port == self.external && (10..=LIFETIME).contains(&seconds))
            .then(|| Duration::from_secs(u64::from(seconds) / 2))
    }

    async fn maintain(&self) {
        let mut delay = self.renew_after;
        loop {
            tokio::time::sleep(delay).await;
            let Some(next) = self.renew().await else {
                return;
            };
            delay = next;
        }
    }

    async fn release(&self) {
        if self.control.request(0, 0).await != Some((0, 0)) {
            self.control.release_now();
        }
    }
}

// 租约和正在申请的请求合计最多八个，与主窗允许同时配对的上限一致。
static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(8);

pub(crate) struct Active {
    control: Arc<Control>,
    // 从登记表移除时关闭通道，同时打断收包和续租。
    _stop: tokio::sync::oneshot::Sender<()>,
}

#[derive(serde::Serialize)]
pub(crate) struct Route {
    handle: String,
    local: std::net::IpAddr,
    internal: u16,
    address: Ipv4Addr,
    external: u16,
}

fn allowed(inner: &RuntimeInner, key: &str) -> bool {
    inner
        .direct
        .as_ref()
        .is_some_and(|config| token_matches(&config.key, key))
}

#[tauri::command]
pub(crate) async fn direct_port_open(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    key: String,
    local: ice::Ice,
    remote: ice::Ice,
) -> Option<Route> {
    if window.label() != "main" || !local.valid() || !remote.valid() {
        return None;
    }
    let runtime = app.state::<RemoteRuntime>();
    if !allowed(
        &runtime.inner.lock().unwrap_or_else(|e| e.into_inner()),
        &key,
    ) {
        return None;
    }
    let slot = SLOTS.try_acquire().ok()?;
    let handle = generate_token().ok()?;
    let router = tauri::async_runtime::spawn_blocking(gateway).await.ok()??;
    let lease = Lease::open(router).await?;
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let route = {
        let mut inner = runtime.inner.lock().unwrap_or_else(|e| e.into_inner());
        // 网关响应期间可能禁用了直连或重置了配对密钥。
        if allowed(&inner, &key) {
            lease.data.local_addr().ok().map(|bound| {
                inner.mappings.insert(
                    handle.clone(),
                    Active {
                        control: lease.control.clone(),
                        _stop: stop,
                    },
                );
                Route {
                    handle: handle.clone(),
                    local: bound.ip(),
                    internal: bound.port(),
                    address: lease.public,
                    external: lease.external,
                }
            })
        } else {
            None
        }
    };
    if route.is_none() {
        lease.release().await;
        return None;
    }
    tauri::async_runtime::spawn(async move {
        tokio::select! {
            _ = stopped => {}
            _ = lease.maintain() => {}
            _ = ice::forward(&lease.data,local,remote) => {}
        }
        lease.release().await;
        remove(&app, &handle);
        drop(slot);
    });
    route
}

fn remove(app: &tauri::AppHandle, handle: &str) {
    app.state::<RemoteRuntime>()
        .inner
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .mappings
        .remove(handle);
}

#[tauri::command]
pub(crate) async fn direct_port_close(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    handle: String,
) {
    if window.label() == "main" {
        remove(&app, &handle);
    }
}

pub(crate) fn shutdown(app: &tauri::AppHandle) {
    let runtime = app.state::<RemoteRuntime>();
    let active = {
        let mut inner = runtime.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.direct = None;
        std::mem::take(&mut inner.mappings)
    };
    for entry in active.into_values() {
        entry.control.release_now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn maps_renews_and_removes_only_its_own_port() {
        let gateway = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let address = gateway.local_addr().unwrap();
        let service = tokio::spawn(async move {
            let mut buffer = [0; 32];
            let mut internal = 0;
            for step in 0..4 {
                let (size, peer) = gateway.recv_from(&mut buffer).await.unwrap();
                if step == 0 {
                    assert_eq!(&buffer[..size], &[0, 0]);
                    gateway
                        .send_to(&[0, 128, 0, 0, 0, 0, 0, 1, 8, 8, 8, 8], peer)
                        .await
                        .unwrap();
                    continue;
                }
                if step == 1 {
                    internal = u16::from_be_bytes([buffer[4], buffer[5]]);
                    assert!(internal > 1023);
                }
                let suggested = if step == 1 { internal } else { 58000 };
                let seconds = if step == 3 { 0 } else { 120 };
                assert_eq!(
                    &buffer[..size],
                    &lease_request(internal, suggested, seconds)
                );
                let mut response = [0u8; 16];
                response[1] = 129;
                response[8..10].copy_from_slice(&internal.to_be_bytes());
                if seconds > 0 {
                    response[10..12].copy_from_slice(&58000u16.to_be_bytes());
                    response[12..].copy_from_slice(&seconds.to_be_bytes());
                }
                gateway.send_to(&response, peer).await.unwrap();
            }
        });
        let lease = Lease::open(address).await.unwrap();
        assert_eq!(lease.external, 58000);
        assert_eq!(lease.renew_after, Duration::from_secs(60));
        lease.renew().await.unwrap();
        lease.release().await;
        tokio::time::timeout(Duration::from_secs(2), service)
            .await
            .unwrap()
            .unwrap();
    }

    #[test]
    fn ignores_private_and_shared_upstream_addresses() {
        for ip in [
            "192.168.10.2",
            "100.64.1.1",
            "198.18.0.1",
            "127.0.0.1",
            "0.0.0.0",
            "224.0.0.1",
        ] {
            assert!(!public_address(ip.parse().unwrap()));
        }
    }

    #[test]
    fn lease_requests_allow_only_short_udp_mappings() {
        let request = lease_request(52000, 58000, 120);
        assert_eq!(request, [0, 1, 0, 0, 203, 32, 226, 144, 0, 0, 0, 120]);
        let close = lease_request(52000, 58000, 0);
        assert_eq!(&close[4..], &[203, 32, 0, 0, 0, 0, 0, 0]);
    }
}

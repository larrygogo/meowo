//! 在本机 WebView 和专用映射套接字之间传递 WebRTC 包，DTLS 仍在两端浏览器终止。
use ring::hmac;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::net::UdpSocket;
use tokio::time::{timeout_at, Instant};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Ice {
    ufrag: String,
    password: String,
}

impl Ice {
    pub(super) fn valid(&self) -> bool {
        let ice_chars = |s: &str| {
            s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'))
        };
        (4..=256).contains(&self.ufrag.len())
            && (22..=256).contains(&self.password.len())
            && ice_chars(&self.ufrag)
            && ice_chars(&self.password)
    }
}

struct Endpoint {
    username: String,
    key: hmac::Key,
    address: Option<SocketAddr>,
    deadline: Instant,
    used: bool,
}

impl Endpoint {
    fn new(source: &Ice, target: &Ice) -> Self {
        Self {
            username: format!("{}:{}", target.ufrag, source.ufrag),
            key: hmac::Key::new(
                hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY,
                target.password.as_bytes(),
            ),
            address: None,
            deadline: Instant::now() + Duration::from_secs(20),
            used: false,
        }
    }

    // RFC 8445 §7.2.2。不能靠最先到达的 UDP 报文决定转给谁。
    fn authenticates(&self, packet: &mut [u8]) -> bool {
        if packet.len() < 20 || packet[..2] != [0, 1] || packet[4..8] != [0x21, 0x12, 0xa4, 0x42] {
            return false;
        }
        let original = [packet[2], packet[3]];
        if usize::from(u16::from_be_bytes(original)) + 20 != packet.len() {
            return false;
        }
        let mut offset = 20;
        let mut identified = false;
        while offset + 4 <= packet.len() {
            let attr = u16::from_be_bytes([packet[offset], packet[offset + 1]]);
            let len = usize::from(u16::from_be_bytes([packet[offset + 2], packet[offset + 3]]));
            let start = offset + 4;
            let end = start + len;
            if end > packet.len() {
                return false;
            }
            match attr {
                0x0006 => {
                    if identified || &packet[start..end] != self.username.as_bytes() {
                        return false;
                    }
                    identified = true;
                }
                0x0008 => {
                    if !identified || len != 20 {
                        return false;
                    }
                    // RFC 8489 §14.5：长度包含 MESSAGE-INTEGRITY，签名输入截止在它之前。
                    packet[2..4].copy_from_slice(&((end - 20) as u16).to_be_bytes());
                    let valid =
                        hmac::verify(&self.key, &packet[..offset], &packet[start..end]).is_ok();
                    packet[2..4].copy_from_slice(&original);
                    return valid;
                }
                _ => {}
            }
            offset = end.next_multiple_of(4);
        }
        false
    }

    fn accepts(&mut self, from: SocketAddr, packet: &mut [u8]) -> bool {
        if let Some(pinned) = self.address {
            return pinned == from;
        }
        if !self.authenticates(packet) {
            return false;
        }
        self.address = Some(from);
        true
    }

    fn observe(&mut self, packet: &[u8]) {
        // ICE 会探测多条路线。只有真正走过 DTLS 的路径才需要保活。
        self.used |= matches!(packet.first(), Some(20..=63));
        if self.used {
            self.deadline = Instant::now() + Duration::from_secs(90);
        }
    }
}

pub(super) async fn forward(socket: &UdpSocket, local: Ice, remote: Ice) -> std::io::Result<()> {
    let lan = socket.local_addr()?;
    let mut host = Endpoint::new(&local, &remote);
    let mut phone = Endpoint::new(&remote, &local);
    let mut first_check: Option<Vec<u8>> = None;
    // Windows 收到超出缓冲区的 UDP 报文会报 WSAEMSGSIZE，避免陌生来源的大包中断配对。
    let mut buffer = vec![0u8; u16::MAX as usize];
    loop {
        let expires = host.deadline.min(phone.deadline);
        if Instant::now() >= expires {
            return Ok(());
        }
        let Ok(received) = timeout_at(expires, socket.recv_from(&mut buffer)).await else {
            return Ok(());
        };
        let (size, from) = received?;
        if size == 0 || size > 4096 || from == lan {
            continue;
        }
        let packet = &mut buffer[..size];
        let (sender, receiver) = if from.ip() == lan.ip() && host.accepts(from, packet) {
            (&mut host, &phone)
        } else if phone.accepts(from, packet) {
            (&mut phone, &host)
        } else {
            continue;
        };
        let Some(destination) = receiver.address else {
            // 先到的一端可能要等另一端收到应答，暂存一份通过校验的检查，避免等待重传。
            if first_check.is_none() {
                first_check = Some(packet.to_vec());
            }
            continue;
        };
        if let Some(check) = first_check.take() {
            socket.send_to(&check, from).await?;
        }
        sender.observe(packet);
        socket.send_to(packet, destination).await?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // RFC 5769 §2.1：HMAC 不覆盖后面的 FINGERPRINT，USERNAME 末尾还有填充。
    const CHECK: [u8; 108] = [
        0, 1, 0, 0x58, 0x21, 0x12, 0xa4, 0x42, 0xb7, 0xe7, 0xa7, 1, 0xbc, 0x34, 0xd6, 0x86, 0xfa,
        0x87, 0xdf, 0xae, 0x80, 0x22, 0, 0x10, 0x53, 0x54, 0x55, 0x4e, 0x20, 0x74, 0x65, 0x73,
        0x74, 0x20, 0x63, 0x6c, 0x69, 0x65, 0x6e, 0x74, 0, 0x24, 0, 4, 0x6e, 0, 1, 0xff, 0x80,
        0x29, 0, 8, 0x93, 0x2f, 0xf9, 0xb1, 0x51, 0x26, 0x3b, 0x36, 0, 6, 0, 9, 0x65, 0x76, 0x74,
        0x6a, 0x3a, 0x68, 0x36, 0x76, 0x59, 0x20, 0x20, 0x20, 0, 8, 0, 20, 0x9a, 0xea, 0xa7, 0x0c,
        0xbf, 0xd8, 0xcb, 0x56, 0x78, 0x1e, 0xf2, 0xb5, 0xb2, 0xd3, 0xf2, 0x49, 0xc1, 0xb5, 0x71,
        0xa2, 0x80, 0x28, 0, 4, 0xe5, 0x7a, 0x3b, 0xcf,
    ];

    fn credentials(ufrag: &str) -> Ice {
        Ice {
            ufrag: ufrag.into(),
            password: "VOkJxbRl1RmTxUk/WvJxBt".into(),
        }
    }

    #[test]
    fn accepts_only_signed_ice_for_this_pair_and_preserves_packet() {
        let source = credentials("h6vY");
        let target = credentials("evtj");
        let endpoint = Endpoint::new(&source, &target);
        let mut packet = CHECK;
        assert!(endpoint.authenticates(&mut packet));
        assert_eq!(packet, CHECK);
        assert!(!Endpoint::new(&target, &source).authenticates(&mut packet));
        for index in [0, 3, 5, 12, 22, 63, 81, 99] {
            let mut invalid = CHECK;
            invalid[index] ^= 1;
            assert!(!endpoint.authenticates(&mut invalid));
        }
        for length in 0..CHECK.len() {
            assert!(!endpoint.authenticates(&mut packet[..length]));
        }
    }

    #[test]
    fn rejects_invalid_ice_credentials() {
        assert!(credentials("evtj").valid());
        assert!(!credentials("abc").valid());
        assert!(!credentials("abcd:efgh").valid());
        assert!(!credentials(&"a".repeat(257)).valid());
        let mut short = credentials("evtj");
        short.password.truncate(8);
        assert!(!short.valid());
    }
}

//! Phat hien thiet bi trong LAN qua UDP broadcast dinh ky (5 giay/lan, chi metadata nho).
//! Khong bao gio gui ma nhom, khoa bi mat hay thong tin xac thuc trong goi tin.

use crate::model::PROTOCOL_VERSION;
use crate::util::now_ms;
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const BEACON_MAGIC: &str = "SUPRALANSYNC1";
pub const BEACON_INTERVAL_SECS: u64 = 5;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Beacon {
    pub magic: String,
    pub protocol: u32,
    pub group_id: String,
    pub device_id: String,
    pub device_name: String,
    pub app_version: String,
    pub revision: u64,
    pub tcp_port: u16,
}

pub fn encode_beacon(b: &Beacon) -> Vec<u8> {
    serde_json::to_vec(b).unwrap_or_default()
}

pub fn decode_beacon(data: &[u8]) -> Option<Beacon> {
    if data.len() > 2048 {
        return None;
    }
    let b: Beacon = serde_json::from_slice(data).ok()?;
    if b.magic != BEACON_MAGIC
        || b.protocol != PROTOCOL_VERSION
        || b.group_id.is_empty()
        || b.group_id.len() > 128
        || b.device_id.is_empty()
        || b.device_id.len() > 128
        || b.device_name.len() > 256
        || b.app_version.len() > 64
        || b.tcp_port == 0
    {
        return None;
    }
    Some(b)
}

pub fn bind_udp(port: u16) -> Result<UdpSocket, String> {
    let sock =
        UdpSocket::bind(("0.0.0.0", port)).map_err(|e| format!("khong mo duoc UDP {port}: {e}"))?;
    let _ = sock.set_broadcast(true);
    let _ = sock.set_read_timeout(Some(Duration::from_millis(300)));
    Ok(sock)
}

/// Vong lap discovery: `make_beacon` tra ve beacon hien tai (None neu chua co nhom) va danh sach dich unicast.
pub fn run_discovery<F, G>(udp_port: u16, stop: Arc<AtomicBool>, make_beacon: F, on_beacon: G)
where
    F: Fn() -> Option<(Beacon, Vec<SocketAddr>)>,
    G: Fn(Beacon, IpAddr),
{
    let sock = match bind_udp(udp_port) {
        Ok(s) => s,
        Err(e) => {
            crate::logging::warn("discovery", &e);
            return;
        }
    };
    let broadcast_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::BROADCAST), udp_port);
    let mut last_sent = Instant::now() - Duration::from_secs(BEACON_INTERVAL_SECS + 1);
    let mut buf = [0u8; 2048];
    while !stop.load(Ordering::Relaxed) {
        if let Ok((n, src)) = sock.recv_from(&mut buf) {
            if let Some(b) = decode_beacon(&buf[..n]) {
                on_beacon(b, src.ip());
            }
        }
        if last_sent.elapsed() >= Duration::from_secs(BEACON_INTERVAL_SECS) {
            last_sent = Instant::now();
            if let Some((beacon, extra)) = make_beacon() {
                let data = encode_beacon(&beacon);
                let _ = sock.send_to(&data, broadcast_addr);
                for addr in extra {
                    let _ = sock.send_to(&data, addr);
                }
            }
        }
    }
}

/// Tao ban ghi peer tu beacon (khong ghi vao DB o day).
pub fn beacon_age_online(last_seen: i64, timeout_ms: i64) -> bool {
    now_ms() - last_seen <= timeout_ms
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beacon_roundtrip_and_reject_garbage() {
        let b = Beacon {
            magic: BEACON_MAGIC.into(),
            protocol: PROTOCOL_VERSION,
            group_id: "abc".into(),
            device_id: "dev1".into(),
            device_name: "May A".into(),
            app_version: "1.0.0".into(),
            revision: 3,
            tcp_port: 47812,
        };
        let data = encode_beacon(&b);
        let d = decode_beacon(&data).unwrap();
        assert_eq!(d.revision, 3);
        assert!(decode_beacon(b"not json").is_none());
        let mut bad = b.clone();
        bad.magic = "OTHER".into();
        assert!(decode_beacon(&encode_beacon(&bad)).is_none());

        let mut wrong_protocol = b.clone();
        wrong_protocol.protocol = PROTOCOL_VERSION + 1;
        assert!(decode_beacon(&encode_beacon(&wrong_protocol)).is_none());

        let mut bad_port = b;
        bad_port.tcp_port = 0;
        assert!(decode_beacon(&encode_beacon(&bad_port)).is_none());
    }
}

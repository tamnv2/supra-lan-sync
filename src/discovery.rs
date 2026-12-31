//! Phat hien thiet bi trong LAN qua UDP broadcast dinh ky (5 giay/lan, chi metadata nho).
//! Khong bao gio gui ma nhom, khoa bi mat hay thong tin xac thuc trong goi tin.

use crate::model::PROTOCOL_VERSION;
use crate::util::now_ms;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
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
    #[serde(default)]
    pub group_name: String,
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
        || b.group_name.len() > 256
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
    sock.set_broadcast(true)
        .map_err(|e| format!("khong bat duoc UDP broadcast: {e}"))?;
    let _ = sock.set_read_timeout(Some(Duration::from_millis(300)));
    Ok(sock)
}

/// Tinh broadcast co huong cua mot IPv4 interface. Giu helper thuần de kiem thu,
/// con danh sach interface Windows duoc lay o `broadcast_destinations`.
pub fn directed_broadcast(addr: Ipv4Addr, mask: Ipv4Addr) -> Option<Ipv4Addr> {
    let addr = u32::from(addr);
    let mask = u32::from(mask);
    if addr == 0 || mask == 0 || (addr >> 24) == 127 {
        return None;
    }
    let broadcast = addr | !mask;
    if broadcast == u32::from(Ipv4Addr::BROADCAST) {
        return None;
    }
    Some(Ipv4Addr::from(broadcast))
}

/// Chuyen DWORD IPv4 ma Windows tra ve trong `MIB_IPADDRROW` (network byte
/// order trong bo nho) thanh dia chi IPv4. Tach rieng de bao ve chuyen doi
/// endian cua FFI bang unit test tren moi nen tang.
fn ipv4_from_windows_dword(value: u32) -> Ipv4Addr {
    Ipv4Addr::from(u32::from_be(value))
}

#[cfg(windows)]
fn local_directed_broadcasts() -> Vec<Ipv4Addr> {
    use std::mem::size_of;
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetIpAddrTable, MIB_IPADDRROW_XP, MIB_IPADDRTABLE,
    };

    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
    let mut bytes = 0u32;
    // SAFETY: The documented sizing call accepts a null table pointer.
    let first = unsafe { GetIpAddrTable(std::ptr::null_mut(), &mut bytes, 0) };
    if first != ERROR_INSUFFICIENT_BUFFER || bytes < size_of::<u32>() as u32 {
        return Vec::new();
    }
    let words = (bytes as usize).div_ceil(size_of::<u32>());
    let mut storage = vec![0u32; words];
    // SAFETY: `storage` is u32-aligned and has the byte capacity supplied by Windows.
    let table = storage.as_mut_ptr().cast::<MIB_IPADDRTABLE>();
    if unsafe { GetIpAddrTable(table, &mut bytes, 0) } != 0 {
        return Vec::new();
    }
    // SAFETY: Windows initialized `dwNumEntries` rows in our sized buffer.
    let count = unsafe { (*table).dwNumEntries as usize };
    let first_row = unsafe { (*table).table.as_ptr() };
    let capacity =
        (storage.len() * size_of::<u32>() - size_of::<u32>()) / size_of::<MIB_IPADDRROW_XP>();
    let mut out = Vec::new();
    for index in 0..count.min(capacity) {
        // SAFETY: `index` is limited to the rows that fit in the supplied buffer.
        let row = unsafe { *first_row.add(index) };
        // The legacy table stores both address and mask in network byte order.
        let addr = ipv4_from_windows_dword(row.dwAddr);
        let mask = ipv4_from_windows_dword(row.dwMask);
        if let Some(broadcast) = directed_broadcast(addr, mask) {
            out.push(broadcast);
        }
    }
    out
}

#[cfg(not(windows))]
fn local_directed_broadcasts() -> Vec<Ipv4Addr> {
    Vec::new()
}

/// Gui den global broadcast va moi broadcast subnet dang hoat dong. Dieu nay
/// giu discovery hoat dong khi Windows chon VPN/adapter khac lam default route.
pub fn broadcast_destinations(port: u16) -> Vec<SocketAddr> {
    let mut seen = BTreeSet::new();
    seen.insert(Ipv4Addr::BROADCAST);
    seen.extend(local_directed_broadcasts());
    seen.into_iter()
        .map(|ip| SocketAddr::new(IpAddr::V4(ip), port))
        .collect()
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
    let broadcast_addrs = broadcast_destinations(udp_port);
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
                for addr in &broadcast_addrs {
                    if let Err(e) = sock.send_to(&data, addr) {
                        crate::logging::warn(
                            "discovery",
                            &format!("khong gui duoc beacon UDP toi {addr}: {e}"),
                        );
                    }
                }
                for addr in extra {
                    if let Err(e) = sock.send_to(&data, addr) {
                        crate::logging::warn(
                            "discovery",
                            &format!("khong gui duoc beacon UDP unicast toi {addr}: {e}"),
                        );
                    }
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
            group_name: "Nhóm thử nghiệm".into(),
            device_id: "dev1".into(),
            device_name: "May A".into(),
            app_version: "1.0.0".into(),
            revision: 3,
            tcp_port: 47812,
        };
        let data = encode_beacon(&b);
        let d = decode_beacon(&data).unwrap();
        assert_eq!(d.revision, 3);
        assert_eq!(d.group_name, "Nhóm thử nghiệm");
        let legacy = br#"{"magic":"SUPRALANSYNC1","protocol":3,"group_id":"abc","device_id":"dev1","device_name":"May A","app_version":"1.0.0","revision":3,"tcp_port":47812}"#;
        assert_eq!(decode_beacon(legacy).unwrap().group_name, "");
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

    #[test]
    fn directed_broadcast_skips_loopback_and_global_and_keeps_subnet() {
        assert_eq!(
            directed_broadcast(
                Ipv4Addr::new(192, 168, 50, 12),
                Ipv4Addr::new(255, 255, 255, 0)
            ),
            Some(Ipv4Addr::new(192, 168, 50, 255))
        );
        assert_eq!(
            directed_broadcast(Ipv4Addr::new(10, 12, 3, 9), Ipv4Addr::new(255, 255, 0, 0)),
            Some(Ipv4Addr::new(10, 12, 255, 255))
        );
        assert_eq!(
            directed_broadcast(Ipv4Addr::new(127, 0, 0, 1), Ipv4Addr::new(255, 0, 0, 0)),
            None
        );
    }

    #[test]
    fn windows_adapter_dwords_decode_as_network_order_ipv4() {
        let address = u32::from_ne_bytes([192, 168, 50, 12]);
        let mask = u32::from_ne_bytes([255, 255, 255, 0]);
        assert_eq!(
            ipv4_from_windows_dword(address),
            Ipv4Addr::new(192, 168, 50, 12)
        );
        assert_eq!(
            directed_broadcast(
                ipv4_from_windows_dword(address),
                ipv4_from_windows_dword(mask)
            ),
            Some(Ipv4Addr::new(192, 168, 50, 255))
        );
    }
}

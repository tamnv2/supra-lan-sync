//! Kenh TCP da ma hoa: bat tay X25519 + xac thuc khoa nhom, ma hoa ChaCha20-Poly1305 theo huong.

use crate::crypto::{
    self, aead_decrypt, aead_encrypt, b64_decode, b64_encode, confirm_nonce, derive_key, Ephemeral,
};
use crate::model::{MAX_FRAME_LEN, MAX_HANDSHAKE_LEN, PROTOCOL_VERSION};
use crate::protocol::{decode_payload, encode_chunk, encode_ctrl, Control, Frame};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct PeerHello {
    pub device_id: String,
    pub device_name: String,
    pub app_version: String,
    pub revision: u64,
}

pub struct ServerMeta {
    pub device_id: String,
    pub device_name: String,
    pub app_version: String,
    pub revision: u64,
}

pub struct SecureChannel {
    stream: TcpStream,
    send_key: [u8; 32],
    recv_key: [u8; 32],
    send_ctr: u64,
    recv_ctr: u64,
    pub peer: PeerHello,
    pub sent_bytes: u64,
    pub recv_bytes: u64,
}

fn write_u32(stream: &mut TcpStream, v: u32) -> Result<(), String> {
    stream
        .write_all(&v.to_be_bytes())
        .map_err(|e| format!("ghi frame loi: {e}"))?;
    Ok(())
}

fn read_exact_to(stream: &mut TcpStream, buf: &mut [u8]) -> Result<(), String> {
    stream
        .read_exact(buf)
        .map_err(|e| format!("doc frame loi: {e}"))
}

fn write_plain(stream: &mut TcpStream, ctrl: &Control) -> Result<(), String> {
    let data = serde_json::to_vec(ctrl).map_err(|e| e.to_string())?;
    if data.len() > MAX_HANDSHAKE_LEN {
        return Err("handshake qua lon".into());
    }
    write_u32(stream, data.len() as u32)?;
    stream
        .write_all(&data)
        .map_err(|e| format!("ghi handshake loi: {e}"))?;
    stream.flush().map_err(|e| e.to_string())
}

fn read_plain(stream: &mut TcpStream) -> Result<Control, String> {
    let mut len_buf = [0u8; 4];
    read_exact_to(stream, &mut len_buf)?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > MAX_HANDSHAKE_LEN {
        return Err("kich thuoc handshake khong hop le".into());
    }
    let mut data = vec![0u8; len];
    read_exact_to(stream, &mut data)?;
    serde_json::from_slice(&data).map_err(|e| format!("handshake json loi: {e}"))
}

fn nonce_from_ctr(ctr: u64) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[4..].copy_from_slice(&ctr.to_be_bytes());
    n
}

fn aad_for(dir: &[u8], ctr: u64) -> [u8; 9] {
    let mut aad = [0u8; 9];
    aad[0] = dir[0];
    aad[1..].copy_from_slice(&ctr.to_be_bytes());
    aad
}

fn send_payload(
    stream: &mut TcpStream,
    key: &[u8; 32],
    dir: &[u8],
    ctr: &mut u64,
    payload: &[u8],
) -> Result<usize, String> {
    if payload.len() > MAX_FRAME_LEN {
        return Err("frame vuot gioi han".into());
    }
    let nonce = nonce_from_ctr(*ctr);
    let aad = aad_for(dir, *ctr);
    let ct = aead_encrypt(key, &nonce, &aad, payload)?;
    let total = 8 + ct.len();
    if total > MAX_FRAME_LEN {
        return Err("frame ma hoa vuot gioi han".into());
    }
    let mut buf = Vec::with_capacity(4 + total);
    buf.extend_from_slice(&(total as u32).to_be_bytes());
    buf.extend_from_slice(&ctr.to_be_bytes());
    buf.extend_from_slice(&ct);
    stream
        .write_all(&buf)
        .map_err(|e| format!("gui frame loi: {e}"))?;
    *ctr += 1;
    Ok(buf.len())
}

fn recv_payload(
    stream: &mut TcpStream,
    key: &[u8; 32],
    dir: &[u8],
    ctr: &mut u64,
) -> Result<Vec<u8>, String> {
    let mut len_buf = [0u8; 4];
    read_exact_to(stream, &mut len_buf)?;
    let total = u32::from_be_bytes(len_buf) as usize;
    if total < 8 + 16 || total > MAX_FRAME_LEN {
        return Err("kich thuoc frame khong hop le".into());
    }
    let mut buf = vec![0u8; total];
    read_exact_to(stream, &mut buf)?;
    let mut ctr_bytes = [0u8; 8];
    ctr_bytes.copy_from_slice(&buf[..8]);
    let recv_ctr = u64::from_be_bytes(ctr_bytes);
    if recv_ctr != *ctr {
        return Err(format!(
            "phat hien replay/lech thu tu frame (mong doi {}, nhan {})",
            *ctr, recv_ctr
        ));
    }
    let nonce = nonce_from_ctr(*ctr);
    let aad = aad_for(dir, *ctr);
    let payload = aead_decrypt(key, &nonce, &aad, &buf[8..])?;
    *ctr += 1;
    Ok(payload)
}

fn transcript_material(
    group_key: &[u8; 32],
    shared: &[u8; 32],
    client_pub: &[u8; 32],
    server_pub: &[u8; 32],
    client_nonce: &[u8; 16],
    server_nonce: &[u8; 16],
) -> Vec<u8> {
    let mut m = Vec::with_capacity(32 * 3 + 16 * 2 + 16);
    m.extend_from_slice(b"supra-lan-sync/v1/transcript");
    m.extend_from_slice(group_key);
    m.extend_from_slice(shared);
    m.extend_from_slice(client_pub);
    m.extend_from_slice(server_pub);
    m.extend_from_slice(client_nonce);
    m.extend_from_slice(server_nonce);
    m
}

fn confirm_tag(
    handshake_key: &[u8; 32],
    role_server: bool,
    material: &[u8],
) -> Result<String, String> {
    let (ctx, msg) = if role_server {
        (
            "supra-lan-sync/v1/server-confirm-nonce",
            b"SLS1-SERVER-OK".as_slice(),
        )
    } else {
        (
            "supra-lan-sync/v1/client-confirm-nonce",
            b"SLS1-CLIENT-OK".as_slice(),
        )
    };
    // Nonce khac nhau theo vai tro (dan xuat tu context khac nhau), aad = transcript bat tay.
    let nonce = confirm_nonce(ctx, handshake_key);
    let tag = aead_encrypt(handshake_key, &nonce, material, msg)?;
    Ok(b64_encode(&tag))
}

fn verify_confirm(
    handshake_key: &[u8; 32],
    role_server: bool,
    material: &[u8],
    confirm: &str,
) -> Result<(), String> {
    let (ctx, msg) = if role_server {
        (
            "supra-lan-sync/v1/server-confirm-nonce",
            b"SLS1-SERVER-OK".as_slice(),
        )
    } else {
        (
            "supra-lan-sync/v1/client-confirm-nonce",
            b"SLS1-CLIENT-OK".as_slice(),
        )
    };
    let nonce = confirm_nonce(ctx, handshake_key);
    let raw = b64_decode(confirm)?;
    let got = aead_decrypt(handshake_key, &nonce, material, &raw)
        .map_err(|_| "xac thuc bat tay that bai (sai mã nhóm hoặc dữ liệu bị sửa)".to_string())?;
    if got != msg {
        return Err("xac thuc bat tay khong khop".into());
    }
    Ok(())
}

fn set_timeouts(stream: &TcpStream, secs: u64) -> Result<(), String> {
    let d = Some(Duration::from_secs(secs));
    stream.set_read_timeout(d).map_err(|e| e.to_string())?;
    stream.set_write_timeout(d).map_err(|e| e.to_string())?;
    let _ = stream.set_nodelay(true);
    Ok(())
}

/// Phia client: mo ket noi, bat tay voi khoa nhom da biet.
#[allow(clippy::too_many_arguments)]
pub fn client_handshake(
    mut stream: TcpStream,
    group_id: &str,
    group_key: &[u8; 32],
    device_id: &str,
    device_name: &str,
    app_version: &str,
    revision: u64,
) -> Result<SecureChannel, String> {
    set_timeouts(&stream, 15)?;
    let eph = Ephemeral::generate();
    let c_pub = eph.public_bytes();
    let c_nonce = crypto::random_bytes::<16>();
    write_plain(
        &mut stream,
        &Control::ClientHello {
            protocol: PROTOCOL_VERSION,
            group_id: group_id.to_string(),
            device_id: device_id.to_string(),
            device_name: device_name.chars().take(64).collect(),
            app_version: app_version.to_string(),
            revision,
            eph_pub: b64_encode(&c_pub),
            nonce: b64_encode(&c_nonce),
        },
    )?;
    let hello = read_plain(&mut stream)?;
    let Control::ServerHello {
        ok,
        error,
        device_id: s_id,
        device_name: s_name,
        app_version: s_ver,
        revision: s_rev,
        eph_pub,
        nonce,
        confirm,
    } = hello
    else {
        return Err("phan hoi bat tay khong hop le".into());
    };
    if !ok {
        return Err(error.unwrap_or_else(|| "may chu tu choi ket noi".into()));
    }
    let s_pub_vec = b64_decode(eph_pub.as_deref().unwrap_or(""))?;
    let s_nonce_vec = b64_decode(nonce.as_deref().unwrap_or(""))?;
    if s_pub_vec.len() != 32 || s_nonce_vec.len() != 16 {
        return Err("khoa tam thoi may chu khong hop le".into());
    }
    let mut s_pub = [0u8; 32];
    s_pub.copy_from_slice(&s_pub_vec);
    let mut s_nonce = [0u8; 16];
    s_nonce.copy_from_slice(&s_nonce_vec);
    let shared = eph.diffie_hellman(&s_pub)?;
    let material = transcript_material(group_key, &shared, &c_pub, &s_pub, &c_nonce, &s_nonce);
    let handshake_key = derive_key("supra-lan-sync/v1/handshake", &material);
    verify_confirm(
        &handshake_key,
        true,
        &material,
        confirm.as_deref().unwrap_or(""),
    )?;
    let client_confirm = confirm_tag(&handshake_key, false, &material)?;
    write_plain(
        &mut stream,
        &Control::ClientConfirm {
            confirm: client_confirm,
        },
    )?;
    let send_key = derive_key("supra-lan-sync/v1/c2s", &handshake_key);
    let recv_key = derive_key("supra-lan-sync/v1/s2c", &handshake_key);
    Ok(SecureChannel {
        stream,
        send_key,
        recv_key,
        send_ctr: 0,
        recv_ctr: 0,
        peer: PeerHello {
            device_id: s_id,
            device_name: s_name,
            app_version: s_ver,
            revision: s_rev,
        },
        sent_bytes: 0,
        recv_bytes: 0,
    })
}

/// Phia server: bat tay. `lookup(group_id, device_id)` tra ve khoa nhom neu hop le, nguoc lai Err(ly do).
pub fn server_handshake(
    mut stream: TcpStream,
    lookup: &dyn Fn(&str, &str) -> Result<[u8; 32], String>,
    meta: &ServerMeta,
) -> Result<SecureChannel, String> {
    set_timeouts(&stream, 30)?;
    let hello = read_plain(&mut stream)?;
    let Control::ClientHello {
        protocol,
        group_id,
        device_id,
        device_name,
        app_version,
        revision,
        eph_pub,
        nonce,
    } = hello
    else {
        let _ = write_plain(
            &mut stream,
            &Control::ServerHello {
                ok: false,
                error: Some("can ClientHello".into()),
                device_id: String::new(),
                device_name: String::new(),
                app_version: String::new(),
                revision: 0,
                eph_pub: None,
                nonce: None,
                confirm: None,
            },
        );
        return Err("handshake khong bat dau bang ClientHello".into());
    };
    let reject = |stream: &mut TcpStream, reason: &str| -> Result<SecureChannel, String> {
        let _ = write_plain(
            stream,
            &Control::ServerHello {
                ok: false,
                error: Some(reason.to_string()),
                device_id: String::new(),
                device_name: String::new(),
                app_version: String::new(),
                revision: 0,
                eph_pub: None,
                nonce: None,
                confirm: None,
            },
        );
        Err(reason.to_string())
    };
    if protocol != PROTOCOL_VERSION {
        return reject(&mut stream, "phien ban giao thuc khong ho tro");
    }
    if device_id.is_empty() || device_id.len() > 64 || device_id == meta.device_id {
        return reject(&mut stream, "device id khong hop le");
    }
    if device_name.len() > 128 || app_version.len() > 32 {
        return reject(&mut stream, "thong tin thiet bi qua dai");
    }
    let c_pub_vec = match b64_decode(&eph_pub) {
        Ok(v) if v.len() == 32 => v,
        _ => return reject(&mut stream, "khoa tam thoi khong hop le"),
    };
    let c_nonce_vec = match b64_decode(&nonce) {
        Ok(v) if v.len() == 16 => v,
        _ => return reject(&mut stream, "nonce khong hop le"),
    };
    let group_key = match lookup(&group_id, &device_id) {
        Ok(k) => k,
        Err(reason) => return reject(&mut stream, &reason),
    };
    let mut c_pub = [0u8; 32];
    c_pub.copy_from_slice(&c_pub_vec);
    let mut c_nonce = [0u8; 16];
    c_nonce.copy_from_slice(&c_nonce_vec);
    let eph = Ephemeral::generate();
    let s_pub = eph.public_bytes();
    let s_nonce = crypto::random_bytes::<16>();
    let shared = match eph.diffie_hellman(&c_pub) {
        Ok(s) => s,
        Err(e) => return reject(&mut stream, &e),
    };
    let material = transcript_material(&group_key, &shared, &c_pub, &s_pub, &c_nonce, &s_nonce);
    let handshake_key = derive_key("supra-lan-sync/v1/handshake", &material);
    let server_confirm = match confirm_tag(&handshake_key, true, &material) {
        Ok(c) => c,
        Err(e) => return reject(&mut stream, &e),
    };
    write_plain(
        &mut stream,
        &Control::ServerHello {
            ok: true,
            error: None,
            device_id: meta.device_id.clone(),
            device_name: meta.device_name.clone(),
            app_version: meta.app_version.clone(),
            revision: meta.revision,
            eph_pub: Some(b64_encode(&s_pub)),
            nonce: Some(b64_encode(&s_nonce)),
            confirm: Some(server_confirm),
        },
    )?;
    let confirm_msg = read_plain(&mut stream)?;
    let Control::ClientConfirm { confirm } = confirm_msg else {
        return Err("can ClientConfirm".into());
    };
    verify_confirm(&handshake_key, false, &material, &confirm)?;
    let send_key = derive_key("supra-lan-sync/v1/s2c", &handshake_key);
    let recv_key = derive_key("supra-lan-sync/v1/c2s", &handshake_key);
    Ok(SecureChannel {
        stream,
        send_key,
        recv_key,
        send_ctr: 0,
        recv_ctr: 0,
        peer: PeerHello {
            device_id,
            device_name,
            app_version,
            revision,
        },
        sent_bytes: 0,
        recv_bytes: 0,
    })
}

impl SecureChannel {
    pub fn set_io_timeout(&self, secs: u64) {
        let _ = set_timeouts(&self.stream, secs);
    }

    pub fn peer_addr(&self) -> String {
        self.stream
            .peer_addr()
            .map(|a| a.to_string())
            .unwrap_or_default()
    }

    pub fn send_ctrl(&mut self, ctrl: &Control) -> Result<(), String> {
        let payload = encode_ctrl(ctrl)?;
        let n = send_payload(
            &mut self.stream,
            &self.send_key,
            b"c",
            &mut self.send_ctr,
            &payload,
        )?;
        self.sent_bytes += n as u64;
        Ok(())
    }

    pub fn send_chunk(&mut self, req_id: u32, offset: u64, data: &[u8]) -> Result<(), String> {
        if data.len() > crate::model::CHUNK_SIZE {
            return Err("chunk vuot gioi han".into());
        }
        let payload = encode_chunk(req_id, offset, data);
        let n = send_payload(
            &mut self.stream,
            &self.send_key,
            b"c",
            &mut self.send_ctr,
            &payload,
        )?;
        self.sent_bytes += n as u64;
        Ok(())
    }

    pub fn send_frame(&mut self, frame: &Frame) -> Result<(), String> {
        match frame {
            Frame::Ctrl(c) => self.send_ctrl(c),
            Frame::Chunk {
                req_id,
                offset,
                data,
            } => self.send_chunk(*req_id, *offset, data),
        }
    }

    pub fn recv_frame(&mut self) -> Result<Frame, String> {
        // AAD dùng chung byte 0x63 ("c"); hướng được bảo vệ bằng khóa send/recv tách biệt.
        let payload = recv_payload(&mut self.stream, &self.recv_key, b"c", &mut self.recv_ctr)?;
        self.recv_bytes += (payload.len() + 28) as u64;
        decode_payload(&payload)
    }

    pub fn flush(&mut self) -> Result<(), String> {
        self.stream.flush().map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn setup() -> (SecureChannel, SecureChannel) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let key = crypto::random_bytes::<32>();
        let key2 = key;
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let lookup = move |gid: &str, dev: &str| -> Result<[u8; 32], String> {
                if gid == "g1" && dev != "revoked" {
                    Ok(key2)
                } else {
                    Err("bi tu choi".into())
                }
            };
            let meta = ServerMeta {
                device_id: "srv".into(),
                device_name: "Server".into(),
                app_version: "1.0.0".into(),
                revision: 5,
            };
            server_handshake(stream, &lookup, &meta)
        });
        let stream = TcpStream::connect(addr).unwrap();
        let client = client_handshake(stream, "g1", &key, "cli", "Client", "1.0.0", 1).unwrap();
        let server = server.join().unwrap().unwrap();
        (client, server)
    }

    #[test]
    fn handshake_and_exchange() {
        let (mut client, mut server) = setup();
        assert_eq!(client.peer.device_id, "srv");
        assert_eq!(server.peer.device_id, "cli");
        let t = std::thread::spawn(move || {
            let f = server.recv_frame().unwrap();
            match f {
                Frame::Ctrl(Control::InfoReq) => server.send_ctrl(&Control::Pong).unwrap(),
                _ => panic!("unexpected frame"),
            }
            assert!(server
                .send_chunk(7, 100, &vec![0u8; crate::model::CHUNK_SIZE + 1])
                .is_err());
            server.send_chunk(7, 100, b"abcdef").unwrap();
        });
        client.send_ctrl(&Control::InfoReq).unwrap();
        match client.recv_frame().unwrap() {
            Frame::Ctrl(Control::Pong) => {}
            _ => panic!("expected pong"),
        }
        match client.recv_frame().unwrap() {
            Frame::Chunk {
                req_id,
                offset,
                data,
            } => {
                assert_eq!(req_id, 7);
                assert_eq!(offset, 100);
                assert_eq!(data, b"abcdef");
            }
            _ => panic!("expected chunk"),
        }
        t.join().unwrap();
    }

    #[test]
    fn wrong_group_key_is_rejected() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server_key = crypto::random_bytes::<32>();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let lookup = move |_g: &str, _d: &str| Ok(server_key);
            let meta = ServerMeta {
                device_id: "srv".into(),
                device_name: "S".into(),
                app_version: "1".into(),
                revision: 0,
            };
            server_handshake(stream, &lookup, &meta).map(|_| ())
        });
        let stream = TcpStream::connect(addr).unwrap();
        let wrong_key = crypto::random_bytes::<32>();
        let res = client_handshake(stream, "g1", &wrong_key, "cli", "C", "1", 0);
        assert!(res.is_err());
        assert!(server.join().unwrap().is_err());
    }

    #[test]
    fn revoked_device_is_rejected() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let key = crypto::random_bytes::<32>();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let lookup = |_g: &str, dev: &str| -> Result<[u8; 32], String> {
                if dev == "revoked" {
                    Err("thiet bi da bi thu hoi".into())
                } else {
                    Ok(key)
                }
            };
            let meta = ServerMeta {
                device_id: "srv".into(),
                device_name: "S".into(),
                app_version: "1".into(),
                revision: 0,
            };
            server_handshake(stream, &lookup, &meta).map(|_| ())
        });
        let stream = TcpStream::connect(addr).unwrap();
        let res = client_handshake(stream, "g1", &key, "revoked", "C", "1", 0);
        assert!(res.is_err());
        assert!(server.join().unwrap().is_err());
    }
}

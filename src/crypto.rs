//! Mat ma: ma nhom, KDF Argon2id, AEAD ChaCha20-Poly1305, trao doi khoa X25519, DPAPI.

use argon2::{Algorithm, Argon2, Params, Version};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce};
use rand::RngCore;
use x25519_dalek::{PublicKey, StaticSecret};

/// Ma nhom moi la ma PIN 4 chu so. Ma cu `SLS1-<group_id 16 hex>-<secret base32 24 ky tu>`
/// van duoc chap nhan de tuong thich nguoc.
pub const GROUP_CODE_PREFIX: &str = "SLS1";
pub const GROUP_SECRET_LEN: usize = 15;
const GROUP_PIN_LEN: usize = 4;
const B32_ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupCode {
    pub group_id: String,
    pub secret: [u8; GROUP_SECRET_LEN],
}

impl GroupCode {
    pub fn generate() -> Self {
        let mut rng = rand::rngs::OsRng;
        let group_id = format!("{:04}", rng.next_u32() % 10_000);
        let secret = secret_from_pin(&group_id);
        GroupCode { group_id, secret }
    }

    pub fn encode(&self) -> String {
        if is_pin(&self.group_id) {
            return self.group_id.clone();
        }
        let s = b32_encode(&self.secret);
        format!(
            "{}-{}-{}",
            GROUP_CODE_PREFIX,
            self.group_id.to_uppercase(),
            s
        )
    }

    /// Parse ma nhom do nguoi dung nhap (bo qua khoang trang, gach noi, khong phan biet hoa thuong).
    pub fn parse(input: &str) -> Result<Self, String> {
        let cleaned: String = input
            .chars()
            .filter(|c| !c.is_whitespace())
            .map(|c| c.to_ascii_uppercase())
            .collect();
        if is_pin(&cleaned) {
            return Ok(GroupCode {
                group_id: cleaned.clone(),
                secret: secret_from_pin(&cleaned),
            });
        }
        let parts: Vec<&str> = cleaned.split('-').filter(|s| !s.is_empty()).collect();
        if parts.len() != 3 || parts[0] != GROUP_CODE_PREFIX {
            return Err("mã nhóm không đúng định dạng (SLS1-<ID>-<mã bí mật>)".into());
        }
        let gid = parts[1];
        if gid.len() != 16 || !gid.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err("Group ID trong mã nhóm không hợp lệ".into());
        }
        let secret_vec = b32_decode(parts[2])?;
        if secret_vec.len() != GROUP_SECRET_LEN {
            return Err("mã bí mật trong mã nhóm không hợp lệ".into());
        }
        let mut secret = [0u8; GROUP_SECRET_LEN];
        secret.copy_from_slice(&secret_vec);
        Ok(GroupCode {
            group_id: gid.to_ascii_lowercase(),
            secret,
        })
    }

    /// Khoa nhom 32 byte = Argon2id(secret, salt = group_id).
    pub fn derive_key(&self) -> Result<[u8; 32], String> {
        derive_group_key(&self.secret, &self.group_id)
    }
}

fn is_pin(value: &str) -> bool {
    value.len() == GROUP_PIN_LEN && value.bytes().all(|b| b.is_ascii_digit())
}

fn secret_from_pin(pin: &str) -> [u8; GROUP_SECRET_LEN] {
    let digest = blake3::derive_key("supra-lan-sync/v1/group-pin-secret", pin.as_bytes());
    let mut secret = [0u8; GROUP_SECRET_LEN];
    secret.copy_from_slice(&digest[..GROUP_SECRET_LEN]);
    secret
}

pub fn derive_group_key(secret: &[u8], group_id: &str) -> Result<[u8; 32], String> {
    let params =
        Params::new(19 * 1024, 2, 1, Some(32)).map_err(|e| format!("argon2 params: {e}"))?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut out = [0u8; 32];
    let salt = if is_pin(group_id) {
        blake3::hash(group_id.as_bytes()).as_bytes().to_vec()
    } else {
        group_id.as_bytes().to_vec()
    };
    argon
        .hash_password_into(secret, &salt, &mut out)
        .map_err(|e| format!("khong dan xuat duoc khoa nhom: {e}"))?;
    Ok(out)
}

fn b32_encode(data: &[u8]) -> String {
    let mut out = String::new();
    let mut buffer: u32 = 0;
    let mut bits = 0u32;
    for &b in data {
        buffer = (buffer << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(B32_ALPHABET[((buffer >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(B32_ALPHABET[((buffer << (5 - bits)) & 31) as usize] as char);
    }
    out
}

fn b32_decode(s: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut buffer: u32 = 0;
    let mut bits = 0u32;
    for c in s.chars() {
        let val = B32_ALPHABET
            .iter()
            .position(|&x| x as char == c)
            .ok_or_else(|| "mã bí mật chứa ký tự không hợp lệ".to_string())?
            as u32;
        buffer = (buffer << 5) | val;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xff) as u8);
        }
    }
    // Cac bit du phai bang 0 (kiem tra chat)
    if bits > 0 && (buffer & ((1 << bits) - 1)) != 0 {
        return Err("mã bí mật không hợp lệ".into());
    }
    Ok(out)
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut buf = [0u8; N];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    buf
}

pub fn b64_encode(data: &[u8]) -> String {
    B64.encode(data)
}

pub fn b64_decode(s: &str) -> Result<Vec<u8>, String> {
    B64.decode(s).map_err(|_| "base64 khong hop le".to_string())
}

pub fn derive_key(context: &str, material: &[u8]) -> [u8; 32] {
    blake3::derive_key(context, material)
}

/// Ma hoa AEAD ChaCha20-Poly1305. Tra ve ciphertext + tag 16 byte.
pub fn aead_encrypt(
    key: &[u8; 32],
    nonce: &[u8; 12],
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>, String> {
    let cipher =
        ChaCha20Poly1305::new_from_slice(key).map_err(|_| "khoa AEAD khong hop le".to_string())?;
    cipher
        .encrypt(
            Nonce::from_slice(nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| "ma hoa AEAD that bai".to_string())
}

pub fn aead_decrypt(
    key: &[u8; 32],
    nonce: &[u8; 12],
    aad: &[u8],
    ciphertext: &[u8],
) -> Result<Vec<u8>, String> {
    let cipher =
        ChaCha20Poly1305::new_from_slice(key).map_err(|_| "khoa AEAD khong hop le".to_string())?;
    cipher
        .decrypt(
            Nonce::from_slice(nonce),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map_err(|_| "giai ma AEAD that bai (sai khoa hoac du lieu bi sua)".to_string())
}

/// Nonce 12 byte cho buoc xac nhan bat tay.
pub fn confirm_nonce(context: &str, handshake_key: &[u8; 32]) -> [u8; 12] {
    let d = blake3::derive_key(context, handshake_key);
    let mut n = [0u8; 12];
    n.copy_from_slice(&d[..12]);
    n
}

pub struct Ephemeral {
    secret: StaticSecret,
}

impl Ephemeral {
    pub fn generate() -> Self {
        Ephemeral {
            secret: StaticSecret::random_from_rng(rand::rngs::OsRng),
        }
    }
    pub fn public_bytes(&self) -> [u8; 32] {
        PublicKey::from(&self.secret).to_bytes()
    }
    pub fn diffie_hellman(&self, peer_public: &[u8; 32]) -> Result<[u8; 32], String> {
        let pk = PublicKey::from(*peer_public);
        let shared = self.secret.diffie_hellman(&pk);
        let bytes = *shared.as_bytes();
        if bytes.iter().all(|&b| b == 0) {
            return Err("khoa chia se khong hop le".into());
        }
        Ok(bytes)
    }
}

pub fn blake3_hex(data: &[u8]) -> String {
    blake3::hash(data).to_hex().to_string()
}

/// Bao ve bi mat cuc bo bang Windows DPAPI (CurrentUser). Tren he dieu hanh khac (chi dung cho test)
/// se luu co danh dau de khong tuyen bo nham la DPAPI.
pub fn protect_secret(plain: &[u8]) -> Result<Vec<u8>, String> {
    #[cfg(windows)]
    {
        dpapi_protect(plain)
    }
    #[cfg(not(windows))]
    {
        let mut out = b"SLSNONWIN1".to_vec();
        out.extend_from_slice(plain);
        Ok(out)
    }
}

pub fn unprotect_secret(data: &[u8]) -> Result<Vec<u8>, String> {
    #[cfg(windows)]
    {
        if data.starts_with(b"SLSNONWIN1") {
            return Ok(data[10..].to_vec());
        }
        dpapi_unprotect(data)
    }
    #[cfg(not(windows))]
    {
        if data.starts_with(b"SLSNONWIN1") {
            Ok(data[10..].to_vec())
        } else {
            Err("du lieu bao ve khong hop le tren he dieu hanh nay".into())
        }
    }
}

#[cfg(windows)]
fn dpapi_protect(plain: &[u8]) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CRYPT_INTEGER_BLOB};
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: plain.len() as u32,
        pbData: plain.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptProtectData(
            &in_blob,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            0x1, // CRYPTPROTECT_UI_FORBIDDEN
            &mut out_blob,
        )
    };
    if ok == 0 {
        return Err("DPAPI CryptProtectData that bai".into());
    }
    let result =
        unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) }.to_vec();
    unsafe {
        LocalFree(out_blob.pbData as *mut _);
    }
    Ok(result)
}

#[cfg(windows)]
fn dpapi_unprotect(data: &[u8]) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptUnprotectData, CRYPT_INTEGER_BLOB};
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &in_blob,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            0x1,
            &mut out_blob,
        )
    };
    if ok == 0 {
        return Err("DPAPI CryptUnprotectData that bai".into());
    }
    let result =
        unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) }.to_vec();
    unsafe {
        LocalFree(out_blob.pbData as *mut _);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_code_roundtrip() {
        let g = GroupCode::generate();
        let s = g.encode();
        assert_eq!(s.len(), 4);
        assert!(s.chars().all(|c| c.is_ascii_digit()));
        let p = GroupCode::parse(&s.to_lowercase().replace('-', " - ")).unwrap();
        assert_eq!(p, g);
    }

    #[test]
    fn group_code_rejects_bad_input() {
        assert!(GroupCode::parse("SLS1-1234-AAAA").is_err());
        assert!(GroupCode::parse("PIN-123456").is_err());
        let g = GroupCode::generate();
        let mut bad = g.encode();
        bad.push('X');
        assert!(GroupCode::parse(&bad).is_err());
    }

    #[test]
    fn pin_secret_is_deterministic() {
        let a = GroupCode::parse("0042").unwrap();
        let b = GroupCode::parse(" 00 42 ").unwrap();
        let c = GroupCode::parse("0043").unwrap();
        assert_eq!(a, b);
        assert_eq!(a.derive_key().unwrap(), b.derive_key().unwrap());
        assert_ne!(a, c);
        assert_ne!(a.derive_key().unwrap(), c.derive_key().unwrap());
    }

    #[test]
    fn old_group_code_still_parses() {
        let old = GroupCode {
            group_id: "0123456789abcdef".into(),
            secret: [7u8; GROUP_SECRET_LEN],
        };
        let encoded = old.encode();
        assert!(encoded.starts_with("SLS1-"));
        assert_eq!(GroupCode::parse(&encoded).unwrap(), old);
    }

    #[test]
    fn group_key_depends_on_code() {
        let a = GroupCode::parse("0000").unwrap();
        let b = GroupCode::parse("0001").unwrap();
        let ka = a.derive_key().unwrap();
        assert_eq!(ka, a.derive_key().unwrap());
        assert_ne!(ka, b.derive_key().unwrap());
    }

    #[test]
    fn aead_roundtrip_and_tamper() {
        let key = random_bytes::<32>();
        let nonce = random_bytes::<12>();
        let ct = aead_encrypt(&key, &nonce, b"aad", b"hello world").unwrap();
        assert_eq!(
            aead_decrypt(&key, &nonce, b"aad", &ct).unwrap(),
            b"hello world"
        );
        assert!(aead_decrypt(&key, &nonce, b"other", &ct).is_err());
        let mut bad = ct.clone();
        bad[0] ^= 1;
        assert!(aead_decrypt(&key, &nonce, b"aad", &bad).is_err());
    }

    #[test]
    fn x25519_shared_secret_matches() {
        let a = Ephemeral::generate();
        let b = Ephemeral::generate();
        let s1 = a.diffie_hellman(&b.public_bytes()).unwrap();
        let s2 = b.diffie_hellman(&a.public_bytes()).unwrap();
        assert_eq!(s1, s2);
    }

    #[test]
    fn dpapi_roundtrip() {
        let data = b"supra secret group key 1234567890";
        let p = protect_secret(data).unwrap();
        assert_ne!(p, data);
        assert_eq!(unprotect_secret(&p).unwrap(), data);
    }
}

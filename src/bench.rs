//! Bo benchmark doc lap (`SupraLANSync.exe --bench`).
//!
//! Chi tao du lieu nho trong thu muc tam (mac dinh 8 MB) va tu don sau khi chay.
//! Khong ket noi mang, khong dung du lieu nguoi dung.

use crate::config::{AppPaths, PerfMode};
use crate::crypto::GroupCode;
use crate::db::Database;
use crate::model::*;
use crate::scan;
use crate::util::now_ms;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use std::time::Instant;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BenchResult {
    pub app_version: String,
    pub mode: String,
    pub fixture_mb: u64,
    pub hash_mb_per_sec: f64,
    pub aead_mb_per_sec: f64,
    pub scan_files_per_sec: f64,
    pub manifest_put_per_sec: f64,
    pub kdf_group_code_ms: f64,
    pub total_ms: u64,
    pub notes: Vec<String>,
}

fn xorshift(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

fn fill_random(buf: &mut [u8], seed: u64) {
    let mut s = seed | 1;
    let mut i = 0;
    while i < buf.len() {
        let v = xorshift(&mut s).to_le_bytes();
        let n = (buf.len() - i).min(v.len());
        buf[i..i + n].copy_from_slice(&v[..n]);
        i += n;
    }
}

/// Chay benchmark. `size_mb` duoc gioi han trong [1, 64] de tranh tao fixture lon.
pub fn run_bench(size_mb: u64, json_only: bool) -> Result<(BenchResult, String), String> {
    let size_mb = size_mb.clamp(1, 64);
    let started = Instant::now();
    let base = std::env::temp_dir().join(format!("supra-lan-sync-bench-{}", std::process::id()));
    let data_dir = base.join("data");
    let state_dir = base.join("state");
    fs::create_dir_all(&data_dir).map_err(|e| e.to_string())?;
    fs::create_dir_all(&state_dir).map_err(|e| e.to_string())?;

    let mut notes = Vec::new();
    let mut result = BenchResult {
        app_version: APP_VERSION.to_string(),
        mode: "balanced".into(),
        fixture_mb: size_mb,
        hash_mb_per_sec: 0.0,
        aead_mb_per_sec: 0.0,
        scan_files_per_sec: 0.0,
        manifest_put_per_sec: 0.0,
        kdf_group_code_ms: 0.0,
        total_ms: 0,
        notes: Vec::new(),
    };

    // 1) Fixture: nhieu file nho + 1 file lon de mo phong thu muc cong viec.
    let total_bytes = size_mb * 1024 * 1024;
    let small_count: usize = 64;
    let small_size = (total_bytes / 4 / small_count as u64).max(1024) as usize;
    let big_size = total_bytes
        .saturating_sub((small_count * small_size) as u64)
        .max(1024);
    let small_dir = data_dir.join("nhieu-file-nho");
    fs::create_dir_all(&small_dir).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 256 * 1024];
    for i in 0..small_count {
        let mut b = vec![0u8; small_size];
        fill_random(&mut b, (i as u64 + 1) * 7919);
        fs::write(small_dir.join(format!("tai-lieu-{i:03}.bin")), &b).map_err(|e| e.to_string())?;
    }
    let big_path = data_dir.join("file-lon.bin");
    {
        let mut f = File::create(&big_path).map_err(|e| e.to_string())?;
        let mut remaining = big_size;
        let mut seed = 42u64;
        while remaining > 0 {
            let n = remaining.min(buf.len() as u64) as usize;
            fill_random(&mut buf[..n], seed);
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            remaining -= n as u64;
        }
    }

    // 2) BLAKE3 streaming tren file lon.
    let t = Instant::now();
    let hash_res = scan::hash_file(&big_path, 256 * 1024)?;
    let dt = t.elapsed().as_secs_f64().max(0.000001);
    result.hash_mb_per_sec = (big_size as f64 / (1024.0 * 1024.0)) / dt;
    notes.push(format!("blake3(file-lon) = {}", hash_res.1));

    // 3) AEAD ChaCha20-Poly1305 (mo phong frame 256 KiB).
    {
        use chacha20poly1305::aead::{Aead, KeyInit, Payload};
        use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
        let key = Key::from_slice(&[7u8; 32]);
        let cipher = ChaCha20Poly1305::new(key);
        let nonce = Nonce::from_slice(&[0u8; 12]);
        let plain = vec![0x5Au8; CHUNK_SIZE];
        let t = Instant::now();
        let rounds = 32u64;
        let mut acc = 0usize;
        for i in 0..rounds {
            let mut n = [0u8; 12];
            n[4..].copy_from_slice(&i.to_be_bytes());
            let nonce = Nonce::from_slice(&n);
            let ct = cipher
                .encrypt(
                    nonce,
                    Payload {
                        msg: &plain,
                        aad: b"supra-lan-sync/v1/bench",
                    },
                )
                .map_err(|e| format!("aead encrypt loi: {e}"))?;
            let pt = cipher
                .decrypt(
                    nonce,
                    Payload {
                        msg: &ct,
                        aad: b"supra-lan-sync/v1/bench",
                    },
                )
                .map_err(|e| format!("aead decrypt loi: {e}"))?;
            acc = acc.wrapping_add(pt.len());
        }
        let dt = t.elapsed().as_secs_f64().max(0.000001);
        let _ = acc;
        result.aead_mb_per_sec = (rounds as f64 * CHUNK_SIZE as f64 / (1024.0 * 1024.0)) / dt;
        let _ = nonce;
    }

    // 4) Quet thu muc (scan + hash + exclusion) tren fixture.
    {
        let t = Instant::now();
        let cache = std::collections::HashMap::new();
        let res = scan::scan_folder(
            "bench",
            &data_dir,
            &["*.tmp".to_string(), "~$*".to_string()],
            &cache,
            true,
            &state_dir,
            &std::sync::atomic::AtomicBool::new(false),
            128 * 1024,
        )?;
        let dt = t.elapsed().as_secs_f64().max(0.000001);
        result.scan_files_per_sec = res.total_files as f64 / dt;
        notes.push(format!(
            "scan: {} file, {} byte trong {:.1} ms",
            res.total_files,
            res.total_bytes,
            dt * 1000.0
        ));

        // 5) Ghi manifest vao SQLite (in-memory file trong thu muc tam).
        let t = Instant::now();
        let mut db = Database::open(&state_dir.join("bench-state.db"))?;
        let info = SessionInfo {
            session_id: "bench-session".into(),
            group_id: "bench-group".into(),
            revision: 1,
            base_revision: 0,
            source_device: "bench".into(),
            manifest_digest: manifest_digest(&res.entries),
            status: "published".into(),
            total_bytes: res.total_bytes,
            change_count: res.entries.len() as u64,
            created_at: now_ms(),
            token: "bench-token".into(),
            coordinator_epoch: 1,
        };
        let changes: Vec<Change> = res
            .entries
            .iter()
            .map(|e| Change {
                folder_id: e.folder_id.clone(),
                path: e.path.clone(),
                kind: ChangeKind::Upsert,
                entry: Some(e.clone()),
            })
            .collect();
        db.commit_new_revision(&info, &res.entries, &changes)?;
        let dt = t.elapsed().as_secs_f64().max(0.000001);
        result.manifest_put_per_sec = res.entries.len() as f64 / dt;
    }

    // 6) KDF ma nhom (Argon2id).
    {
        let t = Instant::now();
        let code = GroupCode::generate();
        let _key = code.derive_key()?;
        result.kdf_group_code_ms = t.elapsed().as_secs_f64() * 1000.0;
    }

    result.total_ms = started.elapsed().as_millis() as u64;
    let mode = std::env::var("SUPRA_LAN_SYNC_BENCH_MODE").unwrap_or_else(|_| "balanced".into());
    let mode = PerfMode::parse(&mode);
    result.mode = match mode {
        PerfMode::Saver => "saver".into(),
        PerfMode::Balanced => "balanced".into(),
        PerfMode::Max => "max".into(),
    };
    result.notes = notes;

    // Don fixture tam.
    let _ = fs::remove_dir_all(&base);
    let _ = AppPaths::resolve(Some(base));

    let human = if json_only {
        serde_json::to_string_pretty(&result).map_err(|e| e.to_string())?
    } else {
        format!(
            "Supra LAN Sync {} — Benchmark (fixture {} MB)\n\
             - BLAKE3 streaming : {:>8.1} MB/s\n\
             - ChaCha20-Poly1305 : {:>8.1} MB/s\n\
             - Quet thu muc      : {:>8.0} file/s\n\
             - Ghi manifest DB   : {:>8.0} muc/s\n\
             - KDF ma nhom       : {:>8.1} ms\n\
             - Tong thoi gian    : {} ms\n\
             Ghi chu: {}\n",
            result.app_version,
            result.fixture_mb,
            result.hash_mb_per_sec,
            result.aead_mb_per_sec,
            result.scan_files_per_sec,
            result.manifest_put_per_sec,
            result.kdf_group_code_ms,
            result.total_ms,
            result.notes.join("; ")
        )
    };
    let _ = Path::new(".");
    Ok((result, human))
}

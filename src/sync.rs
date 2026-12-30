//! Nhom, thu muc, tao phien dong bo thu cong (manual Sync), coordinator lock va phuc vu file.
//! Phan nhan phien / manifest nen / ap dung thay doi / xung dot / backup nam o `pull.rs`.

use crate::channel::SecureChannel;
use crate::config::GroupConfig;
use crate::crypto::{self, GroupCode};
use crate::db::{folders_overlap, Folder};
use crate::logging;
use crate::model::*;
use crate::node::NodeInner;
use crate::protocol::Control;
use crate::scan::{self, ExclusionSet, ScanResult};
use crate::util::{self, now_ms};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

pub const LOCK_LEASE_MS: i64 = 120_000;
#[allow(dead_code)]
const MAX_CONFLICT_ROWS: usize = 200;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SyncOutcome {
    pub status: String,
    pub session: Option<SessionInfo>,
    pub message: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VerifyReport {
    pub folder_id: String,
    pub folder_name: String,
    pub files: u64,
    pub bytes: u64,
    pub hashed: u64,
    pub reused: u64,
    pub added: u64,
    pub removed: u64,
    pub modified: u64,
    pub warnings: Vec<String>,
    pub duration_ms: u64,
}

#[derive(Clone, Debug)]
pub struct LockGrant {
    pub session_id: String,
    pub revision: u64,
    pub token: String,
    pub coordinator_id: String,
    pub epoch: u64,
}

#[derive(Clone, Debug)]
struct LockRespData {
    granted: bool,
    session_id: String,
    revision: u64,
    token: String,
    coordinator_id: String,
    epoch: u64,
    error: Option<String>,
}

fn validate_sync_root(p: &Path) -> Result<(), String> {
    if !p.is_absolute() {
        return Err("đường dẫn thư mục phải là đường dẫn tuyệt đối".into());
    }
    if p.parent().is_none() {
        return Err("không được chọn thư mục gốc của ổ đĩa".into());
    }
    let local = p.to_string_lossy().to_string();
    let mut forbidden: Vec<String> = Vec::new();
    for var in [
        "SystemRoot",
        "windir",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
        "ALLUSERSPROFILE",
    ] {
        if let Ok(v) = std::env::var(var) {
            if !v.is_empty() {
                forbidden.push(v);
            }
        }
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        forbidden.push(
            Path::new(&profile)
                .join("AppData")
                .to_string_lossy()
                .to_string(),
        );
        // Khong cho dong bo ca thu muc Users\<ten> (chua AppData, NTUSER.DAT...)
        forbidden.push(profile);
    }
    // Chỉ cấm khi thư mục được chọn LÀ hoặc CHỨA thư mục hệ thống/hồ sơ người dùng
    // (ví dụ C:\Users\Ten hoặc C:\Windows). Thư mục con như Documents vẫn được phép.
    let norm = |s: &str| {
        s.replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    };
    let local_n = norm(&local);
    for f in &forbidden {
        let f_n = norm(f);
        if local_n == f_n || f_n.starts_with(&format!("{local_n}\\")) {
            return Err(format!(
                "không được đồng bộ thư mục hệ thống hoặc thư mục hồ sơ người dùng: {f}"
            ));
        }
    }
    let lower = local.replace('/', "\\").to_ascii_lowercase();
    for part in [
        "\\windows\\system32",
        "\\$recycle.bin",
        "\\system volume information",
    ] {
        if lower.contains(part) {
            return Err("không được đồng bộ thư mục hệ thống".into());
        }
    }
    Ok(())
}

fn normalize_dir(p: &str) -> String {
    p.trim().trim_end_matches(['\\', '/']).to_string()
}

impl NodeInner {
    // ------------------------------------------------------------------
    // Nhom
    // ------------------------------------------------------------------

    pub fn create_group(&self, name: &str) -> Result<GroupCode, String> {
        let _gate = self
            .sync_gate
            .lock()
            .map_err(|_| "khóa đồng bộ bị lỗi".to_string())?;
        let name = name.trim();
        if name.is_empty() {
            return Err("tên nhóm không được để trống".into());
        }
        if name.chars().count() > 64 {
            return Err("tên nhóm quá dài (tối đa 64 ký tự)".into());
        }
        if self.config_snapshot().group.is_some() {
            return Err("máy đã thuộc một nhóm; hãy rời nhóm trước khi tạo nhóm mới".into());
        }
        let code = GroupCode::generate();
        let key = code.derive_key()?;
        let protected = crypto::protect_secret(&key)?;
        let tmp = self.paths.group_key_file.with_extension("key.tmp");
        fs::write(&tmp, protected).map_err(|e| format!("không ghi được khóa nhóm: {e}"))?;
        if self.paths.group_key_file.exists() {
            let _ = fs::remove_file(&self.paths.group_key_file);
        }
        fs::rename(&tmp, &self.paths.group_key_file)
            .map_err(|e| format!("không lưu được khóa nhóm: {e}"))?;

        self.db.lock().unwrap().reset_group_data()?;
        {
            let db = self.db.lock().unwrap();
            db.set_current_revision(0);
            db.meta_set("manifest_digest", &manifest_digest(&[]));
        }
        *self.group_key.write().unwrap() = Some(key);
        let device_id = self.config_snapshot().device_id;
        self.update_config(|cfg| {
            cfg.group = Some(GroupConfig {
                group_id: code.group_id.clone(),
                name: name.to_string(),
                coordinator_id: device_id,
                coordinator_epoch: 1,
                joined_at: now_ms(),
            });
        })?;
        self.peers.lock().unwrap().clear();
        self.refresh_status_basic();
        self.push_event(
            "INFO",
            &format!("Đã tạo nhóm '{name}'. Mã nhóm chỉ hiển thị một lần — hãy lưu an toàn."),
        );
        Ok(code)
    }

    pub fn join_group(&self, code_str: &str, join_root: Option<&str>) -> Result<(), String> {
        let _gate = self
            .sync_gate
            .lock()
            .map_err(|_| "khóa đồng bộ bị lỗi".to_string())?;
        if self.config_snapshot().group.is_some() {
            return Err("máy đã thuộc một nhóm; hãy rời nhóm trước khi tham gia nhóm khác".into());
        }
        let code = GroupCode::parse(code_str)?;
        let key = code.derive_key()?;
        let protected = crypto::protect_secret(&key)?;
        let tmp = self.paths.group_key_file.with_extension("key.tmp");
        fs::write(&tmp, protected).map_err(|e| format!("không ghi được khóa nhóm: {e}"))?;
        if self.paths.group_key_file.exists() {
            let _ = fs::remove_file(&self.paths.group_key_file);
        }
        fs::rename(&tmp, &self.paths.group_key_file)
            .map_err(|e| format!("không lưu được khóa nhóm: {e}"))?;
        self.db.lock().unwrap().reset_group_data()?;
        {
            let db = self.db.lock().unwrap();
            db.set_current_revision(0);
            db.meta_set("manifest_digest", &manifest_digest(&[]));
        }
        *self.group_key.write().unwrap() = Some(key);
        let gid = code.group_id.clone();
        let default_name = format!("Nhóm {}", &gid[..gid.len().min(6)]);
        let jr = join_root
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        self.update_config(|cfg| {
            cfg.group = Some(GroupConfig {
                group_id: gid.clone(),
                name: default_name.clone(),
                coordinator_id: String::new(),
                coordinator_epoch: 0,
                joined_at: now_ms(),
            });
            if let Some(r) = &jr {
                cfg.join_root = Some(r.clone());
            }
        })?;
        self.peers.lock().unwrap().clear();
        // Hoc ten nhom / thong tin tu peer neu co (khong bat buoc online).
        let mut learned_name: Option<String> = None;
        for (ip, port) in self.candidate_addrs() {
            if let Ok(info) = self.peer_info_at(&ip, port) {
                if !info.group_name.is_empty() {
                    learned_name = Some(info.group_name.clone());
                }
                self.record_peer_seen(
                    &info.device_id,
                    &info.device_name,
                    &info.app_version,
                    info.revision,
                    &ip,
                    port,
                    false,
                );
                break;
            }
        }
        if let Some(n) = learned_name {
            self.update_config(|cfg| {
                if let Some(g) = cfg.group.as_mut() {
                    if g.group_id == gid {
                        g.name = n.clone();
                    }
                }
            })?;
        }
        self.refresh_status_basic();
        self.push_event(
            "INFO",
            "Đã tham gia nhóm. Đang chờ các máy trong nhóm để nhận dữ liệu nền...",
        );
        Ok(())
    }

    /// Roi nhom cuc bo (khong xoa file vat ly).
    pub fn leave_group(&self) -> Result<(), String> {
        let _gate = self
            .sync_gate
            .lock()
            .map_err(|_| "khóa đồng bộ bị lỗi".to_string())?;
        self.db.lock().unwrap().reset_group_data()?;
        {
            let db = self.db.lock().unwrap();
            db.set_current_revision(0);
            db.meta_set("manifest_digest", &manifest_digest(&[]));
        }
        *self.group_key.write().unwrap() = None;
        let _ = fs::remove_file(&self.paths.group_key_file);
        self.update_config(|cfg| cfg.group = None)?;
        self.peers.lock().unwrap().clear();
        self.refresh_status_basic();
        self.push_event("INFO", "Đã rời nhóm. Dữ liệu trên đĩa được giữ nguyên.");
        Ok(())
    }

    // ------------------------------------------------------------------
    // Thu muc
    // ------------------------------------------------------------------

    pub fn add_folder(
        &self,
        name: &str,
        local_path: &str,
        exclusions: Vec<String>,
    ) -> Result<String, String> {
        let _gate = self
            .sync_gate
            .lock()
            .map_err(|_| "khóa đồng bộ bị lỗi".to_string())?;
        let name = name.trim();
        if name.is_empty() {
            return Err("tên thư mục không được để trống".into());
        }
        if name.chars().count() > 80 {
            return Err("tên thư mục quá dài".into());
        }
        let raw = normalize_dir(local_path);
        if raw.is_empty() {
            return Err("đường dẫn thư mục không được để trống".into());
        }
        let p = PathBuf::from(&raw);
        validate_sync_root(&p)?;
        fs::create_dir_all(&p)
            .map_err(|e| format!("không tạo được thư mục {}: {e}", p.display()))?;
        if util::is_reparse(&p) {
            return Err("thư mục là symlink/junction không được hỗ trợ".into());
        }
        let local_norm = p.to_string_lossy().to_string();
        {
            let db = self.db.lock().unwrap();
            if let Some(other) = db.get_folder_by_path(&local_norm) {
                return Err(format!(
                    "đường dẫn đã được cấu hình cho thư mục '{}'",
                    other.name
                ));
            }
            for f in db.list_folders() {
                if folders_overlap(&f.local_path, &local_norm) {
                    return Err(format!(
                        "thư mục trùng hoặc lồng nhau với '{}' ({})",
                        f.name, f.local_path
                    ));
                }
            }
        }
        if folders_overlap(&self.paths.root.to_string_lossy(), &local_norm) {
            return Err("không được đồng bộ thư mục chứa dữ liệu của chính Supra LAN Sync".into());
        }
        let cleaned: Vec<String> = exclusions
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let fid = util::random_hex(8);
        self.db
            .lock()
            .unwrap()
            .add_folder(&fid, name, &local_norm, &cleaned)?;
        self.push_event(
            "INFO",
            &format!("Đã thêm thư mục '{}' ({})", name, local_norm),
        );
        Ok(fid)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_folder(
        &self,
        folder_id: &str,
        name: &str,
        local_path: &str,
        exclusions: Vec<String>,
        enabled: bool,
    ) -> Result<(), String> {
        let _gate = self
            .sync_gate
            .lock()
            .map_err(|_| "khóa đồng bộ bị lỗi".to_string())?;
        let name = name.trim();
        if name.is_empty() {
            return Err("tên thư mục không được để trống".into());
        }
        let raw = normalize_dir(local_path);
        let p = PathBuf::from(&raw);
        validate_sync_root(&p)?;
        fs::create_dir_all(&p)
            .map_err(|e| format!("không tạo được thư mục {}: {e}", p.display()))?;
        if util::is_reparse(&p) {
            return Err("thư mục là symlink/junction không được hỗ trợ".into());
        }
        let local_norm = p.to_string_lossy().to_string();
        {
            let db = self.db.lock().unwrap();
            for f in db.list_folders() {
                if f.folder_id != folder_id && folders_overlap(&f.local_path, &local_norm) {
                    return Err(format!(
                        "đường dẫn trùng hoặc lồng nhau với '{}' ({})",
                        f.name, f.local_path
                    ));
                }
            }
        }
        if folders_overlap(&self.paths.root.to_string_lossy(), &local_norm) {
            return Err("không được đồng bộ thư mục chứa dữ liệu của chính Supra LAN Sync".into());
        }
        let cleaned: Vec<String> = exclusions
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        self.db
            .lock()
            .unwrap()
            .update_folder(folder_id, name, &local_norm, &cleaned, enabled)
    }

    /// Xoa thu muc khoi cau hinh (khong xoa du lieu vat ly).
    pub fn remove_folder(&self, folder_id: &str) -> Result<(), String> {
        let _gate = self
            .sync_gate
            .lock()
            .map_err(|_| "khóa đồng bộ bị lỗi".to_string())?;
        self.db.lock().unwrap().remove_folder(folder_id)
    }

    pub fn set_folder_enabled(&self, folder_id: &str, enabled: bool) -> Result<(), String> {
        let f = self
            .db
            .lock()
            .unwrap()
            .get_folder(folder_id)
            .ok_or("không tìm thấy thư mục")?;
        self.db.lock().unwrap().update_folder(
            folder_id,
            &f.name,
            &f.local_path,
            &f.exclusions,
            enabled,
        )
    }

    pub fn folder_stats(&self) -> Vec<FolderStats> {
        let db = self.db.lock().unwrap();
        let rev = db.current_revision();
        let counts: BTreeMap<String, (u64, u64)> = db
            .manifest_folders(rev)
            .into_iter()
            .map(|(fid, n, b)| (fid, (n, b)))
            .collect();
        db.list_folders()
            .into_iter()
            .map(|f| {
                let (files, bytes) = counts.get(&f.folder_id).copied().unwrap_or((0, 0));
                FolderStats {
                    folder_id: f.folder_id,
                    name: f.name,
                    local_path: f.local_path,
                    enabled: f.enabled,
                    exclusions: f.exclusions,
                    indexed_files: files,
                    indexed_bytes: bytes,
                }
            })
            .collect()
    }

    /// Quet thu muc va cap nhat cache local_scan.
    pub fn scan_and_cache(&self, folder: &Folder, full_verify: bool) -> Result<ScanResult, String> {
        let cache = self.db.lock().unwrap().load_scan(&folder.folder_id);
        let buf_size = (self.config_snapshot().settings.buffer_kb as usize)
            .saturating_mul(1024)
            .clamp(8192, 4 * 1024 * 1024);
        let res = scan::scan_folder(
            &folder.folder_id,
            Path::new(&folder.local_path),
            &folder.exclusions,
            &cache,
            full_verify,
            &self.paths.root,
            &self.stop,
            buf_size,
        )?;
        self.db
            .lock()
            .unwrap()
            .save_scan(&folder.folder_id, &res.rows)?;
        Ok(res)
    }

    /// Kiem tra day du (Full Verify) mot thu muc va so sanh voi manifest hien tai.
    pub fn verify_folder(&self, folder_id: &str) -> Result<VerifyReport, String> {
        let folder = self
            .db
            .lock()
            .unwrap()
            .get_folder(folder_id)
            .ok_or("không tìm thấy thư mục")?;
        let local_rev = self.current_revision();
        let manifest = self.db.lock().unwrap().load_manifest(local_rev);
        let mf: HashMap<&str, &FileEntry> = manifest
            .iter()
            .filter(|e| e.folder_id == folder_id)
            .map(|e| (e.path.as_str(), e))
            .collect();
        let res = self.scan_and_cache(&folder, true)?;
        let scan_map: HashMap<&str, &FileEntry> =
            res.entries.iter().map(|e| (e.path.as_str(), e)).collect();
        let mut added = 0u64;
        let mut modified = 0u64;
        let mut removed = 0u64;
        for (path, se) in &scan_map {
            match mf.get(path) {
                None => added += 1,
                Some(me) if !me.content_eq(se) => modified += 1,
                _ => {}
            }
        }
        for path in mf.keys() {
            if !scan_map.contains_key(path) {
                removed += 1;
            }
        }
        Ok(VerifyReport {
            folder_id: folder.folder_id,
            folder_name: folder.name,
            files: res.total_files,
            bytes: res.total_bytes,
            hashed: res.hashed_files,
            reused: res.reused_files,
            added,
            removed,
            modified,
            warnings: res.warnings,
            duration_ms: res.duration_ms,
        })
    }

    // ------------------------------------------------------------------
    // Tao phien dong bo (nguoi dung bam Sync)
    // ------------------------------------------------------------------

    /// Tinh thay doi giua manifest cu va ket qua quet moi.
    pub fn compute_changes(
        &self,
        old_manifest: &[FileEntry],
        folder_scans: &[(Folder, ScanResult)],
    ) -> (Vec<FileEntry>, Vec<Change>) {
        let mut new_map: BTreeMap<(String, String), FileEntry> = old_manifest
            .iter()
            .map(|e| ((e.folder_id.clone(), e.path.clone()), e.clone()))
            .collect();
        let mut del_files: Vec<Change> = Vec::new();
        let mut del_dirs: Vec<Change> = Vec::new();
        let mut up_dirs: Vec<Change> = Vec::new();
        let mut up_files: Vec<Change> = Vec::new();
        for (folder, scan) in folder_scans {
            let fid = &folder.folder_id;
            let excl = ExclusionSet::new(
                &folder.exclusions,
                Some(&self.paths.root),
                Path::new(&folder.local_path),
            );
            let mut new_paths: HashSet<&str> = HashSet::new();
            for e in &scan.entries {
                new_paths.insert(e.path.as_str());
                let key = (fid.clone(), e.path.clone());
                match new_map.get(&key) {
                    Some(old) if old.content_eq(e) => {
                        if old.kind == EntryKind::File && old.mtime_ms != e.mtime_ms {
                            let mut ne = old.clone();
                            ne.mtime_ms = e.mtime_ms;
                            new_map.insert(key, ne);
                        }
                        continue;
                    }
                    _ => {}
                }
                let ch = Change {
                    folder_id: fid.clone(),
                    path: e.path.clone(),
                    kind: ChangeKind::Upsert,
                    entry: Some(e.clone()),
                };
                if e.kind == EntryKind::Dir {
                    up_dirs.push(ch);
                } else {
                    up_files.push(ch);
                }
                new_map.insert(key, e.clone());
            }
            for old in old_manifest.iter().filter(|e| &e.folder_id == fid) {
                if new_paths.contains(old.path.as_str()) {
                    continue;
                }
                if excl.is_excluded(&old.path, old.kind == EntryKind::Dir) {
                    // File bi loai tru khong duoc coi la da xoa.
                    continue;
                }
                let ch = Change {
                    folder_id: fid.clone(),
                    path: old.path.clone(),
                    kind: ChangeKind::Delete,
                    entry: None,
                };
                if old.kind == EntryKind::Dir {
                    del_dirs.push(ch);
                } else {
                    del_files.push(ch);
                }
                new_map.remove(&(fid.clone(), old.path.clone()));
            }
        }
        del_files.sort_by(|a, b| {
            a.folder_id
                .cmp(&b.folder_id)
                .then_with(|| a.path.cmp(&b.path))
        });
        del_dirs.sort_by(|a, b| {
            a.folder_id
                .cmp(&b.folder_id)
                .then_with(|| b.path.cmp(&a.path))
        });
        up_dirs.sort_by(|a, b| {
            a.folder_id
                .cmp(&b.folder_id)
                .then_with(|| a.path.cmp(&b.path))
        });
        up_files.sort_by(|a, b| {
            a.folder_id
                .cmp(&b.folder_id)
                .then_with(|| a.path.cmp(&b.path))
        });
        let mut changes = Vec::new();
        changes.extend(del_files);
        changes.extend(del_dirs);
        changes.extend(up_dirs);
        changes.extend(up_files);
        (new_map.into_values().collect(), changes)
    }

    /// Nut "Dong bo tat ca may": chi chay khi nguoi dung chu dong goi.
    pub fn sync_all(
        &self,
        folder_ids: Option<Vec<String>>,
        full_verify: bool,
    ) -> Result<SyncOutcome, String> {
        let _gate = self
            .sync_gate
            .lock()
            .map_err(|_| "khóa đồng bộ bị lỗi".to_string())?;
        if self.syncing.swap(true, Ordering::SeqCst) {
            return Err("đang có phiên đồng bộ chạy".into());
        }
        self.set_status(|st| {
            st.syncing = true;
            st.error = None;
            st.phase = "Đang kiểm tra thay đổi...".into();
            st.started_at = Some(now_ms());
            st.files_total = 0;
            st.files_done = 0;
            st.bytes_total = 0;
            st.bytes_done = 0;
            st.speed_bps = 0.0;
            st.eta_sec = None;
            st.device_status.clear();
        });
        let res = self.sync_all_inner(folder_ids, full_verify);
        self.syncing.store(false, Ordering::SeqCst);
        match &res {
            Ok(outcome) => match &outcome.session {
                Some(info) => {
                    let msg = format!(
                        "Đã phát hành phiên đồng bộ revision {} ({} thay đổi, {})",
                        info.revision,
                        info.change_count,
                        util::format_bytes(info.total_bytes)
                    );
                    self.set_status(|st| {
                        st.syncing = false;
                        st.phase = msg.clone();
                        st.last_result = Some(msg.clone());
                    });
                    self.push_event("INFO", &msg);
                }
                None => {
                    self.set_status(|st| {
                        st.syncing = false;
                        st.phase = outcome.message.clone();
                        st.last_result = Some(outcome.message.clone());
                    });
                }
            },
            Err(e) => {
                self.set_status(|st| {
                    st.syncing = false;
                    st.error = Some(e.clone());
                    st.phase = "Lỗi đồng bộ".into();
                });
                self.push_event("ERROR", &format!("Đồng bộ thất bại: {e}"));
            }
        }
        self.refresh_status_basic();
        res
    }

    fn sync_all_inner(
        &self,
        folder_ids: Option<Vec<String>>,
        full_verify: bool,
    ) -> Result<SyncOutcome, String> {
        let cfg = self.config_snapshot();
        let group = cfg.group.clone().ok_or("chưa tạo hoặc tham gia nhóm")?;
        let all_folders = self.db.lock().unwrap().list_folders();
        let selected: Vec<Folder> = match &folder_ids {
            Some(ids) => {
                if ids.is_empty() {
                    return Err("chưa chọn thư mục nào để đồng bộ".into());
                }
                let mut v = Vec::new();
                for id in ids {
                    match all_folders.iter().find(|f| &f.folder_id == id) {
                        Some(f) => v.push(f.clone()),
                        None => return Err(format!("không tìm thấy thư mục {id}")),
                    }
                }
                v
            }
            None => all_folders.iter().filter(|f| f.enabled).cloned().collect(),
        };
        if selected.is_empty() {
            return Err("chưa có thư mục nào được chọn để đồng bộ".into());
        }
        let local_rev = self.current_revision();
        let old_manifest = self.db.lock().unwrap().load_manifest(local_rev);

        let mut folder_scans: Vec<(Folder, ScanResult)> = Vec::new();
        for folder in &selected {
            self.set_status(|st| st.phase = format!("Đang quét thư mục '{}'...", folder.name));
            let res = self.scan_and_cache(folder, full_verify)?;
            for w in res.warnings.iter().take(5) {
                logging::warn("scan", &format!("[{}] {}", folder.name, w));
            }
            folder_scans.push((folder.clone(), res));
        }
        let (new_entries, changes) = self.compute_changes(&old_manifest, &folder_scans);
        if changes.is_empty() {
            return Ok(SyncOutcome {
                status: "up_to_date".into(),
                session: None,
                message: "Không có thay đổi mới — chưa tạo phiên đồng bộ".into(),
            });
        }
        let total_bytes: u64 = changes
            .iter()
            .filter_map(|c| c.entry.as_ref())
            .filter(|e| e.kind == EntryKind::File)
            .map(|e| e.size)
            .sum();
        let file_count = changes.len() as u64;
        let total_files_selected: u64 = folder_scans.iter().map(|(_, r)| r.total_files).sum();
        logging::debug(
            "sync",
            &format!(
                "quét {} file trong {} thư mục, {} thay đổi",
                total_files_selected,
                selected.len(),
                changes.len()
            ),
        );
        self.set_status(|st| {
            st.phase = "Đang xin khóa phiên đồng bộ từ điều phối viên...".into();
            st.files_total = file_count;
            st.bytes_total = total_bytes;
        });

        let grant = self.acquire_sync_lock(local_rev)?;
        let new_digest = manifest_digest(&new_entries);
        let info = SessionInfo {
            session_id: grant.session_id.clone(),
            group_id: group.group_id.clone(),
            revision: grant.revision,
            base_revision: local_rev,
            source_device: cfg.device_id.clone(),
            manifest_digest: new_digest,
            status: "published".into(),
            total_bytes,
            change_count: changes.len() as u64,
            created_at: now_ms(),
            token: grant.token.clone(),
            coordinator_epoch: grant.epoch,
        };

        // Bao cho coordinator (neu khong phai chinh minh) truoc khi commit de coordinator biet phien.
        if grant.coordinator_id != cfg.device_id {
            if let Some((ip, port)) = self.find_peer_addr(&grant.coordinator_id) {
                if let Ok(mut c) = self.connect_addr(&ip, port) {
                    let _ = c.notify(Control::AnnounceSession { info: info.clone() });
                }
            }
        }

        if let Err(e) = self
            .db
            .lock()
            .unwrap()
            .commit_new_revision(&info, &new_entries, &changes)
        {
            self.cancel_lock(&grant.session_id);
            return Err(format!("không ghi nhận được phiên đồng bộ: {e}"));
        }
        let _ = self.update_config(|c| c.last_sync_at = Some(now_ms()));
        self.db.lock().unwrap().upsert_target(
            &info.session_id,
            &cfg.device_id,
            "success",
            total_bytes,
            total_bytes,
            None,
        );
        self.set_status(|st| {
            st.current_session = Some(info.session_id.clone());
            st.files_done = file_count;
            st.bytes_done = total_bytes;
            st.device_status
                .insert(cfg.device_id.clone(), "Đã phát hành".into());
        });
        self.notify_session_available(&info);
        // Khóa chỉ dùng để tuần tự hóa việc phát hành phiên. Phiên đã commit xong thì
        // nhả khóa (thông báo coordinator nếu cần) để máy khác/máy này phát hành phiên kế tiếp.
        self.cancel_lock(&grant.session_id);
        Ok(SyncOutcome {
            status: "published".into(),
            session: Some(info),
            message: String::new(),
        })
    }

    // ------------------------------------------------------------------
    // Coordinator / lock
    // ------------------------------------------------------------------

    pub fn candidate_addrs(&self) -> Vec<(String, u16)> {
        let mut out = self.manual_targets();
        for p in self.online_peers() {
            if !out
                .iter()
                .any(|(i, port)| *i == p.ip && *port == p.tcp_port)
            {
                out.push((p.ip, p.tcp_port));
            }
        }
        out
    }

    pub fn find_peer_addr(&self, device_id: &str) -> Option<(String, u16)> {
        let peers = self.peers.lock().unwrap();
        peers.get(device_id).map(|p| (p.ip.clone(), p.tcp_port))
    }

    fn send_lock_request(
        &self,
        ip: &str,
        port: u16,
        device_id: &str,
        base_revision: u64,
        fallback: bool,
        epoch: u64,
    ) -> Result<LockRespData, String> {
        let mut conn = self.connect_addr(ip, port)?;
        match conn.request(Control::RequestLock {
            device_id: device_id.to_string(),
            base_revision,
            fallback,
            epoch,
        })? {
            Control::LockResp {
                granted,
                session_id,
                revision,
                token,
                coordinator_id,
                epoch,
                error,
                ..
            } => Ok(LockRespData {
                granted,
                session_id,
                revision,
                token,
                coordinator_id,
                epoch,
                error,
            }),
            Control::Error { message } => Err(message),
            _ => Err("phản hồi khóa không hợp lệ".into()),
        }
    }

    fn send_takeover(
        &self,
        ip: &str,
        port: u16,
        coordinator_id: &str,
        epoch: u64,
    ) -> Result<(), String> {
        let mut conn = self.connect_addr(ip, port)?;
        conn.notify(Control::Takeover {
            coordinator_id: coordinator_id.to_string(),
            epoch,
        })
    }

    pub fn cancel_lock(&self, session_id: &str) {
        let cfg = self.config_snapshot();
        if let Some(g) = cfg.group {
            if g.coordinator_id == cfg.device_id || g.coordinator_id.is_empty() {
                self.db.lock().unwrap().release_lock(session_id);
                return;
            }
            if let Some((ip, port)) = self.find_peer_addr(&g.coordinator_id) {
                if let Ok(mut c) = self.connect_addr(&ip, port) {
                    let _ = c.notify(Control::CancelLock {
                        session_id: session_id.to_string(),
                    });
                }
            }
        }
        self.db.lock().unwrap().release_lock(session_id);
    }

    /// Xin khoa tao phien moi. Neu coordinator khong phan hoi: kiem tra tat ca may online cung o mot revision,
    /// bau coordinator moi (device_id nho nhat) va xin khoa voi epoch cao hon (fencing).
    fn acquire_sync_lock(&self, base_rev: u64) -> Result<LockGrant, String> {
        let cfg = self.config_snapshot();
        let group = cfg.group.clone().ok_or("chưa tham gia nhóm")?;
        let self_id = cfg.device_id.clone();
        if group.coordinator_id == self_id {
            let epoch = group.coordinator_epoch.max(1);
            let (sid, rev, token) = self.db.lock().unwrap().try_grant_lock(
                &group.group_id,
                base_rev,
                &self_id,
                LOCK_LEASE_MS,
                epoch,
            )?;
            return Ok(LockGrant {
                session_id: sid,
                revision: rev,
                token,
                coordinator_id: self_id,
                epoch,
            });
        }
        // Thu coordinator hien tai (neu da biet)
        if !group.coordinator_id.is_empty() {
            if let Some((ip, port)) = self.find_peer_addr(&group.coordinator_id) {
                match self.send_lock_request(
                    &ip,
                    port,
                    &self_id,
                    base_rev,
                    false,
                    group.coordinator_epoch,
                ) {
                    Ok(resp) => {
                        if resp.granted {
                            return Ok(LockGrant {
                                session_id: resp.session_id,
                                revision: resp.revision,
                                token: resp.token,
                                coordinator_id: resp.coordinator_id,
                                epoch: resp.epoch,
                            });
                        }
                        return Err(resp
                            .error
                            .unwrap_or_else(|| "điều phối viên từ chối cấp khóa".into()));
                    }
                    Err(e) => {
                        logging::warn(
                            "coordinator",
                            &format!("không gọi được coordinator {}: {e}", group.coordinator_id),
                        );
                    }
                }
            }
        }
        // Failover: thu thap thong tin tat ca may reachable
        let mut reachable: Vec<(String, u16, crate::node::InfoLite)> = Vec::new();
        for (ip, port) in self.candidate_addrs() {
            if ip == "127.0.0.1" && port == self.own_tcp_port.get() {
                continue;
            }
            if let Ok(info) = self.peer_info_at(&ip, port) {
                if info.device_id == self_id {
                    continue;
                }
                self.record_peer_seen(
                    &info.device_id,
                    &info.device_name,
                    &info.app_version,
                    info.revision,
                    &ip,
                    port,
                    false,
                );
                reachable.push((ip, port, info));
            }
        }
        if reachable.is_empty() {
            return Err(
                "không kết nối được điều phối viên và không có máy nào khác trong nhóm".into(),
            );
        }
        for (_, _, info) in &reachable {
            if let Some(active) = &info.active_session {
                if !active.is_empty() {
                    return Err("nhóm đang có phiên đồng bộ khác chưa hoàn tất".into());
                }
            }
            if info.revision != base_rev {
                return Err(format!(
                    "máy {} đang ở revision {} khác với máy này ({}); hãy đồng bộ trước khi phát hành",
                    info.device_name, info.revision, base_rev
                ));
            }
        }
        let mut ids: Vec<String> = reachable
            .iter()
            .map(|(_, _, i)| i.device_id.clone())
            .collect();
        ids.push(self_id.clone());
        ids.sort();
        let elected = ids[0].clone();
        let new_epoch = group.coordinator_epoch.max(1) + 1;
        let grant = if elected == self_id {
            let (sid, rev, token) = self.db.lock().unwrap().try_grant_lock(
                &group.group_id,
                base_rev,
                &self_id,
                LOCK_LEASE_MS,
                new_epoch,
            )?;
            for (ip, port, _) in &reachable {
                let _ = self.send_takeover(ip, *port, &self_id, new_epoch);
            }
            LockGrant {
                session_id: sid,
                revision: rev,
                token,
                coordinator_id: self_id.clone(),
                epoch: new_epoch,
            }
        } else {
            let Some((eip, eport, _)) = reachable
                .iter()
                .find(|(_, _, i)| i.device_id == elected)
                .map(|(ip, p, i)| (ip.clone(), *p, i.clone()))
            else {
                return Err("không tìm thấy điều phối viên mới".into());
            };
            let resp = self.send_lock_request(&eip, eport, &self_id, base_rev, true, new_epoch)?;
            if !resp.granted {
                return Err(resp
                    .error
                    .unwrap_or_else(|| "điều phối viên mới từ chối cấp khóa".into()));
            }
            for (ip, port, info) in &reachable {
                if info.device_id != elected {
                    let _ = self.send_takeover(ip, *port, &resp.coordinator_id, resp.epoch);
                }
            }
            LockGrant {
                session_id: resp.session_id,
                revision: resp.revision,
                token: resp.token,
                coordinator_id: resp.coordinator_id,
                epoch: resp.epoch,
            }
        };
        let gid = grant.coordinator_id.clone();
        let ep = grant.epoch;
        self.update_config(|c| {
            if let Some(g) = c.group.as_mut() {
                g.coordinator_id = gid;
                g.coordinator_epoch = ep;
            }
        })?;
        self.push_event(
            "INFO",
            &format!(
                "Điều phối viên mới được bầu: {} (epoch {})",
                grant.coordinator_id, grant.epoch
            ),
        );
        Ok(grant)
    }

    /// Xu ly RequestLock tren may nay (coordinator hoac tiep nhan failover).
    pub(crate) fn handle_request_lock(
        &self,
        device_id: &str,
        base_revision: u64,
        fallback: bool,
        epoch: u64,
    ) -> Control {
        let deny = |msg: String, coord: &str, ep: u64, active: Option<String>| Control::LockResp {
            granted: false,
            session_id: String::new(),
            revision: 0,
            token: String::new(),
            coordinator_id: coord.to_string(),
            epoch: ep,
            error: Some(msg),
            active_session: active,
        };
        let cfg = self.config_snapshot();
        let Some(group) = cfg.group.clone() else {
            return deny("máy chưa tham gia nhóm".into(), "", 0, None);
        };
        if device_id.len() > 64 || device_id.is_empty() {
            return deny(
                "device id không hợp lệ".into(),
                &group.coordinator_id,
                group.coordinator_epoch,
                None,
            );
        }
        if self.db.lock().unwrap().is_device_revoked(device_id) {
            return deny(
                "thiết bị đã bị thu hồi khỏi nhóm".into(),
                &group.coordinator_id,
                group.coordinator_epoch,
                None,
            );
        }
        if device_id == cfg.device_id {
            return deny(
                "không tự xin khóa qua mạng".into(),
                &cfg.device_id,
                group.coordinator_epoch,
                None,
            );
        }
        let self_id = cfg.device_id.clone();
        let is_coordinator = group.coordinator_id == self_id || group.coordinator_id.is_empty();
        if !is_coordinator && !fallback {
            return deny(
                "không phải điều phối viên hiện tại của nhóm".into(),
                &group.coordinator_id,
                group.coordinator_epoch,
                None,
            );
        }
        let mut used_epoch = group.coordinator_epoch;
        if fallback && epoch > group.coordinator_epoch {
            used_epoch = epoch;
            if self
                .update_config(|c| {
                    if let Some(g) = c.group.as_mut() {
                        g.coordinator_id = self_id.clone();
                        g.coordinator_epoch = epoch;
                    }
                })
                .is_err()
            {
                return deny(
                    "không lưu được thay đổi điều phối viên".into(),
                    &group.coordinator_id,
                    group.coordinator_epoch,
                    None,
                );
            }
            self.push_event("INFO", &format!("Tiếp nhận vai trò điều phối viên (epoch {epoch}) do coordinator cũ không phản hồi"));
        }
        let res = self.db.lock().unwrap().try_grant_lock(
            &group.group_id,
            base_revision,
            device_id,
            LOCK_LEASE_MS,
            used_epoch,
        );
        match res {
            Ok((sid, rev, token)) => Control::LockResp {
                granted: true,
                session_id: sid,
                revision: rev,
                token,
                coordinator_id: self_id,
                epoch: used_epoch,
                error: None,
                active_session: None,
            },
            Err(e) => {
                let active = self.db.lock().unwrap().meta_get("active_session_id");
                deny(e, &self_id, used_epoch, active)
            }
        }
    }

    pub fn notify_session_available(&self, info: &SessionInfo) {
        for (ip, port) in self.candidate_addrs() {
            if ip == "127.0.0.1" && port == self.own_tcp_port.get() {
                continue;
            }
            if let Ok(mut conn) = self.connect_addr(&ip, port) {
                let _ = conn.notify(Control::SessionAvail { info: info.clone() });
            }
        }
    }

    // ------------------------------------------------------------------
    // Phuc vu file cho may khac
    // ------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn serve_file_request(
        &self,
        ch: &mut SecureChannel,
        id: u32,
        revision: u64,
        folder_id: &str,
        path: &str,
        hash: &str,
        offset: u64,
    ) {
        let fail = |ch: &mut SecureChannel, id: u32, msg: String| {
            let _ = ch.send_ctrl(&Control::FileError {
                id: Some(id),
                message: msg,
            });
        };
        if util::validate_rel_path(path).is_err() {
            return fail(ch, id, "đường dẫn không hợp lệ".into());
        }
        let folder = match self.db.lock().unwrap().get_folder(folder_id) {
            Some(f) => f,
            None => return fail(ch, id, "không có ánh xạ thư mục".into()),
        };
        if util::ensure_no_reparse_ancestors(Path::new(&folder.local_path), path).is_err() {
            return fail(ch, id, "đường dẫn đi qua symlink/junction".into());
        }
        let root = Path::new(&folder.local_path);
        // Nguồn 1: file hiện tại nếu manifest hiện tại (hoặc revision yêu cầu) khớp hash.
        // Máy nguồn chỉ giữ manifest mới nhất, nên yêu cầu revision cũ vẫn được phục vụ
        // miễn là nội dung theo hash vẫn còn.
        let mut source: Option<(PathBuf, u64)> = None;
        if let Some(entry) = self
            .db
            .lock()
            .unwrap()
            .get_manifest_entry(revision, folder_id, path)
        {
            if entry.kind == EntryKind::File && entry.hash == hash {
                if let Ok(t) = util::safe_join(root, path) {
                    if let Ok(md) = fs::symlink_metadata(&t) {
                        if md.is_file() && !util::is_reparse_meta(&md) && md.len() == entry.size {
                            source = Some((t, entry.size));
                        }
                    }
                }
            }
        }
        // Nguồn 2: bản backup (file đã bị thay thế/xóa ở revision sau) — tìm theo hash.
        if source.is_none() {
            let backups = self.db.lock().unwrap().list_backups();
            for b in backups {
                if b.folder_id != folder_id || b.original_path != path {
                    continue;
                }
                let Ok(bt) = util::safe_join(&self.paths.backups_dir, &b.backup_rel) else {
                    continue;
                };
                let Ok((_, h)) = scan::hash_file(&bt, crate::backup::COPY_BUF) else {
                    continue;
                };
                if h == hash {
                    if let Ok(md) = fs::symlink_metadata(&bt) {
                        if md.is_file() {
                            source = Some((bt, md.len()));
                        }
                    }
                    break;
                }
            }
        }
        let Some((target, size)) = source else {
            return fail(
                ch,
                id,
                "không có file này trong manifest của revision yêu cầu".into(),
            );
        };
        if offset > size {
            return fail(ch, id, "offset vượt quá kích thước file".into());
        }
        let mut file = match File::open(&target) {
            Ok(f) => f,
            Err(e) => return fail(ch, id, format!("không mở được file nguồn: {e}")),
        };
        if offset > 0 && file.seek(SeekFrom::Start(offset)).is_err() {
            return fail(ch, id, "không đặt được vị trí đọc".into());
        }
        if ch
            .send_ctrl(&Control::FileStart {
                id,
                size,
                hash: hash.to_string(),
            })
            .is_err()
        {
            return;
        }
        let settings = self.config_snapshot().settings;
        let chunk = (settings.buffer_kb as usize)
            .saturating_mul(1024)
            .clamp(16 * 1024, CHUNK_SIZE);
        let mut buf = vec![0u8; chunk];
        let mut pos = offset;
        let throttled = settings.bandwidth_limit_kbps > 0;
        let rate_bytes_per_sec = settings.bandwidth_limit_kbps as f64 * 1024.0;
        let started = Instant::now();
        let mut sent: u64 = 0;
        loop {
            let n = match file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) => {
                    let _ = ch.send_ctrl(&Control::FileError {
                        id: Some(id),
                        message: format!("lỗi đọc file nguồn: {e}"),
                    });
                    return;
                }
            };
            if ch.send_chunk(id, pos, &buf[..n]).is_err() {
                return;
            }
            pos += n as u64;
            sent += n as u64;
            if throttled {
                let expected = sent as f64 / rate_bytes_per_sec;
                let elapsed = started.elapsed().as_secs_f64();
                if expected > elapsed {
                    let sleep_ms = ((expected - elapsed) * 1000.0).min(500.0) as u64;
                    if sleep_ms > 0 {
                        std::thread::sleep(Duration::from_millis(sleep_ms));
                    }
                }
            }
        }
        let _ = ch.send_ctrl(&Control::FileEnd {
            id,
            hash: hash.to_string(),
        });
        let _ = ch.flush();
    }
}

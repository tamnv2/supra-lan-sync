//! Kieu du lieu dung chung.

use serde::{Deserialize, Serialize};

pub const APP_NAME: &str = "Supra LAN Sync";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const PROTOCOL_VERSION: u32 = 3;
/// Do dai khoi du lieu truyen file (256 KiB).
pub const CHUNK_SIZE: usize = 256 * 1024;
/// Kich thuoc frame ma hoa toi da (JSON dieu khien hoac chunk + overhead).
pub const MAX_FRAME_LEN: usize = 1024 * 1024 + 64 * 1024;
/// Kich thuoc frame handshake plaintext toi da.
pub const MAX_HANDSHAKE_LEN: usize = 8 * 1024;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    File,
    Dir,
}

impl EntryKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            EntryKind::File => "file",
            EntryKind::Dir => "dir",
        }
    }
    pub fn from_str(s: &str) -> Self {
        if s == "dir" {
            EntryKind::Dir
        } else {
            EntryKind::File
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileEntry {
    pub folder_id: String,
    /// Duong dan tuong doi, phan tach bang `/`, khong co thanh phan `..`.
    pub path: String,
    pub kind: EntryKind,
    pub size: u64,
    pub mtime_ms: i64,
    /// Hash BLAKE3 hex cua noi dung file; rong voi thu muc.
    pub hash: String,
}

impl FileEntry {
    /// Khoa so sanh noi dung: chi gom kind, size, hash (bo qua mtime).
    pub fn content_eq(&self, other: &FileEntry) -> bool {
        self.kind == other.kind && self.size == other.size && self.hash == other.hash
    }
}

/// Tinh digest manifest (BLAKE3) tu danh sach entry, khong phu thuoc thu tu dau vao.
pub fn manifest_digest(entries: &[FileEntry]) -> String {
    let mut sorted: Vec<&FileEntry> = entries.iter().collect();
    sorted.sort_by(|a, b| (&a.folder_id, &a.path).cmp(&(&b.folder_id, &b.path)));
    let mut h = blake3::Hasher::new();
    h.update(b"supra-lan-sync manifest v1");
    for e in sorted {
        h.update(&(e.folder_id.len() as u32).to_be_bytes());
        h.update(e.folder_id.as_bytes());
        h.update(&(e.path.len() as u32).to_be_bytes());
        h.update(e.path.as_bytes());
        h.update(e.kind.as_str().as_bytes());
        h.update(&e.size.to_be_bytes());
        h.update(&(e.hash.len() as u32).to_be_bytes());
        h.update(e.hash.as_bytes());
    }
    h.finalize().to_hex().to_string()
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ChangeKind {
    Upsert,
    Delete,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Change {
    pub folder_id: String,
    pub path: String,
    pub kind: ChangeKind,
    /// Chi co khi kind = Upsert.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<FileEntry>,
}

impl Change {
    pub fn target_key(&self) -> (String, String) {
        (self.folder_id.clone(), self.path.clone())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionInfo {
    pub session_id: String,
    pub group_id: String,
    pub revision: u64,
    pub base_revision: u64,
    pub source_device: String,
    pub manifest_digest: String,
    pub status: String,
    pub total_bytes: u64,
    pub change_count: u64,
    pub created_at: i64,
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub coordinator_epoch: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionDetail {
    #[serde(flatten)]
    pub info: SessionInfo,
    pub changes: Vec<Change>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct FolderInfo {
    pub folder_id: String,
    pub name: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub local_path: String,
    #[serde(default)]
    pub exclusions: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct RuntimeStatus {
    pub phase: String,
    pub syncing: bool,
    pub files_total: u64,
    pub files_done: u64,
    pub bytes_total: u64,
    pub bytes_done: u64,
    pub speed_bps: f64,
    pub eta_sec: Option<u64>,
    pub error: Option<String>,
    pub last_result: Option<String>,
    pub started_at: Option<i64>,
    pub current_session: Option<String>,
    pub current_revision: u64,
    pub conflict_count: u64,
    pub device_status: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UiEvent {
    pub time: i64,
    pub level: String,
    pub message: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PeerRecord {
    pub device_id: String,
    pub name: String,
    pub ip: String,
    pub tcp_port: u16,
    pub app_version: String,
    pub revision: u64,
    pub last_seen: i64,
    pub manual: bool,
}

impl PeerRecord {
    pub fn addr(&self) -> String {
        format!("{}:{}", self.ip, self.tcp_port)
    }
    pub fn online(&self, now: i64, timeout_ms: i64) -> bool {
        self.manual || now - self.last_seen <= timeout_ms
    }
}

/// Thong tin mot ban backup de hien thi/khoi phuc.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BackupRecord {
    pub id: i64,
    pub session_id: String,
    pub folder_id: String,
    pub original_path: String,
    pub backup_rel: String,
    pub reason: String,
    pub size: u64,
    pub created_at: i64,
    pub expires_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConflictRecord {
    pub id: i64,
    pub session_id: String,
    pub revision: u64,
    pub folder_id: String,
    pub path: String,
    pub reason: String,
    pub created_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionTargetRecord {
    pub session_id: String,
    pub device_id: String,
    pub status: String,
    pub received_bytes: u64,
    pub total_bytes: u64,
    pub error: Option<String>,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FolderStats {
    pub folder_id: String,
    pub name: String,
    pub local_path: String,
    pub enabled: bool,
    pub exclusions: Vec<String>,
    pub indexed_files: u64,
    pub indexed_bytes: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionRow {
    pub info: SessionInfo,
    pub changes_json: String,
}

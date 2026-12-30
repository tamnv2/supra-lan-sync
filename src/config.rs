//! Cau hinh ung dung va duong dan du lieu cuc bo.

use crate::model::APP_NAME;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PerfMode {
    Saver,
    Balanced,
    Max,
}

impl PerfMode {
    pub fn label(&self) -> &'static str {
        match self {
            PerfMode::Saver => "Tiết kiệm",
            PerfMode::Balanced => "Cân bằng",
            PerfMode::Max => "Tốc độ tối đa",
        }
    }
    pub fn defaults(&self) -> (u32, u64, u32, String) {
        match self {
            PerfMode::Saver => (1, 32, 1, "below_normal".to_string()),
            PerfMode::Balanced => (2, 128, 2, "normal".to_string()),
            PerfMode::Max => (4, 512, 0, "above_normal".to_string()),
        }
    }
    pub fn parse(s: &str) -> PerfMode {
        match s {
            "saver" => PerfMode::Saver,
            "max" => PerfMode::Max,
            _ => PerfMode::Balanced,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default = "default_mode")]
    pub mode: PerfMode,
    #[serde(default = "default_tasks")]
    pub max_transfer_tasks: u32,
    /// 0 = khong gioi han (KB/giay nguoi dung cau hinh).
    #[serde(default)]
    pub bandwidth_limit_kbps: u64,
    #[serde(default = "default_buffer_kb")]
    pub buffer_kb: u64,
    /// 0 = tu dong theo so nhan CPU.
    #[serde(default = "default_hash_tasks")]
    pub hash_tasks: u32,
    #[serde(default = "default_priority")]
    pub process_priority: String,
    #[serde(default = "default_backup_days")]
    pub backup_days: u32,
    #[serde(default = "default_backup_max_mb")]
    pub backup_max_mb: u64,
    #[serde(default)]
    pub autostart: bool,
    #[serde(default = "default_true")]
    pub minimize_to_tray: bool,
    #[serde(default)]
    pub debug_log: bool,
    #[serde(default = "default_tcp_port")]
    pub tcp_port: u16,
    #[serde(default = "default_udp_port")]
    pub udp_port: u16,
    #[serde(default = "default_true")]
    pub discovery_enabled: bool,
    #[serde(default = "default_maintenance_ms")]
    pub maintenance_ms: u64,
    /// So byte toi da xu ly trong mot lan gui file (0 = khong thay doi).
    #[serde(default)]
    pub max_session_bytes: u64,
}

fn default_mode() -> PerfMode {
    PerfMode::Balanced
}
fn default_tasks() -> u32 {
    2
}
fn default_buffer_kb() -> u64 {
    128
}
fn default_hash_tasks() -> u32 {
    2
}
fn default_priority() -> String {
    "normal".into()
}
fn default_backup_days() -> u32 {
    7
}
fn default_backup_max_mb() -> u64 {
    5120
}
fn default_true() -> bool {
    true
}
fn default_tcp_port() -> u16 {
    47812
}
fn default_udp_port() -> u16 {
    47811
}
fn default_maintenance_ms() -> u64 {
    5000
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            mode: default_mode(),
            max_transfer_tasks: default_tasks(),
            bandwidth_limit_kbps: 0,
            buffer_kb: default_buffer_kb(),
            hash_tasks: default_hash_tasks(),
            process_priority: default_priority(),
            backup_days: default_backup_days(),
            backup_max_mb: default_backup_max_mb(),
            autostart: false,
            minimize_to_tray: true,
            debug_log: false,
            tcp_port: default_tcp_port(),
            udp_port: default_udp_port(),
            discovery_enabled: true,
            maintenance_ms: default_maintenance_ms(),
            max_session_bytes: 0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct GroupConfig {
    pub group_id: String,
    pub name: String,
    pub coordinator_id: String,
    pub coordinator_epoch: u64,
    pub joined_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub device_name: String,
    #[serde(default)]
    pub group: Option<GroupConfig>,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub manual_peers: Vec<String>,
    #[serde(default)]
    pub join_root: Option<String>,
    #[serde(default)]
    pub last_sync_at: Option<i64>,
    /// Danh dau thiet bi da hoan tat baseline cho group hien tai (chi thong tin, su that nam trong meta DB).
    #[serde(default)]
    pub group_code_hint: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        let host = std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_else(|_| "Windows-PC".to_string());
        let short: String = host.chars().take(24).collect();
        AppConfig {
            device_id: crate::util::random_hex(8),
            device_name: short,
            group: None,
            settings: Settings::default(),
            manual_peers: Vec::new(),
            join_root: None,
            last_sync_at: None,
            group_code_hint: None,
        }
    }
}

impl AppConfig {
    pub fn apply_mode_defaults(&mut self, mode: PerfMode) {
        let (tasks, buffer_kb, hash, prio) = mode.defaults();
        self.settings.mode = mode;
        self.settings.max_transfer_tasks = tasks;
        self.settings.buffer_kb = buffer_kb;
        self.settings.hash_tasks = hash;
        self.settings.process_priority = prio;
    }
}

#[derive(Clone, Debug)]
pub struct AppPaths {
    pub root: PathBuf,
    pub config_file: PathBuf,
    pub identity_file: PathBuf,
    pub group_key_file: PathBuf,
    pub db_file: PathBuf,
    pub logs_dir: PathBuf,
    pub backups_dir: PathBuf,
    pub staging_dir: PathBuf,
    pub diagnostics_dir: PathBuf,
}

impl AppPaths {
    pub fn resolve(root_override: Option<PathBuf>) -> AppPaths {
        let root = root_override
            .or_else(|| std::env::var("SUPRA_LAN_SYNC_HOME").ok().map(PathBuf::from))
            .unwrap_or_else(default_root);
        let root = root;
        AppPaths {
            config_file: root.join("config.json"),
            identity_file: root.join("identity.bin"),
            group_key_file: root.join("group.key"),
            db_file: root.join("state.db"),
            logs_dir: root.join("logs"),
            backups_dir: root.join("backups"),
            staging_dir: root.join("staging"),
            diagnostics_dir: root.join("diagnostics"),
            root,
        }
    }

    pub fn ensure_dirs(&self) -> Result<(), String> {
        for d in [
            &self.root,
            &self.logs_dir,
            &self.backups_dir,
            &self.staging_dir,
            &self.diagnostics_dir,
        ] {
            std::fs::create_dir_all(d)
                .map_err(|e| format!("khong tao duoc thu muc {}: {e}", d.display()))?;
        }
        Ok(())
    }

    pub fn load_config(&self) -> Result<AppConfig, String> {
        if !self.config_file.exists() {
            return Ok(AppConfig::default());
        }
        let data = std::fs::read_to_string(&self.config_file)
            .map_err(|e| format!("doc config loi: {e}"))?;
        serde_json::from_str(&data).map_err(|e| format!("config.json khong hop le: {e}"))
    }

    pub fn save_config(&self, cfg: &AppConfig) -> Result<(), String> {
        std::fs::create_dir_all(&self.root).map_err(|e| e.to_string())?;
        let data = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
        let tmp = self.config_file.with_extension("json.tmp");
        std::fs::write(&tmp, data).map_err(|e| e.to_string())?;
        if self.config_file.exists() {
            let _ = std::fs::remove_file(&self.config_file);
        }
        std::fs::rename(&tmp, &self.config_file).map_err(|e| format!("ghi config loi: {e}"))
    }
}

pub fn default_root() -> PathBuf {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        return Path::new(&local).join(APP_NAME.replace(' ', ""));
    }
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        return Path::new(&xdg).join("supra-lan-sync");
    }
    PathBuf::from(".supra-lan-sync")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip_and_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::resolve(Some(dir.path().to_path_buf()));
        paths.ensure_dirs().unwrap();
        let mut cfg = AppConfig::default();
        cfg.device_name = "May-Test".into();
        cfg.apply_mode_defaults(PerfMode::Max);
        paths.save_config(&cfg).unwrap();
        let loaded = paths.load_config().unwrap();
        assert_eq!(loaded.device_name, "May-Test");
        assert_eq!(loaded.settings.mode, PerfMode::Max);
        assert_eq!(loaded.settings.max_transfer_tasks, 4);
    }
}

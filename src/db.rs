//! Lop SQLite luu trang thai cuc bo.

use crate::model::*;
use crate::util::now_ms;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashMap;
use std::path::Path;

#[derive(Clone, Debug)]
pub struct Folder {
    pub folder_id: String,
    pub name: String,
    pub local_path: String,
    pub enabled: bool,
    pub exclusions: Vec<String>,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScanRow {
    pub path: String,
    pub kind: EntryKind,
    pub size: u64,
    pub mtime_ms: i64,
    pub ctime_ms: i64,
    pub file_id: String,
    pub hash: String,
}

impl ScanRow {
    pub fn matches_meta(
        &self,
        kind: EntryKind,
        size: u64,
        mtime_ms: i64,
        ctime_ms: i64,
        file_id: &str,
    ) -> bool {
        self.kind == kind
            && self.size == size
            && self.mtime_ms == mtime_ms
            && self.ctime_ms == ctime_ms
            && self.file_id == file_id
    }
}

pub struct Database {
    conn: Connection,
}

impl Database {
    pub fn open(path: &Path) -> Result<Database, String> {
        let conn = Connection::open(path).map_err(|e| format!("mo sqlite loi: {e}"))?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;")
            .map_err(|e| format!("pragma sqlite loi: {e}"))?;
        let db = Database { conn };
        db.migrate()?;
        Ok(db)
    }

    pub fn open_in_memory() -> Result<Database, String> {
        let conn = Connection::open_in_memory().map_err(|e| e.to_string())?;
        let db = Database { conn };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&self) -> Result<(), String> {
        self.conn
            .execute_batch(
                r#"
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS folders (
  folder_id TEXT PRIMARY KEY, name TEXT NOT NULL, local_path TEXT NOT NULL,
  enabled INTEGER NOT NULL DEFAULT 1, exclusions TEXT NOT NULL DEFAULT '[]', created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS local_scan (
  folder_id TEXT NOT NULL, path TEXT NOT NULL, kind TEXT NOT NULL, size INTEGER NOT NULL,
  mtime_ms INTEGER NOT NULL, ctime_ms INTEGER NOT NULL DEFAULT 0, file_id TEXT NOT NULL DEFAULT '',
  hash TEXT NOT NULL, PRIMARY KEY(folder_id, path)
);
CREATE TABLE IF NOT EXISTS manifests (
  revision INTEGER NOT NULL, folder_id TEXT NOT NULL, path TEXT NOT NULL, kind TEXT NOT NULL,
  size INTEGER NOT NULL, mtime_ms INTEGER NOT NULL, hash TEXT NOT NULL,
  PRIMARY KEY(revision, folder_id, path)
);
CREATE TABLE IF NOT EXISTS manifest_meta (revision INTEGER PRIMARY KEY, digest TEXT NOT NULL, created_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS sessions (
  session_id TEXT PRIMARY KEY, group_id TEXT NOT NULL, revision INTEGER NOT NULL, base_revision INTEGER NOT NULL,
  source_device TEXT NOT NULL, manifest_digest TEXT NOT NULL, status TEXT NOT NULL,
  total_bytes INTEGER NOT NULL DEFAULT 0, change_count INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL, token TEXT NOT NULL DEFAULT '', coordinator_epoch INTEGER NOT NULL DEFAULT 0,
  changes_json TEXT NOT NULL DEFAULT '[]'
);
CREATE TABLE IF NOT EXISTS session_targets (
  session_id TEXT NOT NULL, device_id TEXT NOT NULL, status TEXT NOT NULL,
  received_bytes INTEGER NOT NULL DEFAULT 0, total_bytes INTEGER NOT NULL DEFAULT 0,
  error TEXT, updated_at INTEGER NOT NULL, PRIMARY KEY(session_id, device_id)
);
CREATE TABLE IF NOT EXISTS applied_sessions (
  session_id TEXT PRIMARY KEY, revision INTEGER NOT NULL, source_device TEXT NOT NULL, applied_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS conflicts (
  id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT NOT NULL, revision INTEGER NOT NULL,
  folder_id TEXT NOT NULL, path TEXT NOT NULL, reason TEXT NOT NULL, created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS backups (
  id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT NOT NULL, folder_id TEXT NOT NULL,
  original_path TEXT NOT NULL, backup_rel TEXT NOT NULL, reason TEXT NOT NULL,
  size INTEGER NOT NULL, created_at INTEGER NOT NULL, expires_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS journal (
  id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT NOT NULL, op TEXT NOT NULL,
  folder_id TEXT NOT NULL, path TEXT NOT NULL, backup_rel TEXT,
  expected_hash TEXT NOT NULL DEFAULT '', had_backup INTEGER NOT NULL DEFAULT 0,
  state TEXT NOT NULL, created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS devices (
  device_id TEXT PRIMARY KEY, name TEXT NOT NULL DEFAULT '', ip TEXT NOT NULL DEFAULT '',
  tcp_port INTEGER NOT NULL DEFAULT 0, app_version TEXT NOT NULL DEFAULT '', revision INTEGER NOT NULL DEFAULT 0,
  last_seen INTEGER NOT NULL DEFAULT 0, online INTEGER NOT NULL DEFAULT 0,
  status TEXT NOT NULL DEFAULT '', revoked INTEGER NOT NULL DEFAULT 0
);
"#,
            )
            .map_err(|e| format!("migrate sqlite loi: {e}"))
    }

    // ---------- meta ----------
    pub fn meta_get(&self, key: &str) -> Option<String> {
        self.conn
            .query_row("SELECT value FROM meta WHERE key=?1", params![key], |r| {
                r.get::<_, String>(0)
            })
            .optional()
            .ok()
            .flatten()
    }

    pub fn meta_set(&self, key: &str, value: &str) {
        let _ = self.conn.execute(
            "INSERT INTO meta(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        );
    }

    pub fn meta_del(&self, key: &str) {
        let _ = self
            .conn
            .execute("DELETE FROM meta WHERE key=?1", params![key]);
    }

    pub fn current_revision(&self) -> u64 {
        self.meta_get("current_revision")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
    }

    pub fn set_current_revision(&self, rev: u64) {
        self.meta_set("current_revision", &rev.to_string());
    }

    pub fn manifest_digest(&self) -> String {
        self.meta_get("manifest_digest")
            .unwrap_or_else(|| manifest_digest(&[]))
    }

    // ---------- folders ----------
    pub fn add_folder(
        &self,
        folder_id: &str,
        name: &str,
        local_path: &str,
        exclusions: &[String],
    ) -> Result<(), String> {
        let excl = serde_json::to_string(exclusions).map_err(|e| e.to_string())?;
        self.conn
            .execute(
                "INSERT INTO folders(folder_id,name,local_path,enabled,exclusions,created_at) VALUES(?1,?2,?3,1,?4,?5)",
                params![folder_id, name, local_path, excl, now_ms()],
            )
            .map(|_| ())
            .map_err(|e| format!("them thu muc loi: {e}"))
    }

    pub fn list_folders(&self) -> Vec<Folder> {
        let mut stmt = match self
            .conn
            .prepare("SELECT folder_id,name,local_path,enabled,exclusions,created_at FROM folders ORDER BY created_at, name")
        {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let rows = stmt
            .query_map([], |r| {
                let excl: String = r.get(4)?;
                Ok(Folder {
                    folder_id: r.get(0)?,
                    name: r.get(1)?,
                    local_path: r.get(2)?,
                    enabled: r.get::<_, i64>(3)? != 0,
                    exclusions: serde_json::from_str(&excl).unwrap_or_default(),
                    created_at: r.get(5)?,
                })
            })
            .ok();
        rows.map(|it| it.flatten().collect()).unwrap_or_default()
    }

    pub fn get_folder(&self, folder_id: &str) -> Option<Folder> {
        self.list_folders()
            .into_iter()
            .find(|f| f.folder_id == folder_id)
    }

    pub fn get_folder_by_path(&self, local_path: &str) -> Option<Folder> {
        let norm = normalize_local_path(local_path);
        self.list_folders()
            .into_iter()
            .find(|f| normalize_local_path(&f.local_path) == norm)
    }

    pub fn update_folder(
        &self,
        folder_id: &str,
        name: &str,
        local_path: &str,
        exclusions: &[String],
        enabled: bool,
    ) -> Result<(), String> {
        let excl = serde_json::to_string(exclusions).map_err(|e| e.to_string())?;
        let n = self
            .conn
            .execute(
                "UPDATE folders SET name=?2, local_path=?3, exclusions=?4, enabled=?5 WHERE folder_id=?1",
                params![folder_id, name, local_path, excl, if enabled { 1 } else { 0 }],
            )
            .map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("khong tim thay thu muc".into());
        }
        Ok(())
    }

    pub fn remove_folder(&self, folder_id: &str) -> Result<(), String> {
        self.conn
            .execute("DELETE FROM folders WHERE folder_id=?1", params![folder_id])
            .map_err(|e| e.to_string())?;
        let _ = self.conn.execute(
            "DELETE FROM local_scan WHERE folder_id=?1",
            params![folder_id],
        );
        // Published manifests are immutable.
        Ok(())
    }

    // ---------- local scan cache ----------
    pub fn load_scan(&self, folder_id: &str) -> HashMap<String, ScanRow> {
        let mut map = HashMap::new();
        let Ok(mut stmt) = self.conn.prepare("SELECT path,kind,size,mtime_ms,ctime_ms,file_id,hash FROM local_scan WHERE folder_id=?1") else {
            return map;
        };
        let rows = stmt.query_map(params![folder_id], |r| {
            Ok(ScanRow {
                path: r.get(0)?,
                kind: EntryKind::from_str(&r.get::<_, String>(1)?),
                size: r.get::<_, i64>(2)? as u64,
                mtime_ms: r.get(3)?,
                ctime_ms: r.get(4)?,
                file_id: r.get(5)?,
                hash: r.get(6)?,
            })
        });
        if let Ok(rows) = rows {
            for row in rows.flatten() {
                map.insert(row.path.clone(), row);
            }
        }
        map
    }

    pub fn save_scan(&mut self, folder_id: &str, rows: &[ScanRow]) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        tx.execute(
            "DELETE FROM local_scan WHERE folder_id=?1",
            params![folder_id],
        )
        .map_err(|e| e.to_string())?;
        {
            let mut stmt = tx
                .prepare("INSERT INTO local_scan(folder_id,path,kind,size,mtime_ms,ctime_ms,file_id,hash) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)")
                .map_err(|e| e.to_string())?;
            for r in rows {
                stmt.execute(params![
                    folder_id,
                    r.path,
                    r.kind.as_str(),
                    r.size as i64,
                    r.mtime_ms,
                    r.ctime_ms,
                    r.file_id,
                    r.hash
                ])
                .map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn upsert_scan_row(&mut self, folder_id: &str, r: &ScanRow) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO local_scan(folder_id,path,kind,size,mtime_ms,ctime_ms,file_id,hash) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
                 ON CONFLICT(folder_id,path) DO UPDATE SET kind=excluded.kind,size=excluded.size,mtime_ms=excluded.mtime_ms,ctime_ms=excluded.ctime_ms,file_id=excluded.file_id,hash=excluded.hash",
                params![folder_id, r.path, r.kind.as_str(), r.size as i64, r.mtime_ms, r.ctime_ms, r.file_id, r.hash],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_scan_row(&self, folder_id: &str, path: &str) {
        let _ = self.conn.execute(
            "DELETE FROM local_scan WHERE folder_id=?1 AND path=?2",
            params![folder_id, path],
        );
    }

    // ---------- manifests ----------
    pub fn load_manifest(&self, revision: u64) -> Vec<FileEntry> {
        let mut out = Vec::new();
        let Ok(mut stmt) = self.conn.prepare("SELECT folder_id,path,kind,size,mtime_ms,hash FROM manifests WHERE revision=?1 ORDER BY folder_id,path") else {
            return out;
        };
        let rows = stmt.query_map(params![revision as i64], |r| {
            Ok(FileEntry {
                folder_id: r.get(0)?,
                path: r.get(1)?,
                kind: EntryKind::from_str(&r.get::<_, String>(2)?),
                size: r.get::<_, i64>(3)? as u64,
                mtime_ms: r.get(4)?,
                hash: r.get(5)?,
            })
        });
        if let Ok(rows) = rows {
            out = rows.flatten().collect();
        }
        out
    }

    pub fn manifest_folders(&self, revision: u64) -> Vec<(String, u64, u64)> {
        let mut out = Vec::new();
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT folder_id, COUNT(CASE WHEN kind='file' THEN 1 END), COALESCE(SUM(CASE WHEN kind='file' THEN size ELSE 0 END),0) FROM manifests WHERE revision=?1 GROUP BY folder_id",
        ) else {
            return out;
        };
        if let Ok(rows) = stmt.query_map(params![revision as i64], |r| {
            Ok((
                r.get(0)?,
                r.get::<_, i64>(1)? as u64,
                r.get::<_, i64>(2)? as u64,
            ))
        }) {
            out = rows.flatten().collect();
        }
        out
    }

    /// Thay toan bo manifest cua mot revision (trong transaction rieng).
    pub fn replace_manifest(
        &mut self,
        revision: u64,
        entries: &[FileEntry],
        digest: &str,
    ) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        tx.execute(
            "DELETE FROM manifests WHERE revision=?1",
            params![revision as i64],
        )
        .map_err(|e| e.to_string())?;
        {
            let mut stmt = tx
                .prepare("INSERT OR REPLACE INTO manifests(revision,folder_id,path,kind,size,mtime_ms,hash) VALUES(?1,?2,?3,?4,?5,?6,?7)")
                .map_err(|e| e.to_string())?;
            for e in entries {
                stmt.execute(params![
                    revision as i64,
                    e.folder_id,
                    e.path,
                    e.kind.as_str(),
                    e.size as i64,
                    e.mtime_ms,
                    e.hash
                ])
                .map_err(|e| e.to_string())?;
            }
        }
        tx.execute(
            "INSERT INTO manifest_meta(revision,digest,created_at) VALUES(?1,?2,?3) ON CONFLICT(revision) DO UPDATE SET digest=excluded.digest",
            params![revision as i64, digest, now_ms()],
        )
        .map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM manifest_meta WHERE revision NOT IN (SELECT DISTINCT revision FROM manifests)", [])
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn prune_manifests(&self, keep_revision: u64) {
        let _ = self.conn.execute(
            "DELETE FROM manifests WHERE revision <> ?1",
            params![keep_revision as i64],
        );
        let _ = self.conn.execute(
            "DELETE FROM manifest_meta WHERE revision <> ?1",
            params![keep_revision as i64],
        );
    }

    pub fn manifest_meta_digest(&self, revision: u64) -> Option<String> {
        self.conn
            .query_row(
                "SELECT digest FROM manifest_meta WHERE revision=?1",
                params![revision as i64],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
    }

    // ---------- sessions ----------
    pub fn upsert_session(
        &self,
        info: &SessionInfo,
        changes: Option<&[Change]>,
    ) -> Result<(), String> {
        let changes_json = match changes {
            Some(c) => serde_json::to_string(c).map_err(|e| e.to_string())?,
            None => "[]".to_string(),
        };
        // Neu da co session va khong truyen changes moi thi giu nguyen changes_json cu.
        if changes.is_none() {
            let existing: Option<String> = self
                .conn
                .query_row(
                    "SELECT changes_json FROM sessions WHERE session_id=?1",
                    params![info.session_id],
                    |r| r.get(0),
                )
                .optional()
                .ok()
                .flatten();
            if existing.is_some() {
                self.conn
                    .execute(
                        "UPDATE sessions SET revision=?2, base_revision=?3, source_device=?4, manifest_digest=?5, status=?6, total_bytes=?7, change_count=?8, token=?9, coordinator_epoch=?10 WHERE session_id=?1",
                        params![
                            info.session_id,
                            info.revision as i64,
                            info.base_revision as i64,
                            info.source_device,
                            info.manifest_digest,
                            info.status,
                            info.total_bytes as i64,
                            info.change_count as i64,
                            info.token,
                            info.coordinator_epoch as i64
                        ],
                    )
                    .map_err(|e| e.to_string())?;
                return Ok(());
            }
        }
        self.conn
            .execute(
                "INSERT INTO sessions(session_id,group_id,revision,base_revision,source_device,manifest_digest,status,total_bytes,change_count,created_at,token,coordinator_epoch,changes_json)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
                 ON CONFLICT(session_id) DO UPDATE SET status=excluded.status, changes_json=CASE WHEN excluded.changes_json='[]' THEN sessions.changes_json ELSE excluded.changes_json END",
                params![
                    info.session_id,
                    info.group_id,
                    info.revision as i64,
                    info.base_revision as i64,
                    info.source_device,
                    info.manifest_digest,
                    info.status,
                    info.total_bytes as i64,
                    info.change_count as i64,
                    info.created_at,
                    info.token,
                    info.coordinator_epoch as i64,
                    changes_json
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_session(&self, session_id: &str) -> Option<SessionDetail> {
        self.conn
            .query_row(
                "SELECT session_id,group_id,revision,base_revision,source_device,manifest_digest,status,total_bytes,change_count,created_at,token,coordinator_epoch,changes_json FROM sessions WHERE session_id=?1",
                params![session_id],
                |r| {
                    let changes_json: String = r.get(12)?;
                    Ok(SessionDetail {
                        info: SessionInfo {
                            session_id: r.get(0)?,
                            group_id: r.get(1)?,
                            revision: r.get::<_, i64>(2)? as u64,
                            base_revision: r.get::<_, i64>(3)? as u64,
                            source_device: r.get(4)?,
                            manifest_digest: r.get(5)?,
                            status: r.get(6)?,
                            total_bytes: r.get::<_, i64>(7)? as u64,
                            change_count: r.get::<_, i64>(8)? as u64,
                            created_at: r.get(9)?,
                            token: r.get(10)?,
                            coordinator_epoch: r.get::<_, i64>(11)? as u64,
                        },
                        changes: serde_json::from_str(&changes_json).unwrap_or_default(),
                    })
                },
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn list_sessions_after(&self, after_revision: u64) -> Vec<SessionInfo> {
        let mut out = Vec::new();
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT session_id,group_id,revision,base_revision,source_device,manifest_digest,status,total_bytes,change_count,created_at,token,coordinator_epoch FROM sessions WHERE revision>?1 ORDER BY revision ASC, created_at ASC LIMIT 200",
        ) else {
            return out;
        };
        let rows = stmt.query_map(params![after_revision as i64], |r| {
            Ok(SessionInfo {
                session_id: r.get(0)?,
                group_id: r.get(1)?,
                revision: r.get::<_, i64>(2)? as u64,
                base_revision: r.get::<_, i64>(3)? as u64,
                source_device: r.get(4)?,
                manifest_digest: r.get(5)?,
                status: r.get(6)?,
                total_bytes: r.get::<_, i64>(7)? as u64,
                change_count: r.get::<_, i64>(8)? as u64,
                created_at: r.get(9)?,
                token: r.get(10)?,
                coordinator_epoch: r.get::<_, i64>(11)? as u64,
            })
        });
        if let Ok(rows) = rows {
            out = rows.flatten().collect();
        }
        out
    }

    pub fn recent_sessions(&self, limit: u32) -> Vec<SessionInfo> {
        let mut out = Vec::new();
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT session_id,group_id,revision,base_revision,source_device,manifest_digest,status,total_bytes,change_count,created_at,token,coordinator_epoch FROM sessions ORDER BY revision DESC, created_at DESC LIMIT ?1",
        ) else {
            return out;
        };
        let rows = stmt.query_map(params![limit as i64], |r| {
            Ok(SessionInfo {
                session_id: r.get(0)?,
                group_id: r.get(1)?,
                revision: r.get::<_, i64>(2)? as u64,
                base_revision: r.get::<_, i64>(3)? as u64,
                source_device: r.get(4)?,
                manifest_digest: r.get(5)?,
                status: r.get(6)?,
                total_bytes: r.get::<_, i64>(7)? as u64,
                change_count: r.get::<_, i64>(8)? as u64,
                created_at: r.get(9)?,
                token: r.get(10)?,
                coordinator_epoch: r.get::<_, i64>(11)? as u64,
            })
        });
        if let Ok(rows) = rows {
            out = rows.flatten().collect();
        }
        out
    }

    pub fn update_session_status(&self, session_id: &str, status: &str) {
        let _ = self.conn.execute(
            "UPDATE sessions SET status=?2 WHERE session_id=?1",
            params![session_id, status],
        );
    }

    pub fn session_count(&self) -> u64 {
        self.conn
            .query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0) as u64
    }

    // ---------- session targets ----------
    pub fn upsert_target(
        &self,
        session_id: &str,
        device_id: &str,
        status: &str,
        received: u64,
        total: u64,
        error: Option<&str>,
    ) {
        let _ = self.conn.execute(
            "INSERT INTO session_targets(session_id,device_id,status,received_bytes,total_bytes,error,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7)
             ON CONFLICT(session_id,device_id) DO UPDATE SET status=excluded.status,received_bytes=excluded.received_bytes,total_bytes=excluded.total_bytes,error=excluded.error,updated_at=excluded.updated_at",
            params![session_id, device_id, status, received as i64, total as i64, error, now_ms()],
        );
    }

    pub fn list_targets(&self, session_id: &str) -> Vec<SessionTargetRecord> {
        let mut out = Vec::new();
        let Ok(mut stmt) = self.conn.prepare("SELECT session_id,device_id,status,received_bytes,total_bytes,error,updated_at FROM session_targets WHERE session_id=?1 ORDER BY device_id") else {
            return out;
        };
        if let Ok(rows) = stmt.query_map(params![session_id], |r| {
            Ok(SessionTargetRecord {
                session_id: r.get(0)?,
                device_id: r.get(1)?,
                status: r.get(2)?,
                received_bytes: r.get::<_, i64>(3)? as u64,
                total_bytes: r.get::<_, i64>(4)? as u64,
                error: r.get(5)?,
                updated_at: r.get(6)?,
            })
        }) {
            out = rows.flatten().collect();
        }
        out
    }

    // ---------- applied sessions ----------
    pub fn mark_applied(&self, session_id: &str, revision: u64, source_device: &str) {
        let _ = self.conn.execute(
            "INSERT OR REPLACE INTO applied_sessions(session_id,revision,source_device,applied_at) VALUES(?1,?2,?3,?4)",
            params![session_id, revision as i64, source_device, now_ms()],
        );
    }

    // ---------- conflicts ----------
    pub fn replace_conflicts(
        &mut self,
        session_id: &str,
        revision: u64,
        items: &[(String, String, String)],
    ) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        tx.execute(
            "DELETE FROM conflicts WHERE session_id=?1",
            params![session_id],
        )
        .map_err(|e| e.to_string())?;
        for (folder_id, path, reason) in items {
            tx.execute(
                "INSERT INTO conflicts(session_id,revision,folder_id,path,reason,created_at) VALUES(?1,?2,?3,?4,?5,?6)",
                params![session_id, revision as i64, folder_id, path, reason, now_ms()],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn list_conflicts(&self) -> Vec<ConflictRecord> {
        let mut out = Vec::new();
        let Ok(mut stmt) = self.conn.prepare("SELECT id,session_id,revision,folder_id,path,reason,created_at FROM conflicts ORDER BY id") else {
            return out;
        };
        if let Ok(rows) = stmt.query_map([], |r| {
            Ok(ConflictRecord {
                id: r.get(0)?,
                session_id: r.get(1)?,
                revision: r.get::<_, i64>(2)? as u64,
                folder_id: r.get(3)?,
                path: r.get(4)?,
                reason: r.get(5)?,
                created_at: r.get(6)?,
            })
        }) {
            out = rows.flatten().collect();
        }
        out
    }

    pub fn clear_conflicts(&self, session_id: Option<&str>) {
        match session_id {
            Some(s) => {
                let _ = self
                    .conn
                    .execute("DELETE FROM conflicts WHERE session_id=?1", params![s]);
            }
            None => {
                let _ = self.conn.execute("DELETE FROM conflicts", []);
            }
        }
    }

    pub fn conflict_count(&self) -> u64 {
        self.conn
            .query_row("SELECT COUNT(*) FROM conflicts", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0) as u64
    }

    // ---------- backups ----------
    pub fn add_backup(
        &self,
        session_id: &str,
        folder_id: &str,
        original_path: &str,
        backup_rel: &str,
        reason: &str,
        size: u64,
        expires_at: i64,
    ) -> Result<i64, String> {
        self.conn
            .execute(
                "INSERT INTO backups(session_id,folder_id,original_path,backup_rel,reason,size,created_at,expires_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                params![session_id, folder_id, original_path, backup_rel, reason, size as i64, now_ms(), expires_at],
            )
            .map_err(|e| e.to_string())?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn list_backups(&self) -> Vec<BackupRecord> {
        let mut out = Vec::new();
        let Ok(mut stmt) = self.conn.prepare("SELECT id,session_id,folder_id,original_path,backup_rel,reason,size,created_at,expires_at FROM backups ORDER BY id DESC") else {
            return out;
        };
        if let Ok(rows) = stmt.query_map([], |r| {
            Ok(BackupRecord {
                id: r.get(0)?,
                session_id: r.get(1)?,
                folder_id: r.get(2)?,
                original_path: r.get(3)?,
                backup_rel: r.get(4)?,
                reason: r.get(5)?,
                size: r.get::<_, i64>(6)? as u64,
                created_at: r.get(7)?,
                expires_at: r.get(8)?,
            })
        }) {
            out = rows.flatten().collect();
        }
        out
    }

    pub fn get_backup(&self, id: i64) -> Option<BackupRecord> {
        self.list_backups().into_iter().find(|b| b.id == id)
    }

    pub fn delete_backup(&self, id: i64) {
        let _ = self
            .conn
            .execute("DELETE FROM backups WHERE id=?1", params![id]);
    }

    pub fn total_backup_bytes(&self) -> u64 {
        self.conn
            .query_row("SELECT COALESCE(SUM(size),0) FROM backups", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap_or(0) as u64
    }

    // ---------- journal ----------
    pub fn add_journal(
        &self,
        session_id: &str,
        op: &str,
        folder_id: &str,
        path: &str,
        backup_rel: Option<&str>,
        expected_hash: &str,
        had_backup: bool,
        state: &str,
    ) -> Result<i64, String> {
        self.conn
            .execute(
                "INSERT INTO journal(session_id,op,folder_id,path,backup_rel,expected_hash,had_backup,state,created_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![session_id, op, folder_id, path, backup_rel, expected_hash, if had_backup { 1 } else { 0 }, state, now_ms()],
            )
            .map_err(|e| e.to_string())?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn set_journal_state(&self, id: i64, state: &str) {
        let _ = self.conn.execute(
            "UPDATE journal SET state=?2 WHERE id=?1",
            params![id, state],
        );
    }

    pub fn list_journal(&self) -> Vec<JournalRow> {
        let mut out = Vec::new();
        let Ok(mut stmt) = self.conn.prepare("SELECT id,session_id,op,folder_id,path,backup_rel,expected_hash,had_backup,state,created_at FROM journal ORDER BY id") else {
            return out;
        };
        if let Ok(rows) = stmt.query_map([], |r| {
            Ok(JournalRow {
                id: r.get(0)?,
                session_id: r.get(1)?,
                op: r.get(2)?,
                folder_id: r.get(3)?,
                path: r.get(4)?,
                backup_rel: r.get(5)?,
                expected_hash: r.get(6)?,
                had_backup: r.get::<_, i64>(7)? != 0,
                state: r.get(8)?,
                created_at: r.get(9)?,
            })
        }) {
            out = rows.flatten().collect();
        }
        out
    }

    pub fn delete_journal(&self, id: i64) {
        let _ = self
            .conn
            .execute("DELETE FROM journal WHERE id=?1", params![id]);
    }

    pub fn delete_journal_session(&self, session_id: &str) {
        let _ = self.conn.execute(
            "DELETE FROM journal WHERE session_id=?1",
            params![session_id],
        );
    }

    // ---------- devices ----------
    pub fn upsert_device(&self, d: &PeerRecord, online: bool, status: &str) {
        let _ = self.conn.execute(
            "INSERT INTO devices(device_id,name,ip,tcp_port,app_version,revision,last_seen,online,status) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)
             ON CONFLICT(device_id) DO UPDATE SET name=excluded.name, ip=excluded.ip, tcp_port=excluded.tcp_port, app_version=excluded.app_version, revision=excluded.revision, last_seen=excluded.last_seen, online=excluded.online, status=excluded.status",
            params![
                d.device_id,
                d.name,
                d.ip,
                d.tcp_port as i64,
                d.app_version,
                d.revision as i64,
                d.last_seen,
                if online { 1 } else { 0 },
                status
            ],
        );
    }

    pub fn list_devices(&self) -> Vec<(PeerRecord, bool, String)> {
        let mut out = Vec::new();
        let Ok(mut stmt) = self.conn.prepare("SELECT device_id,name,ip,tcp_port,app_version,revision,last_seen,online,status FROM devices ORDER BY online DESC, name") else {
            return out;
        };
        if let Ok(rows) = stmt.query_map([], |r| {
            Ok((
                PeerRecord {
                    device_id: r.get(0)?,
                    name: r.get(1)?,
                    ip: r.get(2)?,
                    tcp_port: r.get::<_, i64>(3)? as u16,
                    app_version: r.get(4)?,
                    revision: r.get::<_, i64>(5)? as u64,
                    last_seen: r.get(6)?,
                    manual: false,
                },
                r.get::<_, i64>(7)? != 0,
                r.get(8)?,
            ))
        }) {
            out = rows.flatten().collect();
        }
        out
    }

    pub fn set_all_devices_offline(&self) {
        let _ = self.conn.execute("UPDATE devices SET online=0", []);
    }

    pub fn is_device_revoked(&self, device_id: &str) -> bool {
        self.conn
            .query_row(
                "SELECT revoked FROM devices WHERE device_id=?1",
                params![device_id],
                |r| r.get::<_, i64>(0),
            )
            .optional()
            .ok()
            .flatten()
            .map(|v| v != 0)
            .unwrap_or(false)
    }

    pub fn set_device_revoked(&self, device_id: &str, revoked: bool) {
        let _ = self.conn.execute(
            "INSERT INTO devices(device_id,revoked) VALUES(?1,?2) ON CONFLICT(device_id) DO UPDATE SET revoked=excluded.revoked",
            params![device_id, if revoked { 1 } else { 0 }],
        );
    }

    pub fn remove_device(&self, device_id: &str) {
        let _ = self
            .conn
            .execute("DELETE FROM devices WHERE device_id=?1", params![device_id]);
    }

    // ---------- cac thao tac giao dich cho dong bo ----------

    pub fn get_manifest_entry(
        &self,
        revision: u64,
        folder_id: &str,
        path: &str,
    ) -> Option<FileEntry> {
        // DB chỉ giữ manifest hiện tại; nếu revision yêu cầu là revision cũ (máy chậm
        // đang kéo bù nhiều phiên), tra trong manifest hiện tại và để bên gọi đối chiếu hash.
        self.conn
            .query_row(
                "SELECT folder_id,path,kind,size,mtime_ms,hash FROM manifests
                 WHERE revision = COALESCE(
                     (SELECT revision FROM manifests WHERE revision=?1 AND folder_id=?2 AND path=?3 LIMIT 1),
                     (SELECT CAST(value AS INTEGER) FROM meta WHERE key='current_revision'))
                   AND folder_id=?2 AND path=?3",
                params![revision as i64, folder_id, path],
                |r| {
                    Ok(FileEntry {
                        folder_id: r.get(0)?,
                        path: r.get(1)?,
                        kind: EntryKind::from_str(&r.get::<_, String>(2)?),
                        size: r.get::<_, i64>(3)? as u64,
                        mtime_ms: r.get(4)?,
                        hash: r.get(5)?,
                    })
                },
            )
            .optional()
            .ok()
            .flatten()
    }

    /// Xoa toan bo trang thai thuoc nhom (khi tao nhom moi / tham gia nhom khac / roi nhom).
    pub fn reset_group_data(&mut self) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        for t in [
            "folders",
            "local_scan",
            "manifests",
            "manifest_meta",
            "sessions",
            "session_targets",
            "applied_sessions",
            "conflicts",
            "journal",
        ] {
            tx.execute(&format!("DELETE FROM {t}"), [])
                .map_err(|e| e.to_string())?;
        }
        tx.execute("DELETE FROM devices", [])
            .map_err(|e| e.to_string())?;
        for k in [
            "reserved_revision",
            "current_revision",
            "manifest_digest",
            "active_session_id",
            "active_until",
            "active_token",
            "active_base",
        ] {
            tx.execute("DELETE FROM meta WHERE key=?1", params![k])
                .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())
    }

    fn tx_write_manifest(
        tx: &rusqlite::Transaction,
        revision: u64,
        entries: &[FileEntry],
        digest: &str,
    ) -> Result<(), String> {
        tx.execute(
            "DELETE FROM manifests WHERE revision=?1",
            params![revision as i64],
        )
        .map_err(|e| e.to_string())?;
        {
            let mut stmt = tx
                .prepare("INSERT OR REPLACE INTO manifests(revision,folder_id,path,kind,size,mtime_ms,hash) VALUES(?1,?2,?3,?4,?5,?6,?7)")
                .map_err(|e| e.to_string())?;
            for e in entries {
                stmt.execute(params![
                    revision as i64,
                    e.folder_id,
                    e.path,
                    e.kind.as_str(),
                    e.size as i64,
                    e.mtime_ms,
                    e.hash
                ])
                .map_err(|e| e.to_string())?;
            }
        }
        tx.execute(
            "INSERT INTO manifest_meta(revision,digest,created_at) VALUES(?1,?2,?3) ON CONFLICT(revision) DO UPDATE SET digest=excluded.digest",
            params![revision as i64, digest, now_ms()],
        )
        .map_err(|e| e.to_string())?;
        // Chi giu manifest hien tai de tiet kiem dung luong.
        tx.execute(
            "DELETE FROM manifests WHERE revision<>?1",
            params![revision as i64],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "DELETE FROM manifest_meta WHERE revision<>?1",
            params![revision as i64],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT INTO meta(key,value) VALUES('current_revision',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![revision.to_string()],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT INTO meta(key,value) VALUES('manifest_digest',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![digest],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn tx_upsert_session(
        tx: &rusqlite::Transaction,
        info: &SessionInfo,
        changes_json: &str,
        keep_changes_if_empty: bool,
    ) -> Result<(), String> {
        tx.execute(
            "INSERT INTO sessions(session_id,group_id,revision,base_revision,source_device,manifest_digest,status,total_bytes,change_count,created_at,token,coordinator_epoch,changes_json)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
             ON CONFLICT(session_id) DO UPDATE SET status=excluded.status, manifest_digest=excluded.manifest_digest,
               changes_json=CASE WHEN excluded.changes_json='[]' AND ?14=1 THEN sessions.changes_json ELSE excluded.changes_json END",
            params![
                info.session_id,
                info.group_id,
                info.revision as i64,
                info.base_revision as i64,
                info.source_device,
                info.manifest_digest,
                info.status,
                info.total_bytes as i64,
                info.change_count as i64,
                info.created_at,
                info.token,
                info.coordinator_epoch as i64,
                changes_json,
                if keep_changes_if_empty { 1 } else { 0 }
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Nguon phat hanh phien moi: ghi manifest revision moi + session + tro thanh revision hien tai.
    pub fn commit_new_revision(
        &mut self,
        info: &SessionInfo,
        entries: &[FileEntry],
        changes: &[Change],
    ) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        Self::tx_write_manifest(&tx, info.revision, entries, &info.manifest_digest)?;
        let changes_json = serde_json::to_string(changes).map_err(|e| e.to_string())?;
        Self::tx_upsert_session(&tx, info, &changes_json, false)?;
        tx.commit().map_err(|e| e.to_string())
    }

    /// May nhan da ap dung xong phien: ghi manifest revision moi, danh dau session, xoa journal.
    pub fn commit_applied_revision(
        &mut self,
        detail: &SessionDetail,
        entries: &[FileEntry],
        target_device: &str,
    ) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        Self::tx_write_manifest(
            &tx,
            detail.info.revision,
            entries,
            &detail.info.manifest_digest,
        )?;
        let changes_json = serde_json::to_string(&detail.changes).map_err(|e| e.to_string())?;
        let mut info = detail.info.clone();
        info.status = "completed".to_string();
        Self::tx_upsert_session(&tx, &info, &changes_json, true)?;
        tx.execute(
            "INSERT OR REPLACE INTO applied_sessions(session_id,revision,source_device,applied_at) VALUES(?1,?2,?3,?4)",
            params![info.session_id, info.revision as i64, info.source_device, now_ms()],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "DELETE FROM conflicts WHERE session_id=?1",
            params![info.session_id],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "DELETE FROM journal WHERE session_id=?1",
            params![info.session_id],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT INTO session_targets(session_id,device_id,status,received_bytes,total_bytes,error,updated_at) VALUES(?1,?2,'success',?3,?4,NULL,?5)
             ON CONFLICT(session_id,device_id) DO UPDATE SET status='success', received_bytes=excluded.received_bytes, error=NULL, updated_at=excluded.updated_at",
            params![info.session_id, target_device, info.total_bytes as i64, info.total_bytes as i64, now_ms()],
        )
        .map_err(|e| e.to_string())?;
        // Neu khoa dang hoat dong la cua phien nay thi giai phong
        let active: Option<String> = tx
            .query_row(
                "SELECT value FROM meta WHERE key='active_session_id'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if active.as_deref() == Some(info.session_id.as_str()) {
            for k in [
                "active_session_id",
                "active_until",
                "active_token",
                "active_base",
            ] {
                let _ = tx.execute("DELETE FROM meta WHERE key=?1", params![k]);
            }
        }
        tx.commit().map_err(|e| e.to_string())
    }

    /// Hoan tat dong bo nen: ghi manifest day du revision moi va xoa journal.
    pub fn commit_baseline(
        &mut self,
        revision: u64,
        entries: &[FileEntry],
        digest: &str,
        session_id: &str,
        source_device: &str,
    ) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        Self::tx_write_manifest(&tx, revision, entries, digest)?;
        tx.execute(
            "DELETE FROM journal WHERE session_id=?1",
            params![session_id],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT OR REPLACE INTO applied_sessions(session_id,revision,source_device,applied_at) VALUES(?1,?2,?3,?4)",
            params![session_id, revision as i64, source_device, now_ms()],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }

    /// Coordinator cap khoa tao phien moi. Tra ve (session_id, revision, token).
    pub fn reserve_revision(&self, info: &SessionInfo, peer_id: &str) -> Result<(), String> {
        let granted = self
            .get_session(&info.session_id)
            .ok_or("Phiên không tồn tại")?
            .info;
        if granted.source_device != peer_id
            || info.source_device != peer_id
            || granted.status != "granted"
            || granted.token != info.token
            || granted.revision != info.revision
            || granted.base_revision != info.base_revision
            || self.current_revision() != info.base_revision
            || self.meta_get("active_session_id").as_deref() != Some(&info.session_id)
            || self
                .meta_get("active_until")
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or_default()
                <= now_ms()
        {
            return Err("Khóa phiên không còn hợp lệ".into());
        }
        self.conn
            .execute(
                "INSERT OR REPLACE INTO meta(key,value) VALUES('reserved_revision',?1)",
                params![info.revision.to_string()],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn try_grant_lock(
        &mut self,
        group_id: &str,
        base_revision: u64,
        source_device: &str,
        lease_ms: i64,
        epoch: u64,
    ) -> Result<(String, u64, String), String> {
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        let now = now_ms();
        Self::recover_expired_lock_tx(&tx, now)?;
        let get_meta = |tx: &rusqlite::Transaction, k: &str| -> Option<String> {
            tx.query_row("SELECT value FROM meta WHERE key=?1", params![k], |r| {
                r.get(0)
            })
            .optional()
            .ok()
            .flatten()
        };
        let cur: u64 = get_meta(&tx, "current_revision")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        if get_meta(&tx, "reserved_revision")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or_default()
            > cur
        {
            return Err("Đang chờ điều phối viên nhận phiên đã cấp".into());
        }
        let active = get_meta(&tx, "active_session_id");
        let until: i64 = get_meta(&tx, "active_until")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        if let Some(sid) = active {
            if until > now {
                let status: Option<String> = tx
                    .query_row(
                        "SELECT status FROM sessions WHERE session_id=?1",
                        params![sid],
                        |r| r.get(0),
                    )
                    .optional()
                    .ok()
                    .flatten();
                let finished = matches!(
                    status.as_deref(),
                    Some("completed") | Some("failed") | Some("cancelled") | Some("denied")
                );
                if !finished {
                    return Err("đang có phiên đồng bộ khác chưa hoàn tất".into());
                }
            }
        }
        if base_revision != cur {
            return Err(format!(
                "phiên bản dữ liệu lệch: máy yêu cầu {} nhưng nhóm đang ở {} — hãy đồng bộ trước",
                base_revision, cur
            ));
        }
        let new_rev = cur + 1;
        let session_id = crate::util::random_hex(12);
        let token = crate::util::random_hex(16);
        let base = base_revision.to_string();
        tx.execute("INSERT INTO meta(key,value) VALUES('active_session_id',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value", params![session_id]).map_err(|e| e.to_string())?;
        tx.execute("INSERT INTO meta(key,value) VALUES('active_until',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value", params![(now + lease_ms).to_string()]).map_err(|e| e.to_string())?;
        tx.execute("INSERT INTO meta(key,value) VALUES('active_token',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value", params![token]).map_err(|e| e.to_string())?;
        tx.execute("INSERT INTO meta(key,value) VALUES('active_base',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value", params![base]).map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT OR REPLACE INTO sessions(session_id,group_id,revision,base_revision,source_device,manifest_digest,status,total_bytes,change_count,created_at,token,coordinator_epoch,changes_json)
             VALUES(?1,?2,?3,?4,?5,'', 'granted',0,0,?6,?7,?8,'[]')",
            params![session_id, group_id, new_rev as i64, base_revision as i64, source_device, now, token, epoch as i64],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok((session_id, new_rev, token))
    }

    /// Xoa tron ven trang thai khoa da het han, ke ca phien dang cap va revision da giu cho phien.
    pub fn recover_expired_lock(&mut self, now: i64) -> Result<bool, String> {
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        let recovered = Self::recover_expired_lock_tx(&tx, now)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(recovered)
    }

    fn recover_expired_lock_tx(tx: &rusqlite::Transaction<'_>, now: i64) -> Result<bool, String> {
        let current_revision = tx
            .query_row(
                "SELECT value FROM meta WHERE key='current_revision'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or_default();
        let reserved_revision = tx
            .query_row(
                "SELECT value FROM meta WHERE key='reserved_revision'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .and_then(|v| v.parse::<u64>().ok());
        let active: Option<String> = tx
            .query_row(
                "SELECT value FROM meta WHERE key='active_session_id'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let Some(session_id) = active else {
            let Some(reserved_revision) =
                reserved_revision.filter(|revision| *revision > current_revision)
            else {
                return Ok(false);
            };
            tx.execute(
                "DELETE FROM sessions WHERE status='granted' AND revision=?1",
                params![reserved_revision as i64],
            )
            .map_err(|e| e.to_string())?;
            tx.execute("DELETE FROM meta WHERE key='reserved_revision'", [])
                .map_err(|e| e.to_string())?;
            return Ok(true);
        };
        let until = tx
            .query_row("SELECT value FROM meta WHERE key='active_until'", [], |r| {
                r.get::<_, String>(0)
            })
            .optional()
            .map_err(|e| e.to_string())?
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or_default();
        if until > now {
            return Ok(false);
        }

        tx.execute(
            "DELETE FROM sessions WHERE session_id=?1 AND status='granted'",
            params![session_id],
        )
        .map_err(|e| e.to_string())?;
        for key in [
            "active_session_id",
            "active_until",
            "active_token",
            "active_base",
            "reserved_revision",
        ] {
            tx.execute("DELETE FROM meta WHERE key=?1", params![key])
                .map_err(|e| e.to_string())?;
        }
        Ok(true)
    }

    pub fn release_lock(&self, session_id: &str) {
        if self.meta_get("active_session_id").as_deref() == Some(session_id) {
            for k in [
                "active_session_id",
                "active_until",
                "active_token",
                "active_base",
            ] {
                self.meta_del(k);
            }
            let _ = self.conn.execute(
                "DELETE FROM sessions WHERE session_id=?1 AND status='granted'",
                params![session_id],
            );
        }
    }
}

#[derive(Clone, Debug)]
pub struct JournalRow {
    pub id: i64,
    pub session_id: String,
    pub op: String,
    pub folder_id: String,
    pub path: String,
    pub backup_rel: Option<String>,
    pub expected_hash: String,
    pub had_backup: bool,
    pub state: String,
    pub created_at: i64,
}

pub fn normalize_local_path(p: &str) -> String {
    let trimmed = p.trim().trim_end_matches(['\\', '/']).replace('/', "\\");
    trimmed.to_lowercase()
}

/// Kiem tra trung lap / long nhau giua cac thu muc cau hinh (theo duong dan local).
pub fn folders_overlap(a: &str, b: &str) -> bool {
    let na = normalize_local_path(a);
    let nb = normalize_local_path(b);
    na == nb || na.starts_with(&format!("{nb}\\")) || nb.starts_with(&format!("{na}\\"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_overlap_detects_nested() {
        assert!(folders_overlap("C:\\Data", "c:\\data\\sub"));
        assert!(folders_overlap("C:\\Data\\Sub", "C:\\Data"));
        assert!(!folders_overlap("C:\\Data", "D:\\Data"));
        assert!(!folders_overlap("C:\\Data", "C:\\Data2"));
    }

    #[test]
    fn manifest_and_session_roundtrip() {
        let mut db = Database::open_in_memory().unwrap();
        db.add_folder("f1", "Test", "C:\\tmp\\x", &["node_modules/".into()])
            .unwrap();
        assert_eq!(db.list_folders().len(), 1);
        let entry = FileEntry {
            folder_id: "f1".into(),
            path: "a/b.txt".into(),
            kind: EntryKind::File,
            size: 5,
            mtime_ms: 123,
            hash: "abcd".into(),
        };
        let digest = manifest_digest(std::slice::from_ref(&entry));
        db.replace_manifest(1, std::slice::from_ref(&entry), &digest)
            .unwrap();
        let loaded = db.load_manifest(1);
        assert_eq!(loaded, vec![entry.clone()]);
        assert_eq!(db.manifest_meta_digest(1).as_deref(), Some(digest.as_str()));

        let info = SessionInfo {
            session_id: "s1".into(),
            group_id: "g".into(),
            revision: 1,
            base_revision: 0,
            source_device: "devA".into(),
            manifest_digest: digest.clone(),
            status: "published".into(),
            total_bytes: 5,
            change_count: 1,
            created_at: 1,
            token: "t".into(),
            coordinator_epoch: 0,
        };
        let changes = vec![Change {
            folder_id: "f1".into(),
            path: "a/b.txt".into(),
            kind: ChangeKind::Upsert,
            entry: Some(entry),
        }];
        db.upsert_session(&info, Some(&changes)).unwrap();
        let d = db.get_session("s1").unwrap();
        assert_eq!(d.changes, changes);
        assert_eq!(db.list_sessions_after(0).len(), 1);
    }

    #[test]
    fn coordinator_lock_rejects_second_grant_while_active() {
        let mut db = Database::open_in_memory().unwrap();
        let first = db
            .try_grant_lock("group", 0, "device-a", 60_000, 3)
            .unwrap();

        let second = db.try_grant_lock("group", 0, "device-b", 60_000, 3);
        assert!(second.is_err());
        assert!(second.unwrap_err().contains("chưa hoàn tất"));
        assert_eq!(
            db.meta_get("active_session_id").as_deref(),
            Some(first.0.as_str())
        );
    }

    #[test]
    fn coordinator_lock_expiry_allows_next_grant() {
        let mut db = Database::open_in_memory().unwrap();
        db.try_grant_lock("group", 0, "device-a", 60_000, 3)
            .unwrap();

        // Move the lease into the past so this test does not depend on scheduler timing.
        db.meta_set("active_until", "0");
        let next = db
            .try_grant_lock("group", 0, "device-b", 60_000, 3)
            .unwrap();
        assert_eq!(
            db.get_session(&next.0).unwrap().info.source_device,
            "device-b"
        );
        assert_eq!(
            db.meta_get("active_session_id").as_deref(),
            Some(next.0.as_str())
        );
    }

    #[test]
    fn coordinator_lock_expiry_clears_reserved_revision_and_session() {
        let mut db = Database::open_in_memory().unwrap();
        let (expired_session, _, _) = db
            .try_grant_lock("group", 0, "device-a", 60_000, 3)
            .unwrap();
        let granted = db.get_session(&expired_session).unwrap().info;
        db.reserve_revision(&granted, "device-a").unwrap();
        db.meta_set("active_until", "0");

        let next = db
            .try_grant_lock("group", 0, "device-b", 60_000, 3)
            .unwrap();

        assert!(db.get_session(&expired_session).is_none());
        assert_eq!(db.meta_get("reserved_revision"), None);
        assert_eq!(
            db.meta_get("active_session_id").as_deref(),
            Some(next.0.as_str())
        );
    }

    #[test]
    fn coordinator_lock_recovery_clears_orphaned_reservation_after_lease_metadata_loss() {
        let mut db = Database::open_in_memory().unwrap();
        let (expired_session, _, _) = db
            .try_grant_lock("group", 0, "device-a", 60_000, 3)
            .unwrap();
        let granted = db.get_session(&expired_session).unwrap().info;
        db.reserve_revision(&granted, "device-a").unwrap();
        // Reproduce the old maintenance path: it removed active metadata but
        // left the reserved revision and granted session behind.
        for key in [
            "active_session_id",
            "active_until",
            "active_token",
            "active_base",
        ] {
            db.meta_del(key);
        }

        let next = db
            .try_grant_lock("group", 0, "device-b", 60_000, 3)
            .unwrap();

        assert!(db.get_session(&expired_session).is_none());
        assert_eq!(db.meta_get("reserved_revision"), None);
        assert_eq!(
            db.meta_get("active_session_id").as_deref(),
            Some(next.0.as_str())
        );
    }

    #[test]
    fn coordinator_lock_rejects_stale_base_and_token() {
        let mut db = Database::open_in_memory().unwrap();
        let (session_id, revision, token) = db
            .try_grant_lock("group", 0, "device-a", 60_000, 3)
            .unwrap();
        let granted = db.get_session(&session_id).unwrap().info;

        let mut stale_token = granted.clone();
        stale_token.token = format!("{token}-stale");
        assert!(db.reserve_revision(&stale_token, "device-a").is_err());

        let mut stale_base = granted;
        stale_base.base_revision = 1;
        assert!(db.reserve_revision(&stale_base, "device-a").is_err());
        assert_eq!(revision, 1);
    }
}

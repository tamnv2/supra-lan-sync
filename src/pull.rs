//! Nhan phien dong bo (pull), dong bo nen, ap dung thay doi co journal/rollback,
//! phat hien xu ly xung dot, backup/restore va phuc hoi sau crash.

use crate::backup;
use crate::db::Folder;
use crate::logging;
use crate::model::*;
use crate::node::NodeInner;
use crate::protocol::{Control, Frame};
use crate::scan;
use crate::util::{self, now_ms};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Instant;

const BASELINE_SID_PREFIX: &str = "baseline-";
const MAX_CONFLICT_ROWS: usize = 200;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PullResult {
    pub outcome: String,
    pub from_revision: u64,
    pub to_revision: u64,
    pub applied_sessions: Vec<String>,
    pub conflicts: usize,
    pub message: String,
}

impl PullResult {
    fn simple(outcome: &str, from: u64, to: u64, message: &str) -> PullResult {
        PullResult {
            outcome: outcome.to_string(),
            from_revision: from,
            to_revision: to,
            applied_sessions: Vec::new(),
            conflicts: 0,
            message: message.to_string(),
        }
    }
}

#[derive(Debug)]
enum ApplyOutcome {
    Applied,
    Conflict(usize),
}

fn clear_readonly(p: &Path) {
    if let Ok(md) = fs::symlink_metadata(p) {
        let mut perms = md.permissions();
        if perms.readonly() && md.is_file() {
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = fs::set_permissions(p, perms);
        }
    }
}

fn remove_file_force(p: &Path) {
    clear_readonly(p);
    let _ = fs::remove_file(p);
}

fn reset_staging_for_retry(staging: &Path) -> Result<(), String> {
    if staging.try_exists().map_err(|e| e.to_string())? {
        clear_readonly(staging);
        fs::remove_file(staging).map_err(|e| format!("không xóa staging để thử lại: {e}"))?;
    }
    Ok(())
}

impl NodeInner {
    // ------------------------------------------------------------------
    // Entry point
    // ------------------------------------------------------------------

    pub fn pull_once(&self) -> Result<PullResult, String> {
        let _gate = self
            .sync_gate
            .lock()
            .map_err(|_| "khóa đồng bộ bị lỗi".to_string())?;
        if self.syncing.swap(true, Ordering::SeqCst) {
            return Ok(PullResult::simple(
                "busy",
                self.current_revision(),
                self.current_revision(),
                "đang có phiên đồng bộ khác",
            ));
        }
        let local = self.current_revision();
        self.set_status(|st| {
            st.syncing = true;
            st.error = None;
            st.phase = "Đang kiểm tra các máy trong nhóm...".into();
            st.started_at = Some(now_ms());
            st.files_total = 0;
            st.files_done = 0;
            st.bytes_total = 0;
            st.bytes_done = 0;
            st.speed_bps = 0.0;
            st.eta_sec = None;
        });
        let res = self.recover_journal().and_then(|_| self.pull_core());
        self.syncing.store(false, Ordering::SeqCst);
        match &res {
            Ok(r) => match r.outcome.as_str() {
                "pulled" | "baseline" => {
                    let msg = r.message.clone();
                    self.set_status(|st| {
                        st.syncing = false;
                        st.phase = msg.clone();
                        st.last_result = Some(msg.clone());
                    });
                    self.push_event("INFO", &msg);
                }
                "conflict" => {
                    let msg = r.message.clone();
                    self.set_status(|st| {
                        st.syncing = false;
                        st.phase = "Có xung đột dữ liệu cần xử lý".into();
                        st.last_result = Some(msg.clone());
                    });
                    self.push_event("WARN", &msg);
                }
                _ => {
                    self.set_status(|st| {
                        st.syncing = false;
                        if matches!(
                            st.phase.as_str(),
                            "" | "Đang kiểm tra các máy trong nhóm..." | "Sẵn sàng"
                        ) {
                            st.phase = "Sẵn sàng".into();
                        }
                    });
                }
            },
            Err(e) => {
                self.set_status(|st| {
                    st.syncing = false;
                    st.error = Some(e.clone());
                    st.phase = "Lỗi nhận đồng bộ".into();
                });
                self.push_event("ERROR", &format!("Nhận đồng bộ thất bại: {e}"));
            }
        }
        self.refresh_status_basic();
        if let Ok(r) = &res {
            let _ = local;
            if r.outcome == "pulled" || r.outcome == "baseline" {
                let _ = self.update_config(|c| c.last_sync_at = Some(now_ms()));
            }
        }
        res
    }

    fn pull_core(&self) -> Result<PullResult, String> {
        let cfg = self.config_snapshot();
        let Some(group) = cfg.group.clone() else {
            return Ok(PullResult::simple("no_peer", 0, 0, "chưa tham gia nhóm"));
        };
        if self.db.lock().unwrap().list_folders().len() > 1 {
            return Err(
                "Cấu hình cũ có nhiều thư mục. Dữ liệu vẫn được giữ nguyên; hãy chỉ giữ lại một thư mục trong cấu hình trước khi nhận."
                    .into(),
            );
        }
        let local_rev = self.current_revision();
        // Thu thap thong tin cac may reachable
        let mut remotes: Vec<(String, u16, crate::node::InfoLite)> = Vec::new();
        for (ip, port) in self.candidate_addrs() {
            if ip == "127.0.0.1" && port == self.own_tcp_port.get() {
                continue;
            }
            if let Ok(info) = self.peer_info_at(&ip, port) {
                if info.device_id == cfg.device_id {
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
                remotes.push((ip, port, info));
            }
        }
        if remotes.is_empty() {
            return Ok(PullResult::simple(
                "no_peer",
                local_rev,
                local_rev,
                "không có máy nào trong nhóm online",
            ));
        }
        if let Some((_, _, peer)) = remotes.iter().find(|(_, _, p)| {
            p.device_id == p.coordinator_id
                && !p.coordinator_id.is_empty()
                && (group.coordinator_id.is_empty() || group.coordinator_id == p.device_id)
        }) {
            if group.coordinator_id.is_empty() {
                self.update_config(|cfg| {
                    if let Some(g) = cfg.group.as_mut() {
                        g.coordinator_id = peer.coordinator_id.clone();
                        g.coordinator_epoch = peer.coordinator_epoch;
                        g.name = peer.group_name.clone();
                    }
                })?;
            }
        }
        let mut target_rev = local_rev;
        let mut providers: Vec<(String, u16, u64)> = Vec::new();
        for (ip, port, info) in &remotes {
            providers.push((ip.clone(), *port, info.revision));
            if info.revision > target_rev {
                target_rev = info.revision;
            }
        }
        if target_rev <= local_rev {
            return Ok(PullResult::simple(
                "up_to_date",
                local_rev,
                local_rev,
                "Đã ở phiên bản mới nhất",
            ));
        }
        providers.sort_by(|a, b| b.2.cmp(&a.2));

        // Thu xep chuoi phien tang dan neu co the
        let mut chain: Option<Vec<SessionInfo>> = None;
        if local_rev > 0 && target_rev - local_rev == 1 {
            let (pip, pport, _) = providers[0].clone();
            if let Ok(mut conn) = self.connect_addr(&pip, pport) {
                if let Ok(Control::SessionsResp { sessions, .. }) =
                    conn.request(Control::ListSessions {
                        after_revision: local_rev,
                    })
                {
                    let mut needed: BTreeMap<u64, SessionInfo> = BTreeMap::new();
                    for s in sessions {
                        if s.revision > local_rev
                            && s.revision <= target_rev
                            && matches!(s.status.as_str(), "published" | "completed")
                            && s.group_id == group.group_id
                        {
                            needed.entry(s.revision).or_insert(s);
                        }
                    }
                    let mut cur = local_rev;
                    let mut v = Vec::new();
                    let mut ok = true;
                    while cur < target_rev {
                        let next = cur + 1;
                        match needed.get(&next) {
                            Some(s) if s.base_revision == cur && s.revision == next => {
                                v.push(s.clone());
                                cur = next;
                            }
                            _ => {
                                ok = false;
                                break;
                            }
                        }
                    }
                    if ok && !v.is_empty() && v.iter().all(|s| s.change_count <= 512) {
                        chain = Some(v);
                    }
                }
            }
        }

        if let Some(chain) = chain {
            let mut applied = Vec::new();
            for s in &chain {
                match self.apply_session(s, &providers) {
                    Ok(ApplyOutcome::Applied) => applied.push(s.session_id.clone()),
                    Ok(ApplyOutcome::Conflict(n)) => {
                        return Ok(PullResult {
                            outcome: "conflict".into(),
                            from_revision: local_rev,
                            to_revision: s.revision,
                            applied_sessions: applied,
                            conflicts: n,
                            message: format!(
                                "Xung đột dữ liệu cục bộ tại revision {} ({} mục) — chưa áp dụng, dữ liệu của bạn được giữ nguyên. Mở mục Xung đột để xử lý.",
                                s.revision, n
                            ),
                        });
                    }
                    Err(e) => return Err(e),
                }
            }
            return Ok(PullResult {
                outcome: "pulled".into(),
                from_revision: local_rev,
                to_revision: target_rev,
                applied_sessions: applied,
                conflicts: 0,
                message: format!(
                    "Đã nhận {} phiên, cập nhật lên revision {}",
                    chain.len(),
                    target_rev
                ),
            });
        }
        self.baseline_core(target_rev, &providers)
    }

    // ------------------------------------------------------------------
    // Tang dan: ap dung mot phien
    // ------------------------------------------------------------------

    fn fetch_session_detail(
        &self,
        session_id: &str,
        providers: &[(String, u16, u64)],
    ) -> Result<SessionDetail, String> {
        let mut last = String::new();
        for (ip, port, _) in providers {
            if let Ok(mut conn) = self.connect_addr(ip, *port) {
                match conn.request(Control::GetSession {
                    session_id: session_id.to_string(),
                }) {
                    Ok(Control::SessionDetailResp { detail: Some(d) }) => return Ok(d),
                    Ok(Control::Error { message }) => last = message,
                    _ => {}
                }
            }
        }
        Err(format!(
            "không lấy được thông tin phiên {session_id}: {last}"
        ))
    }

    fn detect_conflicts(
        &self,
        folders: &[Folder],
        revision: u64,
    ) -> Result<Vec<(String, String, String)>, String> {
        let manifest = self.db.lock().unwrap().load_manifest(revision);
        let mut out: Vec<(String, String, String)> = Vec::new();
        for folder in folders {
            let scan = self.scan_and_cache(folder, false)?;
            let excluded = scan::ExclusionSet::new(
                &folder.exclusions,
                Some(&self.paths.root),
                Path::new(&folder.local_path),
            );
            let scan_map: HashMap<&str, &FileEntry> =
                scan.entries.iter().map(|e| (e.path.as_str(), e)).collect();
            let mf_entries: Vec<&FileEntry> = manifest
                .iter()
                .filter(|e| e.folder_id == folder.folder_id)
                .collect();
            let mf_map: HashMap<&str, &FileEntry> =
                mf_entries.iter().map(|e| (e.path.as_str(), *e)).collect();
            for e in &mf_entries {
                if excluded.is_excluded(&e.path, e.kind == EntryKind::Dir) {
                    continue;
                }
                match scan_map.get(e.path.as_str()) {
                    None => out.push((
                        folder.folder_id.clone(),
                        e.path.clone(),
                        "đã bị xóa hoặc đổi tên cục bộ".into(),
                    )),
                    Some(se) if !e.content_eq(se) => out.push((
                        folder.folder_id.clone(),
                        e.path.clone(),
                        "đã bị sửa cục bộ".into(),
                    )),
                    _ => {}
                }
            }
            for se in &scan.entries {
                if !mf_map.contains_key(se.path.as_str()) {
                    out.push((
                        folder.folder_id.clone(),
                        se.path.clone(),
                        "file/thư mục mới cục bộ chưa đồng bộ".into(),
                    ));
                }
            }
            if out.len() >= MAX_CONFLICT_ROWS {
                out.truncate(MAX_CONFLICT_ROWS);
                break;
            }
        }
        Ok(out)
    }

    fn apply_session(
        &self,
        sinfo: &SessionInfo,
        providers: &[(String, u16, u64)],
    ) -> Result<ApplyOutcome, String> {
        let cfg = self.config_snapshot();
        let cfg_group = cfg.group.clone().ok_or("chưa tham gia nhóm")?;
        if sinfo.group_id != cfg_group.group_id {
            return Err("phiên thuộc nhóm khác".into());
        }
        let detail = self.fetch_session_detail(&sinfo.session_id, providers)?;
        self.apply_detail(sinfo, providers, detail)
    }

    fn apply_detail(
        &self,
        sinfo: &SessionInfo,
        providers: &[(String, u16, u64)],
        detail: SessionDetail,
    ) -> Result<ApplyOutcome, String> {
        let cfg = self.config_snapshot();
        let cfg_group = cfg.group.clone().ok_or("Chưa tham gia nhóm")?;
        let info = detail.info.clone();
        if info.session_id != sinfo.session_id
            || info.group_id != cfg_group.group_id
            || info.revision != sinfo.revision
            || info.base_revision != sinfo.base_revision
            || info.manifest_digest != sinfo.manifest_digest
        {
            return Err("thông tin phiên không nhất quán giữa các máy".into());
        }
        let local_rev = self.current_revision();
        if info.revision <= local_rev {
            return Ok(ApplyOutcome::Applied);
        }
        if info.base_revision != local_rev {
            return Err(format!(
                "phiên {} cần base {} nhưng máy đang ở {} — cần đồng bộ nền",
                info.session_id, info.base_revision, local_rev
            ));
        }
        let force = self
            .force_sessions
            .lock()
            .map(|mut s| s.remove(&info.session_id))
            .unwrap_or(false);

        // 1) Dung manifest moi tu manifest hien tai + changes
        let old_entries = self.db.lock().unwrap().load_manifest(local_rev);
        let mut map: BTreeMap<(String, String), FileEntry> = old_entries
            .iter()
            .map(|e| ((e.folder_id.clone(), e.path.clone()), e.clone()))
            .collect();
        let mut affected: BTreeSet<String> = BTreeSet::new();
        for ch in &detail.changes {
            util::validate_rel_path(&ch.path).map_err(|e| format!("manifest độc hại: {e}"))?;
            affected.insert(ch.folder_id.clone());
            let key = (ch.folder_id.clone(), ch.path.clone());
            match ch.kind {
                ChangeKind::Upsert => {
                    let e = ch
                        .entry
                        .as_ref()
                        .ok_or("manifest lỗi: thiếu entry cho upsert")?;
                    if e.folder_id != ch.folder_id || e.path != ch.path {
                        return Err("manifest độc hại: lệch đường dẫn".into());
                    }
                    if e.kind == EntryKind::File
                        && (e.hash.len() != 64 || !e.hash.chars().all(|c| c.is_ascii_hexdigit()))
                    {
                        return Err("manifest độc hại: hash không hợp lệ".into());
                    }
                    map.insert(key, e.clone());
                }
                ChangeKind::Delete => {
                    map.remove(&key);
                }
            }
        }
        let new_entries: Vec<FileEntry> = map.values().cloned().collect();
        let digest = manifest_digest(&new_entries);
        if digest != info.manifest_digest {
            return Err("manifest digest không khớp — phiên bị từ chối".into());
        }
        // Kiem tra khong co duong dan tro ra ngoai / qua reparse point
        let mut folders: Vec<Folder> = Vec::new();
        let missing = affected
            .iter()
            .any(|id| self.db.lock().unwrap().get_folder(id).is_none());
        if missing {
            let remote = providers
                .iter()
                .filter(|(_, _, rev)| *rev >= info.revision)
                .filter_map(|(ip, port, _)| self.peer_info_at(ip, *port).ok())
                .find(|p| {
                    affected
                        .iter()
                        .all(|id| p.folders.iter().any(|f| &f.folder_id == id))
                })
                .ok_or("Chưa nhận được ánh xạ thư mục của phiên")?;
            self.map_missing(&affected, &remote.folders)?;
        }
        for fid in &affected {
            let Some(f) = self.db.lock().unwrap().get_folder(fid) else {
                return Err(format!(
                    "thiếu ánh xạ thư mục {} — hãy thêm thư mục tương ứng rồi thử lại",
                    fid
                ));
            };
            if !f.enabled {
                let items = vec![(
                    fid.clone(),
                    "(thư mục)".to_string(),
                    "thư mục đang tạm ngưng đồng bộ".to_string(),
                )];
                self.db.lock().unwrap().replace_conflicts(
                    &info.session_id,
                    info.revision,
                    &items,
                )?;
                self.db.lock().unwrap().upsert_target(
                    &info.session_id,
                    &cfg.device_id,
                    "conflict",
                    0,
                    info.total_bytes,
                    Some("thư mục tạm ngưng"),
                );
                return Ok(ApplyOutcome::Conflict(1));
            }
            folders.push(f);
        }
        for ch in &detail.changes {
            let Some(f) = folders.iter().find(|f| f.folder_id == ch.folder_id) else {
                continue;
            };
            let excluded = scan::ExclusionSet::new(
                &f.exclusions,
                Some(&self.paths.root),
                Path::new(&f.local_path),
            );
            if excluded.is_excluded(&ch.path, false) {
                return Err(format!("Đường dẫn bị loại trừ trên máy này: {}", ch.path));
            }
            util::safe_join(Path::new(&f.local_path), &ch.path)?;
            util::ensure_no_reparse_ancestors(Path::new(&f.local_path), &ch.path)?;
        }

        // 2) Kiem tra xung dot (tru khi nguoi dung da chon nhan ban nhom)
        if !force {
            let monitored: Vec<_> = self
                .db
                .lock()
                .unwrap()
                .list_folders()
                .into_iter()
                .filter(|f| f.enabled)
                .collect();
            let conflicts = self.detect_conflicts(&monitored, local_rev)?;
            if !conflicts.is_empty() {
                let n = conflicts.len();
                {
                    let mut db = self.db.lock().unwrap();
                    db.replace_conflicts(&info.session_id, info.revision, &conflicts)?;
                    db.upsert_target(
                        &info.session_id,
                        &cfg.device_id,
                        "conflict",
                        0,
                        info.total_bytes,
                        Some("xung đột dữ liệu cục bộ"),
                    );
                }
                return Ok(ApplyOutcome::Conflict(n));
            }
        }

        // 3) Kiem tra dung luong o dia va kho backup
        let settings = cfg.settings.clone();
        let max_backup_bytes = settings.backup_max_mb.saturating_mul(1024 * 1024);
        let mut backup_need: u64 = 0;
        let mut disk_need: BTreeMap<String, u64> = BTreeMap::new();
        for ch in &detail.changes {
            let Some(f) = folders.iter().find(|f| f.folder_id == ch.folder_id) else {
                continue;
            };
            let target = util::safe_join(Path::new(&f.local_path), &ch.path)?;
            let existing_size = fs::symlink_metadata(&target)
                .map(|m| if m.is_file() { m.len() } else { 0 })
                .unwrap_or(0);
            match ch.kind {
                ChangeKind::Delete => backup_need = backup_need.saturating_add(existing_size),
                ChangeKind::Upsert => {
                    let e = match &ch.entry {
                        Some(e) => e,
                        None => continue,
                    };
                    if e.kind == EntryKind::File {
                        let same = target.is_file()
                            && scan::hash_file(&target, backup::COPY_BUF)
                                .map(|(_, h)| h == e.hash)
                                .unwrap_or(false);
                        if !same {
                            if existing_size > 0 {
                                backup_need = backup_need.saturating_add(existing_size);
                            }
                            disk_need.insert(
                                f.folder_id.clone(),
                                disk_need
                                    .get(&f.folder_id)
                                    .copied()
                                    .unwrap_or(0)
                                    .saturating_add(e.size),
                            );
                        }
                    }
                }
            }
        }
        let backup_used = self.db.lock().unwrap().total_backup_bytes();
        if backup_used.saturating_add(backup_need) > max_backup_bytes {
            return Err(format!(
                "kho backup không đủ dung lượng ({} + cần {} > giới hạn {}). Hãy tăng giới hạn backup hoặc dọn backup trước khi đồng bộ.",
                util::format_bytes(backup_used),
                util::format_bytes(backup_need),
                util::format_bytes(max_backup_bytes)
            ));
        }
        for f in &folders {
            let need = disk_need.get(&f.folder_id).copied().unwrap_or(0);
            if need == 0 {
                continue;
            }
            let free = util::free_space(Path::new(&f.local_path));
            let margin = 32 * 1024 * 1024u64;
            if free != u64::MAX && free < need.saturating_add(margin) {
                return Err(format!(
                    "ổ đĩa chứa '{}' không đủ dung lượng (còn {}, cần {})",
                    f.name,
                    util::format_bytes(free),
                    util::format_bytes(need)
                ));
            }
        }

        // 4) Ap dung voi journal + rollback
        let expires_at = now_ms() + (settings.backup_days as i64) * 24 * 3600 * 1000;
        let backup_id = format!("{}-{}", info.session_id, util::random_hex(6));
        let mut files_done: u64 = 0;
        let mut bytes_done: u64 = 0;
        let total_files = detail.changes.len() as u64;
        let started = Instant::now();
        self.set_status(|st| {
            st.phase = format!("Đang nhận revision {}...", info.revision);
            st.files_total = total_files;
            st.files_done = 0;
            st.bytes_total = info.total_bytes;
            st.bytes_done = 0;
            st.current_session = Some(info.session_id.clone());
            st.started_at = Some(now_ms());
        });
        let previous: HashMap<_, _> = old_entries
            .iter()
            .map(|e| ((&e.folder_id, &e.path), e))
            .collect();
        let order = sort_changes(&detail.changes, &old_entries);
        let device_id = cfg.device_id.clone();
        let apply_result: Result<(), String> = (|| {
            for ch in order {
                let folder = folders
                    .iter()
                    .find(|f| f.folder_id == ch.folder_id)
                    .ok_or("thiếu thư mục đích")?;
                let root = Path::new(&folder.local_path);
                let target = util::safe_join(root, &ch.path)?;
                let check_target = || -> Result<(), String> {
                    util::ensure_no_reparse_ancestors(root, &ch.path)?;
                    if !force {
                        let valid = match previous.get(&(&ch.folder_id, &ch.path)) {
                            Some(e) if e.kind == EntryKind::File => {
                                file_matches_hash(&target, &e.hash)
                            }
                            Some(_) => target.is_dir(),
                            None => !target.try_exists().map_err(|e| e.to_string())?,
                        };
                        if !valid {
                            return Err(format!("Đích đã thay đổi khi đang nhận: {}", ch.path));
                        }
                    }
                    Ok(())
                };
                check_target()?;
                match ch.kind {
                    ChangeKind::Delete => {
                        if let Ok(md) = fs::symlink_metadata(&target) {
                            if md.is_file() {
                                let brel = backup::backup_rel_for(
                                    &backup_id,
                                    &folder.folder_id,
                                    &ch.path,
                                )?;
                                let jid = self.db.lock().unwrap().add_journal(
                                    &info.session_id,
                                    "delete",
                                    &folder.folder_id,
                                    &ch.path,
                                    Some(&brel),
                                    "",
                                    true,
                                    "pending",
                                )?;
                                let (actual_rel, size) = backup::move_to_backup(
                                    &self.paths.backups_dir,
                                    &backup_id,
                                    &folder.folder_id,
                                    &ch.path,
                                    &target,
                                )?;
                                self.db.lock().unwrap().add_backup(
                                    &info.session_id,
                                    &folder.folder_id,
                                    &ch.path,
                                    &actual_rel,
                                    "deleted",
                                    size,
                                    expires_at,
                                )?;
                                self.db.lock().unwrap().set_journal_state(jid, "done");
                            } else if md.is_dir() {
                                // Thu muc chi bi xoa khi rong (khong xoa file khong duoc dong bo ben trong)
                                fs::remove_dir(&target).map_err(|e| {
                                    format!("Không xóa được thư mục {}: {e}", target.display())
                                })?;
                                {
                                    let jid = self.db.lock().unwrap().add_journal(
                                        &info.session_id,
                                        "delete_dir",
                                        &folder.folder_id,
                                        &ch.path,
                                        None,
                                        "",
                                        false,
                                        "done",
                                    )?;
                                    let _ = jid;
                                }
                            }
                        }
                    }
                    ChangeKind::Upsert => {
                        let entry = ch.entry.as_ref().ok_or("thiếu entry")?;
                        match entry.kind {
                            EntryKind::Dir => {
                                if !target.exists() {
                                    fs::create_dir_all(&target).map_err(|e| {
                                        format!("không tạo được thư mục {}: {e}", target.display())
                                    })?;
                                    self.db.lock().unwrap().add_journal(
                                        &info.session_id,
                                        "upsert_dir",
                                        &folder.folder_id,
                                        &ch.path,
                                        None,
                                        "",
                                        false,
                                        "done",
                                    )?;
                                }
                            }
                            EntryKind::File => {
                                // Neu file dich da co noi dung giong het thi khong truyen lai
                                if target.is_file() {
                                    if let Ok((sz, h)) = scan::hash_file(&target, backup::COPY_BUF)
                                    {
                                        if sz == entry.size && h == entry.hash {
                                            files_done += 1;
                                            continue;
                                        }
                                    }
                                }
                                if target.exists() && !target.is_file() {
                                    return Err(format!(
                                        "đích {} là thư mục, không thể ghi file",
                                        target.display()
                                    ));
                                }
                                // Tai file ve staging (resume neu da co)
                                let staging =
                                    self.paths.staging_dir.join(format!("{}.part", entry.hash));
                                {
                                    let st = &self.status;
                                    let started_ref = started;
                                    let info_ref = &info;
                                    let mut on_bytes = |n: u64| {
                                        bytes_done += n;
                                        if let Ok(mut guard) = st.lock() {
                                            guard.bytes_done = bytes_done;
                                            let elapsed =
                                                started_ref.elapsed().as_secs_f64().max(0.001);
                                            guard.speed_bps = bytes_done as f64 / elapsed;
                                            if guard.speed_bps > 1.0 {
                                                let remain =
                                                    info_ref.total_bytes.saturating_sub(bytes_done)
                                                        as f64;
                                                guard.eta_sec =
                                                    Some((remain / guard.speed_bps).ceil() as u64);
                                            }
                                        }
                                    };
                                    self.fetch_file_to_staging(
                                        providers,
                                        info.revision,
                                        entry,
                                        &staging,
                                        &mut on_bytes,
                                    )?;
                                }
                                check_target()?;
                                // Backup file cu neu co
                                let jid;
                                let replacing = target.is_file();
                                if replacing {
                                    let brel = backup::backup_rel_for(
                                        &backup_id,
                                        &folder.folder_id,
                                        &ch.path,
                                    )?;
                                    jid = self.db.lock().unwrap().add_journal(
                                        &info.session_id,
                                        "upsert",
                                        &folder.folder_id,
                                        &ch.path,
                                        Some(&brel),
                                        &entry.hash,
                                        true,
                                        "pending",
                                    )?;
                                    let (actual_rel, size) = backup::move_to_backup(
                                        &self.paths.backups_dir,
                                        &backup_id,
                                        &folder.folder_id,
                                        &ch.path,
                                        &target,
                                    )?;
                                    self.db.lock().unwrap().add_backup(
                                        &info.session_id,
                                        &folder.folder_id,
                                        &ch.path,
                                        &actual_rel,
                                        "replaced",
                                        size,
                                        expires_at,
                                    )?;
                                    self.db
                                        .lock()
                                        .unwrap()
                                        .set_journal_state(jid, "backup_done");
                                } else {
                                    jid = self.db.lock().unwrap().add_journal(
                                        &info.session_id,
                                        "upsert",
                                        &folder.folder_id,
                                        &ch.path,
                                        None,
                                        &entry.hash,
                                        false,
                                        "pending",
                                    )?;
                                }
                                self.place_staged_file(&staging, &target)?;
                                let _ = fs::remove_file(&staging);
                                self.db.lock().unwrap().set_journal_state(jid, "done");
                                files_done += 1;
                                if let Ok(mut st) = self.status.lock() {
                                    st.files_done = files_done;
                                    st.bytes_done =
                                        info.total_bytes.min(bytes_done.max(files_done.min(1)));
                                }
                            }
                        }
                    }
                }
                if !matches!(ch.kind, ChangeKind::Upsert)
                    || ch
                        .entry
                        .as_ref()
                        .map(|e| e.kind == EntryKind::Dir)
                        .unwrap_or(false)
                {
                    files_done += 1;
                    if let Ok(mut st) = self.status.lock() {
                        st.files_done = files_done;
                    }
                }
            }
            Ok(())
        })();

        if let Err(e) = apply_result {
            self.recover_journal()?;
            self.db.lock().unwrap().upsert_target(
                &info.session_id,
                &device_id,
                "failed",
                bytes_done,
                info.total_bytes,
                Some(&e),
            );
            self.report_sync(&info, "failed", Some(&e));
            return Err(format!(
                "áp dụng thay đổi thất bại (đã khôi phục trạng thái cũ): {e}"
            ));
        }
        // 5) Commit revision
        let commit =
            self.db
                .lock()
                .unwrap()
                .commit_applied_revision(&detail, &new_entries, &device_id);
        if let Err(e) = commit {
            self.recover_journal()?;
            return Err(format!(
                "ghi nhận revision mới thất bại (đã khôi phục trạng thái cũ): {e}"
            ));
        }
        self.force_sessions.lock().unwrap().remove(&info.session_id);
        self.set_status(|st| {
            st.files_done = total_files;
            st.bytes_done = info.total_bytes;
            st.phase = format!("Đã áp dụng revision {}", info.revision);
        });
        self.report_sync(&info, "success", None);
        Ok(ApplyOutcome::Applied)
    }

    fn place_staged_file(&self, staging: &Path, target: &Path) -> Result<(), String> {
        let parent = target
            .parent()
            .ok_or("đường dẫn đích không có thư mục cha")?;
        fs::create_dir_all(parent)
            .map_err(|e| format!("không tạo được thư mục {}: {e}", parent.display()))?;
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
            let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
            let src = wide(staging);
            let dst = wide(target);
            if unsafe { MoveFileExW(src.as_ptr(), dst.as_ptr(), 0) } != 0 {
                return Ok(());
            }
            if target.try_exists().map_err(|e| e.to_string())? {
                return Err(format!(
                    "Đích đã được tạo trong lúc nhận: {}",
                    target.display()
                ));
            }
        }
        let tmp = parent.join(format!(".sls-tmp-{}", util::random_hex(6)));
        backup::copy_file_buffered(staging, &tmp, backup::COPY_BUF)?;
        // A new file at the destination belongs to the user. Never replace it.
        let result = fs::hard_link(&tmp, target)
            .map_err(|e| format!("Không tạo được file đích an toàn {}: {e}", target.display()));
        let _ = fs::remove_file(&tmp);
        result
    }

    // ------------------------------------------------------------------
    // Tai file tu peer (co resume + kiem tra hash)
    // ------------------------------------------------------------------

    fn fetch_file_to_staging(
        &self,
        providers: &[(String, u16, u64)],
        revision: u64,
        entry: &FileEntry,
        staging: &Path,
        on_bytes: &mut dyn FnMut(u64),
    ) -> Result<(), String> {
        let mut last = String::new();
        for (ip, port, rev) in providers {
            if *rev < revision {
                continue;
            }
            match self.fetch_from_peer(ip, *port, revision, entry, staging, on_bytes) {
                Ok(()) => return Ok(()),
                Err(first_err) => {
                    // A failed connection may leave a truncated/corrupt prefix.
                    // Never resume that unknown prefix from another request: retry
                    // the same provider once from offset zero before moving on.
                    let retry = reset_staging_for_retry(staging).and_then(|_| {
                        self.fetch_from_peer(ip, *port, revision, entry, staging, on_bytes)
                    });
                    match retry {
                        Ok(()) => return Ok(()),
                        Err(e) => {
                            // Do not carry an unverified prefix into the next provider.
                            let cleanup = reset_staging_for_retry(staging);
                            last = format!("{ip}:{port}: lần 1: {first_err}; lần 2: {e}");
                            if let Err(cleanup_err) = cleanup {
                                last.push_str(&format!("; dọn staging lỗi: {cleanup_err}"));
                            }
                            logging::warn(
                                "fetch",
                                &format!("tải {} từ {}:{} lỗi: {}", entry.path, ip, port, last),
                            );
                        }
                    }
                }
            }
        }
        Err(format!(
            "không tải được file {} từ máy nào: {}",
            entry.path, last
        ))
    }

    fn fetch_from_peer(
        &self,
        ip: &str,
        port: u16,
        revision: u64,
        entry: &FileEntry,
        staging: &Path,
        on_bytes: &mut dyn FnMut(u64),
    ) -> Result<(), String> {
        let mut existing: u64 = 0;
        if let Ok(md) = fs::metadata(staging) {
            if md.len() <= entry.size {
                existing = md.len();
            } else {
                remove_file_force(staging);
            }
        }
        if existing == entry.size && existing > 0 {
            let (_, h) = scan::hash_file(staging, backup::COPY_BUF)?;
            if h == entry.hash {
                return Ok(());
            }
            remove_file_force(staging);
            existing = 0;
        }
        let mut conn = self.connect_addr(ip, port)?;
        let id: u32 = rand::random::<u32>().max(1);
        conn.ch.send_ctrl(&Control::FetchFile {
            id,
            revision,
            folder_id: entry.folder_id.clone(),
            path: entry.path.clone(),
            hash: entry.hash.clone(),
            offset: existing,
        })?;
        let mut started = false;
        let mut written = existing;
        let mut file: Option<File> = None;
        loop {
            match conn.ch.recv_frame()? {
                Frame::Ctrl(Control::FileStart {
                    id: rid,
                    size,
                    hash,
                }) => {
                    if started || rid != id || size != entry.size || hash != entry.hash {
                        return Err("nguồn không khớp kích thước/hash".into());
                    }
                    if let Some(parent) = staging.parent() {
                        fs::create_dir_all(parent)
                            .map_err(|e| format!("không tạo được thư mục staging: {e}"))?;
                    }
                    let mut f = OpenOptions::new()
                        .create(true)
                        .truncate(false)
                        .write(true)
                        .open(staging)
                        .map_err(|e| format!("mở staging lỗi: {e}"))?;
                    if existing > 0 {
                        f.set_len(existing)
                            .map_err(|e| format!("đặt kích thước staging lỗi: {e}"))?;
                        f.seek(SeekFrom::Start(existing))
                            .map_err(|e| format!("seek staging lỗi: {e}"))?;
                    }
                    file = Some(f);
                    started = true;
                }
                Frame::Ctrl(Control::FileEnd { id: rid, hash }) => {
                    if rid != id {
                        return Err("FileEnd sai yêu cầu".into());
                    }
                    if !started {
                        return Err("nhận FileEnd trước FileStart".into());
                    }
                    if hash != entry.hash {
                        return Err("hash máy nguồn gửi không khớp".into());
                    }
                    break;
                }
                Frame::Ctrl(Control::FileError { message, .. }) => {
                    return Err(format!("máy nguồn báo lỗi: {message}"))
                }
                Frame::Ctrl(Control::Error { message }) => return Err(message),
                Frame::Ctrl(_) => return Err("thông điệp ngoài dự kiến khi tải file".into()),
                Frame::Chunk {
                    req_id,
                    offset,
                    data,
                } => {
                    if req_id != id || !started {
                        return Err("chunk ngoài dự kiến".into());
                    }
                    if offset != written {
                        return Err("thứ tự chunk sai".into());
                    }
                    if data.is_empty() || data.len() as u64 > entry.size.saturating_sub(written) {
                        return Err("dữ liệu vượt kích thước file".into());
                    }
                    {
                        let f = file.as_mut().ok_or("chưa mở file staging")?;
                        f.write_all(&data)
                            .map_err(|e| format!("ghi staging lỗi: {e}"))?;
                    }
                    written += data.len() as u64;
                    on_bytes(data.len() as u64);
                }
            }
        }
        drop(file);
        if written != entry.size {
            return Err("nhận thiếu dữ liệu file".into());
        }
        let (_, h) = scan::hash_file(staging, backup::COPY_BUF)?;
        if h != entry.hash {
            remove_file_force(staging);
            return Err("hash file nhận được không khớp — đã xóa phần tải và thử lại".into());
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // Dong bo nen (baseline / full)
    // ------------------------------------------------------------------

    fn fetch_full_manifest(
        &self,
        ip: &str,
        port: u16,
        revision: u64,
    ) -> Result<(Vec<FileEntry>, Vec<FolderInfo>, String), String> {
        let mut conn = self.connect_addr(ip, port)?;
        let mut entries: Vec<FileEntry> = Vec::new();
        let mut folders: Vec<FolderInfo> = Vec::new();
        let mut digest = String::new();
        let mut after: Option<(String, String)> = None;
        loop {
            let req = Control::GetManifest {
                revision,
                after_folder: after.as_ref().map(|a| a.0.clone()),
                after_path: after.as_ref().map(|a| a.1.clone()),
                limit: 1000,
            };
            match conn.request(req)? {
                Control::ManifestPage {
                    revision: r,
                    digest: d,
                    entries: es,
                    folders: fs_,
                    next,
                    done,
                } => {
                    if r != revision {
                        return Err("revision manifest không khớp".into());
                    }
                    if digest.is_empty() {
                        digest = d;
                        folders = fs_;
                    } else if digest != d {
                        return Err("digest manifest thay đổi giữa các trang".into());
                    }
                    entries.extend(es);
                    if done {
                        break;
                    }
                    match next {
                        Some(n) if after.as_ref().is_none_or(|prev| prev < &n) => after = Some(n),
                        _ => return Err("Trang manifest không tiến tới".into()),
                    }
                }
                Control::Error { message } => return Err(message),
                _ => return Err("phản hồi manifest không hợp lệ".into()),
            }
        }
        Ok((entries, folders, digest))
    }

    fn map_missing(
        &self,
        folder_ids: &BTreeSet<String>,
        folders_meta: &[FolderInfo],
    ) -> Result<(), String> {
        if folder_ids.len() != 1 {
            return Err(
                "Phiên này chứa nhiều thư mục và không thể nhận theo chế độ một thư mục an toàn."
                    .into(),
            );
        }
        let cfg = self.config_snapshot();
        let join_root = cfg
            .join_root
            .clone()
            .map(PathBuf::from)
            .unwrap_or_else(|| util::documents_dir().join("SupraLANSync"));
        let known = self.db.lock().unwrap().list_folders();
        if known.len() > 1 {
            return Err(
                "Cấu hình cũ có nhiều thư mục. Dữ liệu vẫn được giữ nguyên; hãy chỉ giữ lại một thư mục trong cấu hình trước khi nhận."
                    .into(),
            );
        }
        for fid in folder_ids {
            if fid.len() != 16 || !fid.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("Mã thư mục không hợp lệ".into());
            }
            if self.db.lock().unwrap().get_folder(fid).is_some() {
                continue;
            }
            if !known.is_empty() {
                return Err(
                    "Thư mục cục bộ đã được cấu hình với mã khác. Hãy rời nhóm rồi tham gia lại và chọn đúng thư mục nhận."
                        .into(),
                );
            }
            let meta = folders_meta.iter().find(|f| &f.folder_id == fid);
            let name = meta
                .map(|f| f.name.clone())
                .unwrap_or_else(|| format!("Thư mục {}", fid.chars().take(6).collect::<String>()));
            crate::sync::validate_sync_root(&join_root)?;
            // The local path is chosen by this machine. Source folder IDs and names
            // remain logical metadata and never create a nested destination folder.
            let dir_path = join_root.clone();
            fs::create_dir_all(&dir_path)
                .map_err(|e| format!("không tạo được thư mục nhận {}: {e}", dir_path.display()))?;
            self.db.lock().unwrap().add_folder(
                fid,
                &name,
                &dir_path.to_string_lossy(),
                meta.map(|m| m.exclusions.as_slice()).unwrap_or_default(),
            )?;
            self.push_event(
                "INFO",
                &format!("Đã tạo ánh xạ thư mục '{}' → {}", name, dir_path.display()),
            );
        }
        Ok(())
    }

    fn baseline_core(
        &self,
        target_rev: u64,
        providers: &[(String, u16, u64)],
    ) -> Result<PullResult, String> {
        let target = target_rev;
        let local_rev = self.current_revision();
        let mut entries: Vec<FileEntry> = Vec::new();
        let mut folders_meta: Vec<FolderInfo> = Vec::new();
        let mut digest = String::new();
        let mut source = String::new();
        let mut last_err = String::new();
        let mut ok = false;
        for (ip, port, rev) in providers {
            if *rev < target {
                continue;
            }
            match self.fetch_full_manifest(ip, *port, target) {
                Ok((e, f, d)) => {
                    entries = e;
                    folders_meta = f;
                    digest = d;
                    source = format!("{ip}:{port}");
                    ok = true;
                    break;
                }
                Err(e) => last_err = e,
            }
        }
        if !ok {
            return Err(format!(
                "không tải được manifest nền revision {target}: {last_err}"
            ));
        }
        if manifest_digest(&entries) != digest {
            return Err(
                "manifest nền không khớp digest — dữ liệu có thể bị hỏng hoặc giả mạo".into(),
            );
        }
        self.set_status(|st| st.phase = format!("Đang thiết lập dữ liệu nền revision {target}..."));

        // Anh xa thu muc: tao thu muc local cho cac Folder ID chua co
        let mut folder_ids: BTreeSet<String> =
            entries.iter().map(|e| e.folder_id.clone()).collect();
        for f in &folders_meta {
            folder_ids.insert(f.folder_id.clone());
        }
        let mut seen = BTreeSet::new();
        for e in &entries {
            util::validate_rel_path(&e.path)?;
            if !seen.insert((&e.folder_id, e.path.to_lowercase())) {
                return Err("Trùng đường dẫn Windows trong manifest".into());
            }
        }
        self.map_missing(&folder_ids, &folders_meta)?;
        if local_rev > 0 {
            // A peer may have edited the same path again while we were offline.
            // Diff the last verified state directly against the final manifest.
            let old = self.db.lock().unwrap().load_manifest(local_rev);
            if manifest_digest(&old) != self.db.lock().unwrap().manifest_digest() {
                return Err("Phiên nền cục bộ không toàn vẹn".into());
            }
            let mut prior: BTreeMap<_, _> =
                old.iter().map(|e| ((&e.folder_id, &e.path), e)).collect();
            let mut changes = Vec::new();
            let mut total_bytes = 0u64;
            for e in &entries {
                if prior
                    .remove(&(&e.folder_id, &e.path))
                    .is_some_and(|prev| prev.content_eq(e))
                {
                    continue;
                }
                total_bytes = total_bytes
                    .checked_add(e.size)
                    .ok_or("Dung lượng không hợp lệ")?;
                changes.push(Change {
                    folder_id: e.folder_id.clone(),
                    path: e.path.clone(),
                    kind: ChangeKind::Upsert,
                    entry: Some(e.clone()),
                });
            }
            for e in prior.values() {
                changes.push(Change {
                    folder_id: e.folder_id.clone(),
                    path: e.path.clone(),
                    kind: ChangeKind::Delete,
                    entry: None,
                });
            }
            let group = self.config_snapshot().group.ok_or("Chưa tham gia nhóm")?;
            let info = SessionInfo {
                session_id: format!("catchup-{local_rev}-{target}-{}", &digest[..16]),
                group_id: group.group_id,
                revision: target,
                base_revision: local_rev,
                source_device: source,
                manifest_digest: digest,
                status: "completed".into(),
                total_bytes,
                change_count: changes.len() as u64,
                created_at: now_ms(),
                token: String::new(),
                coordinator_epoch: group.coordinator_epoch,
            };
            let detail = SessionDetail {
                info: info.clone(),
                changes,
            };
            return match self.apply_detail(&info, providers, detail)? {
                ApplyOutcome::Applied => Ok(PullResult {
                    outcome: "pulled".into(),
                    from_revision: local_rev,
                    to_revision: target,
                    applied_sessions: vec![info.session_id],
                    conflicts: 0,
                    message: format!("Đã nhận bản cập nhật gộp {local_rev} → {target}"),
                }),
                ApplyOutcome::Conflict(n) => Ok(PullResult {
                    outcome: "conflict".into(),
                    from_revision: local_rev,
                    to_revision: target,
                    applied_sessions: Vec::new(),
                    conflicts: n,
                    message: format!("{n} xung đột khi nhận bản cập nhật gộp"),
                }),
            };
        }
        let relevant: Vec<Folder> = self
            .db
            .lock()
            .unwrap()
            .list_folders()
            .into_iter()
            .filter(|f| folder_ids.contains(&f.folder_id))
            .collect();
        for f in &relevant {
            fs::create_dir_all(&f.local_path)
                .map_err(|e| format!("không tạo được thư mục {}: {e}", f.local_path))?;
            if !f.enabled {
                return Err(format!("Thư mục đang tạm dừng: {}", f.name));
            }
            self.scan_and_cache(f, true)?;
        }
        // Tinh truoc du lieu can tai (tai su dung file da giong nhau)
        let mut scan_cache: HashMap<String, HashMap<String, crate::db::ScanRow>> = HashMap::new();
        for f in &relevant {
            scan_cache.insert(
                f.folder_id.clone(),
                self.db.lock().unwrap().load_scan(&f.folder_id),
            );
        }
        let expected: HashMap<_, _> = entries
            .iter()
            .map(|e| ((&e.folder_id, &e.path), e))
            .collect();
        for f in &relevant {
            let excluded = scan::ExclusionSet::new(
                &f.exclusions,
                Some(&self.paths.root),
                Path::new(&f.local_path),
            );
            for e in entries.iter().filter(|e| e.folder_id == f.folder_id) {
                util::validate_rel_path(&e.path)?;
                if excluded.is_excluded(&e.path, e.kind == EntryKind::Dir) {
                    return Err(format!("Đường dẫn bị loại trừ: {}", e.path));
                }
            }
            for (path, row) in &scan_cache[&f.folder_id] {
                if !expected
                    .get(&(&f.folder_id, path))
                    .is_some_and(|e| e.kind == row.kind && e.hash == row.hash && e.size == row.size)
                {
                    return Err(format!(
                        "Xung đột dữ liệu nền: {path}. Giữ nguyên dữ liệu cục bộ."
                    ));
                }
            }
        }
        let mut total_bytes: u64 = 0;
        let mut files_total: u64 = 0;
        for e in entries.iter().filter(|e| e.kind == EntryKind::File) {
            files_total += 1;
            let same = scan_cache
                .get(&e.folder_id)
                .and_then(|m| m.get(&e.path))
                .map(|r| r.hash == e.hash && r.size == e.size)
                .unwrap_or(false);
            if !same {
                total_bytes = total_bytes
                    .checked_add(e.size)
                    .ok_or("Dung lượng không hợp lệ")?;
            }
        }
        self.set_status(|st| {
            st.files_total = files_total;
            st.files_done = 0;
            st.bytes_total = total_bytes;
            st.bytes_done = 0;
            st.current_session = Some(format!("{BASELINE_SID_PREFIX}{target}"));
            st.started_at = Some(now_ms());
        });
        let session_id = format!("{BASELINE_SID_PREFIX}{target}");
        let mut files_done = 0u64;
        let mut bytes_done = 0u64;
        let started = Instant::now();

        // Tao thu muc truoc
        for e in entries.iter().filter(|e| e.kind == EntryKind::Dir) {
            let Some(f) = relevant.iter().find(|f| f.folder_id == e.folder_id) else {
                continue;
            };
            util::safe_join(Path::new(&f.local_path), &e.path)?;
            util::ensure_no_reparse_ancestors(Path::new(&f.local_path), &e.path)?;
            let target = util::safe_join(Path::new(&f.local_path), &e.path)?;
            if !target.exists() {
                fs::create_dir_all(&target)
                    .map_err(|er| format!("không tạo được thư mục {}: {er}", target.display()))?;
            }
        }
        for e in entries.iter().filter(|e| e.kind == EntryKind::File) {
            util::validate_rel_path(&e.path)?;
            if e.hash.len() != 64 || !e.hash.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err("manifest nền chứa hash không hợp lệ".into());
            }
            let Some(f) = relevant.iter().find(|f| f.folder_id == e.folder_id) else {
                return Err("thiếu ánh xạ thư mục cho dữ liệu nền".into());
            };
            util::ensure_no_reparse_ancestors(Path::new(&f.local_path), &e.path)?;
            let target = util::safe_join(Path::new(&f.local_path), &e.path)?;
            let same = target.is_file()
                && scan_cache
                    .get(&e.folder_id)
                    .and_then(|m| m.get(&e.path))
                    .map(|r| r.hash == e.hash && r.size == e.size)
                    .unwrap_or(false);
            if same {
                files_done += 1;
                continue;
            }
            if target.exists() && !target.is_file() {
                return Err(format!(
                    "đích {} là thư mục, không thể ghi file",
                    target.display()
                ));
            }
            if target.try_exists().map_err(|e| e.to_string())? {
                return Err(format!("Xung đột dữ liệu nền: {}", target.display()));
            }
            let jid = self.db.lock().unwrap().add_journal(
                &session_id,
                "upsert",
                &f.folder_id,
                &e.path,
                None,
                &e.hash,
                false,
                "pending",
            )?;
            let staging = self.paths.staging_dir.join(format!("{}.part", e.hash));
            {
                let st = &self.status;
                let info_total = total_bytes;
                let mut on_bytes = |n: u64| {
                    bytes_done += n;
                    if let Ok(mut guard) = st.lock() {
                        guard.bytes_done = bytes_done;
                        let elapsed = started.elapsed().as_secs_f64().max(0.001);
                        guard.speed_bps = bytes_done as f64 / elapsed;
                        if guard.speed_bps > 1.0 {
                            guard.eta_sec = Some(
                                ((info_total.saturating_sub(bytes_done)) as f64 / guard.speed_bps)
                                    .ceil() as u64,
                            );
                        }
                    }
                };
                self.fetch_file_to_staging(providers, target_rev, e, &staging, &mut on_bytes)?;
            }
            util::ensure_no_reparse_ancestors(Path::new(&f.local_path), &e.path)?;
            self.place_staged_file(&staging, &target)?;
            let _ = fs::remove_file(&staging);
            self.db.lock().unwrap().set_journal_state(jid, "done");
            files_done += 1;
            if let Ok(mut st) = self.status.lock() {
                st.files_done = files_done;
            }
        }
        self.db
            .lock()
            .unwrap()
            .commit_baseline(target, &entries, &digest, &session_id, &source)?;
        let msg = format!(
            "Đã nhận dữ liệu nền revision {} ({} file)",
            target,
            entries.iter().filter(|e| e.kind == EntryKind::File).count()
        );
        Ok(PullResult {
            outcome: "baseline".into(),
            from_revision: local_rev,
            to_revision: target,
            applied_sessions: vec![session_id],
            conflicts: 0,
            message: msg,
        })
    }

    // ------------------------------------------------------------------
    // Bao cao ket qua cho cac may khac
    // ------------------------------------------------------------------

    fn report_sync(&self, info: &SessionInfo, status: &str, error: Option<&str>) {
        let cfg = self.config_snapshot();
        let msg = Control::ReportSync {
            session_id: info.session_id.clone(),
            device_id: cfg.device_id.clone(),
            status: status.to_string(),
            error: error.map(|e| e.to_string()),
            revision: info.revision,
            received_bytes: info.total_bytes,
            total_bytes: info.total_bytes,
        };
        let mut targets = self.candidate_addrs();
        if let Some((ip, port)) = self.find_peer_addr(&info.source_device) {
            if !targets.iter().any(|(i, p)| *i == ip && *p == port) {
                targets.push((ip, port));
            }
        }
        for (ip, port) in targets {
            if ip == "127.0.0.1" && port == self.own_tcp_port.get() {
                continue;
            }
            if let Ok(mut c) = self.connect_addr(&ip, port) {
                let _ = c.notify(msg.clone());
            }
        }
        self.db.lock().unwrap().upsert_target(
            &info.session_id,
            &cfg.device_id,
            status,
            info.total_bytes,
            info.total_bytes,
            error,
        );
    }

    // ------------------------------------------------------------------
    // Xu ly xung dot
    // ------------------------------------------------------------------

    /// accept_remote = true: sao luu file cuc bo vao backup roi nhan ban cua nhom.
    /// accept_remote = false: chi an danh sach xung dot, giu nguyen du lieu cuc bo.
    pub fn resolve_conflicts(&self, accept_remote: bool) -> Result<String, String> {
        if !accept_remote {
            self.db.lock().unwrap().clear_conflicts(None);
            self.refresh_status_basic();
            return Ok("Đã ẩn danh sách xung đột; dữ liệu cục bộ vẫn được giữ nguyên".into());
        }
        let conflicts = self.db.lock().unwrap().list_conflicts();
        if conflicts.is_empty() {
            return Ok("Không có xung đột".into());
        }
        let mut sids: BTreeSet<String> = BTreeSet::new();
        for c in &conflicts {
            sids.insert(c.session_id.clone());
        }
        {
            let mut fs = self.force_sessions.lock().unwrap();
            for s in &sids {
                fs.insert(s.clone());
            }
        }
        self.db.lock().unwrap().clear_conflicts(None);
        let r = self.pull_once()?;
        Ok(format!("Xử lý xung đột: {} ({} mục cục bộ đã được sao lưu trước khi nhận bản nhóm nếu bị ghi đè)", r.message, conflicts.len()))
    }

    // ------------------------------------------------------------------
    // Backup: khoi phuc, don het han
    // ------------------------------------------------------------------

    pub fn restore_backup(&self, backup_id: i64) -> Result<(), String> {
        let _gate = self
            .sync_gate
            .lock()
            .map_err(|_| "khóa đồng bộ bị lỗi".to_string())?;
        let rec = self
            .db
            .lock()
            .unwrap()
            .get_backup(backup_id)
            .ok_or("không tìm thấy bản backup")?;
        let folder = self
            .db
            .lock()
            .unwrap()
            .get_folder(&rec.folder_id)
            .ok_or("thư mục gốc của bản backup không còn trong cấu hình")?;
        util::validate_rel_path(&rec.original_path)?;
        util::ensure_no_reparse_ancestors(Path::new(&folder.local_path), &rec.original_path)?;
        let target = util::safe_join(Path::new(&folder.local_path), &rec.original_path)?;
        let cfg = self.config_snapshot();
        let expires_at = now_ms() + (cfg.settings.backup_days as i64) * 24 * 3600 * 1000;
        // Sao luu noi dung hien tai (neu co) truoc khi khoi phuc
        if target.is_file() {
            let current_size = target.metadata().map_err(|e| e.to_string())?.len();
            if self.total_backup_bytes().saturating_add(current_size)
                > cfg.settings.backup_max_mb.saturating_mul(1024 * 1024)
            {
                return Err("Kho sao lưu không đủ chỗ để bảo vệ file hiện tại".into());
            }
            let pre_sid = &format!("restore-{}", util::random_hex(12));
            let (brel, size) = backup::move_to_backup(
                &self.paths.backups_dir,
                pre_sid,
                &rec.folder_id,
                &rec.original_path,
                &target,
            )?;
            self.db.lock().unwrap().add_backup(
                pre_sid,
                &rec.folder_id,
                &rec.original_path,
                &brel,
                "restore_pre",
                size,
                expires_at,
            )?;
        }
        backup::restore_from_backup(&self.paths.backups_dir, &rec.backup_rel, &target)?;
        self.db
            .lock()
            .unwrap()
            .delete_scan_row(&rec.folder_id, &rec.original_path);
        self.push_event(
            "INFO",
            &format!(
                "Đã khôi phục {} từ backup #{} — đây là thay đổi cục bộ, hãy đồng bộ khi sẵn sàng",
                rec.original_path, backup_id
            ),
        );
        Ok(())
    }

    pub fn cleanup_expired_backups(&self) -> Result<u64, String> {
        let now = now_ms();
        let backups = self.db.lock().unwrap().list_backups();
        let in_journal: BTreeSet<String> = self
            .db
            .lock()
            .unwrap()
            .list_journal()
            .into_iter()
            .filter_map(|j| j.backup_rel)
            .collect();
        let mut removed = 0u64;
        for b in &backups {
            if b.expires_at < now && !in_journal.contains(&b.backup_rel) {
                if backup::remove_backup_file(&self.paths.backups_dir, &b.backup_rel).is_ok() {
                    self.db.lock().unwrap().delete_backup(b.id);
                    removed += 1;
                }
            }
        }
        if removed > 0 {
            self.push_event("INFO", &format!("Đã dọn {} bản backup hết hạn", removed));
        }
        Ok(removed)
    }

    // ------------------------------------------------------------------
    // Phuc hoi journal sau crash
    // ------------------------------------------------------------------

    pub(crate) fn recover_journal(&self) -> Result<(), String> {
        let rows = self.db.lock().unwrap().list_journal();
        if rows.is_empty() {
            return Ok(());
        }
        let mut restored = 0u64;
        for row in rows.into_iter().rev() {
            if row.session_id.starts_with(BASELINE_SID_PREFIX) {
                // Baseline la idempotent, chi can don journal de chay lai.
                self.db.lock().unwrap().delete_journal(row.id);
                continue;
            }
            let f = self
                .db
                .lock()
                .unwrap()
                .get_folder(&row.folder_id)
                .ok_or("Thiếu ánh xạ khi phục hồi")?;
            let root = Path::new(&f.local_path);
            util::ensure_no_reparse_ancestors(root, &row.path)?;
            let target = util::safe_join(root, &row.path)?;
            if let Some(brel) = &row.backup_rel {
                util::ensure_no_reparse_ancestors(&self.paths.backups_dir, brel)?;
                let backup = util::safe_join(&self.paths.backups_dir, brel)?;
                if backup.try_exists().map_err(|e| e.to_string())? {
                    let original = scan::hash_file(&backup, backup::COPY_BUF)?.1;
                    let exists = target.try_exists().map_err(|e| e.to_string())?;
                    if !exists || !file_matches_hash(&target, &original) {
                        if exists
                            && (row.expected_hash.is_empty()
                                || !file_matches_hash(&target, &row.expected_hash))
                        {
                            return Err(format!(
                                "Có chỉnh sửa riêng sau sự cố, giữ nguyên {} và bản sao {}",
                                target.display(),
                                backup.display()
                            ));
                        }
                        backup::restore_from_backup(&self.paths.backups_dir, brel, &target)?;
                        restored += 1;
                    }
                } else if row.state != "pending" || !target.is_file() {
                    return Err(format!("Không tìm thấy bản sao phục hồi: {brel}"));
                }
            } else if row.op == "upsert"
                && !row.had_backup
                && target.is_file()
                && file_matches_hash(&target, &row.expected_hash)
            {
                clear_readonly(&target);
                fs::remove_file(&target).map_err(|e| e.to_string())?;
            } else if row.op == "delete_dir" {
                fs::create_dir_all(&target).map_err(|e| e.to_string())?;
            } else if row.op == "upsert_dir" && target.is_dir() {
                let _ = fs::remove_dir(&target);
            }
            self.db.lock().unwrap().delete_journal(row.id);
        }
        if restored > 0 {
            self.push_event(
                "WARN",
                &format!(
                    "Đã khôi phục {} file từ backup sau lần dừng đột ngột trước đó",
                    restored
                ),
            );
        }
        Ok(())
    }
}

fn sort_changes<'a>(changes: &'a [Change], old_entries: &[FileEntry]) -> Vec<&'a Change> {
    let mut del_files: Vec<&Change> = Vec::new();
    let mut del_dirs: Vec<&Change> = Vec::new();
    let mut up_dirs: Vec<&Change> = Vec::new();
    let mut up_files: Vec<&Change> = Vec::new();
    for ch in changes {
        match ch.kind {
            ChangeKind::Delete => {
                // Delete changes do not carry an entry. Use the verified old
                // manifest to distinguish directories from files before
                // ordering them, otherwise nested directories can be visited
                // before their children and fail to remove.
                let old_kind = old_entries
                    .iter()
                    .find(|e| e.folder_id == ch.folder_id && e.path == ch.path)
                    .map(|e| e.kind);
                if old_kind == Some(EntryKind::Dir) {
                    del_dirs.push(ch);
                } else {
                    del_files.push(ch);
                }
            }
            ChangeKind::Upsert => match ch.entry.as_ref().map(|e| e.kind) {
                Some(EntryKind::Dir) => up_dirs.push(ch),
                _ => up_files.push(ch),
            },
        }
    }
    del_files.sort_by(|a, b| {
        a.folder_id
            .cmp(&b.folder_id)
            .then_with(|| a.path.cmp(&b.path))
    });
    del_dirs.sort_by(|a, b| {
        a.folder_id.cmp(&b.folder_id).then_with(|| {
            path_depth(&b.path)
                .cmp(&path_depth(&a.path))
                .then_with(|| b.path.cmp(&a.path))
        })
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
    let mut out = Vec::new();
    out.extend(del_files);
    out.extend(del_dirs);
    out.extend(up_dirs);
    out.extend(up_files);
    out
}

fn path_depth(path: &str) -> usize {
    path.split('/').count()
}

/// Kiem tra file co ton tai va dung hash khong (dung cho kiem thu/xac minh).
pub fn file_matches_hash(path: &Path, hash: &str) -> bool {
    scan::hash_file(path, backup::COPY_BUF)
        .map(|(_, h)| h == hash)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::{reset_staging_for_retry, sort_changes};
    use crate::model::{Change, ChangeKind, EntryKind, FileEntry};
    use std::fs;

    #[test]
    fn retry_reset_removes_partial_staging_file() {
        let dir = tempfile::tempdir().unwrap();
        let staging = dir.path().join("partial.part");
        fs::write(&staging, b"truncated prefix").unwrap();

        reset_staging_for_retry(&staging).unwrap();

        assert!(!staging.exists());
    }

    #[test]
    fn retry_reset_is_idempotent_when_staging_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let staging = dir.path().join("missing.part");

        reset_staging_for_retry(&staging).unwrap();

        assert!(!staging.exists());
    }

    #[test]
    fn deleted_directories_are_classified_from_old_manifest_and_sorted_deepest_first() {
        let delete = |path: &str| Change {
            folder_id: "folder".into(),
            path: path.into(),
            kind: ChangeKind::Delete,
            entry: None,
        };
        let changes = vec![
            delete("tree"),
            delete("tree/nested"),
            delete("tree/nested/file"),
        ];
        let old_entries = vec![
            FileEntry {
                folder_id: "folder".into(),
                path: "tree".into(),
                kind: EntryKind::Dir,
                size: 0,
                mtime_ms: 0,
                hash: String::new(),
            },
            FileEntry {
                folder_id: "folder".into(),
                path: "tree/nested".into(),
                kind: EntryKind::Dir,
                size: 0,
                mtime_ms: 0,
                hash: String::new(),
            },
            FileEntry {
                folder_id: "folder".into(),
                path: "tree/nested/file".into(),
                kind: EntryKind::File,
                size: 1,
                mtime_ms: 0,
                hash: "0".repeat(64),
            },
        ];

        let ordered: Vec<_> = sort_changes(&changes, &old_entries)
            .into_iter()
            .map(|change| change.path.as_str())
            .collect();
        assert_eq!(ordered, ["tree/nested/file", "tree/nested", "tree"]);
    }
}

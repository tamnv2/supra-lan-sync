//! Quet thu muc, ap dung ngoai le, bam BLAKE3 co cache theo metadata + file identity.

use crate::db::ScanRow;
use crate::model::{EntryKind, FileEntry};
use crate::util::{is_reparse_meta, now_ms};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

const MAX_WARNINGS: usize = 80;

#[derive(Clone)]
pub struct ExclusionSet {
    set: GlobSet,
    data_root_rel: Option<String>,
}

impl ExclusionSet {
    pub fn new(patterns: &[String], data_root: Option<&Path>, folder_root: &Path) -> Self {
        let mut builder = GlobSetBuilder::new();
        for raw in patterns {
            let p = raw.trim().replace('\\', "/");
            let p = p
                .trim_start_matches("./")
                .trim_start_matches('/')
                .trim_end_matches('/');
            if p.is_empty() {
                continue;
            }
            let mut candidates: Vec<String> = Vec::new();
            if raw.trim().ends_with('/') || raw.trim().ends_with('\\') {
                candidates.push(p.to_string());
                candidates.push(format!("**/{p}"));
                candidates.push(format!("{p}/**"));
                candidates.push(format!("**/{p}/**"));
            } else if p.contains('/') {
                // Pattern chứa dấu "/" được coi là đường dẫn tương đối (có thể là thư mục):
                // khớp chính nó, mọi thứ bên trong nó, và ở mọi độ sâu.
                candidates.push(p.to_string());
                candidates.push(format!("**/{p}"));
                candidates.push(format!("{p}/**"));
                candidates.push(format!("**/{p}/**"));
            } else {
                candidates.push(p.to_string());
                candidates.push(format!("**/{p}"));
            }
            for c in candidates {
                if let Ok(g) = GlobBuilder::new(&c).literal_separator(true).build() {
                    builder.add(g);
                }
            }
        }
        let set = builder.build().unwrap_or_else(|_| GlobSet::empty());
        // Neu thu muc du lieu cua chinh ung dung nam trong thu muc duoc quet, loai tru tuong doi.
        let data_root_rel = data_root.and_then(|dr| relative_inside(dr, folder_root));
        ExclusionSet { set, data_root_rel }
    }

    pub fn is_excluded(&self, rel: &str, is_dir: bool) -> bool {
        if rel.is_empty() {
            return false;
        }
        let normalized = rel.replace('\\', "/");
        for part in normalized.split('/') {
            let lower = part.to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                ".git-credentials"
                    | ".env"
                    | ".npmrc"
                    | ".pypirc"
                    | "id_rsa"
                    | "id_ed25519"
                    | "id_ecdsa"
                    | ".ssh"
            ) || (lower.starts_with(".env.") && lower != ".env.example")
                || lower == ".supra-lan-sync"
                || lower == "$recycle.bin"
                || lower == "system volume information"
                || lower.starts_with(".sls-tmp-")
            {
                return true;
            }
        }
        if let Some(dr) = &self.data_root_rel {
            if normalized.eq_ignore_ascii_case(dr)
                || normalized
                    .to_ascii_lowercase()
                    .starts_with(&format!("{}/", dr.to_ascii_lowercase()))
            {
                return true;
            }
        }
        if self.set.is_match(&normalized)
            || normalized
                .match_indices('/')
                .any(|(i, _)| self.set.is_match(&normalized[..i]))
        {
            return true;
        }
        if is_dir && self.set.is_match(format!("{normalized}/")) {
            return true;
        }
        false
    }
}

/// Tra ve duong dan tuong doi (dau `/`) cua `child` ben trong `root` neu co.
pub fn relative_inside(child: &Path, root: &Path) -> Option<String> {
    let c = absolutize(child);
    let r = absolutize(root);
    let cs: Vec<String> = c
        .components()
        .map(|x| x.as_os_str().to_string_lossy().to_string())
        .collect();
    let rs: Vec<String> = r
        .components()
        .map(|x| x.as_os_str().to_string_lossy().to_string())
        .collect();
    if cs.len() <= rs.len() {
        return None;
    }
    for (a, b) in rs.iter().zip(cs.iter()) {
        if !a.eq_ignore_ascii_case(b) {
            return None;
        }
    }
    Some(cs[rs.len()..].join("/"))
}

fn absolutize(p: &Path) -> PathBuf {
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|c| c.join(p))
            .unwrap_or_else(|_| p.to_path_buf())
    }
}

/// Preset loai tru goi y cho repository lap trinh (khong tu ap dung).
pub fn preset_exclusions() -> Vec<(&'static str, Vec<&'static str>)> {
    vec![
        (
            "Build & dependency",
            vec![
                "target/",
                "node_modules/",
                ".gradle/",
                "build/",
                "dist/",
                "__pycache__/",
                ".venv/",
            ],
        ),
        (
            "Cache & log",
            vec!["*.log", "*.tmp", "*.cache", ".cache/", "*.bak"],
        ),
        (
            "Thong tin xac thuc (khuyen nghi)",
            vec![
                ".env",
                ".env.*",
                "*.pem",
                "*.key",
                "*.pfx",
                "id_rsa",
                "id_ed25519",
                "*credentials*",
                ".npmrc",
                ".pypirc",
            ],
        ),
    ]
}

pub fn is_secret_like(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == ".env"
        || lower.starts_with(".env.")
        || lower.ends_with(".pem")
        || lower.ends_with(".key")
        || lower.ends_with(".pfx")
        || lower.ends_with(".p12")
        || lower == "id_rsa"
        || lower == "id_ed25519"
        || lower.contains("credential")
        || lower == ".npmrc"
        || lower == ".pypirc"
        || lower.starts_with("token.") && lower.ends_with(".json")
}

#[derive(Clone, Debug, Default)]
pub struct ScanResult {
    pub entries: Vec<FileEntry>,
    pub rows: Vec<ScanRow>,
    pub warnings: Vec<String>,
    pub total_files: u64,
    pub total_bytes: u64,
    pub hashed_files: u64,
    pub reused_files: u64,
    pub reparse_skipped: u64,
    pub duration_ms: u64,
}

#[derive(Clone, Debug)]
struct MetaInfo {
    size: u64,
    mtime_ms: i64,
    ctime_ms: i64,
    file_id: String,
}

fn file_time_to_unix_ms(ft: u64) -> i64 {
    // FILETIME: 100ns ke tu 1601-01-01
    (ft / 10_000) as i64 - 11_644_473_600_000
}

#[cfg(windows)]
fn change_key(path: &Path) -> Option<String> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        FileBasicInfo, GetFileInformationByHandleEx, FILE_BASIC_INFO, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_SHARE_READ,
    };
    use windows_sys::Win32::System::Ioctl::FSCTL_READ_FILE_USN_DATA;
    use windows_sys::Win32::System::IO::DeviceIoControl;

    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let handle = file.as_raw_handle();
    let mut buf = [0u8; 4096];
    let mut n = 0;
    // No volume handle, no journal creation. Only consume the documented V2 record.
    unsafe {
        let mut basic: FILE_BASIC_INFO = std::mem::zeroed();
        if GetFileInformationByHandleEx(
            handle,
            FileBasicInfo,
            (&mut basic as *mut FILE_BASIC_INFO).cast(),
            std::mem::size_of::<FILE_BASIC_INFO>() as u32,
        ) == 0
            || basic.ChangeTime == 0
        {
            return None;
        }
        if DeviceIoControl(
            handle,
            FSCTL_READ_FILE_USN_DATA,
            std::ptr::null(),
            0,
            buf.as_mut_ptr().cast(),
            buf.len() as u32,
            &mut n,
            std::ptr::null_mut(),
        ) == 0
            || n < 60
            || buf[4..6] != [2, 0]
        {
            return None;
        }
        let id = u64::from_le_bytes(buf[8..16].try_into().ok()?);
        let usn = i64::from_le_bytes(buf[24..32].try_into().ok()?);
        if usn <= 0 || id == 0 {
            return None;
        }
        Some(format!("v2:{id}:{usn}:{}", basic.ChangeTime))
    }
}

#[cfg(windows)]
fn meta_info(md: &std::fs::Metadata, path: &Path) -> MetaInfo {
    use std::os::windows::fs::MetadataExt;
    let mtime_ms = file_time_to_unix_ms(md.last_write_time());
    let ctime_ms = file_time_to_unix_ms(md.creation_time());
    let file_id = change_key(path).unwrap_or_default();
    MetaInfo {
        size: md.len(),
        mtime_ms,
        ctime_ms,
        file_id,
    }
}

#[cfg(not(windows))]
fn meta_info(md: &std::fs::Metadata, _path: &Path) -> MetaInfo {
    use std::os::unix::fs::MetadataExt;
    let mtime_ms = md.mtime() * 1000 + md.mtime_nsec() / 1_000_000;
    let ctime_ms = md.ctime() * 1000 + md.ctime_nsec() / 1_000_000;
    let file_id = format!("{}:{}:{}", md.dev(), md.ino(), md.ctime_nsec());
    MetaInfo {
        size: md.len(),
        mtime_ms,
        ctime_ms,
        file_id,
    }
}

pub fn hash_file(path: &Path, buf_size: usize) -> Result<(u64, String), String> {
    let mut f = File::open(path).map_err(|e| format!("khong mo duoc {}: {e}", path.display()))?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; buf_size.clamp(4096, 4 * 1024 * 1024)];
    let mut total: u64 = 0;
    loop {
        let n = f
            .read(&mut buf)
            .map_err(|e| format!("doc loi {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((total, hasher.finalize().to_hex().to_string()))
}

/// Quet mot thu muc da cau hinh. `cache` la ket qua quet da xac minh lan truoc (tu local_scan).
#[allow(clippy::too_many_arguments)]
pub fn scan_folder(
    folder_id: &str,
    root: &Path,
    exclusions: &[String],
    cache: &HashMap<String, ScanRow>,
    full_verify: bool,
    data_root: &Path,
    cancel: &AtomicBool,
    buf_size: usize,
) -> Result<ScanResult, String> {
    let started = Instant::now();
    if !root.is_dir() {
        return Err(format!(
            "thu muc khong ton tai hoac khong truy cap duoc: {}",
            root.display()
        ));
    }
    let excl = ExclusionSet::new(exclusions, Some(data_root), root);
    let mut result = ScanResult::default();
    let mut stack: Vec<(PathBuf, String)> = vec![(root.to_path_buf(), String::new())];
    let mut warnings = 0usize;
    let push_warning = |result: &mut ScanResult, msg: String, warnings: &mut usize| {
        if *warnings < MAX_WARNINGS {
            result.warnings.push(msg);
            *warnings += 1;
        }
    };

    while let Some((dir_abs, dir_rel)) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            return Err("da huy quet".into());
        }
        let rd = std::fs::read_dir(&dir_abs)
            .map_err(|e| format!("Không đọc được {}: {e}", dir_abs.display()))?;
        for ent in rd {
            if cancel.load(Ordering::Relaxed) {
                return Err("da huy quet".into());
            }
            let ent = ent.map_err(|e| format!("Không đọc được mục thư mục: {e}"))?;
            let name_str = ent
                .file_name()
                .into_string()
                .map_err(|_| "Tên file không hợp lệ")?;
            let rel = if dir_rel.is_empty() {
                name_str.clone()
            } else {
                format!("{dir_rel}/{name_str}")
            };
            // symlink_metadata de khong di theo symlink/junction
            let md = std::fs::symlink_metadata(ent.path())
                .map_err(|e| format!("Không đọc được thông tin {rel}: {e}"))?;
            let is_dir = md.is_dir();
            if excl.is_excluded(&rel, is_dir) {
                continue;
            }
            if md.file_type().is_symlink() || is_reparse_meta(&md) {
                return Err(format!("Hãy loại trừ liên kết không hỗ trợ: {rel}"));
            }
            let lower = rel.to_ascii_lowercase();
            if (lower == ".git" || lower.ends_with("/.git")) && md.is_file() {
                return Err(format!("Cần kiểm tra ánh xạ worktree/submodule: {rel}"));
            }
            if lower.split('/').any(|p| p == ".git")
                && (lower.ends_with(".lock")
                    || matches!(
                        name_str.as_str(),
                        "MERGE_HEAD"
                            | "REBASE_HEAD"
                            | "rebase-apply"
                            | "rebase-merge"
                            | "gc.pid"
                            | "CHERRY_PICK_HEAD"
                            | "worktrees"
                            | "alternates"
                    ))
            {
                return Err(format!("Git đang bận hoặc có dữ liệu liên kết: {rel}"));
            }
            if is_dir {
                let entry = FileEntry {
                    folder_id: folder_id.to_string(),
                    path: rel.clone(),
                    kind: EntryKind::Dir,
                    size: 0,
                    mtime_ms: 0,
                    hash: String::new(),
                };
                result.entries.push(entry);
                stack.push((ent.path(), rel));
            } else if md.is_file() {
                if lower == ".git/config" || lower.ends_with("/.git/config") {
                    if md.len() > 1024 * 1024 {
                        return Err(format!("Cần kiểm tra cấu hình Git: {rel}"));
                    }
                    let config =
                        std::fs::read_to_string(ent.path()).map_err(|e| format!("{rel}: {e}"))?;
                    if config.lines().any(|line| {
                        let line = line.trim().to_ascii_lowercase();
                        line.starts_with("extraheader")
                            || line.starts_with("worktree =")
                            || line.split_once("://").is_some_and(|(_, rest)| {
                                rest.split('/')
                                    .next()
                                    .is_some_and(|host| host.contains('@'))
                            })
                    }) {
                        return Err(format!("Cấu hình Git có thông tin xác thực hoặc đường dẫn riêng. Kiểm tra hoặc loại trừ {rel}"));
                    }
                }
                if is_secret_like(&name_str) {
                    push_warning(
                        &mut result,
                        format!("file co the chua thong tin xac thuc (can nhac loai tru): {rel}"),
                        &mut warnings,
                    );
                }
                let mi = meta_info(&md, &ent.path());
                let cached = cache.get(&rel);
                let reuse = !full_verify
                    && !mi.file_id.is_empty()
                    && cached
                        .map(|c| {
                            c.kind == EntryKind::File
                                && c.matches_meta(
                                    EntryKind::File,
                                    mi.size,
                                    mi.mtime_ms,
                                    mi.ctime_ms,
                                    &mi.file_id,
                                )
                                && !c.hash.is_empty()
                        })
                        .unwrap_or(false);
                let hash = if reuse {
                    result.reused_files += 1;
                    cached.map(|c| c.hash.clone()).unwrap_or_default()
                } else {
                    let (size, hash) = hash_file(&ent.path(), buf_size)?;
                    let after = std::fs::symlink_metadata(ent.path()).map_err(|e| e.to_string())?;
                    if size != md.len()
                        || size != after.len()
                        || md.modified().ok() != after.modified().ok()
                        || is_reparse_meta(&after)
                        || mi.file_id != meta_info(&after, &ent.path()).file_id
                    {
                        return Err(format!("File thay đổi trong lúc quét: {rel}"));
                    }
                    result.hashed_files += 1;
                    hash
                };
                let entry = FileEntry {
                    folder_id: folder_id.to_string(),
                    path: rel.clone(),
                    kind: EntryKind::File,
                    size: mi.size,
                    mtime_ms: mi.mtime_ms,
                    hash: hash.clone(),
                };
                result.entries.push(entry);
                result.rows.push(ScanRow {
                    path: rel,
                    kind: EntryKind::File,
                    size: mi.size,
                    mtime_ms: mi.mtime_ms,
                    ctime_ms: mi.ctime_ms,
                    file_id: mi.file_id,
                    hash,
                });
                result.total_files += 1;
                result.total_bytes += mi.size;
            } else {
                push_warning(
                    &mut result,
                    format!("bo qua loai file dac biet: {rel}"),
                    &mut warnings,
                );
            }
        }
    }
    // Ghi nhan thu muc (khong ghi hash/size co y nghia)
    for e in result.entries.iter_mut() {
        if e.kind == EntryKind::Dir {
            e.size = 0;
            e.hash.clear();
        }
    }
    result.entries.sort_by(|a, b| a.path.cmp(&b.path));
    result.rows.sort_by(|a, b| a.path.cmp(&b.path));
    result.duration_ms = (now_ms() - started_ms(started)) as u64;
    Ok(result)
}

fn started_ms(started: Instant) -> i64 {
    now_ms() - started.elapsed().as_millis() as i64
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn exclusion_patterns() {
        let set = ExclusionSet::new(
            &[
                "target/".into(),
                "*.log".into(),
                "docs/tmp".into(),
                "repo/.cache/**".into(),
            ],
            None,
            Path::new("C:\\x"),
        );
        assert!(set.is_excluded("repo/.git-credentials", false));
        assert!(set.is_excluded("repo/.env.local", false));
        assert!(!set.is_excluded("repo/.env.example", false));
        assert!(set.is_excluded("target", true));
        assert!(set.is_excluded("proj/target/debug/a.o", false));
        assert!(set.is_excluded("a/b/app.log", false));
        assert!(set.is_excluded("docs/tmp", false));
        assert!(set.is_excluded("docs/tmp/x.txt", false));
        assert!(set.is_excluded("repo/.cache/a/b", false));
        assert!(!set.is_excluded("src/main.rs", false));
        assert!(!set.is_excluded("targets.txt", false));
        assert!(set.is_excluded(".supra-lan-sync/state.db", false));
    }

    #[test]
    fn scan_basic_and_cache() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("data");
        fs::create_dir_all(root.join("sub/empty")).unwrap();
        fs::write(root.join("a.txt"), b"hello").unwrap();
        fs::write(root.join("sub/b.bin"), vec![7u8; 1000]).unwrap();
        fs::write(root.join("debug.log"), b"log").unwrap();
        fs::write(root.join("target.tmp"), b"x").unwrap();
        let cancel = AtomicBool::new(false);
        let excl = vec!["*.log".to_string(), "target/".to_string()];
        let res = scan_folder(
            "f1",
            &root,
            &excl,
            &HashMap::new(),
            false,
            &dir.path().join("appdata"),
            &cancel,
            64 * 1024,
        )
        .unwrap();
        let paths: Vec<&str> = res.entries.iter().map(|e| e.path.as_str()).collect();
        assert!(paths.contains(&"a.txt"));
        assert!(paths.contains(&"sub/b.bin"));
        assert!(paths.contains(&"sub"));
        assert!(paths.contains(&"sub/empty"));
        assert!(!paths.iter().any(|p| p.ends_with(".log")));
        assert_eq!(res.total_files, 3);
        assert_eq!(res.hashed_files, 3);
        let hash_a = res
            .entries
            .iter()
            .find(|e| e.path == "a.txt")
            .unwrap()
            .hash
            .clone();
        assert_eq!(hash_a, blake3::hash(b"hello").to_hex().to_string());

        let cache: HashMap<String, ScanRow> = res
            .rows
            .iter()
            .map(|r| (r.path.clone(), r.clone()))
            .collect();
        let res2 = scan_folder(
            "f1",
            &root,
            &excl,
            &cache,
            false,
            &dir.path().join("appdata"),
            &cancel,
            64 * 1024,
        )
        .unwrap();
        let eligible = res.rows.iter().filter(|r| !r.file_id.is_empty()).count() as u64;
        assert_eq!(res2.hashed_files, 3 - eligible);
        assert_eq!(res2.reused_files, eligible);
        assert_eq!(res.entries, res2.entries);

        // Full verify bam lai tat ca
        let res3 = scan_folder(
            "f1",
            &root,
            &excl,
            &cache,
            true,
            &dir.path().join("appdata"),
            &cancel,
            64 * 1024,
        )
        .unwrap();
        assert_eq!(res3.hashed_files, 3);

        // Sua noi dung cung kich thuoc nhung khac mtime
        fs::write(root.join("a.txt"), b"world").unwrap();
        let res4 = scan_folder(
            "f1",
            &root,
            &excl,
            &cache,
            false,
            &dir.path().join("appdata"),
            &cancel,
            64 * 1024,
        )
        .unwrap();
        let hash_a2 = res4
            .entries
            .iter()
            .find(|e| e.path == "a.txt")
            .unwrap()
            .hash
            .clone();
        assert_ne!(hash_a, hash_a2);
    }

    #[test]
    fn scan_unicode_and_empty_dir() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("d");
        fs::create_dir_all(root.join("thư mục rỗng")).unwrap();
        fs::write(root.join("tiếng việt.txt"), "xin chào".as_bytes()).unwrap();
        let cancel = AtomicBool::new(false);
        let res = scan_folder(
            "f",
            &root,
            &[],
            &HashMap::new(),
            false,
            &dir.path().join("x"),
            &cancel,
            64 * 1024,
        )
        .unwrap();
        let paths: Vec<&str> = res.entries.iter().map(|e| e.path.as_str()).collect();
        assert!(paths.contains(&"thư mục rỗng"));
        assert!(paths.contains(&"tiếng việt.txt"));
    }
}

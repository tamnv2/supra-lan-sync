//! Kho backup: chi luu file bi ghi de hoac bi xoa, gioi han dung luong va thoi gian luu.

use crate::util::safe_join;
use std::fs;
use std::io::{Read, Write};
use std::path::Path;

/// Kich thuoc toi da cua mot lan copy buffer.
pub const COPY_BUF: usize = 256 * 1024;

/// Tinh tong dung luong thu muc backup hien co (byte).
pub fn dir_size_bytes(dir: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        if let Ok(rd) = fs::read_dir(&d) {
            for ent in rd.flatten() {
                if let Ok(md) = ent.metadata() {
                    if md.is_dir() {
                        stack.push(ent.path());
                    } else {
                        total = total.saturating_add(md.len());
                    }
                }
            }
        }
    }
    total
}

/// Sao chep file voi buffer gioi han (khong load toan bo vao RAM).
pub fn copy_file_buffered(src: &Path, dst: &Path, buf_size: usize) -> Result<u64, String> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("tao thu muc backup loi: {e}"))?;
    }
    let mut input =
        fs::File::open(src).map_err(|e| format!("mo file nguon {} loi: {e}", src.display()))?;
    let mut output =
        fs::File::create(dst).map_err(|e| format!("tao file backup {} loi: {e}", dst.display()))?;
    let mut buf = vec![0u8; buf_size.clamp(4096, 4 * 1024 * 1024)];
    let mut total = 0u64;
    loop {
        let n = input
            .read(&mut buf)
            .map_err(|e| format!("doc file nguon loi: {e}"))?;
        if n == 0 {
            break;
        }
        output
            .write_all(&buf[..n])
            .map_err(|e| format!("ghi file backup loi: {e}"))?;
        total += n as u64;
    }
    output
        .flush()
        .map_err(|e| format!("flush file backup loi: {e}"))?;
    Ok(total)
}

fn clear_readonly(p: &Path) {
    if let Ok(md) = fs::symlink_metadata(p) {
        let mut perms = md.permissions();
        if perms.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = fs::set_permissions(p, perms);
        }
    }
}

/// Di chuyen file vao kho backup. Uu tien rename cung volume; neu khac volume thi copy roi xoa.
/// Tra ve (duong dan tuong doi trong backups_dir, kich thuoc file).
pub fn backup_rel_for(session_id: &str, folder_id: &str, rel_path: &str) -> Result<String, String> {
    crate::util::validate_rel_path(rel_path)?;
    let rel_norm = rel_path.replace('\\', "/");
    let safe_sid: String = session_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let safe_sid = if safe_sid.is_empty() {
        "manual".to_string()
    } else {
        safe_sid
    };
    let safe_fid: String = folder_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let safe_fid = if safe_fid.is_empty() {
        "folder".to_string()
    } else {
        safe_fid
    };
    Ok(format!("{safe_sid}/{safe_fid}/{rel_norm}"))
}

pub fn move_to_backup(
    backups_dir: &Path,
    session_id: &str,
    folder_id: &str,
    rel_path: &str,
    src_abs: &Path,
) -> Result<(String, u64), String> {
    let size = fs::symlink_metadata(src_abs).map(|m| m.len()).unwrap_or(0);
    let backup_rel = backup_rel_for(session_id, folder_id, rel_path)?;
    let dst = safe_join(backups_dir, &backup_rel)?;
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("tao thu muc backup loi: {e}"))?;
    }
    clear_readonly(src_abs);
    match fs::rename(src_abs, &dst) {
        Ok(_) => Ok((backup_rel, size)),
        Err(_) => {
            // Khac volume hoac bi chan: copy roi xoa.
            copy_file_buffered(src_abs, &dst, COPY_BUF)?;
            fs::remove_file(src_abs).map_err(|e| format!("xoa file nguon sau backup loi: {e}"))?;
            Ok((backup_rel, size))
        }
    }
}

pub fn restore_from_backup(
    backups_dir: &Path,
    backup_rel: &str,
    target_abs: &Path,
) -> Result<(), String> {
    let src = safe_join(backups_dir, backup_rel)?;
    if !src.is_file() {
        return Err("khong tim thay file backup".into());
    }
    if let Some(parent) = target_abs.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("tao thu muc dich loi: {e}"))?;
    }
    let tmp = target_abs.with_file_name(format!(
        "{}.sls-tmp-restore-{}",
        target_abs
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "file".into()),
        crate::util::random_hex(4)
    ));
    copy_file_buffered(&src, &tmp, COPY_BUF)?;
    clear_readonly(target_abs);
    if target_abs.exists() {
        let _ = fs::remove_file(target_abs);
    }
    fs::rename(&tmp, target_abs).map_err(|e| format!("dat file khoi phuc loi: {e}"))?;
    Ok(())
}

pub fn remove_backup_file(backups_dir: &Path, backup_rel: &str) -> Result<(), String> {
    let p = safe_join(backups_dir, backup_rel)?;
    if p.exists() {
        clear_readonly(&p);
        fs::remove_file(&p).map_err(|e| format!("xoa file backup loi: {e}"))?;
    }
    // Don thu muc rong (khong quan trong neu con file khac)
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_move_and_restore() {
        let dir = tempfile::tempdir().unwrap();
        let backups = dir.path().join("backups");
        let work = dir.path().join("work.txt");
        fs::write(&work, b"old-content").unwrap();
        let (rel, size) =
            move_to_backup(&backups, "sess1", "fold1", "sub/work.txt", &work).unwrap();
        assert_eq!(size, 11);
        assert!(!work.exists());
        assert!(backups.join(&rel).exists());
        restore_from_backup(&backups, &rel, &work).unwrap();
        assert_eq!(fs::read(&work).unwrap(), b"old-content");
        remove_backup_file(&backups, &rel).unwrap();
        assert!(!backups.join(&rel).exists());
    }

    #[test]
    fn backup_rejects_path_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("x.txt");
        fs::write(&src, b"x").unwrap();
        let backups = dir.path().join("backups");
        assert!(move_to_backup(&backups, "s", "f", "../evil.txt", &src).is_err());
        assert!(restore_from_backup(&backups, "../../etc/passwd", &dir.path().join("y")).is_err());
    }
}

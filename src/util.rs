//! Tien ich dung chung: thoi gian, dinh dang, duong dan an toan, dung luong o dia.

use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn format_time(ms: i64) -> String {
    if ms <= 0 {
        return "-".to_string();
    }
    jiff::Timestamp::from_millisecond(ms)
        .map(|d| {
            d.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%d/%m/%Y %H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|_| "-".to_string())
}

pub fn format_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{} {}", n, UNITS[i])
    } else {
        format!("{:.1} {}", v, UNITS[i])
    }
}

pub fn random_hex(bytes: usize) -> String {
    use rand::RngCore;
    let mut buf = vec![0u8; bytes];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    hex::encode(buf)
}

/// Kiem tra duong dan tuong doi an toan (khong tuyet doi, khong `..`, khong o dia, khong NUL).
pub fn validate_rel_path(rel: &str) -> Result<(), String> {
    if rel.is_empty() {
        return Err("duong dan rong".into());
    }
    if rel.contains('\0') {
        return Err("duong dan chua NUL".into());
    }
    if rel.starts_with('/') || rel.starts_with('\\') {
        return Err(format!("duong dan tuyet doi khong hop le: {rel}"));
    }
    let normalized = rel.replace('\\', "/");
    // Tu choi tien to o dia kieu C: hoac UNC
    if normalized.len() >= 2 && normalized.as_bytes()[1] == b':' {
        return Err(format!("duong dan co o dia khong hop le: {rel}"));
    }
    for part in normalized.split('/') {
        if part.is_empty() {
            return Err(format!("thanh phan duong dan rong: {rel}"));
        }
        if part == "." || part == ".." {
            return Err(format!("duong dan chua thanh phan tuong doi: {rel}"));
        }
        // Ky tu khong hop le tren Windows
        if part.chars().any(|c| {
            c == '<' || c == '>' || c == ':' || c == '"' || c == '|' || c == '?' || c == '*'
        }) {
            return Err(format!("ten thanh phan khong hop le: {part}"));
        }
        // Ten thiet bi danh rieng cua Windows
        let upper = part.trim_end_matches(['.', ' ']).to_ascii_uppercase();
        let base = upper.split('.').next().unwrap_or("");
        if matches!(
            base,
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        ) {
            return Err(format!("ten thiet bi Windows khong hop le: {part}"));
        }
        if part.ends_with(' ') || part.ends_with('.') {
            return Err(format!(
                "ten thanh phan ket thuc bang khoang trang/dau cham: {part}"
            ));
        }
    }
    let p = Path::new(rel);
    for comp in p.components() {
        match comp {
            Component::Normal(_) => {}
            _ => return Err(format!("duong dan khong an toan: {rel}")),
        }
    }
    Ok(())
}

/// Noi duong dan tuong doi vao goc thu muc va kiem tra khong thoat ra ngoai goc.
/// Tra ve duong dan tuyet doi (chua nhat ky canonicalize vi file co the chua ton tai).
pub fn safe_join(root: &Path, rel: &str) -> Result<PathBuf, String> {
    validate_rel_path(rel)?;
    let root_abs = if root.is_absolute() {
        root.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| e.to_string())?
            .join(root)
    };
    let mut out = root_abs.clone();
    for part in rel.replace('\\', "/").split('/') {
        out.push(part);
    }
    if !path_starts_with(&out, &root_abs) {
        return Err(format!("duong dan thoat ra ngoai thu muc goc: {rel}"));
    }
    Ok(out)
}

fn path_starts_with(path: &Path, base: &Path) -> bool {
    let norm = |p: &Path| -> Vec<String> {
        p.components()
            .filter_map(|c| match c {
                Component::Prefix(pre) => Some(pre.as_os_str().to_string_lossy().to_lowercase()),
                Component::RootDir => Some("/".to_string()),
                Component::Normal(s) => Some(s.to_string_lossy().to_lowercase()),
                _ => None,
            })
            .collect()
    };
    let a = norm(path);
    let b = norm(base);
    a.len() >= b.len() && a[..b.len()] == b[..]
}

/// Kiem tra moi thanh phan da ton tai tren duong dan den dich khong phai la reparse point/symlink.
pub fn ensure_no_reparse_ancestors(root: &Path, rel: &str) -> Result<(), String> {
    let mut cur = root.to_path_buf();
    if is_reparse(&cur) {
        return Err("thu muc goc la symlink/junction".into());
    }
    let normalized = rel.replace('\\', "/");
    let parts: Vec<&str> = normalized.split('/').filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return Ok(());
    }
    for part in &parts {
        cur.push(part);
        match std::fs::symlink_metadata(&cur) {
            Ok(md) => {
                if is_reparse_meta(&md) || md.file_type().is_symlink() {
                    return Err(format!(
                        "duong dan di qua symlink/junction: {}",
                        cur.display()
                    ));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}

pub fn is_reparse(p: &Path) -> bool {
    match std::fs::symlink_metadata(p) {
        Ok(md) => is_reparse_meta(&md) || md.file_type().is_symlink(),
        Err(_) => false,
    }
}

pub fn is_reparse_meta(md: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        let _ = md;
        false
    }
}

/// Dung luong con trong (byte) tai duong dan; tra ve u64::MAX neu khong xac dinh duoc.
pub fn free_space(path: &Path) -> u64 {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        if !wide.ends_with(&[0]) {
            wide.push(0);
        }
        let mut avail: u64 = 0;
        // Kieu ULARGE_INTEGER trong windows-sys la i64; ep qua *mut u64 tuong thich bo nho.
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut avail as *mut u64 as *mut _,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if ok != 0 {
            avail
        } else {
            u64::MAX
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        u64::MAX
    }
}

/// Chuyen ten file/thu muc thanh ten an toan cho ten thu muc.
pub fn sanitize_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() {
            out.push('_');
        } else {
            out.push(c);
        }
    }
    let trimmed = out.trim().trim_end_matches(['.', ' ']).to_string();
    if trimmed.is_empty() {
        "folder".to_string()
    } else {
        trimmed
    }
}

/// Thu muc du lieu mac dinh cua nguoi dung (Documents tren Windows).
pub fn documents_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Ok(profile) = std::env::var("USERPROFILE") {
            let p = PathBuf::from(&profile).join("Documents");
            if p.exists() {
                return p;
            }
            return PathBuf::from(profile);
        }
    }
    std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
}

#[cfg(test)]
mod tests {
    use super::validate_rel_path;

    #[test]
    fn rejects_windows_reserved_device_names() {
        for path in ["CON", "con.txt", "nested\\AUX.log"] {
            assert!(
                validate_rel_path(path).is_err(),
                "accepted reserved path: {path}"
            );
        }
    }

    #[test]
    fn rejects_trailing_dot_or_space_in_components() {
        for path in ["name.", "name ", "nested\\file.", "nested\\file "] {
            assert!(
                validate_rel_path(path).is_err(),
                "accepted trailing dot/space path: {path}"
            );
        }
    }

    #[test]
    fn rejects_empty_path_components() {
        for path in ["dir//file", "dir\\\\file", "//file"] {
            assert!(
                validate_rel_path(path).is_err(),
                "accepted empty component: {path}"
            );
        }
    }

    #[test]
    fn rejects_unc_paths() {
        for path in [r"\\server\share\file.txt", "//server/share/file.txt"] {
            assert!(
                validate_rel_path(path).is_err(),
                "accepted UNC path: {path}"
            );
        }
    }
}

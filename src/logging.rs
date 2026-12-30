//! Log co cau truc, xoay vong theo kich thuoc, tu don log qua 7 ngay.
//! Khong bao gio ghi ma nhom, khoa bi mat, credential hoac noi dung file.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;
const RETENTION_DAYS: u64 = 7;

struct Logger {
    dir: PathBuf,
    debug: bool,
    file: Mutex<Option<(PathBuf, File)>>,
    last_cleanup: Mutex<i64>,
}

static LOGGER: OnceLock<Logger> = OnceLock::new();

pub fn init(dir: &Path, debug: bool) {
    let _ = std::fs::create_dir_all(dir);
    let _ = LOGGER.set(Logger {
        dir: dir.to_path_buf(),
        debug,
        file: Mutex::new(None),
        last_cleanup: Mutex::new(0),
    });
    cleanup_old_logs(dir);
}

pub fn set_debug(enabled: bool) {
    // Logger chi khoi tao mot lan voi co debug; khi can bat dong, ghi de qua bien moi truong khong kha thi,
    // nen chi ho tro bat tu dau. Ham nay giu lai cho tuong thich API.
    let _ = enabled;
}

pub fn log_dir() -> Option<PathBuf> {
    LOGGER.get().map(|l| l.dir.clone())
}

pub fn cleanup_old_logs(dir: &Path) {
    let cutoff = SystemTime::now().checked_sub(Duration::from_secs(RETENTION_DAYS * 24 * 3600));
    let Some(cutoff) = cutoff else { return };
    if let Ok(entries) = std::fs::read_dir(dir) {
        for ent in entries.flatten() {
            let path = ent.path();
            let is_log = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e == "log")
                .unwrap_or(false);
            if !is_log {
                continue;
            }
            if let Ok(md) = ent.metadata() {
                if let Ok(modified) = md.modified() {
                    if modified < cutoff {
                        let _ = std::fs::remove_file(&path);
                    }
                }
            }
        }
    }
}

fn write_line(level: &str, module: &str, message: &str) {
    let Some(logger) = LOGGER.get() else {
        return;
    };
    if level == "DEBUG" && !logger.debug {
        return;
    }
    let now = jiff::Zoned::now();
    let line = format!(
        "{} {:<5} [{}] {}\n",
        now.strftime("%Y-%m-%d %H:%M:%S%.3f"),
        level,
        module,
        message
    );
    let mut guard = match logger.file.lock() {
        Ok(g) => g,
        Err(_) => return,
    };
    // Xoay vong neu file hien tai qua lon.
    let need_rotate = match guard.as_ref() {
        Some((path, _)) => std::fs::metadata(path)
            .map(|m| m.len() >= MAX_LOG_BYTES)
            .unwrap_or(false),
        None => false,
    };
    if need_rotate {
        if let Some((old_path, _)) = guard.take() {
            let rotated =
                old_path.with_file_name(format!("app-{}.log", now.strftime("%Y%m%d-%H%M%S")));
            let _ = std::fs::rename(&old_path, rotated);
        }
    }
    if guard.is_none() {
        let path = logger
            .dir
            .join(format!("app-{}.log", now.strftime("%Y%m%d")));
        match OpenOptions::new().create(true).append(true).open(&path) {
            Ok(f) => *guard = Some((path, f)),
            Err(_) => return,
        }
    }
    if let Some((_, f)) = guard.as_mut() {
        let _ = f.write_all(line.as_bytes());
        let _ = f.flush();
    }
    drop(guard);
    // Don log qua han toi da 1 lan/ngay.
    let now_ms = crate::util::now_ms();
    if let Ok(mut last) = logger.last_cleanup.lock() {
        if now_ms - *last > 24 * 3600 * 1000 {
            *last = now_ms;
            cleanup_old_logs(&logger.dir);
        }
    }
}

pub fn info(module: &str, msg: &str) {
    write_line("INFO", module, msg);
}
pub fn warn(module: &str, msg: &str) {
    write_line("WARN", module, msg);
}
pub fn error(module: &str, msg: &str) {
    write_line("ERROR", module, msg);
}
pub fn debug(module: &str, msg: &str) {
    write_line("DEBUG", module, msg);
}

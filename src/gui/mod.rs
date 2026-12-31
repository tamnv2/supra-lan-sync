//! Giao dien Win32 native (khong WebView/Electron).
//!
//! Cua so chinh gom: nut dong bo lon, cac nut chuc nang, danh sach thiet bi / thu muc /
//! xung dot, vung nhat ky; bieu tuong khay he thong; single instance; timer 1 giay.

#![allow(clippy::upper_case_acronyms)]

use crate::config::PerfMode;
use crate::model::*;
use crate::node::{parse_manual_peer, Node};
use crate::util;
use std::mem::size_of;
use std::ptr::{null, null_mut};
use std::sync::{Mutex, OnceLock};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[inline]
fn rgb(r: u32, g: u32, b: u32) -> u32 {
    (r & 0xFF) | ((g & 0xFF) << 8) | ((b & 0xFF) << 16)
}

const CLASS_MAIN: &str = "SupraLANSyncMainWnd";
const CLASS_FORM: &str = "SupraLANSyncFormWnd";
const TIMER_ID: usize = 1;
const WM_TRAY: u32 = WM_APP + 1;

// Control IDs
const ID_SYNC: usize = 1000;
const ID_DONE: usize = 1001;
const ID_CREATE_GROUP: usize = 1010;
const ID_JOIN_GROUP: usize = 1011;
const ID_ADD_FOLDER: usize = 1012;
const ID_PULL: usize = 1019;
const ID_VERIFY: usize = 1013;
const ID_SETTINGS: usize = 1014;
const ID_BACKUP: usize = 1015;
const ID_CONFLICTS: usize = 1016;
const ID_LOG: usize = 1017;
const ID_LEAVE: usize = 1018;
const ID_STATUS: usize = 1100;
const ID_GROUP: usize = 1101;
const ID_PROGRESS: usize = 1102;
const ID_DEVICES: usize = 1110;
const ID_FOLDERS: usize = 1111;
const ID_CONFLICT_LIST: usize = 1112;
const ID_LOG_EDIT: usize = 1120;
const ID_TRAY_OPEN: usize = 9001;
const ID_TRAY_SYNC: usize = 9002;
const ID_TRAY_EXIT: usize = 9003;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn loword(v: usize) -> usize {
    v & 0xFFFF
}

struct GuiState {
    node: Node,
    hwnd: isize,
    h_status: isize,
    h_group: isize,
    h_progress: isize,
    h_devices: isize,
    h_folders: isize,
    h_conflicts: isize,
    h_log: isize,
    last_seq: u64,
    last_dev_sig: String,
    last_folder_sig: String,
    last_conflict_sig: String,
    tray_added: bool,
    exiting: bool,
}

static GUI: OnceLock<Mutex<GuiState>> = OnceLock::new();

fn with_gui<R>(f: impl FnOnce(&mut GuiState) -> R) -> Option<R> {
    GUI.get().and_then(|m| m.lock().ok().map(|mut g| f(&mut g)))
}

struct FormState {
    hwnd: isize,
    edits: Vec<isize>,
    values: Option<Vec<String>>,
}
static FORM: OnceLock<Mutex<FormState>> = OnceLock::new();

unsafe fn set_text(hwnd: HWND, s: &str) {
    if hwnd.is_null() {
        return;
    }
    let w = wide(s);
    SetWindowTextW(hwnd, w.as_ptr());
}

unsafe fn get_text(hwnd: HWND) -> String {
    if hwnd.is_null() {
        return String::new();
    }
    let len = GetWindowTextLengthW(hwnd);
    let mut buf = vec![0u16; (len.max(0) as usize) + 2];
    let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

unsafe fn msg_box(parent: HWND, text: &str, title: &str, flags: MESSAGEBOX_STYLE) -> i32 {
    let t = wide(text);
    let c = wide(title);
    MessageBoxW(parent, t.as_ptr(), c.as_ptr(), flags) as i32
}

#[allow(clippy::too_many_arguments)]
unsafe fn ctl(
    class: &str,
    text: &str,
    style: u32,
    ex: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    parent: HWND,
    id: usize,
) -> HWND {
    let c = wide(class);
    let t = wide(text);
    let hwnd = CreateWindowExW(
        ex,
        c.as_ptr(),
        t.as_ptr(),
        style,
        x,
        y,
        w,
        h,
        parent,
        id as HMENU,
        GetModuleHandleW(null()),
        null(),
    );
    if !hwnd.is_null() {
        SendMessageW(hwnd, WM_SETFONT, ui_font(false), 1);
    }
    hwnd
}

unsafe fn child(
    parent: HWND,
    class: &str,
    text: &str,
    style: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: usize,
) -> HWND {
    ctl(
        class,
        text,
        style | WS_CHILD | WS_VISIBLE,
        0,
        x,
        y,
        w,
        h,
        parent,
        id,
    )
}

fn status_text(node: &Node) -> String {
    let st = node.status_snapshot();
    let mut s = if st.phase.is_empty() {
        "Sẵn sàng".to_string()
    } else {
        st.phase.clone()
    };
    if let Some(err) = &st.error {
        s.push_str(&format!(" — Lỗi: {err}"));
    }
    s
}

fn status_detail(st: &RuntimeStatus) -> String {
    let mut parts: Vec<String> = Vec::new();
    parts.push(format!("Revision hiện tại: {}", st.current_revision));
    parts.push(format!("Xung đột: {}", st.conflict_count));
    if st.bytes_total > 0 {
        parts.push(format!(
            "Tiến độ: {} / {}",
            util::format_bytes(st.bytes_done),
            util::format_bytes(st.bytes_total)
        ));
        if st.speed_bps > 1.0 {
            parts.push(format!(
                "Tốc độ: {}/s",
                util::format_bytes(st.speed_bps as u64)
            ));
        }
    } else if st.files_total > 0 {
        parts.push(format!("Mục: {}/{}", st.files_done, st.files_total));
    }
    if let Some(eta) = st.eta_sec {
        parts.push(format!("Còn lại ~{eta}s"));
    }
    if st.syncing {
        parts.push("Đang đồng bộ...".into());
    }
    parts.join("  •  ")
}

fn group_text(node: &Node, folders: &[FolderStats]) -> String {
    let cfg = node.config_snapshot();
    match &cfg.group {
        Some(g) => format!(
            "{}  •  {}  •  {} thư mục  •  {}",
            g.name,
            cfg.device_name,
            folders.len(),
            util::format_bytes(folders.iter().map(|f| f.indexed_bytes).sum())
        ),
        None => {
            let groups = node.discovered_groups();
            if groups.is_empty() {
                format!("Chưa tham gia nhóm nào  •  Máy này: {}", cfg.device_name)
            } else {
                let available = groups
                    .iter()
                    .map(|group| format!("{} [{}]", group.name, group.group_id))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "Chưa tham gia nhóm nào  •  Máy này: {}  •  Nhóm khả dụng: {}",
                    cfg.device_name, available
                )
            }
        }
    }
}

fn sync_trigger(node: &Node) {
    static REQUESTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if node.status_snapshot().syncing || REQUESTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    node.push_event("INFO", "Đang chuẩn bị gửi thay đổi từ máy này");
    let n = node.clone();
    std::thread::spawn(move || {
        let _ = n.sync_all(None, false);
        REQUESTED.store(false, std::sync::atomic::Ordering::SeqCst);
    });
}

fn pull_trigger(node: &Node) {
    static REQUESTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if node.status_snapshot().syncing || REQUESTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    node.push_event("INFO", "Đang chủ động nhận thay đổi từ máy khác");
    let n = node.clone();
    std::thread::spawn(move || {
        if let Err(e) = n.pull_once() {
            n.push_event("ERROR", &format!("Nhận đồng bộ thất bại: {e}"));
        }
        REQUESTED.store(false, std::sync::atomic::Ordering::SeqCst);
    });
}

fn refresh_gui(g: &mut GuiState) {
    let node = g.node.clone();
    let hwnd = g.hwnd as HWND;
    unsafe {
        let joined = node.config_snapshot().group.is_some();
        let folders = node.folder_stats();
        let busy = node.status_snapshot().syncing;
        for (id, enabled) in [
            (ID_CREATE_GROUP, !joined),
            (ID_JOIN_GROUP, !joined),
            (ID_ADD_FOLDER, joined),
            (ID_PULL, joined),
            (ID_LEAVE, joined),
            (ID_SYNC, joined && folders.iter().any(|f| f.enabled)),
        ] {
            EnableWindow(GetDlgItem(hwnd, id as i32), i32::from(enabled && !busy));
        }
        // Trang thai
        let ready = !folders.is_empty() && status_text(&node) == "Chưa cấu hình thư mục";
        let heading = if joined && ready {
            "Sẵn sàng".into()
        } else if joined {
            status_text(&node)
        } else {
            "Tạo nhóm hoặc tham gia bằng mã nhóm".into()
        };
        set_text(g.h_status as HWND, &heading);
        let st = node.status_snapshot();
        set_text(g.h_progress as HWND, &status_detail(&st));
        set_text(g.h_group as HWND, &group_text(&node, &folders));

        // Thiet bi
        let devices = node.list_devices();
        let dev_sig: String = devices
            .iter()
            .map(|(p, on, s)| {
                format!(
                    "{}|{}|{}|{}|{}|{}",
                    p.name, p.device_id, p.ip, p.revision, on, s
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        if dev_sig != g.last_dev_sig {
            g.last_dev_sig = dev_sig;
            let lb = g.h_devices as HWND;
            SendMessageW(lb, LB_RESETCONTENT, 0, 0);
            let cfg = node.config_snapshot();
            for (p, online, status) in &devices {
                let this = if p.device_id == cfg.device_id {
                    " (máy này)"
                } else {
                    ""
                };
                let line = format!(
                    "  {} {}{}   ·   {}   ·   v{}   ·   R{}   ·   {}:{}   [{}]",
                    if *online { "●" } else { "○" },
                    p.name,
                    this,
                    status,
                    p.app_version,
                    p.revision,
                    p.ip,
                    p.tcp_port,
                    p.device_id
                );
                let w = wide(&line);
                SendMessageW(lb, LB_ADDSTRING, 0, w.as_ptr() as isize);
            }
            if devices.is_empty() {
                let w = wide("  Chưa có thiết bị kết nối");
                SendMessageW(lb, LB_ADDSTRING, 0, w.as_ptr() as isize);
            }
        }

        // Thu muc
        let f_sig: String = folders
            .iter()
            .map(|f| {
                format!(
                    "{}|{}|{}|{}|{:?}",
                    f.folder_id,
                    f.name,
                    f.local_path,
                    f.enabled,
                    (f.indexed_files, f.indexed_bytes)
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        if f_sig != g.last_folder_sig {
            g.last_folder_sig = f_sig;
            let lb = g.h_folders as HWND;
            SendMessageW(lb, LB_RESETCONTENT, 0, 0);
            for f in &folders {
                let line = format!(
                    "{} {} → {}  ({} file, {})",
                    if f.enabled { "●" } else { "○" },
                    f.name,
                    f.local_path,
                    f.indexed_files,
                    util::format_bytes(f.indexed_bytes)
                );
                let w = wide(&line);
                SendMessageW(lb, LB_ADDSTRING, 0, w.as_ptr() as isize);
            }
            if folders.is_empty() {
                let w = wide("  Chọn “Thư mục đồng bộ” để bắt đầu");
                SendMessageW(lb, LB_ADDSTRING, 0, w.as_ptr() as isize);
            }
        }

        // Xung dot
        let conflicts = node.list_conflicts();
        let c_sig = format!(
            "{}:{}",
            conflicts.len(),
            conflicts.first().map(|c| c.id).unwrap_or(0)
        );
        if c_sig != g.last_conflict_sig {
            g.last_conflict_sig = c_sig;
            let lb = g.h_conflicts as HWND;
            SendMessageW(lb, LB_RESETCONTENT, 0, 0);
            for c in conflicts.iter().take(50) {
                let line = format!("rev {} — {} ({})", c.revision, c.path, c.reason);
                let w = wide(&line);
                SendMessageW(lb, LB_ADDSTRING, 0, w.as_ptr() as isize);
            }
            if conflicts.is_empty() {
                let w = wide("  Không có xung đột");
                SendMessageW(lb, LB_ADDSTRING, 0, w.as_ptr() as isize);
            }
        }

        // Nhat ky
        let (seq, events) = node.events_since(0);
        if seq != g.last_seq {
            g.last_seq = seq;
            let mut text = String::new();
            for ev in events.iter().rev().take(200).rev() {
                text.push_str(&format!(
                    "[{}] {:<5} {}\r\n",
                    util::format_time(ev.time),
                    ev.level,
                    ev.message
                ));
            }
            let log = g.h_log as HWND;
            let w = wide(&text);
            SetWindowTextW(log, w.as_ptr());
        }
        InvalidateRect(hwnd, null(), 0);
    }
}

fn prompt_form(parent: HWND, title: &str, fields: &[(&str, &str, bool)]) -> Option<Vec<String>> {
    unsafe {
        let hinst = GetModuleHandleW(null());
        let cls = wide(CLASS_FORM);
        let mut wc: WNDCLASSEXW = std::mem::zeroed();
        wc.cbSize = size_of::<WNDCLASSEXW>() as u32;
        wc.style = CS_HREDRAW | CS_VREDRAW;
        wc.lpfnWndProc = Some(form_proc);
        wc.hInstance = hinst;
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        wc.hbrBackground = (COLOR_BTNFACE + 1) as HBRUSH;
        wc.lpszClassName = cls.as_ptr();
        RegisterClassExW(&wc);

        let n = fields.len() as i32;
        let cols = if n > 5 { 2 } else { 1 };
        let fw = if cols == 2 { 740 } else { 508 };
        let cell = (fw - 40) / cols;
        let fh = 114 + ((n + cols - 1) / cols) * 62;
        let mut rc: RECT = std::mem::zeroed();
        if !parent.is_null() {
            GetWindowRect(parent, &mut rc);
        }
        let x = if rc.right > rc.left {
            (rc.left + rc.right - fw) / 2
        } else {
            200
        };
        let y = if rc.bottom > rc.top {
            (rc.top + rc.bottom - fh) / 2
        } else {
            160
        };
        let wt = wide(title);
        let hwnd = CreateWindowExW(
            WS_EX_DLGMODALFRAME,
            cls.as_ptr(),
            wt.as_ptr(),
            WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            x.max(0),
            y.max(0),
            fw,
            fh,
            parent,
            null_mut(),
            hinst,
            null(),
        );
        if hwnd.is_null() {
            return None;
        }
        let mut edits = Vec::new();
        for (i, (label, initial, password)) in fields.iter().enumerate() {
            let ly = 14 + i as i32 / cols * 62;
            let lx = 18 + i as i32 % cols * cell;
            let lw = wide(label);
            let h_static = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                lw.as_ptr(),
                WS_CHILD | WS_VISIBLE,
                lx,
                ly,
                cell - 12,
                18,
                hwnd,
                null_mut(),
                hinst,
                null(),
            );
            SendMessageW(h_static, WM_SETFONT, ui_font(false), 1);
            let mut style = WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32;
            if *password {
                style |= ES_PASSWORD as u32;
            }
            let hl = wide(initial);
            let h_edit = CreateWindowExW(
                WS_EX_CLIENTEDGE,
                wide("EDIT").as_ptr(),
                hl.as_ptr(),
                style,
                lx,
                ly + 22,
                cell - 12,
                24,
                hwnd,
                (100 + i) as HMENU,
                hinst,
                null(),
            );
            SendMessageW(h_edit, WM_SETFONT, ui_font(false), 1);
            if h_edit.is_null() {
                DestroyWindow(hwnd);
                return None;
            }
            edits.push(h_edit as isize);
        }
        let by = fh - 86;
        let okw = wide("OK");
        let h_ok = CreateWindowExW(
            0,
            wide("BUTTON").as_ptr(),
            okw.as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
            fw - 220,
            by,
            90,
            30,
            hwnd,
            1 as HMENU,
            hinst,
            null(),
        );
        SendMessageW(h_ok, WM_SETFONT, ui_font(false), 1);
        let cancelw = wide("Hủy");
        let h_cancel = CreateWindowExW(
            0,
            wide("BUTTON").as_ptr(),
            cancelw.as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
            fw - 120,
            by,
            90,
            30,
            hwnd,
            2 as HMENU,
            hinst,
            null(),
        );
        SendMessageW(h_cancel, WM_SETFONT, ui_font(false), 1);

        let state = FormState {
            hwnd: hwnd as isize,
            edits: edits.clone(),
            values: None,
        };
        {
            let cell = FORM.get_or_init(|| {
                Mutex::new(FormState {
                    hwnd: 0,
                    edits: Vec::new(),
                    values: None,
                })
            });
            *cell.lock().unwrap() = state;
        }
        if !parent.is_null() {
            EnableWindow(parent, 0);
        }
        SetForegroundWindow(hwnd);
        if let Some(first) = edits.first() {
            SetFocus(*first as HWND);
        }
        #[cfg(test)]
        TEST_ACTION.with(|action| {
            if let Some(callback) = action.take() {
                callback(hwnd);
            }
        });
        let mut msg: MSG = std::mem::zeroed();
        while IsWindow(hwnd) != 0 {
            let r = GetMessageW(&mut msg, null_mut(), 0, 0);
            if r <= 0 {
                if r == 0 {
                    PostQuitMessage(msg.wParam as i32);
                }
                break;
            }
            if msg.message == WM_KEYDOWN && matches!(msg.wParam, 13 | 27) {
                let action = if msg.wParam == 13 { 1 } else { 2 };
                SendMessageW(hwnd, WM_COMMAND, action, 0);
                continue;
            }
            if IsDialogMessageW(hwnd, &msg) != 0 {
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if !parent.is_null() {
            EnableWindow(parent, 1);
            SetForegroundWindow(parent);
        }
        if IsWindow(hwnd) != 0 {
            DestroyWindow(hwnd);
        }
        FORM.get()?.lock().ok()?.values.take()
    }
}

unsafe extern "system" fn form_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let id = loword(wparam);
            if id == 1 {
                if let Some(cell) = FORM.get() {
                    if let Ok(mut s) = cell.lock() {
                        if s.hwnd == hwnd as isize {
                            s.values = Some(s.edits.iter().map(|e| get_text(*e as HWND)).collect());
                        }
                    }
                }
                DestroyWindow(hwnd);
                return 0;
            }
            if id == 2 {
                DestroyWindow(hwnd);
                return 0;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn edit_folder(hwnd: HWND) {
    let Some(node) = with_gui(|g| g.node.clone()) else {
        return;
    };
    if node.status_snapshot().syncing {
        return;
    }
    let index = SendMessageW(GetDlgItem(hwnd, ID_FOLDERS as i32), LB_GETCURSEL, 0, 0) as usize;
    let folders = node.db.lock().unwrap().list_folders();
    let Some(f) = folders.get(index) else { return };
    let Some(v) = prompt_form(
        hwnd,
        "Cấu hình thư mục",
        &[
            ("Tên hiển thị", &f.name, false),
            (
                "Loại trừ, phân cách bằng dấu chấm phẩy",
                &f.exclusions.join("; "),
                false,
            ),
            (
                "Đồng bộ (1 = bật, 0 = tạm dừng)",
                if f.enabled { "1" } else { "0" },
                false,
            ),
        ],
    ) else {
        return;
    };
    if !matches!(v[2].trim(), "0" | "1") {
        msg_box(hwnd, "Chọn 0 hoặc 1.", APP_NAME, MB_OK | MB_ICONWARNING);
        return;
    }
    let exclusions = v[1].split(';').map(str::to_owned).collect();
    if let Err(e) = node.update_folder(
        &f.folder_id,
        &v[0],
        &f.local_path,
        exclusions,
        v[2].trim() == "1",
    ) {
        msg_box(hwnd, &e, APP_NAME, MB_OK | MB_ICONERROR);
    }
}

unsafe fn handle_command(hwnd: HWND, id: usize) {
    let Some(node) = with_gui(|g| g.node.clone()) else {
        return;
    };
    match id {
        ID_SYNC | ID_TRAY_SYNC => {
            sync_trigger(&node);
        }
        ID_PULL => {
            pull_trigger(&node);
        }
        ID_DONE => {}
        ID_CREATE_GROUP => {
            if node.config_snapshot().group.is_some() {
                msg_box(
                    hwnd,
                    "Máy này đã thuộc một nhóm. Hãy rời nhóm trước khi tạo nhóm mới.",
                    APP_NAME,
                    MB_OK | MB_ICONWARNING,
                );
                return;
            }
            // Tên nhóm là thông tin cục bộ, không cần người dùng nhập trong luồng tạo nhóm.
            // Dùng tên thiết bị làm mặc định để nhóm vẫn dễ nhận biết trong danh sách.
            let default_name = format!("Nhóm cục bộ — {}", node.config_snapshot().device_name);
            match node.create_group(&default_name) {
                Ok(code) => {
                    let short_id: String = code
                        .group_id
                        .chars()
                        .take(4)
                        .collect::<String>()
                        .to_uppercase();
                    let s = format!(
                        "Đã tạo nhóm '{}'.\n\nPIN NHÓM (đúng 4 chữ số): {}\n\nHãy lưu PIN này an toàn và nhập PIN trên các máy muốn tham gia. Bây giờ chọn một thư mục duy nhất trên máy này, rồi bấm “GỬI THAY ĐỔI MÁY NÀY”. Máy nhận sẽ tự nhận đúng phiên bạn đã gửi nếu an toàn.\nKhông gửi PIN qua kênh không an toàn.",
                        default_name.trim(),
                        short_id
                    );
                    msg_box(hwnd, &s, "Mã nhóm", MB_OK | MB_ICONINFORMATION);
                }
                Err(e) => {
                    msg_box(
                        hwnd,
                        &format!("Không tạo được nhóm: {e}"),
                        APP_NAME,
                        MB_OK | MB_ICONERROR,
                    );
                }
            }
        }
        ID_JOIN_GROUP => {
            if node.config_snapshot().group.is_some() {
                msg_box(
                    hwnd,
                    "Máy này đã thuộc một nhóm. Hãy rời nhóm trước khi tham gia nhóm khác.",
                    APP_NAME,
                    MB_OK | MB_ICONWARNING,
                );
                return;
            }
            let discovered = node.discovered_groups();
            let Some(v) = prompt_form(
                hwnd,
                "Tham gia nhóm",
                &[
                    (
                        "PIN nhóm (đúng 4 chữ số):",
                        discovered
                            .first()
                            .map(|g| g.group_id.as_str())
                            .unwrap_or(""),
                        false,
                    ),
                    (
                        "Thư mục nhận duy nhất (để trống = Documents\\SupraLANSync):",
                        "",
                        false,
                    ),
                ],
            ) else {
                return;
            };
            let pin = v[0].trim();
            if pin.len() != 4 || !pin.chars().all(|c| c.is_ascii_digit()) {
                msg_box(
                    hwnd,
                    "PIN nhóm phải gồm đúng 4 chữ số.",
                    APP_NAME,
                    MB_OK | MB_ICONWARNING,
                );
                return;
            }
            let root = if v[1].trim().is_empty() {
                None
            } else {
                Some(v[1].trim())
            };
            let result = if discovered.iter().any(|g| g.group_id == pin) {
                node.join_discovered_group(pin, root)
            } else {
                node.join_group(pin, root)
            };
            match result {
                Ok(()) => {
                    msg_box(
                        hwnd,
                        "Đã tham gia nhóm.\n\nMáy này dùng đúng thư mục bạn đã chọn. Khi máy nguồn bấm gửi, ứng dụng tự nhận phiên đó nếu dữ liệu cục bộ an toàn. Nếu chưa thấy máy nguồn, dùng IP thủ công trong Cài đặt.",
                        APP_NAME,
                        MB_OK | MB_ICONINFORMATION,
                    );
                }
                Err(e) => {
                    msg_box(
                        hwnd,
                        &format!(
                            "Không tham gia được nhóm: {e}\n\nKiểm tra mã nhóm và thư mục đích."
                        ),
                        APP_NAME,
                        MB_OK | MB_ICONERROR,
                    );
                }
            }
        }
        ID_ADD_FOLDER => {
            if !node.folder_stats().is_empty() {
                msg_box(
                    hwnd,
                    "Mỗi máy chỉ có một thư mục đồng bộ. Nhấp đúp thư mục hiện tại để đổi cấu hình.",
                    APP_NAME,
                    MB_OK | MB_ICONINFORMATION,
                );
                return;
            }
            let Some(v) = prompt_form(
                hwnd,
                "Chọn thư mục đồng bộ",
                &[
                    ("Tên hiển thị:", "Thư mục đồng bộ", false),
                    ("Đường dẫn đầy đủ trên máy này:", "", false),
                ],
            ) else {
                return;
            };
            match node.add_folder(&v[0], &v[1], vec![]) {
                Ok(_) => {
                    msg_box(
                        hwnd,
                        &format!("Đã chọn thư mục '{}'.\n\nBấm 'GỬI THAY ĐỔI MÁY NÀY' để gửi trạng thái máy này đến các máy khác.", v[0].trim()),
                        APP_NAME,
                        MB_OK | MB_ICONINFORMATION,
                    );
                }
                Err(e) => {
                    msg_box(
                        hwnd,
                        &format!("Không thêm được thư mục: {e}"),
                        APP_NAME,
                        MB_OK | MB_ICONERROR,
                    );
                }
            }
        }
        ID_VERIFY => {
            if node.folder_stats().is_empty() {
                msg_box(
                    hwnd,
                    "Chưa có thư mục nào để kiểm tra.",
                    APP_NAME,
                    MB_OK | MB_ICONINFORMATION,
                );
                return;
            }
            let n = node.clone();
            std::thread::spawn(move || {
                let mut lines = Vec::new();
                for f in n.folder_stats() {
                    match n.verify_folder(&f.folder_id) {
                        Ok(r) => lines.push(format!(
                            "{}: {} file, {} — mới {}, sửa {}, xoá {} — băm {} / dùng cache {} — {:.0} ms{}",
                            r.folder_name,
                            r.files,
                            util::format_bytes(r.bytes),
                            r.added,
                            r.modified,
                            r.removed,
                            r.hashed,
                            r.reused,
                            r.duration_ms as f64,
                            if r.warnings.is_empty() { String::new() } else { format!(" — {} cảnh báo (xem log)", r.warnings.len()) }
                        )),
                        Err(e) => lines.push(format!("{}: lỗi kiểm tra — {e}", f.name)),
                    }
                }
                n.push_event("INFO", "Đã kiểm tra toàn bộ thư mục (Full Verify)");
                n.push_event("INFO", &lines.join(" | "));
            });
            msg_box(hwnd, "Đang kiểm tra toàn bộ (băm lại mọi file) trong nền. Kết quả sẽ hiện trong Nhật ký sau ít giây.", APP_NAME, MB_OK | MB_ICONINFORMATION);
        }
        ID_SETTINGS => {
            let cfg = node.config_snapshot();
            let s = &cfg.settings;
            let peers = cfg.manual_peers.join(", ");
            let Some(v) = prompt_form(
                hwnd,
                "Cài đặt",
                &[
                    ("Tên máy này:", &cfg.device_name, false),
                    (
                        "Chế độ hiệu năng (saver / balanced / max):",
                        match s.mode {
                            PerfMode::Saver => "saver",
                            PerfMode::Balanced => "balanced",
                            PerfMode::Max => "max",
                        },
                        false,
                    ),
                    (
                        "Giới hạn băng thông KB/s (0 = không giới hạn):",
                        &s.bandwidth_limit_kbps.to_string(),
                        false,
                    ),
                    (
                        "Backup giữ bao nhiêu ngày:",
                        &s.backup_days.to_string(),
                        false,
                    ),
                    (
                        "Backup tối đa bao nhiêu MB:",
                        &s.backup_max_mb.to_string(),
                        false,
                    ),
                    (
                        "Tự khởi động cùng Windows (1 = có, 0 = không):",
                        if s.autostart { "1" } else { "0" },
                        false,
                    ),
                    (
                        "Thu nhỏ xuống khay khi bấm X (1 = có, 0 = không):",
                        if s.minimize_to_tray { "1" } else { "0" },
                        false,
                    ),
                    (
                        "Cổng TCP (đổi cần khởi động lại; 0 = giữ nguyên):",
                        "0",
                        false,
                    ),
                    ("IP hoặc IP:cổng, cách nhau bằng dấu phẩy", &peers, false),
                ],
            ) else {
                return;
            };
            let name = v[0].trim().to_string();
            if name.is_empty() || name.chars().count() > 48 {
                msg_box(
                    hwnd,
                    "Tên máy phải từ 1 đến 48 ký tự.",
                    APP_NAME,
                    MB_OK | MB_ICONWARNING,
                );
                return;
            }
            let mode = PerfMode::parse(v[1].trim().to_ascii_lowercase().as_str());
            let bw = v[2].trim().parse::<u64>().unwrap_or(s.bandwidth_limit_kbps);
            let days = v[3]
                .trim()
                .parse::<u32>()
                .unwrap_or(s.backup_days)
                .clamp(1, 365);
            let max_mb = v[4]
                .trim()
                .parse::<u64>()
                .unwrap_or(s.backup_max_mb)
                .clamp(16, 1024 * 1024);
            let autostart = v[5].trim() == "1";
            let tray = v[6].trim() == "1";
            let new_port = v[7].trim().parse::<u16>().unwrap_or(0);
            let peers: Vec<String> = v[8]
                .split(',')
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty())
                .collect();
            for p in &peers {
                let (ip, _) = parse_manual_peer(p, s.tcp_port);
                if ip.parse::<std::net::IpAddr>().is_err()
                    && ip.parse::<std::net::Ipv4Addr>().is_err()
                {
                    msg_box(
                        hwnd,
                        &format!("Địa chỉ IP không hợp lệ: {p}"),
                        APP_NAME,
                        MB_OK | MB_ICONWARNING,
                    );
                    return;
                }
            }
            let old_port = s.tcp_port;
            let mut mode_changed = false;
            let r = node.update_config(|c| {
                c.device_name = name.clone();
                if c.settings.mode != mode {
                    c.apply_mode_defaults(mode);
                    mode_changed = true;
                }
                c.settings.bandwidth_limit_kbps = bw;
                c.settings.backup_days = days;
                c.settings.backup_max_mb = max_mb;
                c.settings.autostart = autostart;
                c.settings.minimize_to_tray = tray;
                if new_port >= 1024 {
                    c.settings.tcp_port = new_port;
                }
                c.manual_peers = peers.clone();
            });
            if let Err(e) = r {
                msg_box(
                    hwnd,
                    &format!("Không lưu được cài đặt: {e}"),
                    APP_NAME,
                    MB_OK | MB_ICONERROR,
                );
                return;
            }
            let mut notes = Vec::new();
            if let Err(e) = apply_autostart(autostart) {
                notes.push(format!("Không cập nhật được khởi động cùng Windows: {e}"));
            }
            if mode_changed {
                notes.push(format!(
                    "Đã áp dụng preset hiệu năng '{}' ({} tác vụ, buffer {} KB).",
                    mode.label(),
                    node.config_snapshot().settings.max_transfer_tasks,
                    node.config_snapshot().settings.buffer_kb
                ));
            }
            if node.config_snapshot().settings.tcp_port != old_port {
                notes.push("Cổng TCP mới có hiệu lực sau khi khởi động lại ứng dụng.".to_string());
            }
            notes.push("Đã lưu cài đặt.".to_string());
            msg_box(
                hwnd,
                &notes.join("\n"),
                APP_NAME,
                MB_OK | MB_ICONINFORMATION,
            );
        }
        ID_BACKUP => {
            let list = node.list_backups();
            let mut text = format!(
                "Kho backup: {} bản, {} (giữ {} ngày, tối đa {} MB)\n\n",
                list.len(),
                util::format_bytes(node.total_backup_bytes()),
                node.config_snapshot().settings.backup_days,
                node.config_snapshot().settings.backup_max_mb
            );
            for b in list.iter().take(30) {
                text.push_str(&format!(
                    "#{}  {}  {}  {}  ({})  hết hạn {}\n",
                    b.id,
                    b.reason,
                    b.original_path,
                    util::format_bytes(b.size),
                    b.session_id,
                    util::format_time(b.expires_at)
                ));
            }
            if list.is_empty() {
                text.push_str("(chưa có bản backup nào — backup được tạo tự động trước khi ghi đè/xoá file)\n");
            }
            text.push_str("\nGhi nhớ mã bản sao cần khôi phục.");
            msg_box(hwnd, &text, "Danh sách bản sao", MB_OK | MB_ICONINFORMATION);
            if list.is_empty() {
                return;
            }
            let Some(v) = prompt_form(
                hwnd,
                "Khôi phục",
                &[("Mã bản sao cần khôi phục", "", false)],
            ) else {
                return;
            };
            let id = v[0].trim().parse::<i64>().unwrap_or(0);
            if id > 0 {
                match node.restore_backup(id) {
                    Ok(()) => msg_box(hwnd, "Đã khôi phục file từ backup. Đây là thay đổi cục bộ — hãy đồng bộ khi sẵn sàng.", APP_NAME, MB_OK | MB_ICONINFORMATION),
                    Err(e) => msg_box(hwnd, &format!("Không khôi phục được: {e}"), APP_NAME, MB_OK | MB_ICONERROR),
                };
            }
        }
        ID_CONFLICTS => {
            let list = node.list_conflicts();
            if list.is_empty() {
                msg_box(
                    hwnd,
                    "Không có xung đột nào.",
                    APP_NAME,
                    MB_OK | MB_ICONINFORMATION,
                );
                return;
            }
            let mut text = format!(
                "Có {} mục xung đột giữa dữ liệu cục bộ và phiên của nhóm:\n\n",
                list.len()
            );
            for c in list.iter().take(15) {
                text.push_str(&format!(
                    "• rev {} — {} ({})\n",
                    c.revision, c.path, c.reason
                ));
            }
            text.push_str("\nChọn CÓ (Yes): sao lưu dữ liệu cục bộ vào Backup rồi nhận bản của nhóm.\nChọn KHÔNG (No): giữ nguyên dữ liệu cục bộ và ẩn danh sách (chưa nhận phiên này).");
            let r = msg_box(hwnd, &text, "Xử lý xung đột", MB_YESNO | MB_ICONWARNING);
            if r == IDYES {
                let n = node.clone();
                std::thread::spawn(move || match n.resolve_conflicts(true) {
                    Ok(msg) => n.push_event("INFO", &msg),
                    Err(e) => n.push_event("ERROR", &format!("Xử lý xung đột lỗi: {e}")),
                });
            } else {
                let _ = node.resolve_conflicts(false);
            }
        }
        ID_LOG => {
            let dir = node.paths.logs_dir.to_string_lossy().to_string();
            let op = wide("open");
            let path = wide(&dir);
            ShellExecuteW(
                hwnd,
                op.as_ptr(),
                path.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            );
        }
        ID_LEAVE => {
            if node.config_snapshot().group.is_none() {
                msg_box(
                    hwnd,
                    "Máy này chưa thuộc nhóm nào.",
                    APP_NAME,
                    MB_OK | MB_ICONINFORMATION,
                );
                return;
            }
            let r = msg_box(
                hwnd,
                "Rời nhóm?\n\nMáy này sẽ mất ánh xạ thư mục và lịch sử phiên. Hãy khôi phục bản sao cần dùng trước khi rời nhóm. Dữ liệu đã đồng bộ trong các thư mục KHÔNG bị xoá. Muốn tham gia lại cần mã nhóm.",
                "Rời nhóm",
                MB_YESNO | MB_ICONWARNING,
            );
            if r == IDYES {
                match node.leave_group() {
                    Ok(()) => msg_box(
                        hwnd,
                        "Đã rời nhóm. Dữ liệu trên đĩa được giữ nguyên.",
                        APP_NAME,
                        MB_OK | MB_ICONINFORMATION,
                    ),
                    Err(e) => msg_box(
                        hwnd,
                        &format!("Không rời được nhóm: {e}"),
                        APP_NAME,
                        MB_OK | MB_ICONERROR,
                    ),
                };
            }
        }
        ID_TRAY_OPEN => {
            if let Some(h) = with_gui(|g| g.hwnd as HWND) {
                ShowWindow(h, SW_SHOW);
                ShowWindow(h, SW_RESTORE);
                SetForegroundWindow(h);
            }
        }
        ID_TRAY_EXIT => {
            if let Some(h) = with_gui(|g| {
                g.exiting = true;
                g.hwnd as HWND
            }) {
                DestroyWindow(h);
            }
        }
        _ => {}
    }
}

fn apply_autostart(enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_s = exe.to_string_lossy().to_string();
    let status = if enabled {
        std::process::Command::new("reg")
            .args([
                "add",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "SupraLANSync",
                "/t",
                "REG_SZ",
                "/d",
                &format!("\"{exe_s}\""),
                "/f",
            ])
            .status()
    } else {
        std::process::Command::new("reg")
            .args([
                "delete",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "SupraLANSync",
                "/f",
            ])
            .status()
    };
    match status {
        Ok(s) if s.success() || !enabled => Ok(()),
        Ok(_) => Err("lệnh reg thất bại".into()),
        Err(e) => Err(format!("không chạy được reg: {e}")),
    }
}

unsafe fn show_tray_menu(hwnd: HWND) {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let a = wide("Mở cửa sổ Supra LAN Sync");
    let b = wide("Gửi thay đổi máy này");
    let c = wide("Thoát");
    AppendMenuW(menu, MF_STRING, ID_TRAY_OPEN, a.as_ptr());
    AppendMenuW(menu, MF_STRING, ID_TRAY_SYNC, b.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, MF_STRING, ID_TRAY_EXIT, c.as_ptr());
    let mut pt: POINT = std::mem::zeroed();
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    TrackPopupMenu(
        menu,
        TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
        pt.x,
        pt.y,
        0,
        hwnd,
        null(),
    );
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);
}

unsafe fn add_tray(hwnd: HWND) {
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = LoadIconW(null_mut(), IDI_APPLICATION);
    let tip = wide("Supra LAN Sync — đồng bộ dữ liệu LAN");
    for (i, ch) in tip.iter().take(127).enumerate() {
        nid.szTip[i] = *ch;
    }
    Shell_NotifyIconW(NIM_ADD, &nid);
}

unsafe fn remove_tray(hwnd: HWND) {
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    Shell_NotifyIconW(NIM_DELETE, &nid);
}

unsafe fn paint_main(hwnd: HWND, hwnd_isize: isize) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let surface = CreateSolidBrush(rgb(243, 246, 250));
    FillRect(hdc, &rc, surface);
    DeleteObject(surface);
    rc.right = 184;
    let nav = CreateSolidBrush(rgb(24, 43, 72));
    FillRect(hdc, &rc, nav);
    DeleteObject(nav);
    GetClientRect(hwnd, &mut rc);
    let bar = RECT {
        left: 204,
        top: 100,
        right: rc.right - 20,
        bottom: 105,
    };
    let bg = CreateSolidBrush(rgb(224, 231, 241));
    FillRect(hdc, &bar, bg);
    DeleteObject(bg as HGDIOBJ);
    let ratio = with_gui(|g| {
        let st = g.node.status_snapshot();
        if g.hwnd != hwnd_isize {
            return 0.0;
        }
        if st.bytes_total > 0 {
            (st.bytes_done as f64 / st.bytes_total as f64).clamp(0.0, 1.0)
        } else if st.files_total > 0 {
            (st.files_done as f64 / st.files_total as f64).clamp(0.0, 1.0)
        } else {
            0.0
        }
    })
    .unwrap_or(0.0);
    if ratio > 0.0 {
        let w = ((bar.right - bar.left) as f64 * ratio) as i32;
        let fill = RECT {
            left: bar.left,
            top: bar.top,
            right: bar.left + w,
            bottom: bar.bottom,
        };
        let br = CreateSolidBrush(rgb(37, 99, 235));
        FillRect(hdc, &fill, br);
        DeleteObject(br as HGDIOBJ);
    }
    EndPaint(hwnd, &ps);
}

unsafe extern "system" fn main_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_COMMAND => {
            // Do not reacquire GUI mutex on EN_CHANGE from log refresh.
            if loword(wparam) == ID_FOLDERS && wparam >> 16 == 2 {
                edit_folder(hwnd);
                return 0;
            }
            if wparam >> 16 != 0 || loword(wparam) == ID_LOG_EDIT {
                return 0;
            }
            let id = loword(wparam);
            handle_command(hwnd, id);
            0
        }
        WM_GETMINMAXINFO => {
            let limits = &mut *(lparam as *mut MINMAXINFO);
            limits.ptMinTrackSize = POINT { x: 754, y: 508 };
            0
        }
        WM_SIZE => {
            if wparam != SIZE_MINIMIZED as usize {
                arrange(hwnd);
            }
            0
        }
        WM_DRAWITEM => draw_button(lparam),
        WM_CTLCOLORSTATIC => {
            let dc = wparam as HDC;
            let id = GetDlgCtrlID(lparam as HWND) as usize;
            let side = id == 1200;
            let bg = if side {
                rgb(24, 43, 72)
            } else if id == ID_LOG_EDIT {
                rgb(255, 255, 255)
            } else {
                rgb(243, 246, 250)
            };
            SetTextColor(
                dc,
                if side {
                    rgb(255, 255, 255)
                } else {
                    rgb(31, 55, 86)
                },
            );
            SetBkColor(dc, bg);
            SetDCBrushColor(dc, bg);
            GetStockObject(DC_BRUSH) as isize
        }
        WM_TIMER => {
            if wparam == TIMER_ID && IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 {
                let _ = with_gui(|g| refresh_gui(g));
            }
            0
        }
        WM_PAINT => {
            paint_main(hwnd, hwnd as isize);
            0
        }
        WM_TRAY => {
            let ev = lparam as u32;
            if ev == WM_LBUTTONUP || ev == WM_LBUTTONDBLCLK {
                ShowWindow(hwnd, SW_SHOW);
                ShowWindow(hwnd, SW_RESTORE);
                SetForegroundWindow(hwnd);
            } else if ev == WM_RBUTTONUP || ev == WM_CONTEXTMENU {
                show_tray_menu(hwnd);
            }
            0
        }
        WM_CLOSE => {
            let minimize =
                with_gui(|g| g.node.config_snapshot().settings.minimize_to_tray && !g.exiting)
                    .unwrap_or(false);
            if minimize {
                ShowWindow(hwnd, SW_HIDE);
            } else {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, TIMER_ID);
            remove_tray(hwnd);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

const ACTIONS: [(usize, &str); 10] = [
    (ID_CREATE_GROUP, "Tạo nhóm"),
    (ID_JOIN_GROUP, "Tham gia nhóm"),
    (ID_ADD_FOLDER, "Thư mục đồng bộ"),
    (ID_PULL, "Nhận từ máy khác"),
    (ID_VERIFY, "Kiểm tra thay đổi"),
    (ID_CONFLICTS, "Xử lý xung đột"),
    (ID_BACKUP, "Bản sao lưu"),
    (ID_LOG, "Mở nhật ký"),
    (ID_SETTINGS, "Cài đặt"),
    (ID_LEAVE, "Rời nhóm"),
];

unsafe fn ui_font(bold: bool) -> usize {
    static NORMAL: OnceLock<usize> = OnceLock::new();
    static TITLE: OnceLock<usize> = OnceLock::new();
    let slot = if bold { &TITLE } else { &NORMAL };
    *slot.get_or_init(|| {
        CreateFontW(
            if bold { -18 } else { -15 },
            0,
            0,
            0,
            if bold { 600 } else { 400 },
            0,
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            wide("Segoe UI").as_ptr(),
        ) as usize
    })
}

unsafe fn draw_button(param: LPARAM) -> LRESULT {
    let item = &*(param as *const windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT);
    let dc = item.hDC;
    let primary = item.CtlID == ID_SYNC as u32;
    let pressed = item.itemState & 1 != 0;
    let disabled = item.itemState & 4 != 0;
    let bg = match (primary, disabled, pressed) {
        (true, true, _) => rgb(215, 224, 236),
        (true, false, true) => rgb(20, 67, 170),
        (true, false, false) => rgb(28, 91, 207),
        (false, _, true) => rgb(52, 88, 139),
        _ => rgb(30, 56, 91),
    };
    let brush = CreateSolidBrush(bg);
    let mut rc = item.rcItem;
    FillRect(dc, &rc, brush);
    DeleteObject(brush);
    let old = SelectObject(dc, ui_font(false) as HGDIOBJ);
    SetBkColor(dc, bg);
    SetTextColor(
        dc,
        match (primary, disabled) {
            (true, true) => rgb(75, 95, 123),
            (false, true) => rgb(151, 172, 200),
            _ => rgb(255, 255, 255),
        },
    );
    let label = wide(&get_text(item.hwndItem));
    DrawTextW(
        dc,
        label.as_ptr(),
        -1,
        &mut rc,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
    if item.itemState & 16 != 0 {
        DrawFocusRect(dc, &rc);
    }
    SelectObject(dc, old);
    1
}

unsafe fn arrange(hwnd: HWND) {
    let mut r: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut r);
    let w = (r.right - 224).max(500);
    let h = (r.bottom - 224).max(188);
    // Keep every left-rail action inside the smallest supported window.
    let action_step = ((r.bottom - 72) / ACTIONS.len() as i32).clamp(34, 42);
    let action_height = (action_step - 4).max(30);
    let half = (w - 16) / 2;
    let top = 146;
    let grid = h / 2;
    let bottom = top + grid + 10;
    let conflicts = (h / 5).max(44);
    let log = bottom + conflicts + 32;
    let place = |id: usize, x, y, width, height| {
        let control = GetDlgItem(hwnd, id as i32);
        if !control.is_null() {
            MoveWindow(control, x, y, width, height, 1);
        }
    };
    place(1200, 16, 21, 164, 26);
    for (i, (id, _)) in ACTIONS.iter().enumerate() {
        place(*id, 12, 64 + i as i32 * action_step, 160, action_height);
    }
    place(ID_SYNC, r.right - 196, 18, 176, 40);
    place(ID_STATUS, 204, 16, w - 188, 24);
    place(ID_GROUP, 204, 44, w - 188, 20);
    place(ID_PROGRESS, 204, 73, w, 21);
    place(1201, 204, 119, half, 23);
    place(1202, 220 + half, 119, half, 23);
    place(ID_DEVICES, 204, top, half, grid);
    place(ID_FOLDERS, 220 + half, top, w - half - 16, grid);
    place(1203, 204, bottom, w, 22);
    place(ID_CONFLICT_LIST, 204, bottom + 23, w, conflicts);
    place(1204, 204, log, w, 22);
    place(ID_LOG_EDIT, 204, log + 23, w, r.bottom - log - 38);
}

fn create_children(hwnd: HWND) -> Result<(), String> {
    unsafe {
        let add = |class, text, style, id| {
            let c = child(hwnd, class, text, style, 0, 0, 1, 1, id);
            if c.is_null() {
                return Err(format!("Không tạo được điều khiển {id}"));
            }
            if (1200..=1204).contains(&id) || id == ID_STATUS {
                SendMessageW(c, WM_SETFONT, ui_font(true), 0);
            }
            Ok(())
        };
        for (id, title) in [
            (1200, "Supra LAN Sync"),
            (1201, "Thiết bị trong nhóm"),
            (1202, "Thư mục đồng bộ · nhấp đúp để sửa"),
            (1203, "Xung đột"),
            (1204, "Nhật ký hoạt động"),
            (ID_STATUS, ""),
            (ID_GROUP, ""),
            (ID_PROGRESS, ""),
        ] {
            add("STATIC", title, 0x4000 | 0x80, id)?;
        }
        for (id, title) in ACTIONS
            .into_iter()
            .chain([(ID_SYNC, "Gửi thay đổi máy này")])
        {
            add("BUTTON", title, BS_OWNERDRAW as u32 | WS_TABSTOP, id)?;
        }
        for id in [ID_DEVICES, ID_FOLDERS, ID_CONFLICT_LIST] {
            add(
                "LISTBOX",
                "",
                WS_VSCROLL | WS_HSCROLL | LBS_NOINTEGRALHEIGHT as u32 | LBS_NOTIFY as u32,
                id,
            )?;
            SendMessageW(GetDlgItem(hwnd, id as i32), LB_SETHORIZONTALEXTENT, 1300, 0);
        }
        add(
            "EDIT",
            "",
            WS_VSCROLL | ES_MULTILINE as u32 | ES_READONLY as u32 | ES_AUTOVSCROLL as u32,
            ID_LOG_EDIT,
        )?;
        arrange(hwnd);
        Ok(())
    }
}

#[cfg(test)]
thread_local! {
    static TEST_ACTION: std::cell::Cell<Option<fn(HWND)>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
#[test]
fn windows_modal_captures_live_unicode_and_discards_cancel() {
    let fields = [("Tên", "", false), ("Mã", "", true)];
    TEST_ACTION.with(|a| {
        a.set(Some(|h| unsafe {
            set_text(GetDlgItem(h, 100), "Nhóm Hưng Yên");
            set_text(GetDlgItem(h, 101), "test-123");
            PostMessageW(h, WM_COMMAND, 1, 0);
        }))
    });
    let values = prompt_form(null_mut(), "Test", &fields).unwrap();
    assert_eq!(values, ["Nhóm Hưng Yên", "test-123"]);
    TEST_ACTION.with(|a| {
        a.set(Some(|h| unsafe {
            PostMessageW(h, WM_COMMAND, 2, 0);
        }))
    });
    assert!(prompt_form(null_mut(), "Test", &fields).is_none());
}

/// Mo GUI va chay vong lap message cho den khi nguoi dung thoat.
pub fn run_gui() -> Result<(), String> {
    unsafe {
        // Single instance: chi cho mot ban chay trong cung phien dang nhap.
        let mname = wide("Local\\SupraLANSyncSingleInstance");
        let _mtx = CreateMutexW(null(), 1, mname.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let t = wide("Supra LAN Sync đang chạy (biểu tượng ở khay hệ thống cạnh đồng hồ).");
            let c = wide(APP_NAME);
            MessageBoxW(
                null_mut(),
                t.as_ptr(),
                c.as_ptr(),
                MB_OK | MB_ICONINFORMATION,
            );
            return Ok(());
        }
        // Khoa mutex duoc giu den khi tien trinh ket thuc (khong dong handle).
        let _ = _mtx;
    }
    let paths = crate::config::AppPaths::resolve(None);
    let node = Node::open(paths)?;
    node.start(true)?;
    node.push_event(
        "INFO",
        &format!(
            "Supra LAN Sync {} đã khởi động. Đồng bộ chỉ chạy khi bạn bấm nút.",
            APP_VERSION
        ),
    );
    unsafe {
        let hinst = GetModuleHandleW(null());
        let cls = wide(CLASS_MAIN);
        let mut wc: WNDCLASSEXW = std::mem::zeroed();
        wc.cbSize = size_of::<WNDCLASSEXW>() as u32;
        wc.style = CS_HREDRAW | CS_VREDRAW;
        wc.lpfnWndProc = Some(main_proc);
        wc.hInstance = hinst;
        wc.hIcon = LoadIconW(null_mut(), IDI_APPLICATION);
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        wc.hbrBackground = (COLOR_BTNFACE + 1) as HBRUSH;
        wc.lpszClassName = cls.as_ptr();
        wc.hIconSm = wc.hIcon;
        if RegisterClassExW(&wc) == 0 {
            node.shutdown();
            return Err("không đăng ký được lớp cửa sổ Win32".into());
        }
        let title = wide(&format!(
            "{APP_NAME} {APP_VERSION} — Đồng bộ dữ liệu LAN (thủ công)"
        ));
        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            980.min(GetSystemMetrics(SM_CXSCREEN)),
            680.min(GetSystemMetrics(SM_CYSCREEN) - 44),
            null_mut(),
            null_mut(),
            hinst,
            null(),
        );
        if hwnd.is_null() {
            node.shutdown();
            return Err("không tạo được cửa sổ chính".into());
        }
        create_children(hwnd)?;
        let get = |id: usize| GetDlgItem(hwnd, id as i32) as isize;
        let _ = GUI.set(Mutex::new(GuiState {
            node: node.clone(),
            hwnd: hwnd as isize,
            h_status: get(ID_STATUS),
            h_group: get(ID_GROUP),
            h_progress: get(ID_PROGRESS),
            h_devices: get(ID_DEVICES),
            h_folders: get(ID_FOLDERS),
            h_conflicts: get(ID_CONFLICT_LIST),
            h_log: get(ID_LOG_EDIT),
            last_seq: u64::MAX,
            last_dev_sig: "-".into(),
            last_folder_sig: "-".into(),
            last_conflict_sig: String::new(),
            tray_added: false,
            exiting: false,
        }));
        add_tray(hwnd);
        if let Some(g) = GUI.get() {
            if let Ok(mut g) = g.lock() {
                g.tray_added = true;
            }
        }
        SetTimer(hwnd, TIMER_ID, 1000, None);
        let _ = with_gui(|g| refresh_gui(g));
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    node.shutdown();
    Ok(())
}

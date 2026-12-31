#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::time::Duration;
use supra_lan_sync::config::AppPaths;
use supra_lan_sync::model::{APP_NAME, APP_VERSION};
use supra_lan_sync::node::{parse_manual_peer, Node};

const HELP: &str = "\
Supra LAN Sync 1.0.4 — đồng bộ dữ liệu LAN ngang hàng (Windows 10/11 x64)

Cách dùng:
  SupraLANSync                         Mở giao diện đồ họa (mặc định)
  SupraLANSync --bench [MB] [--json]   Chạy bộ benchmark độc lập (fixture nhỏ 1..64 MB)
  SupraLANSync --headless [tùy chọn]   Chế độ dòng lệnh không giao diện
  SupraLANSync --version               In phiên bản
  SupraLANSync --help                  In trợ giúp

Tùy chọn --headless:
  --home DIR              Thư mục dữ liệu ứng dụng (mặc định %LOCALAPPDATA%\\SupraLANSync)
  --name TEN_MAY          Đặt tên thiết bị
  --create-group TEN_NHOM Tạo nhóm mới và in PIN 4 chữ số
  --join PIN              Tham gia nhóm bằng PIN 4 chữ số
  --root DIR              Thư mục đích khi tham gia nhóm (mặc định Documents\\SupraLANSync)
  --peer IP[:PORT]        Thêm địa chỉ máy khác (có thể lặp lại nhiều lần)
  --add-folder TEN=DIR    Chọn thư mục đồng bộ duy nhất cho máy này
  --exclude GLOB          Loại trừ cho --add-folder kế tiếp (có thể lặp lại)
  --sync                  Bấm đồng bộ tất cả máy (chỉ chạy một lần rồi thoát)
  --pull                  Chỉ nhận phiên bản mới nhất từ máy khác rồi thoát
  --wait-rev N --timeout S  Chờ đạt revision N (giây, mặc định 30)
  --status                In trạng thái nhóm, thiết bị, thư mục
  --seconds N             Giữ tiến trình nền N giây để chờ thao tác mạng (mặc định 0)
  --no-discovery          Tắt phát hiện UDP broadcast (mặc định BẬT)
";

struct Headless {
    home: Option<String>,
    name: Option<String>,
    create_group: Option<String>,
    join: Option<String>,
    root: Option<String>,
    peers: Vec<String>,
    add_folders: Vec<(String, String)>,
    excludes: Vec<String>,
    sync: bool,
    pull: bool,
    wait_rev: Option<u64>,
    timeout_sec: u64,
    status: bool,
    seconds: u64,
    discovery: bool,
}

impl Default for Headless {
    fn default() -> Self {
        Headless {
            home: None,
            name: None,
            create_group: None,
            join: None,
            root: None,
            peers: Vec::new(),
            add_folders: Vec::new(),
            excludes: Vec::new(),
            sync: false,
            pull: false,
            wait_rev: None,
            timeout_sec: 30,
            status: false,
            seconds: 0,
            discovery: true,
        }
    }
}

fn parse_headless(args: &[String]) -> Result<Headless, String> {
    let mut h = Headless::default();
    let mut i = 0;
    let next = |i: &mut usize| -> Result<String, String> {
        *i += 1;
        args.get(*i)
            .cloned()
            .ok_or_else(|| format!("thiếu giá trị cho {}", args[*i - 1]))
    };
    while i < args.len() {
        match args[i].as_str() {
            "--home" => h.home = Some(next(&mut i)?),
            "--name" => h.name = Some(next(&mut i)?),
            "--create-group" => h.create_group = Some(next(&mut i)?),
            "--join" => h.join = Some(next(&mut i)?),
            "--root" => h.root = Some(next(&mut i)?),
            "--peer" => {
                let raw = next(&mut i)?;
                for p in raw.split(',') {
                    if !p.trim().is_empty() {
                        h.peers.push(p.trim().to_string());
                    }
                }
            }
            "--add-folder" => {
                let raw = next(&mut i)?;
                let (name, dir) = raw
                    .split_once('=')
                    .ok_or("--add-folder cần dạng TEN=DUONG_DAN")?;
                h.add_folders
                    .push((name.trim().to_string(), dir.trim().to_string()));
            }
            "--exclude" => h.excludes.push(next(&mut i)?),
            "--sync" => h.sync = true,
            "--pull" => h.pull = true,
            "--wait-rev" => {
                h.wait_rev = Some(next(&mut i)?.parse().map_err(|_| "revision không hợp lệ")?)
            }
            "--timeout" => {
                h.timeout_sec = next(&mut i)?.parse().map_err(|_| "timeout không hợp lệ")?
            }
            "--status" => h.status = true,
            "--seconds" => h.seconds = next(&mut i)?.parse().map_err(|_| "seconds không hợp lệ")?,
            "--discovery" => h.discovery = true,
            "--no-discovery" => h.discovery = false,
            other => return Err(format!("tùy chọn không hỗ trợ: {other}")),
        }
        i += 1;
    }
    Ok(h)
}

fn run_headless(args: &[String]) -> Result<(), String> {
    let h = parse_headless(args)?;
    let paths = AppPaths::resolve(h.home.clone().map(std::path::PathBuf::from));
    let node = Node::open(paths)?;
    if let Some(name) = &h.name {
        let n = name.trim().to_string();
        if n.is_empty() || n.chars().count() > 48 {
            return Err("tên máy phải từ 1 đến 48 ký tự".into());
        }
        node.update_config(|c| c.device_name = n)?;
    }
    if !h.peers.is_empty() {
        node.update_config(|c| {
            for p in &h.peers {
                let (ip, port) = parse_manual_peer(p, c.settings.tcp_port);
                let s = if port == c.settings.tcp_port {
                    ip
                } else {
                    format!("{ip}:{port}")
                };
                if !c.manual_peers.contains(&s) {
                    c.manual_peers.push(s);
                }
            }
        })?;
    }
    if let Some(group_name) = &h.create_group {
        let code = node.create_group(group_name)?;
        println!("Đã tạo nhóm '{group_name}'.");
        println!(
            "PIN NHÓM 4 CHỮ SỐ (chỉ hiển thị lần này — hãy lưu an toàn): {}",
            code.encode()
        );
    }
    if let Some(code) = &h.join {
        node.join_group(code, h.root.as_deref())?;
        println!("Đã tham gia nhóm.");
    }
    for (name, dir) in &h.add_folders {
        let fid = node.add_folder(name, dir, h.excludes.clone())?;
        println!("Đã thêm thư mục '{name}' → {dir} (Folder ID {fid})");
    }
    let started = node.start(h.discovery);
    if let Err(e) = started {
        eprintln!("Cảnh báo: không khởi động được mạng nội bộ: {e}");
    }
    let cfg = node.config_snapshot();
    if let Some(g) = &cfg.group {
        println!(
            "Nhóm: {} ({}), máy: {} ({}), revision hiện tại: {}",
            g.name,
            g.group_id,
            cfg.device_name,
            cfg.device_id,
            node.current_revision()
        );
    } else {
        println!(
            "Chưa thuộc nhóm nào. Máy: {} ({})",
            cfg.device_name, cfg.device_id
        );
    }
    if h.sync {
        let out = node.sync_all(None, false)?;
        println!(
            "Kết quả đồng bộ: {} — {}",
            out.status,
            if out.message.is_empty() {
                "đã phát hành phiên"
            } else {
                &out.message
            }
        );
        // Cho các máy khác thời gian nhận thông báo.
        std::thread::sleep(Duration::from_millis(400));
    }
    if h.pull {
        let r = node.pull_once()?;
        println!("Kết quả nhận: {} — {}", r.outcome, r.message);
    }
    if let Some(target) = h.wait_rev {
        let deadline = std::time::Instant::now() + Duration::from_secs(h.timeout_sec.max(1));
        loop {
            if node.current_revision() >= target {
                break;
            }
            if std::time::Instant::now() >= deadline {
                node.shutdown();
                return Err(format!(
                    "hết thời gian chờ revision {target}; hiện tại revision {} (máy khác có online không? đã thêm --peer chưa?)",
                    node.current_revision()
                ));
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
    if h.seconds > 0 {
        std::thread::sleep(Duration::from_secs(h.seconds));
    }
    if h.status || h.wait_rev.is_some() || h.seconds > 0 {
        let st = node.status_snapshot();
        println!(
            "Trạng thái: {} | revision {} | xung đột {}",
            st.phase, st.current_revision, st.conflict_count
        );
        for f in node.folder_stats() {
            println!(
                "  Thư mục: {} → {} ({} file, {}; {})",
                f.name,
                f.local_path,
                f.indexed_files,
                supra_lan_sync::util::format_bytes(f.indexed_bytes),
                if f.enabled { "bật" } else { "tạm ngưng" }
            );
        }
        for (p, online, status) in node.list_devices() {
            println!(
                "  Thiết bị: {} ({}) {}:{} rev {} — {}",
                p.name,
                p.device_id,
                p.ip,
                p.tcp_port,
                p.revision,
                if online { "online" } else { "offline" }
            );
            let _ = status;
        }
    }
    node.shutdown();
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{HELP}");
        return;
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("{APP_NAME} {APP_VERSION}");
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--bench") {
        let json = args.iter().any(|a| a == "--json");
        let size_mb = args
            .get(pos + 1)
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(8);
        match supra_lan_sync::bench::run_bench(size_mb, json) {
            Ok((_, out)) => {
                println!("{out}");
            }
            Err(e) => {
                eprintln!("Benchmark thất bại: {e}");
                std::process::exit(1);
            }
        }
        return;
    }
    if args.iter().any(|a| a == "--headless") {
        let rest: Vec<String> = args.into_iter().filter(|a| a != "--headless").collect();
        match run_headless(&rest) {
            Ok(()) => {}
            Err(e) => {
                eprintln!("Lỗi: {e}");
                std::process::exit(2);
            }
        }
        return;
    }
    #[cfg(windows)]
    {
        if let Err(e) = supra_lan_sync::gui::run_gui() {
            eprintln!("Không mở được giao diện: {e}");
            std::process::exit(1);
        }
    }
    #[cfg(not(windows))]
    {
        eprintln!("Giao diện đồ họa chỉ hỗ trợ Windows. Dùng --help để xem chế độ dòng lệnh.");
    }
}

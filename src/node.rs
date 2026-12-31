//! Nut dong bo: trang thai dung chung, vong doi, TCP server, discovery, worker va maintenance.

use crate::channel::{self, SecureChannel, ServerMeta};
use crate::config::{AppConfig, AppPaths};
use crate::db::Database;
use crate::discovery::{self, Beacon};
use crate::logging;
use crate::model::*;
use crate::protocol::{Control, Frame};
use crate::util::now_ms;
use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::ops::Deref;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::Duration;

pub const PEER_ONLINE_TIMEOUT_MS: i64 = 15_000;
const PUBLIC_GROUP_ONLINE_TIMEOUT_MS: i64 = 15_000;
const MAX_CONNECTIONS: usize = 48;
const EVENT_RING: usize = 300;

pub enum WorkerMsg {
    Pull,
    Shutdown,
}

pub struct NodeInner {
    pub paths: AppPaths,
    pub config: RwLock<AppConfig>,
    pub db: Mutex<Database>,
    pub group_key: RwLock<Option<[u8; 32]>>,
    pub peers: Mutex<HashMap<String, PeerRecord>>,
    pub public_groups: Mutex<HashMap<String, DiscoveredGroup>>,
    pub status: Mutex<RuntimeStatus>,
    pub stop: Arc<AtomicBool>,
    /// Khoa tuan tu hoa cac thao tac dong bo (sync_all / pull_once / baseline).
    pub sync_gate: Mutex<()>,
    pub syncing: AtomicBool,
    pub pending_pull: AtomicBool,
    pub events: Mutex<VecDeque<UiEvent>>,
    pub event_seq: AtomicU64,
    pub worker_tx: Mutex<Option<Sender<WorkerMsg>>>,
    /// Cac session nguoi dung da chon "nhan ban nhom" (bo qua kiem tra xung dot mot lan).
    pub force_sessions: Mutex<std::collections::HashSet<String>>,
    pub handles: Mutex<Vec<JoinHandle<()>>>,
    pub own_tcp_port: AtomicU16Wrapper,
    pub started: AtomicBool,
    pub active_conns: Arc<AtomicUsize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveredGroup {
    pub group_id: String,
    pub name: String,
    pub ip: String,
    pub tcp_port: u16,
    pub last_seen: i64,
}

/// Boc u16 trong Atomic de luu cong TCP dang lang nghe.
pub struct AtomicU16Wrapper(pub AtomicUsize);
impl AtomicU16Wrapper {
    pub fn new(v: u16) -> Self {
        AtomicU16Wrapper(AtomicUsize::new(v as usize))
    }
    pub fn get(&self) -> u16 {
        self.0.load(Ordering::Relaxed) as u16
    }
    pub fn set(&self, v: u16) {
        self.0.store(v as usize, Ordering::Relaxed);
    }
}

#[derive(Clone)]
pub struct Node(pub Arc<NodeInner>);

impl Deref for Node {
    type Target = NodeInner;
    fn deref(&self) -> &NodeInner {
        &self.0
    }
}

pub struct PeerConn {
    pub ch: SecureChannel,
}

impl PeerConn {
    /// Gui mot yeu cau va cho phan hoi Control tuong ung.
    pub fn request(&mut self, ctrl: Control) -> Result<Control, String> {
        self.ch.send_ctrl(&ctrl)?;
        match self.ch.recv_frame()? {
            Frame::Ctrl(c) => Ok(c),
            Frame::Chunk { .. } => Err("nhan du lieu chunk ngoai du kien".into()),
        }
    }

    pub fn notify(&mut self, ctrl: Control) -> Result<(), String> {
        self.ch.send_ctrl(&ctrl)
    }
}

impl Node {
    /// Mo nut voi thu muc du lieu cho truoc (khong khoi dong mang).
    pub fn open(paths: AppPaths) -> Result<Node, String> {
        paths.ensure_dirs()?;
        let mut cfg = paths.load_config()?;
        if cfg.device_id.is_empty() {
            cfg.device_id = crate::util::random_hex(8);
            paths.save_config(&cfg)?;
        }
        logging::init(&paths.logs_dir, cfg.settings.debug_log);
        // Danh tinh thiet bi (khoa tinh X25519 bao ve bang DPAPI). Hien tai dung lam khoa dinh danh cuc bo.
        if !paths.identity_file.exists() {
            let secret = crate::crypto::random_bytes::<32>();
            let protected = crate::crypto::protect_secret(&secret)?;
            std::fs::write(&paths.identity_file, protected)
                .map_err(|e| format!("khong ghi duoc identity: {e}"))?;
        }
        // Khoa nhom
        let group_key: Option<[u8; 32]> = if cfg.group.is_some() {
            match std::fs::read(&paths.group_key_file) {
                Ok(data) => match crate::crypto::unprotect_secret(&data) {
                    Ok(raw) if raw.len() == 32 => {
                        let mut k = [0u8; 32];
                        k.copy_from_slice(&raw);
                        Some(k)
                    }
                    _ => {
                        return Err(
                            "group.key khong hop le hoac khong giai ma duoc bang DPAPI".into()
                        );
                    }
                },
                Err(_) => return Err("thieu group.key cho nhom da cau hinh".into()),
            }
        } else {
            None
        };
        let db = Database::open(&paths.db_file)?;
        let port = cfg.settings.tcp_port;
        let node = Node(Arc::new(NodeInner {
            paths,
            config: RwLock::new(cfg),
            db: Mutex::new(db),
            group_key: RwLock::new(group_key),
            peers: Mutex::new(HashMap::new()),
            public_groups: Mutex::new(HashMap::new()),
            status: Mutex::new(RuntimeStatus::default()),
            stop: Arc::new(AtomicBool::new(false)),
            sync_gate: Mutex::new(()),
            syncing: AtomicBool::new(false),
            pending_pull: AtomicBool::new(false),
            events: Mutex::new(VecDeque::new()),
            event_seq: AtomicU64::new(0),
            worker_tx: Mutex::new(None),
            force_sessions: Mutex::new(std::collections::HashSet::new()),
            handles: Mutex::new(Vec::new()),
            own_tcp_port: AtomicU16Wrapper::new(port),
            started: AtomicBool::new(false),
            active_conns: Arc::new(AtomicUsize::new(0)),
        }));
        node.refresh_status_basic();
        if let Err(e) = node.recover_journal() {
            node.push_event(
                "ERROR",
                &format!("Phuc hoi journal sau crash that bai: {e}"),
            );
        }
        Ok(node)
    }
}

impl NodeInner {
    pub fn config_snapshot(&self) -> AppConfig {
        self.config.read().unwrap().clone()
    }

    pub fn update_config<F: FnOnce(&mut AppConfig)>(&self, f: F) -> Result<(), String> {
        let mut cfg = self.config.write().unwrap();
        let mut next = cfg.clone();
        f(&mut next);
        self.paths.save_config(&next)?;
        *cfg = next;
        Ok(())
    }

    pub fn group_key_copy(&self) -> Option<[u8; 32]> {
        *self.group_key.read().unwrap()
    }

    pub fn current_revision(&self) -> u64 {
        self.db.lock().unwrap().current_revision()
    }

    pub fn push_event(&self, level: &str, message: &str) {
        match level {
            "ERROR" => logging::error("app", message),
            "WARN" => logging::warn("app", message),
            "DEBUG" => logging::debug("app", message),
            _ => logging::info("app", message),
        }
        let ev = UiEvent {
            time: now_ms(),
            level: level.to_string(),
            message: message.to_string(),
        };
        if let Ok(mut evs) = self.events.lock() {
            while evs.len() >= EVENT_RING {
                evs.pop_front();
            }
            evs.push_back(ev);
        }
        self.event_seq.fetch_add(1, Ordering::SeqCst);
    }

    pub fn events_since(&self, seq: u64) -> (u64, Vec<UiEvent>) {
        let cur = self.event_seq.load(Ordering::SeqCst);
        let evs = self
            .events
            .lock()
            .map(|e| e.iter().cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        let n = (cur.saturating_sub(seq) as usize).min(evs.len());
        let start = evs.len() - n;
        (cur, evs[start..].to_vec())
    }

    pub fn set_status<F: FnOnce(&mut RuntimeStatus)>(&self, f: F) {
        if let Ok(mut st) = self.status.lock() {
            f(&mut st);
        }
    }

    pub fn status_snapshot(&self) -> RuntimeStatus {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn refresh_status_basic(&self) {
        let rev = self.current_revision();
        let conflicts = self.db.lock().unwrap().conflict_count();
        let folder_count = self.db.lock().unwrap().list_folders().len();
        self.set_status(|st| {
            st.current_revision = rev;
            st.conflict_count = conflicts;
            if folder_count == 0 && st.phase.is_empty() {
                st.phase = "Chưa cấu hình thư mục".into();
            }
        });
    }
}

impl Node {
    /// Khoi dong mang va cac luong nen.
    pub fn start(&self, enable_discovery: bool) -> Result<(), String> {
        if self.started.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        let cfg = self.config_snapshot();
        let port = cfg.settings.tcp_port;
        let listener = match TcpListener::bind(("0.0.0.0", port)) {
            Ok(l) => l,
            Err(e) => {
                self.started.store(false, Ordering::SeqCst);
                return Err(format!("khong mo duoc cong TCP {port}: {e}"));
            }
        };
        let actual_port = listener.local_addr().map(|a| a.port()).unwrap_or(port);
        self.own_tcp_port.set(actual_port);
        logging::info("node", &format!("TCP server lang nghe cong {actual_port}"));

        // 1) Accept loop
        {
            let node = self.clone();
            let stop = self.stop.clone();
            let active = self.active_conns.clone();
            let h = std::thread::Builder::new()
                .name("sls-accept".into())
                .spawn(move || {
                    for incoming in listener.incoming() {
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        match incoming {
                            Ok(stream) => {
                                if active.load(Ordering::Relaxed) >= MAX_CONNECTIONS {
                                    logging::warn("tcp", "vuot gioi han ket noi, tu choi");
                                    drop(stream);
                                    continue;
                                }
                                active.fetch_add(1, Ordering::Relaxed);
                                let n = node.clone();
                                let a = active.clone();
                                std::thread::spawn(move || {
                                    if let Err(e) = n.handle_connection(stream) {
                                        logging::debug("tcp", &format!("ket noi ket thuc: {e}"));
                                    }
                                    a.fetch_sub(1, Ordering::Relaxed);
                                });
                            }
                            Err(_) => {
                                if stop.load(Ordering::Relaxed) {
                                    break;
                                }
                            }
                        }
                    }
                })
                .map_err(|e| e.to_string())?;
            self.handles.lock().unwrap().push(h);
        }

        // 2) Worker xu ly pull
        {
            let (tx, rx) = mpsc::channel::<WorkerMsg>();
            *self.worker_tx.lock().unwrap() = Some(tx);
            let node = self.clone();
            let h = std::thread::Builder::new()
                .name("sls-worker".into())
                .spawn(move || loop {
                    let msg = rx.recv_timeout(Duration::from_millis(500));
                    match msg {
                        Ok(WorkerMsg::Shutdown) => break,
                        Ok(WorkerMsg::Pull) | Err(RecvTimeoutError::Timeout) => {
                            if node.pending_pull.swap(false, Ordering::SeqCst) {
                                if let Err(e) = node.pull_once() {
                                    logging::debug("worker", &format!("pull_once: {e}"));
                                }
                            }
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                })
                .map_err(|e| e.to_string())?;
            self.handles.lock().unwrap().push(h);
        }

        // 3) Maintenance loop
        {
            let node = self.clone();
            let stop = self.stop.clone();
            let h = std::thread::Builder::new()
                .name("sls-maint".into())
                .spawn(move || {
                    let mut last_backup_clean = 0i64;
                    loop {
                        let interval = node
                            .config_snapshot()
                            .settings
                            .maintenance_ms
                            .clamp(100, 60_000);
                        let mut slept = 0u64;
                        while slept < interval {
                            if stop.load(Ordering::Relaxed) {
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(
                                100.min(interval - slept).max(1),
                            ));
                            slept += 100;
                        }
                        if stop.load(Ordering::Relaxed) {
                            return;
                        }
                        node.maintenance_tick(&mut last_backup_clean);
                    }
                })
                .map_err(|e| e.to_string())?;
            self.handles.lock().unwrap().push(h);
        }

        // 4) Discovery
        if enable_discovery && self.config_snapshot().settings.discovery_enabled {
            let node = self.clone();
            let stop = self.stop.clone();
            let udp_port = self.config_snapshot().settings.udp_port;
            let h = std::thread::Builder::new()
                .name("sls-discovery".into())
                .spawn(move || {
                    let make_beacon = || -> Option<(Beacon, Vec<SocketAddr>)> {
                        let cfg = node.config_snapshot();
                        let g = cfg.group?;
                        let b = Beacon {
                            magic: discovery::BEACON_MAGIC.to_string(),
                            protocol: PROTOCOL_VERSION,
                            group_id: g.group_id,
                            group_name: g.name,
                            device_id: cfg.device_id.clone(),
                            device_name: cfg.device_name.clone(),
                            app_version: APP_VERSION.to_string(),
                            revision: node.current_revision(),
                            tcp_port: node.own_tcp_port.get(),
                        };
                        let mut targets = Vec::new();
                        for raw in &cfg.manual_peers {
                            let (ip, _tcp) = parse_manual_peer(raw, cfg.settings.tcp_port);
                            if let Ok(ipaddr) = ip.parse::<IpAddr>() {
                                targets.push(SocketAddr::new(ipaddr, cfg.settings.udp_port));
                            }
                        }
                        Some((b, targets))
                    };
                    let on_beacon = |b: Beacon, ip: IpAddr| {
                        Self::on_beacon(&node, b, ip);
                    };
                    discovery::run_discovery(udp_port, stop, make_beacon, on_beacon);
                })
                .map_err(|e| e.to_string())?;
            self.handles.lock().unwrap().push(h);
        }
        Ok(())
    }

    pub fn shutdown(&self) {
        if !self.started.swap(false, Ordering::SeqCst) {
            return;
        }
        self.stop.store(true, Ordering::SeqCst);
        if let Some(tx) = self.worker_tx.lock().unwrap().take() {
            let _ = tx.send(WorkerMsg::Shutdown);
        }
        // Danh thuc accept loop
        let port = self.own_tcp_port.get();
        let _ = TcpStream::connect(("127.0.0.1", port));
        let handles: Vec<JoinHandle<()>> = self.handles.lock().unwrap().drain(..).collect();
        for h in handles {
            let _ = h.join();
        }
        self.db.lock().unwrap().set_all_devices_offline();
    }

    fn on_beacon(node: &Node, b: Beacon, ip: IpAddr) {
        let cfg = node.config_snapshot();
        let ip_str = if ip.is_loopback() {
            "127.0.0.1".to_string()
        } else {
            ip.to_string()
        };
        let Some(g) = cfg.group else {
            if b.app_version == APP_VERSION {
                node.public_groups.lock().unwrap().insert(
                    b.group_id.clone(),
                    DiscoveredGroup {
                        group_id: b.group_id,
                        name: b.group_name,
                        ip: ip_str,
                        tcp_port: b.tcp_port,
                        last_seen: now_ms(),
                    },
                );
            }
            return;
        };
        if g.group_id != b.group_id
            || b.device_id == cfg.device_id
            || b.app_version != APP_VERSION
        {
            return;
        }
        node.record_peer_seen(
            &b.device_id,
            &b.device_name,
            &b.app_version,
            b.revision,
            &ip_str,
            b.tcp_port,
            false,
        );
        let local_rev = node.current_revision();
        if b.revision > local_rev {
            node.refresh_status_basic();
        }
    }
}

impl NodeInner {
    pub fn record_peer_seen(
        &self,
        device_id: &str,
        name: &str,
        app_version: &str,
        revision: u64,
        ip: &str,
        tcp_port: u16,
        manual: bool,
    ) {
        let rec = PeerRecord {
            device_id: device_id.to_string(),
            name: name.to_string(),
            ip: ip.to_string(),
            tcp_port,
            app_version: app_version.to_string(),
            revision,
            last_seen: now_ms(),
            manual,
        };
        self.peers
            .lock()
            .unwrap()
            .insert(device_id.to_string(), rec.clone());
        self.db.lock().unwrap().upsert_device(&rec, true, "online");
    }

    pub fn trigger_pull(&self) {
        self.pending_pull.store(true, Ordering::SeqCst);
        if let Some(tx) = self.worker_tx.lock().unwrap().as_ref() {
            let _ = tx.send(WorkerMsg::Pull);
        }
    }

    pub fn list_devices(&self) -> Vec<(PeerRecord, bool, String)> {
        let cfg = self.config_snapshot();
        let mut devices = self.db.lock().unwrap().list_devices();
        if cfg.group.is_some() {
            devices.push((
                PeerRecord {
                    device_id: cfg.device_id,
                    name: cfg.device_name,
                    ip: "127.0.0.1".into(),
                    tcp_port: self.own_tcp_port.get(),
                    app_version: APP_VERSION.into(),
                    revision: self.current_revision(),
                    last_seen: now_ms(),
                    manual: true,
                },
                true,
                "online".into(),
            ));
        }
        devices.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.name.cmp(&b.0.name)));
        devices
    }

    /// Return same-version group beacons seen recently while this node is unjoined.
    pub fn discovered_groups(&self) -> Vec<DiscoveredGroup> {
        let cutoff = now_ms() - PUBLIC_GROUP_ONLINE_TIMEOUT_MS;
        let mut groups = self.public_groups.lock().unwrap();
        groups.retain(|_, group| group.last_seen >= cutoff);
        let mut out: Vec<_> = groups.values().cloned().collect();
        out.sort_by(|a, b| a.group_id.cmp(&b.group_id));
        out
    }

    /// Join a PIN group selected from discovery. Full legacy codes still need the secret.
    pub fn join_discovered_group(
        &self,
        group_id: &str,
        join_root: Option<&str>,
    ) -> Result<(), String> {
        if self.config_snapshot().group.is_some() {
            return Err("máy đã thuộc một nhóm; hãy rời nhóm trước khi tham gia nhóm khác".into());
        }
        let id = group_id.trim();
        if id.len() != 4 || !id.bytes().all(|b| b.is_ascii_digit()) {
            return Err("nhóm phát hiện được cần mã PIN 4 chữ số để tham gia".into());
        }
        let discovered = self
            .discovered_groups()
            .into_iter()
            .find(|group| group.group_id == id)
            .ok_or_else(|| {
                "nhóm không còn được phát hiện; hãy quét lại hoặc nhập mã nhóm".to_string()
            })?;
        let peer = format!("{}:{}", discovered.ip, discovered.tcp_port);
        self.update_config(|cfg| {
            if !cfg.manual_peers.iter().any(|p| p == &peer) {
                cfg.manual_peers.push(peer.clone());
            }
        })?;
        self.join_group(id, join_root)
    }

    pub fn list_conflicts(&self) -> Vec<ConflictRecord> {
        self.db.lock().unwrap().list_conflicts()
    }

    pub fn list_backups(&self) -> Vec<BackupRecord> {
        self.db.lock().unwrap().list_backups()
    }

    pub fn total_backup_bytes(&self) -> u64 {
        self.db.lock().unwrap().total_backup_bytes()
    }

    pub fn online_peers(&self) -> Vec<PeerRecord> {
        let now = now_ms();
        self.peers
            .lock()
            .unwrap()
            .values()
            .filter(|p| p.online(now, PEER_ONLINE_TIMEOUT_MS))
            .cloned()
            .collect()
    }

    pub fn manual_targets(&self) -> Vec<(String, u16)> {
        let cfg = self.config_snapshot();
        let mut out: Vec<(String, u16)> = Vec::new();
        for raw in &cfg.manual_peers {
            let (ip, port) = parse_manual_peer(raw, cfg.settings.tcp_port);
            if !out.iter().any(|(i, p)| *i == ip && *p == port) {
                out.push((ip, port));
            }
        }
        out
    }

    /// Ket noi TCP + bat tay toi dia chi cho truoc.
    pub fn connect_addr(&self, ip: &str, port: u16) -> Result<PeerConn, String> {
        let cfg = self.config_snapshot();
        let Some(g) = cfg.group.clone() else {
            return Err("chưa tham gia nhóm".into());
        };
        let Some(key) = self.group_key_copy() else {
            return Err("thiếu khóa nhóm".into());
        };
        let addr: SocketAddr = format!("{ip}:{port}")
            .to_socket_addrs()
            .map_err(|e| format!("dia chi khong hop le {ip}:{port}: {e}"))?
            .next()
            .ok_or_else(|| "khong phan giai duoc dia chi".to_string())?;
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(4))
            .map_err(|e| format!("ket noi {ip}:{port} loi: {e}"))?;
        let rev = self.current_revision();
        let ch = channel::client_handshake(
            stream,
            &g.group_id,
            &key,
            &cfg.device_id,
            &cfg.device_name,
            APP_VERSION,
            rev,
        )?;
        if ch.peer.device_id == cfg.device_id {
            return Err("tu ket noi chinh minh".into());
        }
        self.record_peer_seen(
            &ch.peer.device_id,
            &ch.peer.device_name,
            &ch.peer.app_version,
            ch.peer.revision,
            ip,
            port,
            false,
        );
        Ok(PeerConn { ch })
    }

    fn maintenance_tick(&self, last_backup_clean: &mut i64) {
        let cfg = self.config_snapshot();
        let now = now_ms();
        // Danh dau offline cac peer khong con beacon
        {
            let mut peers = self.peers.lock().unwrap();
            let db = self.db.lock().unwrap();
            for p in peers.values_mut() {
                if p.online(now, PEER_ONLINE_TIMEOUT_MS) {
                    db.upsert_device(p, true, "online");
                    p.manual = false;
                } else {
                    db.upsert_device(p, false, "offline");
                }
            }
        }
        // Het han lock coordinator
        {
            let mut db = self.db.lock().unwrap();
            let _ = db.recover_expired_lock(now);
        }
        // Don backup het han (toi da 1 lan/gio)
        if now - *last_backup_clean > 3600 * 1000 {
            *last_backup_clean = now;
            let _ = self.cleanup_expired_backups();
        }
        if cfg.group.is_none() || self.syncing.load(Ordering::SeqCst) {
            return;
        }
        // Kiem tra cac IP thu cong (khong co beacon): truy van InfoReq dinh ky theo maintenance_ms.
        for (ip, port) in self.manual_targets() {
            match self.peer_info_at(&ip, port) {
                Ok(info) => {
                    self.record_peer_seen(
                        &info.device_id,
                        &info.device_name,
                        &info.app_version,
                        info.revision,
                        &ip,
                        port,
                        true,
                    );
                }
                Err(_) => {
                    // Danh dau peer tai dia chi nay offline neu tung biet
                    let mut peers = self.peers.lock().unwrap();
                    for p in peers.values_mut() {
                        if p.ip == ip && p.tcp_port == port {
                            p.manual = false;
                        }
                    }
                }
            }
        }
    }

    /// Truy van InfoResp tu mot dia chi (khong dua vao bang peers).
    pub fn peer_info_at(&self, ip: &str, port: u16) -> Result<InfoLite, String> {
        let mut conn = self.connect_addr(ip, port)?;
        match conn.request(Control::InfoReq)? {
            Control::InfoResp {
                device_id,
                device_name,
                app_version,
                revision,
                manifest_digest,
                active_session,
                folders,
                group_name,
                coordinator_id,
                coordinator_epoch,
            } => Ok(InfoLite {
                device_id,
                device_name,
                app_version,
                revision,
                manifest_digest,
                active_session,
                folders,
                group_name,
                coordinator_id,
                coordinator_epoch,
            }),
            Control::Error { message } => Err(message),
            _ => Err("phan hoi khong mong doi".into()),
        }
    }

    fn handle_connection(&self, stream: TcpStream) -> Result<(), String> {
        let cfg = self.config_snapshot();
        let group = cfg.group.clone();
        let key = self.group_key_copy();
        let node = self;
        let lookup = move |gid: &str, dev: &str| -> Result<[u8; 32], String> {
            match (&group, key) {
                (Some(g), Some(k)) if g.group_id == gid => {
                    if node.db.lock().unwrap().is_device_revoked(dev) {
                        Err("thiết bị đã bị thu hồi khỏi nhóm".into())
                    } else {
                        Ok(k)
                    }
                }
                _ => Err("nhóm không tồn tại trên máy này".into()),
            }
        };
        let meta = ServerMeta {
            device_id: cfg.device_id.clone(),
            device_name: cfg.device_name.clone(),
            app_version: APP_VERSION.to_string(),
            revision: self.current_revision(),
        };
        let mut ch = channel::server_handshake(stream, &lookup, &meta)?;
        logging::debug(
            "tcp",
            &format!(
                "bat tay thanh cong voi {} ({})",
                ch.peer.device_name, ch.peer.device_id
            ),
        );
        loop {
            if self.stop.load(Ordering::Relaxed) {
                break;
            }
            let frame = ch.recv_frame()?;
            match frame {
                Frame::Ctrl(ctrl) => {
                    if ctrl.is_notification() {
                        self.handle_notification(&ctrl, &ch.peer.device_id);
                    } else {
                        let peer_id = ch.peer.device_id.clone();
                        if let Err(e) = self.handle_request(&mut ch, ctrl, &peer_id) {
                            let _ = ch.send_ctrl(&Control::Error { message: e });
                            return Err("loi xu ly yeu cau".into());
                        }
                    }
                }
                Frame::Chunk { .. } => return Err("nhan chunk ngoai du kien".into()),
            }
        }
        Ok(())
    }

    fn handle_notification(&self, ctrl: &Control, from_device: &str) {
        match ctrl {
            Control::SessionAvail { info } => {
                let our_gid = self.config_snapshot().group.map(|g| g.group_id);
                if our_gid.as_deref() == Some(info.group_id.as_str())
                    && info.source_device == from_device
                    && info.source_device != self.config_snapshot().device_id
                {
                    if info.revision <= self.current_revision() {
                        return;
                    }
                    self.push_event(
                        "INFO",
                        &format!(
                            "Đã nhận thông báo phiên revision {} từ {} — đang nhận dữ liệu nguồn an toàn.",
                            info.revision, from_device
                        ),
                    );
                    // A published session is an explicit source-side action. The receiver
                    // may fetch it automatically, but never publishes its own files here.
                    self.trigger_pull();
                }
            }
            Control::ReportSync {
                session_id,
                device_id,
                status,
                error,
                received_bytes,
                total_bytes,
                ..
            } => {
                if device_id != from_device {
                    return;
                }
                let db = self.db.lock().unwrap();
                db.upsert_target(
                    session_id,
                    device_id,
                    status,
                    *received_bytes,
                    *total_bytes,
                    error.as_deref(),
                );
            }
            Control::CancelLock { session_id } => {
                let cfg = self.config_snapshot();
                let Some(group) = cfg.group else { return };
                // Only the current coordinator may release a lock, and only its
                // authenticated owner may cancel that owner's active session.
                if group.coordinator_id != cfg.device_id {
                    return;
                }
                let db = self.db.lock().unwrap();
                let Some(session) = db.get_session(session_id) else {
                    return;
                };
                let active = db.meta_get("active_session_id");
                let token = db.meta_get("active_token");
                if active.as_deref() == Some(session_id.as_str())
                    && token.as_deref() == Some(session.info.token.as_str())
                    && session.info.group_id == group.group_id
                    && session.info.status == "granted"
                    && session.info.source_device == from_device
                {
                    db.meta_del("active_session_id");
                    db.meta_del("active_until");
                    db.meta_del("active_token");
                    db.meta_del("active_base");
                }
            }
            // Only a fenced request can reserve a revision. Ignore legacy takeover broadcasts.
            _ => {}
        }
    }

    fn build_info_resp(&self) -> Control {
        let cfg = self.config_snapshot();
        let db = self.db.lock().unwrap();
        let folders = db
            .list_folders()
            .into_iter()
            .map(|f| FolderInfo {
                folder_id: f.folder_id,
                name: f.name,
                enabled: f.enabled,
                local_path: f.local_path,
                exclusions: f.exclusions,
            })
            .collect();
        let active = db.meta_get("active_session_id");
        Control::InfoResp {
            device_id: cfg.device_id,
            device_name: cfg.device_name,
            app_version: APP_VERSION.to_string(),
            revision: db.current_revision(),
            manifest_digest: db.manifest_digest(),
            active_session: active,
            folders,
            coordinator_id: cfg
                .group
                .as_ref()
                .map(|g| g.coordinator_id.clone())
                .unwrap_or_default(),
            coordinator_epoch: cfg
                .group
                .as_ref()
                .map(|g| g.coordinator_epoch)
                .unwrap_or_default(),
            group_name: cfg
                .group
                .as_ref()
                .map(|g| g.name.clone())
                .unwrap_or_default(),
        }
    }

    fn get_manifest_page(
        &self,
        revision: u64,
        after_folder: Option<String>,
        after_path: Option<String>,
        limit: u32,
    ) -> Result<Control, String> {
        let db = self.db.lock().unwrap();
        let all = db.load_manifest(revision);
        let cur = db.current_revision();
        if all.is_empty() && cur != revision && db.manifest_meta_digest(revision).is_none() {
            return Err(format!("khong co manifest revision {revision}"));
        }
        let digest = db
            .manifest_meta_digest(revision)
            .unwrap_or_else(|| manifest_digest(&all));
        let folders = db
            .list_folders()
            .into_iter()
            .map(|f| FolderInfo {
                folder_id: f.folder_id,
                name: f.name,
                enabled: f.enabled,
                local_path: f.local_path,
                exclusions: f.exclusions,
            })
            .collect();
        drop(db);
        let limit = limit.clamp(1, 1000) as usize;
        let after: Option<(String, String)> = match (after_folder, after_path) {
            (Some(f), Some(p)) => Some((f, p)),
            _ => None,
        };
        let filtered: Vec<FileEntry> = all
            .into_iter()
            .filter(|e| match &after {
                Some((f, p)) => (&e.folder_id, &e.path) > (f, p),
                None => true,
            })
            .collect();
        let done = filtered.len() <= limit;
        let entries: Vec<FileEntry> = filtered.into_iter().take(limit).collect();
        let next = if done {
            None
        } else {
            entries
                .last()
                .map(|e| (e.folder_id.clone(), e.path.clone()))
        };
        Ok(Control::ManifestPage {
            revision,
            digest,
            entries,
            folders,
            next,
            done,
        })
    }

    fn handle_request(
        &self,
        ch: &mut SecureChannel,
        ctrl: Control,
        peer_id: &str,
    ) -> Result<(), String> {
        match ctrl {
            Control::ReserveRevision { info } => {
                let cfg = self.config_snapshot();
                let group = cfg.group.ok_or("Chưa tham gia nhóm")?;
                if group.coordinator_id != cfg.device_id
                    || group.group_id != info.group_id
                    || group.coordinator_epoch != info.coordinator_epoch
                {
                    return Err("Sai điều phối viên".into());
                }
                self.db.lock().unwrap().reserve_revision(&info, peer_id)?;
                ch.send_ctrl(&Control::Pong)
            }
            Control::Ping => ch.send_ctrl(&Control::Pong),
            Control::InfoReq => ch.send_ctrl(&self.build_info_resp()),
            Control::ListSessions { after_revision } => {
                let db = self.db.lock().unwrap();
                let gid = self
                    .config_snapshot()
                    .group
                    .map(|g| g.group_id)
                    .unwrap_or_default();
                let sessions: Vec<SessionInfo> = db
                    .list_sessions_after(after_revision)
                    .into_iter()
                    .filter(|s| s.group_id == gid)
                    .collect();
                let resp = Control::SessionsResp {
                    sessions,
                    current_revision: db.current_revision(),
                    manifest_digest: db.manifest_digest(),
                    active_session: db.meta_get("active_session_id"),
                };
                drop(db);
                ch.send_ctrl(&resp)
            }
            Control::GetSession { session_id } => {
                let detail = self.db.lock().unwrap().get_session(&session_id);
                ch.send_ctrl(&Control::SessionDetailResp { detail })
            }
            Control::GetManifest {
                revision,
                after_folder,
                after_path,
                limit,
            } => {
                let page = self.get_manifest_page(revision, after_folder, after_path, limit)?;
                ch.send_ctrl(&page)
            }
            Control::FetchFile {
                id,
                revision,
                folder_id,
                path,
                hash,
                offset,
            } => {
                self.serve_file_request(ch, id, revision, &folder_id, &path, &hash, offset);
                Ok(())
            }
            Control::RequestLock {
                device_id,
                base_revision,
                fallback,
                epoch,
            } => {
                if device_id != peer_id {
                    return Err("Sai thiết bị yêu cầu".into());
                }
                let resp = self.handle_request_lock(&device_id, base_revision, fallback, epoch);
                ch.send_ctrl(&resp)
            }
            Control::Pong => Ok(()),
            _ => ch.send_ctrl(&Control::Error {
                message: "yeu cau khong duoc ho tro".into(),
            }),
        }
    }
}

#[derive(Clone, Debug)]
pub struct InfoLite {
    pub device_id: String,
    pub device_name: String,
    pub app_version: String,
    pub revision: u64,
    pub manifest_digest: String,
    pub active_session: Option<String>,
    pub folders: Vec<FolderInfo>,
    pub group_name: String,
    pub coordinator_id: String,
    pub coordinator_epoch: u64,
}

/// Parse "ip" hoac "ip:port" (ho ten may cung duoc).
pub fn parse_manual_peer(raw: &str, default_port: u16) -> (String, u16) {
    let s = raw.trim();
    if let Some((ip, port)) = s.rsplit_once(':') {
        if let Ok(p) = port.parse::<u16>() {
            return (ip.trim_matches(['[', ']']).to_string(), p);
        }
    }
    (s.to_string(), default_port)
}

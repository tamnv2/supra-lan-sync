//! Kiem thu tich hop nhieu Node tren localhost (khong can LAN that).
//! Moi test dung thu muc tam rieng, cong TCP dong (port 0), khong bat UDP discovery.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use supra_lan_sync::config::AppPaths;
use supra_lan_sync::node::Node;
use tempfile::TempDir;

struct TestNode {
    node: Node,
    _dir: TempDir,
    data: PathBuf,
}

impl Drop for TestNode {
    fn drop(&mut self) {
        self.node.shutdown();
    }
}

fn new_node(name: &str) -> TestNode {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state");
    let paths = AppPaths::resolve(Some(state));
    let node = Node::open(paths).unwrap();
    node.update_config(|c| {
        c.device_name = name.to_string();
        c.settings.tcp_port = 0;
        c.settings.udp_port = 0;
        c.settings.discovery_enabled = false;
        c.settings.maintenance_ms = 150;
        c.settings.backup_max_mb = 4096;
    })
    .unwrap();
    // Integration tests model an explicit user-initiated pull.
    node.start(false).unwrap();
    let data = dir.path().join("data");
    fs::create_dir_all(&data).unwrap();
    TestNode {
        node,
        _dir: dir,
        data,
    }
}

fn add_peer(from: &TestNode, to: &TestNode) {
    let port = to.node.own_tcp_port.get();
    let addr = format!("127.0.0.1:{port}");
    from.node
        .update_config(|c| {
            if !c.manual_peers.contains(&addr) {
                c.manual_peers.push(addr.clone());
            }
        })
        .unwrap();
}

fn pull_until<F: FnMut() -> bool>(node: &Node, timeout_secs: u64, mut condition: F) -> bool {
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    loop {
        let _ = node.pull_once();
        if condition() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn revision_until(node: &Node, revision: u64, timeout_secs: u64) -> bool {
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    while Instant::now() < deadline {
        if node.current_revision() == revision {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    node.current_revision() == revision
}

fn write(root: &Path, rel: &str, content: &[u8]) {
    let p = root.join(rel);
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(p, content).unwrap();
}

fn setup_pair() -> (TestNode, TestNode, String) {
    let a = new_node("May-A");
    let b = new_node("May-B");
    let code = a.node.create_group("Nhóm kiểm thử").unwrap().encode();
    let root_b = b.data.to_string_lossy().to_string();
    b.node.join_group(&code, Some(&root_b)).unwrap();
    add_peer(&a, &b);
    add_peer(&b, &a);
    (a, b, code)
}

#[test]
fn baseline_then_incremental_sync_two_nodes() {
    let (a, b, _code) = setup_pair();
    let folder_a = a.data.join("docs");
    fs::create_dir_all(&folder_a).unwrap();
    write(&folder_a, "hello.txt", b"xin chao the gioi");
    write(&folder_a, "sub/du lieu.bin", &[7u8; 4096]);
    write(&folder_a, "skip.tmp", b"tam thoi");
    fs::create_dir_all(folder_a.join("empty-dir")).unwrap();
    let fid = a
        .node
        .add_folder(
            "Tài liệu",
            &folder_a.to_string_lossy(),
            vec!["*.tmp".into()],
        )
        .unwrap();
    assert!(fid.len() >= 8);

    let out = a.node.sync_all(None, false).unwrap();
    assert_eq!(out.status, "published");
    let rev1 = a.node.current_revision();
    assert_eq!(rev1, 1);
    let session1 = out.session.unwrap();
    assert_eq!(session1.change_count, 4); // hello, du lieu, empty-dir, sub? (sub created automatically) -> >=4

    let root_b = b.data.clone();
    assert!(
        pull_until(&b.node, 20, || b.node.current_revision() == 1),
        "May-B chưa nhận baseline (rev={})",
        b.node.current_revision()
    );
    let mapped = b.node.folder_stats();
    assert_eq!(mapped.len(), 1);
    let folder_b = PathBuf::from(&mapped[0].local_path);
    assert!(folder_b.starts_with(&root_b));
    assert_eq!(
        fs::read(folder_b.join("hello.txt")).unwrap(),
        b"xin chao the gioi"
    );
    assert_eq!(
        fs::read(folder_b.join("sub/du lieu.bin")).unwrap(),
        vec![7u8; 4096]
    );
    assert!(folder_b.join("empty-dir").is_dir());
    assert!(
        !folder_b.join("skip.tmp").exists(),
        "file loai tru khong duoc dong bo"
    );

    // Sua doi tang dan: sua 1 file, them 1 file, xoa 1 file
    write(&folder_a, "hello.txt", b"xin chao lan hai");
    write(&folder_a, "moi.txt", b"file moi");
    fs::remove_file(folder_a.join("sub/du lieu.bin")).unwrap();
    let out2 = a.node.sync_all(None, false).unwrap();
    assert_eq!(out2.status, "published");
    assert_eq!(a.node.current_revision(), 2);
    let s2 = out2.session.unwrap();
    assert_eq!(s2.base_revision, 1);
    assert_eq!(s2.change_count, 3);

    assert!(
        pull_until(&b.node, 20, || b.node.current_revision() == 2),
        "May-B chưa nhận incremental (rev={})",
        b.node.current_revision()
    );
    assert_eq!(
        fs::read(folder_b.join("hello.txt")).unwrap(),
        b"xin chao lan hai"
    );
    assert_eq!(fs::read(folder_b.join("moi.txt")).unwrap(), b"file moi");
    assert!(!folder_b.join("sub/du lieu.bin").exists());

    // Backup cua file bi ghi de/xoa ton tai tren May-B
    let backups = b.node.list_backups();
    assert!(backups
        .iter()
        .any(|x| x.original_path == "hello.txt" && x.reason == "replaced"));
    assert!(backups
        .iter()
        .any(|x| x.original_path == "sub/du lieu.bin" && x.reason == "deleted"));

    // Khong co thay doi -> khong tao phien moi
    let out3 = a.node.sync_all(None, false).unwrap();
    assert_eq!(out3.status, "up_to_date");
    assert_eq!(a.node.current_revision(), 2);
}

#[test]
fn three_nodes_and_late_joiner_baseline() {
    let (a, b, code) = setup_pair();
    let c = new_node("May-C");
    let root_c = c.data.to_string_lossy().to_string();
    c.node.join_group(&code, Some(&root_c)).unwrap();
    add_peer(&c, &a);
    add_peer(&c, &b);
    add_peer(&a, &c);
    add_peer(&b, &c);

    let folder_a = a.data.join("shared");
    fs::create_dir_all(&folder_a).unwrap();
    write(&folder_a, "mot.txt", b"1");
    a.node
        .add_folder("Chia sẻ", &folder_a.to_string_lossy(), vec![])
        .unwrap();
    a.node.sync_all(None, false).unwrap();
    assert!(pull_until(&b.node, 20, || b.node.current_revision() == 1));
    assert!(
        pull_until(&c.node, 20, || c.node.current_revision() == 1),
        "May-C chưa nhận baseline rev1"
    );
    let folder_c = PathBuf::from(&c.node.folder_stats()[0].local_path);
    assert_eq!(fs::read(folder_c.join("mot.txt")).unwrap(), b"1");

    // May C (muon) phat hanh thay doi: may A va B deu nhan.
    write(&folder_c, "hai.txt", b"2");
    let out = c.node.sync_all(None, false).unwrap();
    assert_eq!(out.status, "published");
    assert!(
        pull_until(&a.node, 20, || a.node.current_revision() == 2),
        "May-A chưa nhận rev2 từ C (rev={})",
        a.node.current_revision()
    );
    assert!(
        pull_until(&b.node, 20, || b.node.current_revision() == 2),
        "May-B chưa nhận rev2 từ C (rev={})",
        b.node.current_revision()
    );
    let folder_a = PathBuf::from(&a.node.folder_stats()[0].local_path);
    assert_eq!(fs::read(folder_a.join("hai.txt")).unwrap(), b"2");
}

#[test]
fn offline_member_resumes_incrementally_when_back_online() {
    let (a, b, _code) = setup_pair();
    let folder_a = a.data.join("off");
    fs::create_dir_all(&folder_a).unwrap();
    write(&folder_a, "base.txt", b"base");
    a.node
        .add_folder("Offline", &folder_a.to_string_lossy(), vec![])
        .unwrap();
    a.node.sync_all(None, false).unwrap();
    assert!(pull_until(&b.node, 20, || b.node.current_revision() == 1));

    // Cho May-B ngoai tuyen: May-B khong con biet dia chi nao (mo phong may tat).
    b.node.update_config(|c| c.manual_peers.clear()).unwrap();
    b.node.peers.lock().unwrap().clear();
    std::thread::sleep(Duration::from_millis(400));
    b.node.peers.lock().unwrap().clear();

    write(&folder_a, "base.txt", b"base-v2");
    a.node.sync_all(None, false).unwrap();
    assert_eq!(a.node.current_revision(), 2);
    write(&folder_a, "base.txt", b"base-v3");
    write(&folder_a, "ba.txt", b"v3");
    a.node.sync_all(None, false).unwrap();
    assert_eq!(a.node.current_revision(), 3);
    assert_eq!(
        b.node.current_revision(),
        1,
        "May-B offline khong duoc nhan som"
    );

    // May-B online tro lai.
    b.node.peers.lock().unwrap().clear();
    add_peer(&b, &a);
    assert!(
        pull_until(&b.node, 25, || b.node.current_revision() == 3),
        "May-B chua bat kip (rev={}) peers={:?} manual={:?} events={:?}",
        b.node.current_revision(),
        b.node
            .online_peers()
            .iter()
            .map(|p| (p.device_id.clone(), p.ip.clone(), p.tcp_port, p.revision))
            .collect::<Vec<_>>(),
        b.node.manual_targets(),
        b.node
            .events_since(0)
            .1
            .iter()
            .rev()
            .take(6)
            .map(|e| format!("{}: {}", e.level, e.message))
            .collect::<Vec<_>>()
    );
    let folder_b = PathBuf::from(&b.node.folder_stats()[0].local_path);
    assert_eq!(fs::read(folder_b.join("base.txt")).unwrap(), b"base-v3");
    assert_eq!(fs::read(folder_b.join("ba.txt")).unwrap(), b"v3");
}

#[test]
fn local_conflict_is_detected_never_overwritten_and_can_be_resolved() {
    let (a, b, _code) = setup_pair();
    let folder_a = a.data.join("conf");
    fs::create_dir_all(&folder_a).unwrap();
    write(&folder_a, "hopdong.txt", b"ban goc");
    write(&folder_a, "khac.txt", b"du lieu 1");
    a.node
        .add_folder("Hợp đồng", &folder_a.to_string_lossy(), vec![])
        .unwrap();
    a.node.sync_all(None, false).unwrap();
    assert!(pull_until(&b.node, 20, || b.node.current_revision() == 1));
    let folder_b = PathBuf::from(&b.node.folder_stats()[0].local_path);

    // May-B sua file cuc bo (chua dong bo).
    write(&folder_b, "hopdong.txt", b"ban cuc bo quan trong");

    // May-A phat hanh thay doi o file khac.
    write(&folder_a, "khac.txt", b"du lieu 2");
    a.node.sync_all(None, false).unwrap();
    assert_eq!(a.node.current_revision(), 2);

    // May-B phat hien xung dot, KHONG ghi de du lieu cuc bo.
    assert!(
        pull_until(&b.node, 20, || !b.node.list_conflicts().is_empty()),
        "May-B khong phat hien xung dot"
    );
    assert_eq!(b.node.current_revision(), 1);
    assert_eq!(
        fs::read(folder_b.join("hopdong.txt")).unwrap(),
        b"ban cuc bo quan trong"
    );
    assert!(b
        .node
        .list_conflicts()
        .iter()
        .any(|c| c.path == "hopdong.txt"));

    // Nguoi dung chon "nhan ban cua nhom": ap dung rev2. File ma phien nhom KHONG cham toi
    // (hopdong.txt) van duoc giu nguyen tren dia — khong bi ghi de.
    let msg = b.node.resolve_conflicts(true).unwrap();
    assert!(!msg.is_empty());
    assert!(
        pull_until(&b.node, 20, || b.node.current_revision() == 2),
        "May-B chua nhan duoc rev2 sau khi xu ly xung dot"
    );
    assert_eq!(fs::read(folder_b.join("khac.txt")).unwrap(), b"du lieu 2");
    assert_eq!(
        fs::read(folder_b.join("hopdong.txt")).unwrap(),
        b"ban cuc bo quan trong"
    );

    // Sau do B phat hanh chinh sua cuc bo thanh phien moi; ban cuc bo duoc backup khi A ghi de.
    let out = b.node.sync_all(None, false).unwrap();
    assert_eq!(out.status, "published");
    assert_eq!(b.node.current_revision(), 3);
    assert!(
        pull_until(&a.node, 20, || a.node.current_revision() == 3),
        "May-A chua nhan rev3 (rev={})",
        a.node.current_revision()
    );
    let folder_a = PathBuf::from(&a.node.folder_stats()[0].local_path);
    assert_eq!(
        fs::read(folder_a.join("hopdong.txt")).unwrap(),
        b"ban cuc bo quan trong"
    );
    assert_eq!(fs::read(folder_a.join("khac.txt")).unwrap(), b"du lieu 2");
    // A giu ban cu trong backup truoc khi ghi de.
    let backups = a.node.list_backups();
    assert!(
        backups.iter().any(|x| x.original_path == "hopdong.txt"),
        "ban cu tren May-A phai duoc backup truoc khi ghi de"
    );
    let rec = backups
        .iter()
        .find(|x| x.original_path == "hopdong.txt")
        .unwrap()
        .clone();
    a.node.restore_backup(rec.id).unwrap();
    assert_eq!(fs::read(folder_a.join("hopdong.txt")).unwrap(), b"ban goc");
}

#[test]
fn simultaneous_sync_only_one_wins_and_no_split_brain() {
    let (a, b, _code) = setup_pair();
    let fa = a.data.join("fa");
    fs::create_dir_all(&fa).unwrap();
    write(&fa, "n1.txt", b"ban dau");
    a.node
        .add_folder("A", &fa.to_string_lossy(), vec![])
        .unwrap();
    a.node.sync_all(None, false).unwrap();
    assert!(pull_until(&b.node, 20, || b.node.current_revision() == 1));
    let fb = PathBuf::from(&b.node.folder_stats()[0].local_path);

    write(&fa, "n1.txt", b"tu May-A");
    write(&fb, "n1.txt", b"tu May-B");
    let na = a.node.clone();
    let nb = b.node.clone();
    let ha = std::thread::spawn(move || na.sync_all(None, false));
    let hb = std::thread::spawn(move || nb.sync_all(None, false));
    let ra = ha.join().unwrap();
    let rb = hb.join().unwrap();
    let ok_count = [&ra, &rb].iter().filter(|r| r.is_ok()).count();
    assert_eq!(
        ok_count,
        1,
        "chi mot may duoc phat hanh: A={:?} B={:?}",
        ra.as_ref().map(|x| &x.status),
        rb.as_ref().map(|x| &x.status)
    );
    let winner_rev = if ra.is_ok() {
        a.node.current_revision()
    } else {
        b.node.current_revision()
    };
    assert_eq!(winner_rev, 2);
    // May thua se nhan phien cua may thang, hoac bao xung dot (vi no cung sua n1.txt) va cho nguoi dung xu ly.
    let winner_is_a = ra.is_ok();
    let loser = if winner_is_a { &b } else { &a };
    assert!(
        pull_until(&loser.node, 25, || loser.node.current_revision() == 2
            || !loser.node.list_conflicts().is_empty()),
        "may thua khong nhan phien cung khong bao xung dot (rev={})",
        loser.node.current_revision()
    );
    if loser.node.current_revision() < 2 {
        loser.node.resolve_conflicts(true).unwrap();
        assert!(
            pull_until(&loser.node, 25, || loser.node.current_revision() == 2),
            "may thua khong hoi tu sau khi xu ly xung dot (rev={})",
            loser.node.current_revision()
        );
    }
    assert_eq!(a.node.current_revision(), 2);
    assert_eq!(b.node.current_revision(), 2);
}

#[test]
fn wrong_group_code_cannot_connect_or_receive_data() {
    let (a, _b, _code) = setup_pair();
    let folder_a = a.data.join("secret");
    fs::create_dir_all(&folder_a).unwrap();
    write(&folder_a, "bi-mat.txt", b"chi trong nhom");
    a.node
        .add_folder("Bí mật", &folder_a.to_string_lossy(), vec![])
        .unwrap();
    a.node.sync_all(None, false).unwrap();

    let x = new_node("May-La");
    let wrong = supra_lan_sync::crypto::GroupCode::generate().encode();
    x.node
        .join_group(&wrong, Some(&x.data.to_string_lossy()))
        .unwrap();
    add_peer(&x, &a);
    add_peer(&a, &x);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(
        x.node.current_revision(),
        0,
        "may sai ma nhom khong duoc nhan du lieu"
    );
    assert!(x.node.folder_stats().is_empty());
    assert_eq!(
        fs::read_dir(&x.data).unwrap().count(),
        0,
        "khong duoc ghi file nao"
    );
}

#[test]
fn tampered_manifest_with_path_traversal_is_rejected() {
    use supra_lan_sync::model::*;
    let a = new_node("May-Doc");
    let b = new_node("May-Nan");
    let code = a.node.create_group("Nhóm độc hại").unwrap().encode();
    b.node
        .join_group(&code, Some(&b.data.to_string_lossy()))
        .unwrap();
    add_peer(&a, &b);
    add_peer(&b, &a);

    // May A tu ghi mot "manifest" doc hai co duong dan thoat ra ngoai thu muc.
    let bad_path = "../thoat-ra-ngoai.txt".to_string();
    let entries = vec![
        FileEntry {
            folder_id: "f1".into(),
            path: bad_path.clone(),
            kind: EntryKind::File,
            size: 5,
            mtime_ms: 0,
            hash: blake3::hash(b"hello").to_hex().to_string(),
        },
        FileEntry {
            folder_id: "f1".into(),
            path: "binh-thuong.txt".into(),
            kind: EntryKind::File,
            size: 5,
            mtime_ms: 0,
            hash: blake3::hash(b"hello").to_hex().to_string(),
        },
    ];
    let changes: Vec<Change> = entries
        .iter()
        .map(|e| Change {
            folder_id: e.folder_id.clone(),
            path: e.path.clone(),
            kind: ChangeKind::Upsert,
            entry: Some(e.clone()),
        })
        .collect();
    let info = SessionInfo {
        session_id: "doc-hai-1".into(),
        group_id: a.node.config_snapshot().group.unwrap().group_id,
        revision: 1,
        base_revision: 0,
        source_device: a.node.config_snapshot().device_id,
        manifest_digest: manifest_digest(&entries),
        status: "published".into(),
        total_bytes: 10,
        change_count: 2,
        created_at: 1,
        token: "t".into(),
        coordinator_epoch: 1,
    };
    a.node
        .db
        .lock()
        .unwrap()
        .commit_new_revision(&info, &entries, &changes)
        .unwrap();

    // May B co gang dong bo: phai tu choi manifest doc hai, khong duoc ghi file ra ngoai.
    let _ = b.node.pull_once();
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(b.node.current_revision(), 0);
    let escaped = b.data.parent().unwrap().join("thoat-ra-ngoai.txt");
    assert!(
        !escaped.exists(),
        "file doc hai khong duoc phep thoat ra ngoai thu muc du lieu"
    );
    // Thu muc "f1" co the da duoc tao (anh xa folder) nhung khong duoc co file.
    for f in b.node.folder_stats() {
        assert!(!Path::new(&f.local_path).join("thoat-ra-ngoai.txt").exists());
        assert!(!Path::new(&f.local_path).join("binh-thuong.txt").exists());
    }
}

#[test]
fn path_validation_and_exclusions_unit_surface() {
    use supra_lan_sync::util::{safe_join, validate_rel_path};
    assert!(validate_rel_path("../a.txt").is_err());
    assert!(validate_rel_path("a/../../b.txt").is_err());
    assert!(validate_rel_path("/abs/path").is_err());
    assert!(validate_rel_path("C:\\Windows\\a.txt").is_err());
    assert!(validate_rel_path("a/\0b").is_err());
    assert!(validate_rel_path("sub/dir/file.txt").is_ok());
    assert!(validate_rel_path("tiếng việt/thư mục/bài.txt").is_ok());
    let root = std::env::temp_dir().join("sls-root-test");
    assert!(safe_join(&root, "../x").is_err());
    let _ = root;
}

#[test]
fn group_name_and_git_lock_guard() {
    let a = new_node("Máy ở nhà");
    assert!(a.node.create_group("   ").is_err());
    a.node.create_group("   Nhóm Hưng Yên   ").unwrap();
    assert_eq!(
        a.node.config_snapshot().group.unwrap().name,
        "Nhóm Hưng Yên"
    );
    write(&a.data, "src/main.rs", b"test");
    a.node
        .add_folder("Repo", &a.data.to_string_lossy(), vec![])
        .unwrap();
    a.node.sync_all(None, false).unwrap();
    write(&a.data, ".git/index.lock", b"locked");
    assert!(a.node.sync_all(None, false).is_err());
    assert_eq!(a.node.current_revision(), 1);
    assert!(a.data.join(".git/index.lock").exists());
}

#[test]
fn baseline_keeps_existing_local_file() {
    let (a, b, _) = setup_pair();
    write(&b.data, "Work/note.txt", b"local");
    write(&a.data, "note.txt", b"other");
    a.node
        .add_folder("Work", &a.data.to_string_lossy(), vec![])
        .unwrap();
    a.node.sync_all(None, false).unwrap();
    assert!(b.node.pull_once().is_err());
    assert_eq!(b.node.current_revision(), 0);
    assert_eq!(fs::read(b.data.join("Work/note.txt")).unwrap(), b"local");
}

#[test]
fn preserved_time_does_not_hide_changed_contents() {
    let a = new_node("A");
    a.node.create_group("Family").unwrap();
    write(&a.data, "a.txt", b"123");
    let path = a.data.join("a.txt");
    let time = fs::metadata(&path).unwrap().modified().unwrap();
    a.node
        .add_folder("Work", &a.data.to_string_lossy(), vec![])
        .unwrap();
    a.node.sync_all(None, false).unwrap();
    write(&a.data, "a.txt", b"456");
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
    a.node.sync_all(None, false).unwrap();
    assert_eq!(a.node.current_revision(), 2);
    assert!(a.node.sync_all(None, false).unwrap().session.is_none());
}

#[test]
fn source_push_arrives_automatically_and_second_root_is_rejected() {
    let (a, b, _) = setup_pair();
    write(&a.data, "one/a.txt", b"v1");
    a.node
        .add_folder("One", &a.data.join("one").to_string_lossy(), vec![])
        .unwrap();
    a.node.sync_all(None, false).unwrap();
    assert!(
        revision_until(&b.node, 1, 10),
        "Máy B phải tự nhận phiên khi A bấm gửi"
    );
    let folder_b = PathBuf::from(&b.node.folder_stats()[0].local_path);
    assert_eq!(fs::read(folder_b.join("a.txt")).unwrap(), b"v1");

    let second = a
        .node
        .add_folder("Two", &a.data.join("two").to_string_lossy(), vec![]);
    assert!(second.is_err());
    assert_eq!(a.node.folder_stats().len(), 1);

    // B only becomes a source after its user explicitly presses Send.
    write(&folder_b, "a.txt", b"v2");
    b.node.sync_all(None, false).unwrap();
    assert!(
        revision_until(&a.node, 2, 10),
        "Máy A phải tự nhận phiên khi B bấm gửi"
    );
    assert_eq!(fs::read(a.data.join("one/a.txt")).unwrap(), b"v2");
}

#[test]
fn leaving_group_clears_receive_root() {
    let (a, b, _) = setup_pair();
    let old_root = b.data.to_string_lossy().to_string();
    assert_eq!(
        b.node.config_snapshot().join_root.as_deref(),
        Some(old_root.as_str())
    );

    b.node.leave_group().unwrap();
    assert!(b.node.config_snapshot().join_root.is_none());

    // Keep the source alive so this verifies only configuration cleanup.
    assert!(a.node.config_snapshot().group.is_some());
}

#[test]
fn journal_does_not_replace_concurrent_local_edit() {
    let a = new_node("A");
    a.node.create_group("Home").unwrap();
    let id = a
        .node
        .add_folder("Work", &a.data.to_string_lossy(), vec![])
        .unwrap();
    write(&a.data, "note.txt", b"original");
    let path = a.data.join("note.txt");
    let (rel, _) = supra_lan_sync::backup::move_to_backup(
        &a.node.paths.backups_dir,
        "session",
        &id,
        "note.txt",
        &path,
    )
    .unwrap();
    let expected = blake3::hash(b"incoming").to_hex().to_string();
    a.node
        .db
        .lock()
        .unwrap()
        .add_journal(
            "session",
            "upsert",
            &id,
            "note.txt",
            Some(&rel),
            &expected,
            true,
            "backup_done",
        )
        .unwrap();
    write(&a.data, "note.txt", b"local");
    assert!(a.node.sync_all(None, false).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"local");
    assert_eq!(a.node.db.lock().unwrap().list_journal().len(), 1);
    write(&a.data, "note.txt", b"incoming");
    a.node.sync_all(None, false).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"original");
    assert!(a.node.db.lock().unwrap().list_journal().is_empty());
}

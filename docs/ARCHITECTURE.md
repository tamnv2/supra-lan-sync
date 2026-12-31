# Kiến trúc — Supra LAN Sync v1.1.0

## Tổng quan

Một tiến trình duy nhất (`SupraLANSync.exe`), một crate Rust gồm thư viện `supra_lan_sync` và binary mỏng:

```
main.rs ──► GUI Win32 (mặc định, Windows)  ──┐
        └──► --headless CLI (mọi nền tảng)  ──┼──► Node (runtime dùng chung)
        └──► --bench (độc lập, không mạng)  ──┘
```

`Node` = `Arc<NodeInner>` gồm:

- `config: RwLock<AppConfig>` — đồng bộ với `%LOCALAPPDATA%\SupraLANSync\config.json`.
- `db: Mutex<Database>` — SQLite (WAL), file `state.db`.
- `paths: AppPaths` — config, identity, group.key, logs, backups, staging, diagnostics.
- `group_key: RwLock<Option<[u8;32]>>` — khóa nhóm trong RAM (nạp từ `group.key` đã bảo vệ DPAPI).
- `peers: Mutex<HashMap<DeviceId, PeerInfo>>` — địa chỉ + lần thấy cuối.
- `status: Mutex<RuntimeStatus>` — tiến trình, lỗi, phiên hiện tại cho UI.
- `events: Mutex<VecDeque<UiEvent>>` — log sự kiện cho UI.
- `tcp_port: AtomicU16` — cổng TCP thực tế (hỗ trợ `0` cho test).
- `stop: AtomicBool`, `syncing: AtomicBool`, `cancel: AtomicBool`.
- `worker_tx: Mutex<Option<Sender<WorkerMsg>>>` — kênh gửi yêu cầu sang worker pool.

## Luồng nền

| Luồng | Vai trò |
| --- | --- |
| TCP accept loop | Nhận kết nối, `server_handshake`, xử lý request/notification |
| UDP discovery loop | Gửi/nhận beacon (mặc định bật, kể cả headless), cập nhật `peers`; không tự phát hành phiên |
| Maintenance loop | Dọn backup, làm mới trạng thái và thăm dò peer định kỳ; không áp dụng phiên |
| Background pull thread | Chạy khi nhận `SessionAvail` hợp lệ từ nguồn đang online hoặc khi người dùng gọi `--pull`; chỉ nhận an toàn, **không** tự động phát hành phiên |
| Worker pool | Xử lý yêu cầu phục vụ file (`SendFile`) theo `max_transfer_tasks` |
| GUI thread | Win32 message loop, timer làm mới UI (không chặn mạng) |

Idle: các luồng ngủ theo sự kiện/`recv_timeout`; không busy-wait.

## Mô hình dữ liệu (SQLite)

| Bảng | Nội dung |
| --- | --- |
| `meta` | Khóa–giá trị: revision hiện tại, group_id, … |
| `folders` | Folder ID → tên, đường dẫn cục bộ, loại trừ (JSON), enabled |
| `local_scan` | Cache quét: kích thước, mtime, ctime, file_id, hash BLAKE3 |
| `manifests` | Ảnh chụp manifest theo revision (entry: folder_id, path, kind, size, mtime, hash) |
| `manifest_meta` | Digest của manifest theo revision |
| `sessions` | Phiên: session_id, group_id, revision, base_revision, source_device, digest, trạng thái, changes JSON, token, coordinator_epoch |
| `session_targets` | Trạng thái từng máy đích cho mỗi phiên |
| `applied_sessions` | Phiên đã áp dụng trên máy này (chống áp dụng trùng) |
| `conflicts` | Xung đột phát hiện: revision, path, folder, lý do, thời điểm |
| `backups` | Bản ghi backup: đường dẫn gốc, file backup, lý do (deleted/replaced), kích thước, thời điểm |
| `journal` | Nhật ký thao tác ghi đĩa để phục hồi sau crash |
| `devices` | Thiết bị trong nhóm: tên, lần thấy cuối, cờ `revoked` |

## Luồng một thư mục và đồng bộ nguồn

Mỗi `Node` chỉ chấp nhận một `Folder` cục bộ. Khi thêm thư mục thứ hai, cấu hình mới bị từ chối. Nếu cơ sở dữ liệu kế thừa đã chứa nhiều thư mục, cả `sync_all()` lẫn ánh xạ thư mục khi `pull` đều dừng với lỗi an toàn; mã không xóa dữ liệu hoặc cấu hình đó.

Máy nguồn chỉ được tạo khi người dùng chủ động bấm **Gửi thay đổi máy này** hoặc dùng `--sync`. Một peer đang online nhận `SessionAvail` hợp lệ sẽ đặt yêu cầu `pull` nền. Worker chỉ tải và áp dụng phiên nguồn, không quét hay phát hành dữ liệu cục bộ của máy nhận. Peer offline lúc thông báo không tự bắt kịp chỉ nhờ quay lại mạng; người dùng dùng **Nhận từ máy khác** hoặc `--pull`.

## Luồng gửi và nhận

```
Người dùng bấm "Gửi thay đổi máy này" (hoặc --sync)
  └─ Node::sync_all()
       1. Chọn/thêm thư mục cục bộ? (đã cấu hình từ trước)
       2. Quét thư mục (cache metadata; full_verify nếu "Kiểm tra toàn bộ")
       3. So sánh manifest cục bộ ↔ manifest revision hiện tại → danh sách thay đổi
       4. Không có thay đổi → trả "up_to_date"
       5. Xin khóa coordinator (cục bộ nếu là coordinator, RPC LockRequest nếu không;
          fallback failover với epoch cao hơn khi coordinator offline)
       6. Tạo phiên mới (session_id, revision+1, base_revision, changes, digest, token)
       7. Ghi manifest + session vào DB, tăng revision
        8. Gửi `SessionAvail` tới các peer đang online (best-effort)
       9. Trả SyncOutcome { status: "published", session }
```

Sau `SessionAvail` hợp lệ, peer đang online gọi `trigger_pull()` → `pull_once()`. Người dùng vẫn có thể chủ động bấm "Nhận từ máy khác" hoặc chạy `--pull`, đặc biệt sau khi peer từng offline:

```
pull_once()
  ├─ Tìm peer có revision > cục bộ (qua kết nối đã xác thực)
  ├─ Xin InfoLite (revision, digest, group_name)
  ├─ Nếu cục bộ chưa có nền tảng của revision đích → baseline_core(target_rev)
  │    └─ Tải toàn bộ file của manifest đích vào staging, kiểm hash, rồi áp dụng
  ├─ Ngược lại → pull_incremental: tải các change (upsert/delete) từ source
  ├─ Kiểm tra xung đột cục bộ (file bị sửa so với manifest nền nhưng phiên nhóm cũng đổi/xóa)
  │    └─ Có xung đột: ghi bảng conflicts, KHÔNG ghi đè, dừng áp dụng phiên đó
  ├─ Áp dụng nguyên tử theo từng file: journal → move bản cũ vào backup → ghi staging→đích
  │    → cập nhật local_scan → xóa journal
  ├─ commit_applied_revision / applied_sessions
  └─ Nếu bỏ qua vì xung đột, người dùng xử lý trong UI/API resolve_conflicts()
```

- Ghi file luôn qua thư mục tạm cùng thư mục đích rồi rename; bản cũ được `move_to_backup`.
- Staging cho tải dở nằm ở `%LOCALAPPDATA%\SupraLANSync\staging\<session>/<folder>/<path>`; resume dựa trên kích thước đã có + `Range`/`FileFetch(offset)`.
- `journal` ghi trước mỗi thao tác thay thế/xóa; khi khởi động `recover_journal()` sửa/hoàn tác trạng thái dở.

## Coordinator, lease và fencing

- Nhóm có `coordinator_id`, `coordinator_epoch`. Máy tạo nhóm là coordinator đầu tiên.
- `try_grant_lock(group_id, base_revision, source_device, lease_ms, epoch)` là giao dịch SQLite tuần tự: chỉ cấp khóa nếu không có khóa hiệu lực khác (hoặc khóa đã hết hạn) và epoch không thấp hơn.
- Trả về `(session_id, revision, token)`; token là fencing token dùng để kiểm tra khi commit.
- Máy không phải coordinator gửi `LockRequest`; coordinator trả `LockGrant`/`LockDeny`.
- Nếu coordinator không phản hồi và peer đủ điều kiện, máy đề xuất epoch cao hơn; các máy khác từ chối epoch cũ → không split-brain.
- Khóa có thời hạn (lease); hết hạn có thể bị thu hồi bởi phiên mới.

## Backup & retention

- Trước khi ghi đè/xóa file đích, bản cũ được chuyển vào `backups/<session>/<folder_id>/<rel_path>` (rename cùng ổ đĩa, fallback copy+xóa).
- Bảng `backups` lưu `backup_rel`, kích thước, thời điểm, lý do.
- Maintenance dọn bản ghi/file quá `backup_days` (mặc định 7) và cắt bớt cũ nhất khi vượt `backup_max_mb` (mặc định 5120 MB = 5 GB).
- `restore_backup(id)` sao chép bản backup về đường dẫn gốc an toàn (bản hiện tại được backup trước khi khôi phục).

## GUI Win32 native

- `gui/mod.rs` dùng `windows-sys` 0.59, không thư viện UI ngoài.
- Cửa sổ chính (`SupraLANSyncMainWnd`): trạng thái, tên nhóm, tiến trình, nút đồng bộ lớn, danh sách thiết bị/thư mục/xung đột, log.
- Hộp thoại biểu mẫu (`prompt_form`, lớp `SupraLANSyncFormWnd`) cho tạo nhóm, tham gia, thêm thư mục, cài đặt, backup, log.
- Tray icon (`Shell_NotifyIconW`) với menu Mở / Đồng bộ / Thoát; đóng cửa sổ thu vào tray nếu bật.
- Single-instance bằng mutex đặt tên `Local\SupraLANSyncSingleInstance`.
- Tự khởi động ghi `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
- Timer UI (~250ms) đọc `status_snapshot`/`list_*`; không gọi mạng trên UI thread.

## Đóng gói

- Release build: `opt-level="s"`, LTO thin, `codegen-units=1`, strip, panic abort.
- Inno Setup (`installer/supra-lan-sync.iss`) cài `SupraLANSync.exe` + docs, shortcut, autostart tùy chọn, firewall rules qua `netsh` (Private/Domain), gỡ cài đặt dừng app và xóa firewall rule nhưng giữ `%LOCALAPPDATA%\SupraLANSync`.

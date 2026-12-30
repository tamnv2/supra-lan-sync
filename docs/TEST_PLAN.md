# Kế hoạch kiểm thử — Supra LAN Sync v1.0.0

## 1. Nguyên tắc

- Fixture nhỏ (vài KB đến vài MB), không upload dữ liệu lớn.
- Test tích hợp chạy nhiều `Node` trong cùng tiến trình trên `127.0.0.1` (cổng TCP/UDP động, tắt discovery), mỗi test dùng thư mục tạm riêng.
- Không phụ thuộc Internet, không cần LAN thật, không cần quyền admin.
- Máy phát triển không build được SQLite bundled → **GitHub Actions Windows runner là môi trường kiểm thử chính thức** (`.github/workflows/ci.yml`).

## 2. Kiểm thử tự động

### 2.1 Unit tests (`cargo test --locked --lib`)

| Module | Nội dung |
| --- | --- |
| `crypto` | Sinh/parse mã nhóm, sai định dạng, dẫn xuất khóa ổn định, AEAD niêm phong/mở, sai khóa/AAD/nonce, X25519 thỏa thuận khóa, bảo vệ/giải bảo vệ bí mật (DPAPI trên Windows) |
| `config` | Mặc định, roundtrip JSON, `PerfMode`, đường dẫn `AppPaths` |
| `util` | `validate_rel_path` (traversal, tuyệt đối, ổ đĩa, NUL, Unicode hợp lệ), `safe_join`, `ensure_no_reparse_ancestors`, glob loại trừ, tính `now_ms` |
| `scan` | Quét file/thư mục rỗng, loại trừ, cache theo metadata, phát hiện sửa/xóa, hash BLAKE3 khớp, tên tiếng Việt |
| `db` | Schema/migration, thêm/sửa thư mục, manifest commit, session commit, `try_grant_lock` (cấp/trùng/hết hạn/epoch), `commit_applied_revision`, conflicts, backups, devices, reset nhóm |
| `backup` | `backup_rel_for` an toàn, `move_to_backup`, khôi phục, xóa backup, chính sách retention |
| `channel` / `protocol` | Mã hóa/giải mã Control/Chunk, từ chối frame quá lớn, sai counter, tampering |
| `model` | `manifest_digest` ổn định theo thứ tự, `GroupCode`, `EntryKind` |
| `logging` | Ghi log có cấu trúc, xoay vòng khi vượt 5 MB, dọn log cũ hơn 7 ngày, không lỗi khi thiếu thư mục |
| `bench` | Chạy thử fixture nhỏ, JSON hợp lệ |

### 2.2 Integration tests (`cargo test --locked --tests`, `tests/integration.rs`)

| # | Test | Kỳ vọng |
| --- | --- | --- |
| I1 | `baseline_then_incremental_sync_two_nodes` | A tạo nhóm + thư mục; phiên 1 (rev 1) baseline tới B; sửa/thêm/xóa → phiên 2 (base_rev 1, đúng số change); B nhận tăng dần; backup file bị ghi đè/xóa tồn tại; không thay đổi → `up_to_date` |
| I2 | `three_nodes_and_late_joiner_baseline` | A, B nhận rev 1; C tham gia muộn nhận baseline rev 1; C phát hành rev 2 → A, B đều nhận |
| I3 | `offline_member_resumes_incrementally_when_back_online` | B ngoại tuyến; A phát hành rev 2, 3; B online lại nhận đủ rev 3, nội dung đúng |
| I4 | `local_conflict_is_detected_never_overwritten_and_can_be_resolved` | B sửa cục bộ file X; A đổi file Y → B phát hiện xung đột, **không ghi đè**, revision B giữ nguyên; `resolve_conflicts(true)` backup bản cục bộ rồi nhận bản nhóm; `restore_backup` khôi phục bản cục bộ |
| I5 | `simultaneous_sync_only_one_wins_and_no_split_brain` | A, B bấm đồng bộ đồng thời → đúng 1 máy phát hành thành công (rev 2); sau đó hai máy hội tụ cùng revision |
| I6 | `wrong_group_code_cannot_connect_or_receive_data` | Máy X sai mã nhóm không nhận dữ liệu, không ghi file, revision 0 |
| I7 | `tampered_manifest_with_path_traversal_is_rejected` | Manifest chứa `../thoat-ra-ngoai.txt` bị từ chối; không file nào được ghi ra ngoài thư mục dữ liệu |
| I8 | `path_validation_and_exclusions_unit_surface` | Kiểm tra bề mặt API `validate_rel_path`/`safe_join` |

Ghi chú: I1–I5 dùng cơ chế chờ có timeout (20–25s) để tránh flaky; các test đồng bộ dữ liệu thật qua TCP loopback và handshake mã hóa đầy đủ.

### 2.3 Build & công cụ

- `cargo fmt --all -- --check`
- `cargo clippy --locked --all-targets -- -D warnings`
- `cargo build --locked` (debug, có GUI Win32)
- `SupraLANSync.exe --version` → `1.0.0`
- `SupraLANSync.exe --bench 8` → hoàn tất, in kết quả đo (không cần mạng)
- `cargo audit` (advisory, không chặn CI)

### 2.4 Release workflow (khi dispatch/tag `v1.0.0`)

- Chạy lại fmt/clippy/`cargo test --locked`.
- `cargo build --release --locked --target x86_64-pc-windows-msvc`.
- Đóng gói Inno Setup 6 → `dist\SupraLANSync_Setup_1.0.0.exe`.
- Smoke test: `SupraLANSync.exe --version`, `--bench 8`.
- Sinh `SHA256SUMS.txt`, `release-manifest.json` (có `signed: false`, commit, run URL).
- Upload artifact + tạo GitHub Release công khai.

## 3. Kiểm thử thủ công / thực địa

Xem [`FIELD_ACCEPTANCE.md`](FIELD_ACCEPTANCE.md). Tóm tắt bắt buộc trên 3 PC cùng LAN:

1. Cài đặt (unsigned, chấp nhận cảnh báo SmartScreen), shortcut, firewall, autostart tùy chọn.
2. Tạo nhóm trên A, tham gia trên B/C (mã nhóm đúng; thử mã sai bị từ chối).
3. Baseline A→B,C; kiểm tra nội dung, thư mục rỗng, file bị loại trừ.
4. Sửa/thêm/xóa trên B → A,C nhận tăng dần.
5. Xung đột: sửa cùng file trên B cục bộ, A phát hành thay đổi → B báo xung đột, không mất dữ liệu; xử lý cả hai hướng; khôi phục backup.
6. Tắt B, A phát hành 2 phiên, bật B → B bắt kịp.
7. Bấm đồng bộ đồng thời A và B → chỉ một phiên mới, không split-brain.
8. Tắt UDP discovery (hoặc mạng chặn broadcast) → thêm IP thủ công vẫn đồng bộ.
9. Kiểm tra tài nguyên idle (CPU ~0%, RAM) và 3 chế độ hiệu năng.
10. Nâng cấp/gỡ cài đặt: cấu hình/backup/dữ liệu đồng bộ còn nguyên; cài lại nhận lại trạng thái.

## 4. Tiêu chí đạt

- Tất cả test tự động xanh trên CI.
- Release đủ 4 artifact + GitHub Release.
- Biên bản thực địa 3 máy có đủ 10 mục, ghi rõ môi trường, phiên bản, hash installer, người thực hiện, ngày giờ. Cho tới khi đó trạng thái là `READY_FOR_FIELD_TEST`.

# Kế hoạch kiểm thử — Supra LAN Sync v1.1.0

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
| `util` | `validate_rel_path` (traversal, tuyệt đối, ổ đĩa, NUL, Unicode hợp lệ, tên thiết bị Windows, component rỗng, dấu chấm/khoảng trắng cuối, UNC), `safe_join`, `ensure_no_reparse_ancestors`, glob loại trừ, tính `now_ms` |
| `scan` | Quét file/thư mục rỗng, loại trừ, cache theo metadata, phát hiện sửa/xóa, hash BLAKE3 khớp, tên tiếng Việt |
| `db` | Schema/migration, thêm/sửa thư mục, manifest commit, session commit, `try_grant_lock` (cấp/trùng/hết hạn/epoch), `commit_applied_revision`, conflicts, backups, devices, reset nhóm |
| `backup` | `backup_rel_for` an toàn, `move_to_backup`, khôi phục, xóa backup, chính sách retention |
| `channel` / `protocol` | Mã hóa/giải mã Control/Chunk, giới hạn chunk 256 KiB khi gửi/nhận, từ chối frame quá lớn, payload rỗng, JSON điều khiển lỗi, header chunk thiếu, loại frame lạ, sai counter, tampering |
| `discovery` | Roundtrip beacon; từ chối protocol sai, cổng TCP bằng 0 và metadata vượt giới hạn |
| `pull` | Dọn staging bị cắt dở trước khi thử lại; thao tác idempotent khi staging không tồn tại |
| `model` | `manifest_digest` ổn định theo thứ tự, `GroupCode`, `EntryKind` |
| `logging` | Ghi log có cấu trúc, xoay vòng khi vượt 5 MB, dọn log cũ hơn 7 ngày, không lỗi khi thiếu thư mục |
| `bench` | Chạy thử fixture nhỏ, JSON hợp lệ |

### 2.2 Integration tests (`cargo test --locked --tests`, `tests/integration.rs`)

| # | Test | Kỳ vọng |
| --- | --- | --- |
| I1 | `baseline_then_incremental_sync_two_nodes` | A tạo nhóm + thư mục; phiên 1 (rev 1) baseline tới B; sửa/thêm/xóa → phiên 2 (base_rev 1, đúng số change); B nhận tăng dần; backup file bị ghi đè/xóa tồn tại; không thay đổi → `up_to_date` |
| I2 | `three_nodes_and_late_joiner_baseline` | A, B nhận rev 1; C tham gia muộn nhận baseline rev 1; C chỉ thành nguồn khi người dùng gửi tường minh rev 2, rồi A/B nhận |
| I3 | `offline_member_resumes_incrementally_when_back_online` | B ngoại tuyến; A phát hành rev 2, 3; B online lại nhận đủ rev 3, nội dung đúng |
| I4 | `local_conflict_is_detected_never_overwritten_and_can_be_resolved` | B sửa cục bộ file X; A đổi file Y → B phát hiện xung đột, **không ghi đè**, revision B giữ nguyên; `resolve_conflicts(true)` backup bản cục bộ rồi nhận bản nhóm; `restore_backup` khôi phục bản cục bộ |
| I5 | `simultaneous_sync_only_one_wins_and_no_split_brain` | A, B bấm đồng bộ đồng thời → đúng 1 máy phát hành thành công (rev 2); sau đó hai máy hội tụ cùng revision |
| I6 | `wrong_group_code_cannot_connect_or_receive_data` | Máy X sai mã nhóm không nhận dữ liệu, không ghi file, revision 0 |
| I7 | `tampered_manifest_with_path_traversal_is_rejected` | Manifest chứa `../thoat-ra-ngoai.txt` bị từ chối; không file nào được ghi ra ngoài thư mục dữ liệu |
| I8 | `path_validation_and_exclusions_unit_surface` | Kiểm tra bề mặt API `validate_rel_path`/`safe_join` |
| I9 | `journal_does_not_replace_concurrent_local_edit` | Journal không thay thế chỉnh sửa cục bộ xảy ra đồng thời |
| I10 | `preserved_time_does_not_hide_changed_contents` | Nội dung thay đổi vẫn được phát hiện dù thời gian giữ nguyên |
| I11 | `group_name_and_git_lock_guard` | Tên nhóm và khóa Git không hợp lệ làm phiên dừng an toàn |
| I12 | `baseline_keeps_existing_local_file` | Baseline không ghi đè file cục bộ đã tồn tại |
| I13 | `source_push_arrives_automatically_and_second_root_is_rejected` | A gửi tường minh → B đang online tự nhận revision và nội dung đúng; thêm root thứ hai bị từ chối, vẫn chỉ một thư mục; B chỉ trở thành nguồn sau lệnh gửi tường minh của B |

Ghi chú: I1–I5 và I13 dùng cơ chế chờ có timeout (20–25s) để tránh flaky; các test đồng bộ dữ liệu thật qua TCP loopback và handshake mã hóa đầy đủ. Các test tự động không thay thế nghiệm thu LAN thực địa.

### 2.3 Build & công cụ

- `cargo fmt --all -- --check`
- `cargo clippy --locked --all-targets -- -D warnings`
- `cargo build --locked` (debug, có GUI Win32)
- `SupraLANSync.exe --version` → `1.1.0`
- `SupraLANSync.exe --bench 8` → hoàn tất, in kết quả đo (không cần mạng)
- `cargo audit` (advisory; job audit của CI và bước release **chặn** khi không tải/đọc được cơ sở dữ liệu hoặc phát hiện cảnh báo)

### 2.4 Bằng chứng kiểm tra cục bộ hiện có

- Windows local (2027-01-01): `cargo test --locked --lib` — 33 passed; `cargo test --locked --tests` — 33 unit và 13 integration passed.
- Artifact lịch sử v1.0.4: `dist\SupraLANSync.exe --bench 8` hoàn tất; `--version` in `Supra LAN Sync 1.0.4`. Các artifact này chỉ là bản local, chưa chứng minh CI hay GitHub Release v1.1.0.

### 2.5 Release workflow (khi dispatch/tag `v1.1.0`)

- Chạy lại fmt/clippy/`cargo test --locked`.
- `cargo build --release --locked --target x86_64-pc-windows-msvc`.
- Đóng gói Inno Setup 6 → `dist\SupraLANSync_Setup_1.1.0.exe`.
- Smoke test: `SupraLANSync.exe --version`, `--bench 8`.
- Sinh `SHA256SUMS.txt`, `release-manifest.json` (có `signed: false`, commit, run URL).
- Workflow sẽ upload artifact và tạo GitHub Release công khai sau khi được dispatch/tag; tài liệu này chưa xác nhận workflow đã chạy thành công hay Release đã tồn tại.

## 3. Kiểm thử thủ công / thực địa

Xem [`FIELD_ACCEPTANCE.md`](FIELD_ACCEPTANCE.md). Tóm tắt bắt buộc trên 3 PC cùng LAN:

1. Cài đặt (unsigned, chấp nhận cảnh báo SmartScreen), shortcut, firewall, autostart tùy chọn.
2. Tạo nhóm trên A, tham gia trên B/C (mã nhóm đúng; thử mã sai bị từ chối).
3. A gửi tường minh → B,C đang online tự nhận an toàn; kiểm tra nội dung, thư mục rỗng, file bị loại trừ.
4. Sửa/thêm/xóa trên B → chỉ sau khi người dùng B gửi tường minh thì A,C mới nhận tăng dần; B không tự phát hành sau một lần nhận.
5. Xung đột: sửa cùng file trên B cục bộ, A phát hành thay đổi → B báo xung đột, không mất dữ liệu; xử lý cả hai hướng; khôi phục backup.
6. Tắt B, A phát hành 2 phiên, bật B → người dùng B bấm nhận/`--pull`, rồi B bắt kịp.
7. Bấm đồng bộ đồng thời A và B → chỉ một phiên mới, không split-brain.
8. Tắt UDP discovery (hoặc mạng chặn broadcast) → thêm IP thủ công vẫn đồng bộ.
9. Kiểm tra tài nguyên idle (CPU ~0%, RAM) và 3 chế độ hiệu năng.
10. Nâng cấp/gỡ cài đặt: cấu hình/backup/dữ liệu đồng bộ còn nguyên; cài lại nhận lại trạng thái.

## 4. Tiêu chí đạt

- Tất cả test tự động xanh trên CI.
- Release đủ 4 artifact + GitHub Release.
- Biên bản thực địa 3 máy có đủ 10 mục, ghi rõ môi trường, phiên bản, hash installer, người thực hiện, ngày giờ. Cho tới khi đó trạng thái là `READY_FOR_FIELD_TEST`.

# AGENTS.md — Hướng dẫn cho cộng tác viên & agent

Repo: `tamnv2/supra-lan-sync` · Ứng dụng: **Supra LAN Sync v1.0.3** (Rust, Windows 10/11 x64, Win32 native).

## Nguyên tắc bất di bất dịch

1. **Đồng bộ thủ công**. Không thêm auto-sync, scheduler, watcher tự động phát hành phiên, hay auto git. Người dùng chỉ đồng bộ khi bấm nút **“ĐỒNG BỘ TẤT CẢ MÁY”** (hoặc `--sync` / `--pull` tường minh).
2. **Không tự chạy git mutation** (reset/clean/pull/push/commit) trong ứng dụng. Việc kiểm tra khóa/worktree/submodule/LFS nếu có chỉ ở mức cảnh báo/đọc.
3. **Không cloud, VPS, AI API, telemetry**. Ứng dụng phải hoạt động khi Internet hỏng (LAN thuần).
4. **Không ghi đè dữ liệu cục bộ chưa đồng bộ**. Mọi thay thế/xóa phải kiểm tra xung đột trước; bản cũ phải vào backup trước khi bị thay thế.
5. **Không xóa dữ liệu người dùng** khi nâng cấp/gỡ cài đặt/rời nhóm. `%LOCALAPPDATA%\SupraLANSync` (config, DB, backup, log) được giữ nguyên khi uninstall.
6. **Không phá vỡ giao thức v1** (`docs/PROTOCOL.md`) nếu không tăng `PROTOCOL_VERSION` và cập nhật tài liệu.
7. **Không log bí mật**: mã nhóm, khóa nhóm, khóa riêng, nội dung file không bao giờ vào log.
8. **Giới hạn tài nguyên**: buffer có hạn, frame ≤ `MAX_FRAME_LEN` (1 MiB + 64 KiB), chunk 256 KiB, log xoay 5 MB/7 ngày, backup mặc định 7 ngày/5 GB.
9. **Không tuyên bố PASS thực địa khi chưa có bằng chứng**. Trạng thái chuẩn hiện tại: `READY_FOR_FIELD_TEST`.
10. **Không ký số giả**. Bộ cài là unsigned; mọi tài liệu phải nói rõ.

## Quy ước mã nguồn

- Rust stable, edition theo `Cargo.toml`; ghim toolchain `1.100.1` trong CI. Giữ `Cargo.lock` và dùng `--locked`.
- `src/lib.rs` chứa toàn bộ module; `src/gui` chỉ biên dịch trên Windows (`#[cfg(windows)]`).
- Mã định danh, tên hàm/biến dùng tiếng Anh; log/chú thích/chuỗi UI có thể tiếng Việt. Nguồn phải là **UTF-8 không BOM** (đừng ghi file bằng PowerShell mặc định ANSI).
- Định dạng bằng `cargo fmt --all`. Clippy phải sạch với `-D warnings` (một số lint phong cách được allow ở đầu `src/lib.rs`).
- Giữ mọi đường dẫn IPC/file đi qua `util::validate_rel_path`, `util::safe_join`, `util::ensure_no_reparse_ancestors`.
- Thêm test cho mọi thay đổi hành vi (unit trong module hoặc `tests/integration.rs`).

## Kiểm tra trước khi push

CI là nơi biên dịch chính (máy người dùng có thể không build được `libsqlite3-sys` bundled). Trước khi push:

```powershell
cargo fmt --all
git add -A
git commit -m "<type>: <mô tả>"
git push
gh run watch
```

Workflow CI (`.github/workflows/ci.yml`): `fmt --check`, `clippy -D warnings`, `cargo test --locked`, build debug, chạy `--bench 8`, kiểm tra an toàn phụ thuộc (advisory). Release (`.github/workflows/release.yml`): chỉ `workflow_dispatch` hoặc tag `v1.0.3`; chạy lại fmt/clippy/test, build release, đóng gói Inno Setup, tạo SHA-256 + manifest, tạo GitHub Release.

## Cấu trúc thư mục

| Đường dẫn | Vai trò |
| --- | --- |
| `src/model.rs` | Kiểu dữ liệu chung, hằng số giao thức |
| `src/config.rs` | `AppConfig`, `Settings`, `PerfMode`, đường dẫn dữ liệu |
| `src/crypto.rs` | GroupCode, Argon2id, X25519, AEAD, DPAPI |
| `src/channel.rs` | Bắt tay + kênh TCP mã hóa |
| `src/protocol.rs` | `Control`, `Frame`, mã hóa/giải mã payload |
| `src/discovery.rs` | UDP broadcast beacon |
| `src/db.rs` | Schema + truy vấn SQLite |
| `src/scan.rs` | Quét thư mục, loại trừ, băm BLAKE3 |
| `src/backup.rs` | Kho backup, khôi phục |
| `src/sync.rs` | Nhóm, thư mục, phiên, khóa coordinator, phục vụ file |
| `src/pull.rs` | Nhận phiên, baseline, áp dụng, journal, xung đột |
| `src/node.rs` | Runtime node, server TCP, vòng nền |
| `src/bench.rs` | `--bench` độc lập |
| `src/gui/mod.rs` | GUI Win32 native + tray |
| `src/main.rs` | CLI, `--headless`, `--bench` |
| `tests/integration.rs` | Kiểm thử tích hợp nhiều node |
| `installer/` | Kịch bản Inno Setup |
| `docs/` | Tài liệu bắt buộc |

## Giới hạn đã biết (đừng “làm mờ” chúng)

Xem đầy đủ ở [`docs/PROJECT_STATUS.md`](docs/PROJECT_STATUS.md). Tóm tắt: chưa ký số; chưa có kiểm tra cập nhật trong app; chưa có USN Journal; không delta/chunk-diff; chưa có UI thu hồi thiết bị/xoay mã; chưa nghiệm thu thực địa.

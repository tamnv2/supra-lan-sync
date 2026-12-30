# Supra LAN Sync v1.0.0

Đồng bộ dữ liệu **ngang hàng trong mạng LAN** cho Windows 10/11 x64 — ứng dụng desktop gốc (Rust + Win32 native, không WebView/Electron), chỉ đồng bộ khi người dùng bấm nút, không cloud, không VPS, không cần Internet.

> **Trạng thái phát hành: `READY_FOR_FIELD_TEST`** — đã build/test tự động trên GitHub Actions (Windows runner), **chưa** nghiệm thu thực địa trên 3 máy LAN. Bộ cài **chưa ký số (unsigned)** — Windows SmartScreen có thể cảnh báo "Unknown publisher". Xem [`docs/PROJECT_STATUS.md`](docs/PROJECT_STATUS.md).

## Tính năng chính

- **Đồng bộ thủ công**: nút lớn **“ĐỒNG BỘ TẤT CẢ MÁY”**; bất kỳ thành viên nào cũng có thể phát hành phiên mới, mọi máy khác tự nhận. Không tự động đồng bộ, không tự chạy git.
- **Mã nhóm mật độ cao** (`SLS1-<group_id>-<secret>`), khóa dẫn xuất bằng **Argon2id**; bí mật không bao giờ phát tán dạng rõ.
- **Kênh mã hóa**: bắt tay **X25519 + xác thực khóa nhóm**, mã hóa **ChaCha20-Poly1305** theo từng frame, chống phát lại bằng bộ đếm + AAD.
- **Toàn vẹn BLAKE3** cho từng file, manifest và manifest digest.
- **Mạng LAN**: UDP broadcast discovery (cổng 47811) + nhập IP thủ công; TCP 47812. Hoạt động khi Internet hỏng.
- **Mô hình phiên bản**: revision tăng đơn điệu, `Session ID`, `Group ID`, `Source Device`, `Base/New Revision`, `manifest digest`, trạng thái từng máy đích; **baseline toàn bộ** cho máy mới, **tăng dần (incremental)** cho phiên sau.
- **Điều phối viên (coordinator) + fencing token/epoch**: chỉ một máy được phát hành tại một thời điểm; failover khi coordinator offline; không split-brain.
- **Ngoại tuyến & resume**: phiên được kéo lại khi máy online; tải file dở dang được tiếp tục (staging + hash kiểm tra).
- **Không ghi đè dữ liệu cục bộ chưa đồng bộ**: phát hiện xung đột, hiển thị và để người dùng chọn (giữ bản cục bộ hoặc nhận bản nhóm; bản bị thay thế luôn được backup trước).
- **Backup & khôi phục**: mặc định giữ **7 ngày / 5 GB**, có thể khôi phục từng file; chính sách lưu trữ tự dọn.
- **An toàn đường dẫn**: chặn traversal, absolute path, symlink/junction, ghi vào thư mục hệ thống/hồ sơ người dùng; hỗ trợ loại trừ theo glob.
- **Hiệu năng**: idle ~0% CPU (sự kiện + poll thưa), RAM thấp, truyền theo luồng với buffer có giới hạn (mặc định 256 KiB/khối), 3 chế độ **Tiết kiệm / Cân bằng / Tối đa**.
- **Tray icon**, single-instance, tự khởi động cùng Windows (tùy chọn), không cần quyền admin để chạy.
- **Log có cấu trúc**, xoay vòng theo kích thước (5 MB), tự xóa sau 7 ngày, không ghi bí mật.
- **Bảo mật**: DPAPI bảo vệ `identity.bin` và `group.key`; giới hạn kích thước frame; timeout; rate limit; thu hồi thiết bị ở tầng xác thực.

## Cài đặt & chạy

Tải từ [GitHub Releases](https://github.com/tamnv2/supra-lan-sync/releases):

| Tệp | Mô tả |
| --- | --- |
| `SupraLANSync_Setup_1.0.0.exe` | Bộ cài Inno Setup (khuyên dùng), **unsigned** |
| `SupraLANSync.exe` | Bản chạy trực tiếp (portable) |
| `SHA256SUMS.txt` | Mã băm SHA-256 để kiểm tra trước khi chạy |
| `release-manifest.json` | Manifest phát hành (phiên bản, commit, hash, ghi chú unsigned) |

Kiểm tra hash (PowerShell):

```powershell
Get-FileHash .\SupraLANSync_Setup_1.0.0.exe -Algorithm SHA256
# So sánh với SHA256SUMS.txt
```

Bộ cài cho phép chọn: shortcut Desktop/Start Menu, tự khởi động cùng Windows, mở firewall (TCP 47812 / UDP 47811 trên mạng Private/Domain). Cấu hình, nhóm, chỉ mục SQLite, backup và log nằm tại `%LOCALAPPDATA%\SupraLANSync`; **gỡ cài đặt không xóa dữ liệu đã đồng bộ** và không xóa thư mục trạng thái này.

## Sử dụng nhanh (3 máy)

1. Máy A: mở **Supra LAN Sync** → **Tạo nhóm** → nhập tên nhóm → sao chép **mã nhóm** (chỉ hiện một lần, chia sẻ kênh an toàn).
2. Máy A: **Thêm thư mục** → chọn thư mục cần chia sẻ (có thể thêm loại trừ như `*.tmp`, `.git`).
3. Máy B, C: **Tham gia nhóm** → dán mã nhóm → chọn thư mục đích (mặc định `Documents\SupraLANSync`). Máy A có thể cần thêm IP thủ công nếu UDP broadcast bị chặn.
4. Máy A bấm **ĐỒNG BỘ TẤT CẢ MÁY** → B, C nhận bản đầy đủ (baseline).
5. Sửa/thêm/xóa file trên bất kỳ máy nào → bấm lại nút đồng bộ → các máy còn lại nhận thay đổi tăng dần.

Nếu GUI bị chặn bởi chính sách máy, dùng chế độ dòng lệnh (xem `--help`):

```powershell
SupraLANSync --headless --name May-A --create-group "Nhom Van Phong" --add-folder "Docs=D:\Share" --sync --seconds 60
SupraLANSync --headless --name May-B --join "SLS1-..." --root "C:\Users\B\Sync" --peer 192.168.1.10 --wait-rev 1 --timeout 60
SupraLANSync --headless --status
SupraLANSync --bench 16
```

## Build từ mã nguồn

Yêu cầu: Windows 10/11 x64, Rust stable (ghim `1.100.1` trong CI), **Visual Studio Build Tools** có MSVC + Windows SDK (cần cho `libsqlite3-sys` bundled), Inno Setup 6 (chỉ khi đóng gói).

```powershell
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```

CI (`.github/workflows/ci.yml`) chạy tự động khi push/PR/lệnh tay. Release (`.github/workflows/release.yml`) chỉ chạy khi `workflow_dispatch` hoặc tag `v1.0.0`, tạo EXE + installer + SHA-256 + manifest + GitHub Release.

> **Lưu ý:** không chạy build release nặng trên máy người dùng; mọi biên dịch/đóng gói thực hiện trên GitHub Actions runner `windows-latest`.

## Tài liệu

- [`docs/SPEC_V1_LOCKED.md`](docs/SPEC_V1_LOCKED.md) — đặc tả v1.0.0 đã khóa
- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) — kiến trúc, module, luồng dữ liệu
- [`docs/PROTOCOL.md`](docs/PROTOCOL.md) — giao thức mạng, khung tin, handshake
- [`docs/SECURITY.md`](docs/SECURITY.md) — mô hình mối đe dọa, mật mã, lưu trữ bí mật
- [`docs/TEST_PLAN.md`](docs/TEST_PLAN.md) — kế hoạch kiểm thử tự động & thủ công
- [`docs/FIELD_ACCEPTANCE.md`](docs/FIELD_ACCEPTANCE.md) — kịch bản nghiệm thu thực địa 3 máy
- [`docs/PROJECT_STATUS.md`](docs/PROJECT_STATUS.md) — trạng thái thực tế, giới hạn đã biết, việc cần làm
- [`AGENTS.md`](AGENTS.md) — quy ước cho cộng tác viên/agent
- [`CHANGELOG.md`](CHANGELOG.md)

## Giấy phép

Mã nguồn công khai trong repo này. Xem `LICENSE` nếu có; nếu chưa có, liên hệ chủ repo trước khi tái sử dụng.

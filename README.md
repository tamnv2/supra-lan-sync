# Supra LAN Sync v1.1.1

Đồng bộ dữ liệu **ngang hàng trong mạng LAN** cho Windows 10/11 x64 — ứng dụng desktop gốc (Rust + Win32 native, không WebView/Electron). Phiên mới chỉ được phát hành khi người dùng bấm gửi; không cloud, không VPS, không cần Internet.

> **Trạng thái: `READY_FOR_FIELD_TEST`** — bản v1.1.1 bổ sung quét nhóm LAN cùng phiên bản nhưng chưa thay thế nghiệm thu thực địa trên 3 máy LAN. Bộ cài **chưa ký số (unsigned)** — Windows SmartScreen có thể cảnh báo "Unknown publisher". Xem [`docs/PROJECT_STATUS.md`](docs/PROJECT_STATUS.md).

## Mô hình v1.1.1: quét nhóm LAN, một thư mục và gửi có chủ đích

Mỗi máy trong nhóm có **đúng một thư mục cục bộ**. Máy nguồn bấm **GỬI THAY ĐỔI MÁY NÀY** (hoặc `--sync`) mới phát hành phiên. Các máy đích đang online nhận thông báo rồi tự tải và áp dụng phiên một cách an toàn; việc nhận này **không** phát hành ngược các chỉnh sửa cục bộ của chúng. Máy offline tại lúc gửi phải được người dùng chủ động bấm **NHẬN TỪ MÁY KHÁC** hoặc chạy `--pull` sau khi online.

Cấu hình cũ có nhiều thư mục bị chặn cả khi gửi lẫn khi nhận. Ứng dụng giữ nguyên dữ liệu và cấu hình, không tự xóa thư mục nào; người dùng phải chuyển cấu hình về một thư mục trước. Nếu dữ liệu cục bộ khác manifest nền, ứng dụng chặn áp dụng phiên, ghi xung đột và không ghi đè dữ liệu cục bộ.

## Tính năng chính

- **Một thư mục cục bộ trên mỗi máy**: cấu hình mới từ chối thêm thư mục thứ hai; cấu hình nhiều thư mục kế thừa bị dừng an toàn khi gửi/nhận, không xóa dữ liệu.
- **Gửi tường minh, nhận tự động có giới hạn**: **“GỬI THAY ĐỔI MÁY NÀY”** chỉ phát hành thay đổi của máy đang bấm. Peer đang online tự nhận phiên nguồn đã phát hành; peer nhận không tự phát hành hay đồng bộ ngược. Máy offline cần thao tác nhận tường minh sau khi trở lại.
- **Mã nhóm 4 chữ số**: dễ nhập trên mạng LAN cá nhân; các máy trong cùng nhóm dùng chung PIN để bắt tay mã hóa. Mã `SLS1-...` cũ vẫn được đọc để tương thích.
- **Kênh mã hóa**: bắt tay **X25519 + xác thực khóa nhóm**, mã hóa **ChaCha20-Poly1305** theo từng frame, chống phát lại bằng bộ đếm + AAD.
- **Toàn vẹn BLAKE3** cho từng file, manifest và manifest digest.
- **Mạng LAN**: UDP broadcast discovery mặc định (kể cả `--headless`, cổng 47811) + nhập IP thủ công bằng `--peer`; TCP 47812. Hoạt động khi Internet hỏng.
- **Mô hình phiên bản**: revision tăng đơn điệu, `Session ID`, `Group ID`, `Source Device`, `Base/New Revision`, `manifest digest`, trạng thái từng máy đích; **baseline toàn bộ** cho máy mới, **tăng dần (incremental)** cho phiên sau.
- **Điều phối viên (coordinator) + fencing token/epoch**: chỉ một máy được phát hành tại một thời điểm; máy điều phối phải trực tuyến khi phát hành phiên mới.
- **Ngoại tuyến & resume**: phiên được kéo lại khi máy online; tải file dở dang được tiếp tục (staging + hash kiểm tra).
- **Không ghi đè dữ liệu cục bộ chưa đồng bộ**: phát hiện xung đột, hiển thị và để người dùng chọn (giữ bản cục bộ hoặc nhận bản nhóm; bản bị thay thế luôn được backup trước).
- **Backup & khôi phục**: mặc định giữ **7 ngày / 5 GB**, có thể khôi phục từng file; chính sách lưu trữ tự dọn.
- **An toàn đường dẫn**: chặn traversal, absolute path, symlink/junction, ghi vào thư mục hệ thống/hồ sơ người dùng; hỗ trợ loại trừ theo glob.
- **Hiệu năng**: truyền theo luồng với buffer có giới hạn (mặc định 256 KiB/khối), 3 chế độ **Tiết kiệm / Cân bằng / Tối đa**.
- **Tray icon**, single-instance, tự khởi động cùng Windows (tùy chọn), không cần quyền admin để chạy.
- **Log có cấu trúc**, xoay vòng theo kích thước (5 MB), tự xóa sau 7 ngày, không ghi bí mật.
- **Bảo mật**: DPAPI bảo vệ `identity.bin` và `group.key`; giới hạn kích thước frame; timeout; rate limit; thu hồi thiết bị ở tầng xác thực.

## Cài đặt & chạy bản phát hành đã công bố

Tải từ [GitHub Releases](https://github.com/tamnv2/supra-lan-sync/releases):

| Tệp | Mô tả |
| --- | --- |
| `SupraLANSync_Setup_1.1.1.exe` | Bộ cài Inno Setup (khuyên dùng), **unsigned** |
| `SupraLANSync.exe` | Bản chạy trực tiếp (portable) |
| `SHA256SUMS.txt` | Mã băm SHA-256 để kiểm tra trước khi chạy |
| `release-manifest.json` | Manifest phát hành (phiên bản, commit, hash, ghi chú unsigned) |

Kiểm tra hash (PowerShell):

```powershell
Get-FileHash .\SupraLANSync_Setup_1.1.1.exe -Algorithm SHA256
# So sánh với SHA256SUMS.txt
```

Bộ cài cho phép chọn: shortcut Desktop/Start Menu, tự khởi động cùng Windows, mở firewall (TCP 47812 / UDP 47811 trên mạng Private, LocalSubnet). Cấu hình, nhóm, chỉ mục SQLite, backup và log nằm tại `%LOCALAPPDATA%\SupraLANSync`; **gỡ cài đặt không xóa dữ liệu đã đồng bộ** và không xóa thư mục trạng thái này.

## Sử dụng nhanh (3 máy)

1. Máy A: mở **Supra LAN Sync** → **Tạo nhóm** → ghi lại **PIN 4 chữ số** hiển thị.
2. Máy A: **Thư mục đồng bộ** → chọn thư mục nguồn duy nhất. Máy B, C mỗi máy chọn một thư mục đích cục bộ duy nhất khi tham gia.
3. Máy B, C: **Tham gia nhóm** → chọn ID/PIN đang được quét trong LAN → chọn thư mục đích. Chỉ beacon từ đúng phiên bản mới được hiển thị; nếu broadcast bị chặn, nhập IP của peer thủ công.
4. Khi B và C đang online, A bấm **GỬI THAY ĐỔI MÁY NÀY**. B và C tự nhận phiên A sau thông báo nguồn, với kiểm tra hash, staging, backup và xung đột.
5. Việc nhận không làm B/C tự phát hành file của chúng. Chỉ khi người dùng bấm gửi trên B hoặc C thì máy đó mới trở thành nguồn. Máy nào offline lúc A gửi cần bấm **NHẬN TỪ MÁY KHÁC** hoặc chạy `--pull` khi online.

Nếu GUI bị chặn bởi chính sách máy, dùng chế độ dòng lệnh (xem `--help`):

```powershell
SupraLANSync --headless --name May-A --create-group "Nhom Van Phong" --add-folder "Docs=D:\Share" --peer 192.168.1.11 --seconds 60
SupraLANSync --headless --name May-B --join "0427" --root "C:\Users\B\Sync" --peer 192.168.1.10 --wait-rev 1 --timeout 60
SupraLANSync --headless --sync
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

CI (`.github/workflows/ci.yml`) chạy tự động khi push/PR/lệnh tay. Bản v1.1.0 đã được phát hành; xem hash và trạng thái nghiệm thu thực địa trong [`docs/PROJECT_STATUS.md`](docs/PROJECT_STATUS.md).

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

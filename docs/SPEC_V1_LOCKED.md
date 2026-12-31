# Đặc tả lịch sử v1.0.0 — ĐÃ KHÓA

Trạng thái: `LOCKED_v1.0.0` · Ngày khóa: 2026-12-30 · Sản phẩm: **Supra LAN Sync 1.0.0** (Windows 10/11 x64).

## 1. Mục tiêu

Ứng dụng desktop giúp các máy trong cùng mạng LAN đồng bộ dữ liệu thư mục ngang hàng, thủ công, an toàn, hoạt động không cần Internet/cloud/VPS, không cần quyền admin, tài nguyên thấp.

## 2. Phạm vi bắt buộc (v1.0.0)

| # | Yêu cầu | Trạng thái |
| --- | --- | --- |
| R1 | Nút đồng bộ thủ công “ĐỒNG BỘ TẤT CẢ MÁY”; mọi máy khác nhận; không auto/scheduled sync; không tự git | Đạt |
| R2 | Mọi thành viên hợp lệ đều có thể phát hành phiên | Đạt |
| R3 | Máy mới nhận baseline đầy đủ; phiên sau tăng dần | Đạt |
| R4 | Rust stable, GUI Win32 native, không WebView/Electron | Đạt |
| R5 | SQLite + config lưu cục bộ | Đạt |
| R6 | TCP LAN mã hóa + xác thực bằng mật mã chuẩn (X25519, ChaCha20-Poly1305, Argon2id) | Đạt |
| R7 | Toàn vẹn BLAKE3 (file, manifest, manifest digest) | Đạt |
| R8 | UDP broadcast discovery + nhập IP thủ công; chạy khi Internet hỏng | Đạt |
| R9 | Mã nhóm entropy cao; không phát tán bí mật dạng rõ | Đạt |
| R10 | Quản lý thiết bị; ánh xạ thư mục theo Folder ID; loại trừ glob | Đạt (UI thu hồi thiết bị: chưa) |
| R11 | Chống traversal/symlink escape; không ghi thư mục hệ thống | Đạt |
| R12 | Phiên có Session ID, Group ID, Source Device, Base/New Revision, manifest digest, trạng thái đích | Đạt |
| R13 | Coordinator + fencing token/lease, failover, chống split-brain | Đạt |
| R14 | Resume khi offline; không ghi đè dữ liệu cục bộ chưa đồng bộ; xung đột được hiển thị | Đạt |
| R15 | Backup mặc định 7 ngày / 5 GB, khôi phục, chính sách lưu trữ | Đạt |
| R16 | An toàn repo git: không auto reset/clean/pull/push; kiểm tra lock/worktree/submodule/LFS | **Một phần** — app không chạm git; chưa có màn kiểm tra git chuyên biệt |
| R17 | Hiệu năng: idle ~0% CPU, RAM thấp, streaming, buffer hữu hạn, 3 chế độ Saver/Balanced/Max | Đạt (đo thực địa: chờ) |
| R18 | Tray icon, single-instance, tự khởi động, không cần admin | Đạt |
| R19 | Log có cấu trúc, xoay vòng, dọn sau 7 ngày, không ghi bí mật | Đạt |
| R20 | Gia cố bảo mật: chống replay, frame lỗi, giới hạn kích thước, timeout, rate limit, DPAPI | Đạt |
| R21 | CI trên PR/dispatch; Release chỉ dispatch/tag `v1.0.0`; Windows runner; Rust ghim; `Cargo.lock`; `--locked`; cache có giới hạn; Inno Setup; SHA-256; manifest; GitHub Release; ghi chú unsigned | Đạt |
| R22 | Bộ cài: cài/nâng cấp/gỡ, shortcut, tùy chọn autostart, firewall, giữ config/state/backup khi nâng cấp, không xóa dữ liệu đồng bộ khi gỡ | Đạt |
| R23 | Kiểm tra cập nhật thủ công từ GitHub Releases công khai (không token hardcode) | **Chưa triển khai trong v1.0.0** (dự kiến v1.1) |
| R24 | Kiểm thử bắt buộc + `--bench` độc lập; fixture nhỏ | Đạt (xem `docs/TEST_PLAN.md`) |
| R25 | Tài liệu bắt buộc | Đạt |

## 3. Ngoài phạm vi v1.0.0

Đồng bộ xuyên Internet/VPN tự động, phiên bản di động, chữ ký số trả phí, delta/chunk-diff, USN Journal, chống hai máy trùng Device ID do sao chép thư mục dữ liệu, xoay mã nhóm qua UI.

## 4. Ràng buộc phi chức năng

- Windows 10/11 x64, không yêu cầu admin khi chạy (chỉ cài đặt/firewall cần admin).
- Idle CPU gần 0%, RAM mục tiêu 10–30 MB (đo bằng Task Manager trong nghiệm thu).
- Không phụ thuộc dịch vụ ngoài khi đồng bộ.
- Mọi thay đổi giao thức phải nâng `PROTOCOL_VERSION`.

## 5. Tiêu chí hoàn thành phát hành

1. CI xanh (`fmt`, `clippy -D warnings`, unit + integration tests, build, bench).
2. Release tạo đủ `SupraLANSync_Setup_1.0.0.exe`, `SupraLANSync.exe`, `SHA256SUMS.txt`, `release-manifest.json`, GitHub Release.
3. Tài liệu phản ánh đúng mã nguồn và giới hạn.
4. Nghiệm thu thực địa 3 máy theo `docs/FIELD_ACCEPTANCE.md` — **chưa thực hiện**; trạng thái phát hành là `READY_FOR_FIELD_TEST`.

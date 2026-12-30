# Changelog

Định dạng theo [Keep a Changelog](https://keepachangelog.com/vi/1.1.0/), phiên bản theo [SemVer](https://semver.org/lang/vi/).

## [1.0.0] — 2026-12-30

### Thêm mới

- Lõi đồng bộ LAN ngang hàng bằng Rust (thư viện `supra_lan_sync` + binary `SupraLANSync`), Windows 10/11 x64.
- Mã nhóm `SLS1-...` mật độ cao, Argon2id KDF, kênh mã hóa X25519 + ChaCha20-Poly1305, bảo vệ bí mật bằng DPAPI.
- SQLite lưu manifest, phiên bản, phiên, thiết bị, khóa điều phối, journal, xung đột, backup.
- Quét thư mục với loại trừ glob, băm BLAKE3 có cache theo metadata.
- Đồng bộ thủ công: tạo nhóm, tham gia, ánh xạ thư mục theo Folder ID, phát hành phiên mới, baseline cho máy mới, incremental cho phiên sau, resume khi tải dở.
- Điều phối viên với lease + fencing epoch, failover, chống split-brain.
- Phát hiện xung đột, không ghi đè dữ liệu cục bộ chưa đồng bộ; xử lý xung đột có backup.
- Kho backup mặc định 7 ngày / 5 GB, khôi phục file, dọn theo chính sách.
- Phục hồi sau crash bằng journal + staging.
- Giao diện Win32 native (cửa sổ chính, hộp thoại biểu mẫu, tray icon, single-instance, tự khởi động).
- Chế độ dòng lệnh `--headless`, `--bench`, `--version`, `--help`.
- Log có cấu trúc, xoay vòng 5 MB, lưu 7 ngày.
- 3 chế độ hiệu năng: Tiết kiệm / Cân bằng / Tối đa.
- Bộ cài Inno Setup (unsigned) + workflow CI và Release trên GitHub Actions.

### Giới hạn đã biết

- Bộ cài chưa ký số (SmartScreen sẽ cảnh báo).
- Chưa có kiểm tra cập nhật tự động/thủ công từ GitHub Releases trong ứng dụng (dự kiến v1.1).
- Không có USN Journal: phát hiện thay đổi dựa trên metadata + cache file-id; có “Kiểm tra toàn bộ” thủ công.
- Không có delta/chunk-diff cho file lớn: file thay đổi được truyền lại toàn bộ theo luồng.
- Chưa có giao diện thu hồi thiết bị/xoay mã nhóm (hàm DB đã có, cờ thu hồi được kiểm tra khi bắt tay/khóa).
- Chưa nghiệm thu thực địa 3 máy LAN (trạng thái `READY_FOR_FIELD_TEST`).

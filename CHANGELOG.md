# Changelog

## 1.1.1 • Phát hiện nhóm LAN và danh sách máy online

- Máy tạo nhóm phát beacon công khai trong LAN; máy chưa tham gia chỉ hiển thị beacon cùng phiên bản.
- Máy tham gia nhóm tự ghi nhận peer cùng nhóm, hiển thị cả máy hiện tại, và giữ endpoint phát hiện để hoàn tất join không cần nhập IP thủ công.
- Sửa profile thiếu `device_id` và xóa đường dẫn nhận cũ khi rời/tham gia nhóm mới.

## 1.1.0 • Một thư mục, nguồn gửi tường minh

- Mỗi máy chỉ có một thư mục cục bộ. Cấu hình mới từ chối thêm thư mục thứ hai. Cấu hình kế thừa có nhiều thư mục bị chặn khi gửi **và** nhận, giữ nguyên dữ liệu để người dùng tự xử lý.
- Một lần gửi tường minh từ nguồn thông báo phiên cho peer đang online; peer tự nhận phiên qua luồng kiểm tra staging, hash, backup và xung đột. Nhận tự động không phát hành file cục bộ hoặc đồng bộ ngược.
- Khi có khác biệt cục bộ so với manifest nền, máy nhận dừng an toàn và ghi xung đột thay vì ghi đè.
- UDP discovery bật mặc định trong GUI và `--headless`; `--peer IP[:PORT]` là phương án dự phòng khi broadcast bị chặn.
- Trạng thái vẫn là `READY_FOR_FIELD_TEST`; chưa có tuyên bố `FIELD_PASS`.

## 1.0.4 • Bố cục và smoke test

- Giữ mọi thao tác Gửi/Nhận tường minh trong cửa sổ 754×508; không còn control bị cắt.
- Smoke test Win32 xác minh đúng process mới mở, tạo nhóm PIN 4 chữ số và hỗ trợ chạy cục bộ qua `%TEMP%`.
- Giữ nguyên giao thức v3 và luồng PIN 4 chữ số của 1.0.3.

## 1.0.3 • PIN nhóm và đồng bộ thủ công

- Mã nhóm mới là PIN 4 chữ số, vẫn đọc được mã SLS1 cũ.
- Bỏ tự động pull sau khi tham gia nhóm; người dùng chủ động bấm Đồng bộ hoặc chạy `--pull`.
- Làm rõ luồng thư mục nguồn/đích và cập nhật font, màu giao diện Win32.

Định dạng theo [Keep a Changelog](https://keepachangelog.com/vi/1.1.0/), phiên bản theo [SemVer](https://semver.org/lang/vi/).

## 1.0.2 • Cập nhật thư viện

- Thay thế bản 1.0.1. Nâng rusqlite lên 0.44.0 và libsqlite3-sys lên 0.41.0 để xử lý RUSTSEC-2026-0459. Thay chrono bằng jiff.
- CI và bước đóng gói kiểm tra Cargo.lock bằng cargo-audit. Dừng nếu không tải hoặc không đọc được cơ sở dữ liệu cảnh báo.
- Giữ nguyên giao thức 2, mã nhóm và đường dẫn dữ liệu của 1.0.1. Các giới hạn thực địa của 1.0.1 vẫn áp dụng.
- Giới hạn chunk nhận/gửi ở 256 KiB theo giao thức; thêm kiểm tra beacon protocol, metadata và cổng TCP.
- Ràng buộc thông báo phiên, báo cáo đồng bộ và hủy khóa với peer đã xác thực; ngăn cập nhật trạng thái giả mạo.
- Khi tải file lỗi, dọn staging và thử lại cùng peer từ đầu trước khi chuyển sang peer khác.
- Workflow release kiểm tra phiên bản installer, hỗ trợ chạy lại release idempotent và cập nhật tài liệu hiện hành lên 1.0.4.

## 1.0.1 • Windows x64

- Đọc giá trị Unicode trước khi đóng hộp thoại. Sửa tạo nhóm, nhập mã, thêm thư mục, cài đặt và khôi phục.
- Bố cục co giãn, thanh thao tác bên trái, sửa tên và bộ lọc khi nhấp đúp thư mục.
- Dừng khi quét thiếu dữ liệu, gặp khóa Git hoặc phát hiện dữ liệu nền cục bộ khác biệt. Tải và xác minh trước khi thay thế. Kiểm tra giới hạn sao lưu khi khôi phục.
- Đọc USN từng file trên Windows khi có thể, băm lại nếu thiếu bằng chứng, bỏ ghi cache không đổi. Gộp các phiên bị bỏ lỡ và nhận thư mục mới.
- Giao thức 2 yêu cầu nâng cấp mọi máy và giữ máy điều phối trực tuyến khi gửi. Giới hạn firewall của bộ cài vào mạng Private, LocalSubnet và hai cổng mặc định.
- Kiểm thử Win32 trên GitHub Actions. Chưa ký số, chưa nghiệm thu thực địa.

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

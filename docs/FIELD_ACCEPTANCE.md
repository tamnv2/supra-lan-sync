# Nghiệm thu thực địa — Supra LAN Sync v1.1.0

Trạng thái hiện tại: **CHƯA THỰC HIỆN** (`READY_FOR_FIELD_TEST`).

## Điều kiện tiên quyết

- 3 PC Windows 10/11 x64 cùng một mạng LAN (cùng subnet, cho phép broadcast UDP; hoặc chuẩn bị dùng IP thủ công).
- Tài khoản Windows thông thường (không cần admin để chạy; chỉ cần admin khi cài/firewall).
- Sau khi release v1.1.0 được publish, tải `SupraLANSync_Setup_1.1.0.exe` và `SHA256SUMS.txt` từ GitHub Releases; đối chiếu SHA-256.
- Ghi lại: ngày giờ, tên 3 máy, loại mạng (Private/Domain), hash installer, người thực hiện.

> Cảnh báo: bộ cài **unsigned** — SmartScreen sẽ hiện “Windows protected your PC”. Chỉ chọn “More info → Run anyway” sau khi đã kiểm tra SHA-256.

## Kịch bản & biên bản

Đánh dấu `[ ]` / `[x]` và ghi chú thực tế cho từng mục.

### A. Cài đặt & hệ thống

| # | Bước | Kỳ vọng | KQ | Ghi chú |
| --- | --- | --- | --- | --- |
| A1 | Chạy installer trên Máy A (chọn Desktop + Start Menu + Firewall + Autostart) | Cài xong, có shortcut, app chạy | [ ] | |
| A2 | Chạy installer trên Máy B, C (không chọn autostart) | Cài xong | [ ] | |
| A3 | Kiểm tra Windows Firewall (wf.msc) | Có rule “Supra LAN Sync”, TCP 47812, UDP 47811 cho Private/Domain | [ ] | |
| A4 | Mở app 2 lần | Chỉ một cửa sổ (single-instance) | [ ] | |
| A5 | Đóng cửa sổ bằng X | Thu xuống tray (nếu bật trong Cài đặt); menu tray Mở/Đồng bộ/Thoát hoạt động | [ ] | |
| A6 | Đăng nhập lại Windows trên máy có autostart | App tự chạy | [ ] | |
| A7 | Mở Task Manager lúc idle 5 phút | CPU ≈ 0%, RAM trong khoảng 10–30 MB (ghi số thực tế) | [ ] | CPU: ___ RAM: ___ |

### B. Nhóm & kết nối

| # | Bước | Kỳ vọng | KQ | Ghi chú |
| --- | --- | --- | --- | --- |
| B1 | Máy A: Tạo nhóm “Nghiệm thu”, ghi PIN 4 chữ số | Hiện PIN một lần; nhập được trên máy khác | [ ] | |
| B2 | Máy B: Tham gia bằng mã đúng, chọn thư mục đích | Vào nhóm, thấy Máy A trong danh sách thiết bị | [ ] | |
| B3 | Máy C: Tham gia bằng mã đúng | Vào nhóm | [ ] | |
| B4 | Máy X (hoặc sửa mã sai 1 ký tự): thử tham gia | Không nhận dữ liệu, báo lỗi xác thực | [ ] | |
| B5 | Tắt tạm UDP/mạng chặn broadcast; thêm IP Máy A thủ công trên B | Kết nối được, thấy thiết bị online | [ ] | |
| B6 | Trên bản sao cấu hình/fixture cô lập có từ 2 thư mục kế thừa, thử gửi rồi nhận | Cả hai thao tác bị chặn an toàn; không thư mục hay dữ liệu nào bị xóa | [ ] | Không dùng dữ liệu thật |

### C. Đồng bộ baseline

| # | Bước | Kỳ vọng | KQ | Ghi chú |
| --- | --- | --- | --- | --- |
| C1 | Máy A thêm thư mục `ShareA` chứa: file văn bản, file nhị phân ~5 MB, thư mục con lồng nhau, thư mục rỗng, tên tiếng Việt có dấu, file `.tmp` bị loại trừ `*.tmp` | Thêm thành công | [ ] | |
| C2 | Máy A bấm **GỬI THAY ĐỔI MÁY NÀY** khi B/C đang online | Tạo phiên rev 1; chỉ thay đổi của A được phát hành | [ ] | |
| C3 | Chờ B, C tự nhận thông báo và phiên A | Nội dung giống hệt (so sánh hash/file), thư mục rỗng tồn tại, file `.tmp` KHÔNG xuất hiện | [ ] | Ghi thời gian nhận |
| C4 | Không thay đổi gì, A bấm đồng bộ lần nữa | Báo “đã cập nhật” (không tạo phiên mới), rev vẫn 1 | [ ] | |

### D. Đồng bộ tăng dần, không phát hành ngược tự động

| # | Bước | Kỳ vọng | KQ | Ghi chú |
| --- | --- | --- | --- | --- |
| D1 | Sau C3, không bấm Gửi trên B/C; kiểm tra revision và dữ liệu trên A | B/C không tự tạo phiên hay phát hành ngược file cục bộ | [ ] | |
| D2 | Trên B: sửa 1 file, thêm 1 file, xóa 1 file; bấm **GỬI THAY ĐỔI MÁY NÀY** trên B | Tạo phiên rev 2 từ B; A và C đang online tự nhận đúng thay đổi | [ ] | |
| D3 | Trên C: thêm file rồi bấm gửi trên C | Rev 3; A, B tự nhận | [ ] | |
| D4 | Kiểm tra backup trên B/C | Có bản backup file bị ghi đè/xóa; xem/xác minh qua màn Backup & khôi phục | [ ] | |
| D5 | Khôi phục 1 backup trên máy nhận | File gốc được khôi phục; thay đổi này là cục bộ, chỉ phát hành nếu người dùng bấm gửi | [ ] | |

### E. Xung đột & bảo toàn dữ liệu

| # | Bước | Kỳ vọng | KQ | Ghi chú |
| --- | --- | --- | --- | --- |
| E1 | Trên B sửa cục bộ `hopdong.txt` (chưa đồng bộ). Trên A sửa file KHÁC rồi phát hành | B phát hiện xung đột, KHÔNG ghi đè `hopdong.txt`, hiển thị danh sách xung đột | [ ] | |
| E2 | Trên B chọn “nhận bản của nhóm” | B backup bản cục bộ trước, sau đó nhận bản nhóm; phiên được áp dụng | [ ] | |
| E3 | Khôi phục bản cục bộ đã backup | Lấy lại được nội dung cục bộ | [ ] | |
| E4 | Lặp E1 nhưng chọn “giữ bản cục bộ” (nếu có trong UI) hoặc sửa rồi phát hành | Bản cục bộ trở thành phiên mới, máy khác nhận | [ ] | |

### F. Ngoại tuyến, resume & đồng thời

| # | Bước | Kỳ vọng | KQ | Ghi chú |
| --- | --- | --- | --- | --- |
| F1 | Tắt app trên C. Trên A phát hành 2 phiên liên tiếp | Rev tăng trên A/B; C vẫn rev cũ | [ ] | |
| F2 | Bật lại app trên C, rồi bấm **NHẬN TỪ MÁY KHÁC** hoặc chạy `--pull` | C bắt kịp revision mới nhất, dữ liệu đúng; C không tự phát hành | [ ] | |
| F3 | A và B bấm **ĐỒNG BỘ TẤT CẢ MÁY** gần như đồng thời | Chỉ một máy phát hành thành công (1 phiên mới); máy kia báo bận/không phải coordinator và sau đó nhận phiên; không có 2 revision cùng cấp | [ ] | |
| F4 | Rút mạng giữa chừng khi đang tải file lớn (~vài chục MB) trên B, cắm lại | Resume/hoàn tất tải, hash đúng, không hỏng file | [ ] | |
| F5 | Tắt ngang app B (Task Manager) giữa lúc áp dụng phiên, mở lại | Không mất dữ liệu; journal phục hồi; B tiếp tục nhận | [ ] | |

### G. Hiệu năng & cài đặt

| # | Bước | Kỳ vọng | KQ | Ghi chú |
| --- | --- | --- | --- | --- |
| G1 | Chuyển lần lượt 3 chế độ Tiết kiệm / Cân bằng / Tối đa, đồng bộ bộ fixture nhỏ (~20 MB) | Tốc độ/tài nguyên khác biệt hợp lý; không lỗi | [ ] | Saver: ___ Balanced: ___ Max: ___ |
| G2 | Kiểm tra nhật ký (log) | Có file log xoay vòng, không thấy mã nhóm/khóa/nội dung file | [ ] | |
| G3 | Nâng cấp: chạy installer bản đang nghiệm thu trên toàn bộ máy cùng nhóm | Giữ nguyên nhóm, cấu hình, backup, log; dữ liệu đồng bộ còn nguyên | [ ] | Ghi phiên bản/hash thực tế |

### H. Gỡ cài đặt

| # | Bước | Kỳ vọng | KQ | Ghi chú |
| --- | --- | --- | --- | --- |
| H1 | Gỡ cài đặt trên một máy | App dừng, thư mục cài đặt + shortcut + firewall rule bị xóa | [ ] | |
| H2 | Kiểm tra thư mục dữ liệu đồng bộ và `%LOCALAPPDATA%\SupraLANSync` | Dữ liệu đồng bộ KHÔNG bị xóa; config/backup/state vẫn còn; cài lại nhận lại trạng thái cũ | [ ] | |

## Kết luận nghiệm thu

- Tổng số mục đạt: ____ / 36
- Mục thất bại/ghi chú: ____________________________________________
- Người thực hiện: ____________________  Ngày giờ: ____________________
- Ký xác nhận: ____________________
- Nếu tất cả đạt → cập nhật `docs/PROJECT_STATUS.md` thành `FIELD_PASS` kèm biên bản này (có thể đính kèm ảnh chụp màn hình vào issue/PR).

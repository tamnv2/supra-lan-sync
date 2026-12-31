# Bảo mật — Supra LAN Sync v1.1.0

## Mô hình mối đe dọa

Giả định kẻ tấn công:

- Có mặt trên cùng mạng LAN (nghe lén, chèn/sửa gói, phát lại, gửi frame rác, mở kết nối TCP tới cổng 47812).
- Không biết **PIN nhóm** (4 chữ số) và không được chạy mã tùy ý trên chính máy nạn nhân với quyền người dùng khác (nếu chiếm được tài khoản người dùng, DPAPI bị vô hiệu hóa — ngoài phạm vi bảo vệ).
- Có thể là một máy trong nhóm nhưng gửi manifest/file độc hại (path traversal, file quá lớn, dữ liệu sửa đổi).

## Nguyên thủy mật mã

| Thành phần | Thuật toán | Ghi chú |
| --- | --- | --- |
| Mã nhóm | `PIN 4 chữ số` (mã `SLS1-...` cũ vẫn tương thích) | PIN 4 chữ số; phù hợp mạng LAN cá nhân, không chống được brute-force khi kẻ tấn công có thể thử mã không giới hạn; khóa dẫn xuất Argon2id và được bảo vệ trong kênh LAN mã hóa |
| KDF khóa nhóm | Argon2id (m=19 MiB, t=2, p=1, out=32) với salt = `group_id` | `crypto::GroupCode::derive_key` |
| Trao đổi khóa | X25519 (ephemeral mỗi kết nối) | Chống forward secrecy trước khi lộ khóa nhóm |
| AEAD | ChaCha20-Poly1305 | Khóa tách theo hướng (c2s/s2c), nonce = counter, AAD = `0x63`‖counter |
| Xác thực bắt tay | AEAD với khóa dẫn xuất từ transcript + `group_key` | Xác thực hai chiều khóa nhóm |
| Băm toàn vẹn | BLAKE3 | File, manifest, manifest digest |
| Bảo vệ bí mật nghỉ | Windows DPAPI (CurrentUser) | `identity.bin`, `group.key` |

Mọi thuật toán là chuẩn, không tự phát minh mật mã; triển khai dùng crate đã kiểm chứng (`argon2`, `x25519-dalek`, `chacha20poly1305`, `blake3`, `zeroize`).

## Tài sản & lưu trữ

| Tệp | Nội dung | Bảo vệ |
| --- | --- | --- |
| `%LOCALAPPDATA%\SupraLANSync\identity.bin` | Khóa riêng X25519/định danh thiết bị | DPAPI (CurrentUser) |
| `...\group.key` | Khóa nhóm 32 byte | DPAPI (CurrentUser) |
| `...\config.json` | Cấu hình, tên thiết bị, danh sách peer, **không** chứa mã nhóm/khóa | Quyền người dùng hiện tại |
| `...\state.db` | Manifest, phiên, backup metadata, journal | Quyền người dùng hiện tại |
| `...\backups\` | Bản sao file bị thay thế/xóa | Quyền người dùng hiện tại |
| `...\logs\` | Log vận hành có cấu trúc | Quyền người dùng hiện tại |

- PIN nhóm **không được ghi xuống đĩa** dưới dạng rõ; GUI chỉ hiển thị một lần khi tạo nhóm (không lưu clipboard tự động).
- Khóa nhóm trong RAM được giữ trong `RwLock<Option<[u8;32]>>`; khóa riêng không rời khỏi tiến trình.
- Log không bao giờ ghi mã nhóm, khóa, hay nội dung file; chỉ tên thiết bị, ID, đường dẫn tương đối, kích thước, hash rút gọn (nếu có).
- Mỗi máy dùng một thư mục cục bộ. Cấu hình nhiều thư mục từ phiên bản cũ không bị chuyển đổi hay xóa tự động; gửi và nhận đều bị chặn để tránh áp dụng mơ hồ.

## Kiểm soát giao thức

- **Chống replay**: bộ đếm frame 64-bit tăng nghiêm ngặt; `ctr` sai/trùng/lùi → từ chối ngay. Nonce tách theo hướng nên không tái sử dụng.
- **Chống giả mạo/MITM**: `ServerHello.confirm`/`ClientConfirm` chỉ tạo được khi biết `group_key`; transcript ràng buộc cả khóa ephemeral và nonce hai phía.
- **Xác thực thành viên**: handshake server tra `group_id` + `group_key`; thiết bị có cờ `revoked` bị từ chối tại handshake (`is_device_revoked`). Giao thức khóa (`RequestLock`/`LockResp`) cũng kiểm tra coordinator/epoch và cờ này.
- **Giới hạn kích thước**: handshake ≤ 8 KiB, frame ≤ 1 MiB + 64 KiB, chunk ≤ 256 KiB, manifest tải theo trang.
- **Timeout**: đọc/ghi handshake 15–30s; các kết nối/khóa có timeout; tránh treo vô hạn.
- **Dữ liệu không tin cậy**: JSON được kiểm tra biến thể; mọi đường dẫn lấy từ manifest/change đều qua kiểm tra (xem dưới); file tải về được băm lại BLAKE3 và so khớp trước khi ghi vào thư mục đích.
- **Rate limit/kích thước**: giới hạn frame gián tiếp giới hạn băng thông mỗi kết nối; worker pool có giới hạn (`max_transfer_tasks`), băng thông tùy chọn (`bandwidth_limit_kbps`), hạn mức phiên (`max_session_bytes`).

## An toàn hệ tệp

Mọi thao tác ghi/xóa trên thư mục người dùng thực hiện qua:

- `util::validate_rel_path`: từ chối đường dẫn rỗng, tuyệt đối, có ổ đĩa (`C:`), thành phần `..`/`.`, NUL, ký tự cấm Windows, đường dẫn quá dài.
- `util::safe_join`: ghép an toàn và xác nhận kết quả nằm dưới thư mục gốc.
- `util::ensure_no_reparse_ancestors`: từ chối nếu thư mục gốc hoặc thành phần cha là symlink/junction/reparse point (chống thoát thư mục).
- Kiểm tra thư mục gốc: không cho chọn/chứa thư mục hệ thống hoặc hồ sơ người dùng (`C:\Windows`, `C:\Users\<user>`, `%ProgramFiles%`, `%SystemRoot%`, …), nhưng vẫn cho phép thư mục con như `Documents\...`.
- Tên/path được chuẩn hóa (`\`→`/`) trước khi lưu và kiểm tra lại khi áp dụng.
- Tạo thư mục/file qua thư mục tạm cùng cha + rename; kiểm tra lại đường dẫn thực sau khi mở.

## Backup & phục hồi

- Mọi ghi đè/xóa file đích đều `move_to_backup` trước; nếu backup thất bại → hủy thao tác (không mất dữ liệu).
- Backup lưu ngoài thư mục đồng bộ (`%LOCALAPPDATA%\SupraLANSync\backups`), chính sách 7 ngày/5 GB mặc định.
- `restore_backup` kiểm tra lại đường dẫn đích và backup hiện tại trước khi khôi phục.
- Journal ghi trước thao tác để phục hồi sau crash (không để file nửa vời).

## Xung đột dữ liệu

- Trước khi áp dụng phiên nhóm, mỗi file đích được so với manifest nền; nếu người dùng đã sửa cục bộ (hash khác nền) và phiên nhóm cũng thay đổi/xóa file → ghi `conflicts`, **không ghi đè**, không đánh dấu phiên đã áp dụng.
- Người dùng quyết định: giữ bản cục bộ (đẩy thành phiên mới) hoặc nhận bản nhóm (bản cục bộ vào backup trước).
- GUI hiển thị danh sách xung đột và nút xử lý.
- Thông báo `SessionAvail` từ một nguồn đang online có thể đánh thức nhận nền, nhưng nhận nền đi qua cùng kiểm tra manifest nền, xung đột, staging, hash và backup. Nó không biến máy nhận thành nguồn hay tự phát hành dữ liệu cục bộ.

## Chống split-brain

- Coordinator duy nhất giữ khóa qua `try_grant_lock` (giao dịch SQLite tuần tự, kiểm tra lease + epoch).
- Fencing token/epoch: phiên mới có epoch ≥ epoch hiện tại; máy khác từ chối epoch cũ.
- Khi coordinator offline, failover chỉ thành công nếu epoch tăng và các máy đồng thuận; nếu không chắc chắn → từ chối phát hành thay vì tạo nhánh.

## Gia cố triển khai

- Single-instance (mutex `Local\SupraLANSyncSingleInstance`) tránh hai tiến trình ghi cùng SQLite/config.
- SQLite dùng tham số hóa; không nối chuỗi SQL từ input.
- Không mở cổng ra Internet: chỉ bind/accept trên LAN; firewall rule giới hạn Private/Domain.
- Bộ cài yêu cầu admin để cài đặt/firewall; ứng dụng chạy không cần admin.
- Không có cơ chế tự cập nhật/tải mã từ xa trong v1.1.0 (giảm bề mặt tấn công chuỗi cung ứng).

## Rủi ro còn lại (v1.1.0)

1. **Chưa ký số**: installer/exe unsigned; SmartScreen cảnh báo; không có bảo đảm toàn vẹn phát hành ngoài HTTPS GitHub + SHA-256 công bố.
2. **Chưa có UI thu hồi thiết bị/xoay mã nhóm**: API DB (`set_device_revoked`, `remove_device`, `reset_group_data`) đã có, nhưng thành viên bị lộ máy vẫn giữ khóa nhóm cho tới khi xoay mã (chưa có UI). Khuyến nghị: tạo nhóm mới nếu nghi lộ mã.
3. **Bảo vệ khóa nhóm nghỉ bằng DPAPI CurrentUser**: nếu kẻ tấn công chạy được mã dưới cùng tài khoản người dùng, có thể lấy khóa.
4. **Metadata lộ trong LAN**: UDP beacon mặc định để lộ `group_id`, tên thiết bị, revision, cổng TCP cho bất kỳ ai trong LAN; có thể tắt discovery và dùng IP thủ công.
5. **Từ chối dịch vụ trong LAN**: kẻ tấn công gửi nhiều kết nối/frame rác có thể làm tốn CPU/băng thông; đã có giới hạn kích thước/timeout nhưng chưa có rate-limit theo IP toàn cục.
6. **Chưa kiểm tra cập nhật trong app**: người dùng tự theo dõi GitHub Releases.
7. **Chưa nghiệm thu thực địa**: các thuộc tính hiệu năng/idle được thiết kế và đo trong `--bench`/test, chưa đo trên 3 máy thật.

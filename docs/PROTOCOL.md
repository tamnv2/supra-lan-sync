# Giao thức mạng — Supra LAN Sync v1.1.0

`PROTOCOL_VERSION = 3`. Phiên bản 1.1.0 vẫn dùng PIN nhóm 4 chữ số, không tương thích với node 1.0.2; mọi máy trong nhóm phải nâng cấp cùng lúc. Mọi thay đổi không tương thích khác cũng phải tăng số phiên bản này và từ chối handshake khác phiên bản.

## Cổng & vận chuyển

| Kênh | Giao thức | Cổng mặc định | Ghi chú |
| --- | --- | --- | --- |
| Điều khiển + dữ liệu | TCP | 47812 | Kênh mã hóa sau bắt tay |
| Discovery | UDP broadcast/unicast | 47811 | Beacon JSON không chứa bí mật |

Cổng có thể đổi trong `config.json` (`tcp_port`, `udp_port`; `0` = hệ điều hành chọn, dùng cho test).

## Khung tin (framing)

Tất cả số nguyên nhiều byte dùng **big-endian**.

### Giai đoạn handshake (plaintext có kiểm soát)

```
[u32 len][JSON Control]
```

- `len` ∈ (0, `MAX_HANDSHAKE_LEN` = 8 KiB]. Vượt giới hạn → đóng kết nối.
- Chỉ chấp nhận `ClientHello`, `ServerHello`, `ClientConfirm`; mọi biến thể khác → lỗi handshake.
- Không có bí mật nhóm nào được gửi dạng rõ.

### Giai đoạn kênh bảo mật

```
[u32 total][u64 ctr][ciphertext + 16-byte Poly1305 tag]
```

- `total = 8 + ciphertext.len()`; yêu cầu `8 + 16 <= total <= MAX_FRAME_LEN` (1 MiB + 64 KiB).
- Nonce 12 byte = `0x00000000 || ctr (u64 BE)`; AAD 9 byte = `0x63 ('c') || ctr (u64 BE)`.
- Hướng được bảo vệ bằng **khóa riêng**: client gửi bằng `send_key = c2s`, server gửi bằng `send_key = s2c`; mỗi bên nhận bằng khóa đối ứng. AAD dùng chung byte `0x63` cho cả hai hướng.
- `ctr` gửi bắt đầu từ 0, tăng 1 mỗi frame; bên nhận yêu cầu `ctr` khớp chính xác bộ đếm kỳ vọng → **chống replay/reorder**.
- Khóa gửi/nhận tách biệt: `send_key = HKDF-like BLAKE3("supra-lan-sync/v1/c2s", handshake_key)`, `recv_key = ...("s2c", ...)` (hướng ngược lại ở mỗi phía).
- Payload sau giải mã:
  - `Ctrl`: JSON `Control`.
  - `Chunk`: header + dữ liệu file (tối đa `CHUNK_SIZE` = 256 KiB).

## Handshake

### ClientHello (client → server, plaintext)

```json
{
  "t": "ClientHello",
  "protocol": 3,
  "group_id": "<16 hex>",
  "device_id": "<uuid>",
  "device_name": "<tối đa 64 ký tự>",
  "app_version": "1.1.0",
  "revision": 0,
  "eph_pub": "<base64 32 byte X25519>",
  "nonce": "<base64 16 byte ngẫu nhiên>"
}
```

### ServerHello (server → client, plaintext)

```json
{
  "t": "ServerHello",
  "ok": true,
  "error": null,
  "device_id": "...", "device_name": "...", "app_version": "...", "revision": 0,
  "eph_pub": "<base64 32 byte>", "nonce": "<base64 16 byte>",
  "confirm": "<base64 AEAD tag>"
}
```

Server từ chối (`ok:false`, `error`) nếu: sai protocol, không có nhóm, không có khóa nhóm, thiết bị bị thu hồi, hoặc lỗi giải mã/xác thực.

### Dẫn xuất khóa

```
shared        = X25519(eph_private, peer_eph_public)
material      = transcript(group_key, shared, c_pub, s_pub, c_nonce, s_nonce)
handshake_key = derive_key("supra-lan-sync/v1/handshake", material)
server_confirm = AEAD(handshake_key, nonce(ctx="...server-confirm-nonce"), aad=material, "SLS1-SERVER-OK")
client_confirm = AEAD(handshake_key, nonce(ctx="...client-confirm-nonce"), aad=material, "SLS1-CLIENT-OK")
```

- Client xác thực `confirm` của server → chứng minh server biết `group_key` (xác thực khóa nhóm, chống MITM).
- Server xác thực `ClientConfirm` → chứng minh client biết `group_key` trước khi phục vụ bất kỳ yêu cầu nào.
- `handshake_key` chỉ dùng để xác nhận; khóa phiên là `c2s`/`s2c` dẫn xuất từ nó.

## Kiểu điều khiển (`Control`)

| Nhóm | Biến thể | Mục đích |
| --- | --- | --- |
| Handshake | `ClientHello`, `ServerHello`, `ClientConfirm` | Thiết lập kênh |
| Cơ bản | `Ping`, `Pong` | Đo kết nối |
| Thông tin | `InfoReq`, `InfoResp` | Revision, digest, tên nhóm |
| Phiên | `SessionAvail`, `ListSessions`, `SessionsResp`, `GetSession`, `SessionDetailResp` | Liệt kê/lấy chi tiết phiên |
| Manifest | `GetManifest`, `ManifestPage` | Tải manifest theo trang |
| File | `FetchFile`, `FileStart`, `FileEnd`, `FileError`, `Cancel...` | Truyền file theo luồng (có offset để resume) |
| Báo cáo | `ReportSync` | Máy đích báo trạng thái nhận phiên |
| Khóa | `RequestLock`, `LockResp`, `CancelLock`, `ReserveRevision` | Cấp khóa coordinator, fencing epoch |
| Lỗi | `Error` | Lỗi chung |

Mọi payload được kiểm tra kích thước và trường bắt buộc; JSON lạ/không đúng biến thể → `Error` hoặc đóng kết nối.

## Discovery (UDP 47811)

Beacon JSON:

```json
{
  "magic": "SUPRALANSYNC1",
  "group_id": "...",
  "device_id": "...",
  "device_name": "...",
  "tcp_port": 47812,
  "revision": 3,
  "protocol": 3
}
```

- Gửi broadcast mỗi `BEACON_INTERVAL_SECS` = 5 giây (và unicast tới peer đã biết). Discovery bật mặc định trong GUI và `--headless`; `--no-discovery` tắt nó.
 - Bỏ qua beacon sai `magic`, sai `protocol`, thiếu hoặc quá dài `group_id`/`device_id`, metadata quá dài, port TCP bằng 0, hoặc của chính mình.
- Beacon **không** chứa mã nhóm, khóa, hay bất kỳ bí mật nào; kẻ nghe lén chỉ biết có nhóm tồn tại và tên thiết bị (có thể tắt discovery, dùng IP thủ công).
- Khi broadcast bị chặn, `--peer IP[:PORT]` lưu một địa chỉ TCP dự phòng; maintenance truy vấn địa chỉ này định kỳ để cập nhật trạng thái peer.

## Mô hình phiên & revision

- `revision` là số nguyên tăng đơn điệu bắt đầu từ 1, gắn với `manifest` toàn cục (tất cả Folder ID).
- `manifest_digest = BLAKE3(canonical binary entries)` (xem `model::manifest_digest`).
- `SessionInfo`: `session_id`, `group_id`, `revision`, `base_revision`, `source_device`, `manifest_digest`, `status`, `total_bytes`, `change_count`, `created_at`, `token`, `coordinator_epoch`.
- `Change`: `{ folder_id, path, kind: upsert|delete, entry? }`.
- Máy mới có revision cục bộ 0 hoặc không có manifest nền → nhận **baseline** ở `target_rev` (toàn bộ file).
- Máy đã có nền tảng → nhận **incremental** theo danh sách `Change`.
- Khoảng trống revision (bỏ lỡ nhiều phiên) → nhảy tới manifest mới nhất hiện có và đồng bộ phần thiếu như baseline/incremental phù hợp.
- Một phiên v1.1.0 chứa đúng một Folder ID. Phiên nhiều thư mục bị từ chối khi nhận; cấu hình cục bộ kế thừa có nhiều thư mục cũng bị chặn nhận/gửi, không bị xóa dữ liệu.
- `SessionAvail` chỉ là hệ quả của một lần gửi tường minh từ nguồn. Máy nhận cùng nhóm, đang online và có revision thấp hơn được phép gọi `pull_once()` tự động; luồng này không tạo `SessionInfo`, không gửi `SessionAvail` và không phát hành thay đổi cục bộ ngược lại.

## Khóa coordinator

- `RequestLock { group_id, base_revision, source_device, epoch, ... }` → coordinator `try_grant_lock` (tuần tự trong SQLite).
- `LockResp { granted, session_id, revision, token, epoch, reason?, coordinator_id? }`.
- Máy gửi yêu cầu `ReserveRevision`. Điều phối viên xác minh thiết bị, token, thời hạn và phiên nền. Sau khi lưu số phiên đã dành trong SQLite, điều phối viên phản hồi `Pong`.
- Không tự bầu máy khác khi mất kết nối. Nếu máy gửi bị hỏng sau khi dành phiên và trước khi ghi nhận, hệ thống có thể dừng chờ. Không tự xóa dữ liệu để bỏ khóa.
- Khi bỏ lỡ nhiều phiên hoặc danh sách thay đổi lớn, máy nhận tải manifest theo trang và tính chênh lệch từ phiên đã xác minh gần nhất.
- Bản lịch sử 1.0.0 dùng giao thức 1 nên phải nâng cấp đồng bộ các máy. Mã ghép nhóm SLS1 vẫn giữ nguyên định dạng.

## Giới hạn & timeout

- Handshake: read/write timeout 15s (client), 30s (server).
- Frame: tối đa 1 MiB + 64 KiB; chunk dữ liệu 256 KiB.
- Handshake JSON tối đa 8 KiB.
- Kết nối/khóa có timeout cố định trong `channel.rs`/`sync.rs`.

## Tương thích

- `InfoResp` có `group_name` (mặc định rỗng nếu thiếu) để tương thích tiến/lùi trong v2.
- Mọi thay đổi cấu trúc frame, khóa dẫn xuất, kiểu `Control` bắt buộc tăng `PROTOCOL_VERSION`.

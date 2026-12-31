# Trạng thái dự án — Supra LAN Sync

## 1.1.1 • Quét nhóm LAN và danh sách máy online

- Máy tạo nhóm phát beacon công khai trong LAN; máy chưa tham gia chỉ nhận beacon cùng phiên bản và có thể chọn ID/PIN đang online để tham gia. Máy đã tham gia ghi nhận peer cùng group và hiển thị cả máy hiện tại.
- Profile thiếu `device_id` được tự cấp danh tính mới; rời hoặc tham gia nhóm mới không giữ lại thư mục nhận cũ nếu không chọn lại.
- Bằng chứng build/test bản 1.1.1 chờ GitHub Actions; trạng thái vẫn `READY_FOR_FIELD_TEST` vì chưa nghiệm thu LAN thật.

## 1.1.0 • Một thư mục, nguồn gửi tường minh

- `Cargo.toml` khai báo phiên bản mã nguồn `1.1.1`. Mỗi máy chỉ có một thư mục cục bộ: thêm thư mục thứ hai bị từ chối; cấu hình nhiều thư mục kế thừa bị chặn an toàn khi gửi và nhận, không tự xóa dữ liệu hay cấu hình.
- Khi người dùng nguồn bấm gửi, `SessionAvail` đánh thức peer đang online để nhận an toàn. Máy nhận không tự phát hành dữ liệu cục bộ hoặc đồng bộ ngược. Máy offline lúc nguồn gửi phải được người dùng bấm nhận hoặc chạy `--pull` sau khi online.
- UDP discovery bật mặc định cả GUI và `--headless`; `--peer IP[:PORT]` là phương án thủ công khi broadcast không khả dụng.
- Bằng chứng tự động gồm integration test `source_push_arrives_automatically_and_second_root_is_rejected`; `cargo test --locked --no-fail-fast` đã PASS với **40 unit + 13 integration**, cùng fmt, clippy và build MSVC x64.
- GitHub Release [v1.1.0](https://github.com/tamnv2/supra-lan-sync/releases/tag/v1.1.0) đã publish từ commit `f5e7f8d`; workflow release Windows [53025945355](https://github.com/tamnv2/supra-lan-sync/actions/runs/53025945355) PASS. SHA-256: `SupraLANSync.exe` `e1f638d6c3d9881da87f037f85c7446a5f0f7f716e40dcb1c4e4d7f5f74f31d5`; `SupraLANSync_Setup_1.1.0.exe` `dbb29d28fb953b3c74402cd68c6f5df157005c206b88cb6e94ef09a1ddcdd42c`.
- **Trạng thái:** `READY_FOR_FIELD_TEST`. Đã có artifact phát hành v1.1.0 nhưng chưa có biên bản nghiệm thu LAN 3 máy, vì vậy không có tuyên bố `FIELD_PASS`. Thông tin release 1.0.4 dưới đây là hồ sơ lịch sử.

## Hồ sơ lịch sử 1.0.4 • Bố cục đồng bộ thủ công

- Bản 1.0.4 thay thế bản lịch sử 1.0.2. PIN nhóm 4 chữ số giúp nhập nhanh trong mạng LAN cá nhân; mã SLS1 cũ vẫn tương thích. Vì định dạng nhóm mới thay đổi khóa, giao thức v3 từ chối node 1.0.2; cần nâng cấp toàn bộ máy trong nhóm trước khi đồng bộ. Nâng rusqlite lên 0.44.0 và libsqlite3-sys lên 0.41.0 để xử lý RUSTSEC-2026-0459. Thay chrono bằng jiff. Đồng bộ vẫn hoàn toàn thủ công: nút **Gửi thay đổi máy này** chỉ phát hành thay đổi của máy đang bấm; máy nhận phải chủ động bấm **Nhận từ máy khác** hoặc chạy `--pull`.
- CI và bước đóng gói kiểm tra Cargo.lock bằng cargo-audit. Dừng nếu không tải hoặc không đọc được cơ sở dữ liệu cảnh báo.
- Giao thức tăng lên v3 vì định dạng PIN nhóm 4 chữ số không tương thích với node 1.0.2. Cần nâng cấp tất cả máy trong cùng nhóm; đường dẫn dữ liệu và các giới hạn thực địa cũ vẫn áp dụng.
- Hardening bổ sung: giới hạn chunk 256 KiB khi gửi/nhận; xác thực protocol, metadata beacon và cổng TCP; ràng buộc thông báo phiên, báo cáo đồng bộ và hủy khóa với peer đã xác thực; dọn staging rồi thử lại từ offset 0; từ chối tên thiết bị Windows, component rỗng, dấu chấm/khoảng trắng cuối và UNC path.
- Bộ kiểm thử cục bộ Windows ngày 2027-01-01: `cargo test --locked --no-fail-fast` **38 unit + 13 integration PASS**; `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets -- -D warnings` và `cargo metadata --locked --no-deps` cũng PASS. Đây là bằng chứng cục bộ, chưa thay thế kết quả CI.
- Artifact cục bộ trong `dist/` (chưa phải GitHub Release): `SupraLANSync.exe`, `SupraLANSync_Setup_1.0.4.exe`, `SHA256SUMS.txt` và `release-manifest.json`. Đối chiếu SHA-256 trong `SHA256SUMS.txt`; installer local dùng Inno Setup 7.1.1, không tương đương Inno Setup 6 của CI. Installer và EXE vẫn unsigned.
- **Trạng thái:** `READY_FOR_FIELD_TEST`. GitHub Release [v1.0.4](https://github.com/tamnv2/supra-lan-sync/releases/tag/v1.0.4) đã publish từ commit `6b1832b`; workflow release Windows [53021008523](https://github.com/tamnv2/supra-lan-sync/actions/runs/53021008523) PASS. Chưa nghiệm thu thực địa.

## Hồ sơ lịch sử của bản 1.0.1 • Windows x64

- Đọc giá trị Unicode trước khi đóng hộp thoại. Sửa tạo nhóm, nhập mã, thêm thư mục, cài đặt và khôi phục.
- Bố cục co giãn, thanh thao tác bên trái, sửa tên và bộ lọc khi nhấp đúp thư mục.
- Dừng khi quét thiếu dữ liệu, gặp khóa Git hoặc phát hiện dữ liệu nền cục bộ khác biệt. Tải và xác minh trước khi thay thế. Kiểm tra giới hạn sao lưu khi khôi phục.
- Đọc USN từng file trên Windows khi có thể, băm lại nếu thiếu bằng chứng, bỏ ghi cache không đổi. Gộp các phiên bị bỏ lỡ và nhận thư mục mới.
- Giao thức 2 yêu cầu nâng cấp mọi máy và giữ máy điều phối trực tuyến khi gửi. Giới hạn firewall của bộ cài vào mạng Private, LocalSubnet và hai cổng mặc định.
- Kiểm thử Win32 trên GitHub Actions. Chưa ký số, chưa nghiệm thu thực địa.

### Phạm vi nghiệm thu

Xem kết quả Windows và manifest phát hành trên GitHub Actions. Bài kiểm thử giao diện chạy trực tiếp EXE với cấu hình tạm. Kiểm tra các điều khiển ở 754×508, 900×690 và 1280×720, nhập tên nhóm tiếng Việt rồi kiểm tra cấu hình đã lưu. Các bài tích hợp mạng dùng loopback.

Chưa xác nhận đầy đủ đặc tả. Còn thiếu nghiệm thu LAN thật 54 GB, đo CPU/RAM và DPI nhiều màn hình, chuyển điều phối an toàn sau sự cố, thay mã và thu hồi thiết bị toàn nhóm, điều khiển tạm dừng/hủy phiên trực tiếp, hỗ trợ đầy đủ metadata NTFS và kiểm tra cập nhật tích hợp. Nếu máy gửi mất kết nối ngay khi dành phiên, các máy có thể phải chờ khôi phục. Chưa chứng minh phục hồi mọi thời điểm mất điện. Không dùng lần đầu trên dữ liệu duy nhất.

## Hồ sơ lịch sử 1.0.0 — Trạng thái dự án

- **Phiên bản:** 1.0.0
- **Repo:** https://github.com/tamnv2/supra-lan-sync (công khai)
- **Nhánh:** `main`
- **Trạng thái phát hành:** `READY_FOR_FIELD_TEST` (đã đóng gói; **chưa** nghiệm thu thực địa 3 máy)
- **Cập nhật lần cuối:** 2026-12-30

## 1. Đã hoàn thành

| Hạng mục | Bằng chứng |
| --- | --- |
| Mã nguồn Rust đầy đủ (lõi, mạng, đồng bộ, GUI Win32, CLI, bench) | `src/`, `Cargo.toml`, `Cargo.lock` |
| Kiểm thử đơn vị trong module | `cargo test --locked --lib` — xem kết quả CI bên dưới |
| Kiểm thử tích hợp 2–3 node (baseline, incremental, offline resume, xung đột, đồng thời, sai mã nhóm, traversal) | `tests/integration.rs` — xem kết quả CI |
| CI: fmt, clippy `-D warnings`, test, build, bench, audit advisory | `.github/workflows/ci.yml` |
| Release: build release `--locked`, Inno Setup, SHA-256, manifest, GitHub Release | `.github/workflows/release.yml` |
| Bộ cài Inno Setup (shortcut, autostart tùy chọn, firewall, giữ dữ liệu khi gỡ) | `installer/supra-lan-sync.iss` |
| Tài liệu bắt buộc | `AGENTS.md`, `README.md`, `CHANGELOG.md`, `docs/*.md` |

### Kết quả CI gần nhất

- CI (`push` lên `main`, commit `4798773`, run `52776968274`): **PASS** — fmt, clippy `-D warnings`, 18 unit test, 8 integration test, build debug (GUI + CLI), `--bench 8`, audit advisory.
- Release `v1.0.0` (run `52779170291`, commit `efc5c39`): **PASS** — build release x64 `--locked`, 18 unit + 8 integration test PASS, Inno Setup 6.7.1 đóng gói thành công, smoke test `--version` + `--bench 8` PASS, SHA-256 + manifest + GitHub Release đã tạo.
  - Release: https://github.com/tamnv2/supra-lan-sync/releases/tag/v1.0.0
  - `SupraLANSync_Setup_1.0.0.exe` — 3.249.200 byte — SHA-256 `4b5c909cd7f4b7fab8da40ae6b51f26d911567906de9084c6cee85659c3ebffc`
  - `SupraLANSync.exe` (portable) — 2.968.064 byte — SHA-256 `1822f079f342b4d90a025698e10c5591024f4a2fd060bcf80aecb4d9a5ded950`
  - `SHA256SUMS.txt`, `release-manifest.json` (`signed: false`, `code_signing: none`) đính kèm release.

## 2. Giới hạn & khoảng trống đã biết (trung thực)

1. **Chưa ký số**: installer và EXE unsigned; SmartScreen sẽ cảnh báo “Unknown publisher”. Không có chứng thư code signing.
2. **Chưa nghiệm thu thực địa**: mọi kết luận hiệu năng/idle/RAM/3 máy LAN mới ở mức thiết kế + test tự động loopback; cần thực hiện `docs/FIELD_ACCEPTANCE.md`.
3. **Chưa có kiểm tra cập nhật trong ứng dụng**: yêu cầu “manual update check from public GitHub Release” ở bản này được thực hiện thủ công qua trang Releases; ứng dụng không gọi mạng ngoài. Dự kiến v1.1 (HTTPS tới GitHub API, không token hardcode).
4. **Chưa có USN Journal**: thay đổi được phát hiện bằng quét metadata + cache `local_scan`; có “Kiểm tra toàn bộ” (full verify) thủ công.
5. **Không delta/chunk-diff**: file thay đổi được truyền lại toàn bộ (có resume theo offset).
6. **Chưa có UI thu hồi thiết bị / xoay mã nhóm**: tầng DB có `set_device_revoked`, `remove_device`, `reset_group_data` và handshake/lock kiểm tra cờ thu hồi, nhưng người dùng chưa có nút bấm. Nếu nghi lộ mã nhóm → tạo nhóm mới.
7. **Kiểm tra an toàn git**: ứng dụng không chạy bất kỳ lệnh git nào (đạt yêu cầu “không auto git ops”); chưa có màn hình kiểm tra lock/worktree/submodule/LFS riêng.
8. **Chưa có LICENSE chính thức** trong repo (bổ sung khi có quyết định pháp lý).
9. **Benchmark** đo trên runner CI (ảo hóa) không đại diện LAN thật; chỉ là smoke test chức năng + số liệu tham khảo.
10. **Bộ cài xin quyền admin** (UAC) để mở firewall và cài vào Program Files; ứng dụng chạy không cần admin. Inno Setup 6.7.1 bản dùng để đóng gói ghi chú “Non-commercial use only” — nếu dùng thương mại cần xem điều kiện giấy phép của Inno Setup hoặc thay công cụ đóng gói.
11. **Smoke test bản release** chỉ chạy trên runner CI (headless `--version`, `--bench`); chưa cài thử installer trên máy Windows thật (cần làm trong nghiệm thu thực địa).

## 3. Việc cần làm để đạt `FIELD_PASS`

- [ ] Chạy `docs/FIELD_ACCEPTANCE.md` trên 3 PC Windows 10/11 x64 cùng LAN; điền biên bản, đính kèm ảnh chụp.
- [ ] Đo CPU/RAM idle thực tế (Task Manager/PerfMon) và ghi vào biên bản.
- [ ] Xác nhận SmartScreen + hướng dẫn người dùng kiểm tra SHA-256.
- [ ] (Khuyến nghị) Bổ sung UI thu hồi thiết bị + kiểm tra cập nhật GitHub Releases ở v1.1.
- [ ] (Tùy chọn) Mua chứng thư ký số để bỏ cảnh báo unsigned.

## 4. Việc chủ dự án cần làm

- Theo dõi/duyệt GitHub Actions; xác nhận quyền `contents: write` cho `GITHUB_TOKEN` (mặc định repo mới thường cho phép workflow tạo release).
- Tải artifact từ Release, kiểm tra hash, phân phối nội bộ.
- Cử người thực hiện nghiệm thu thực địa và ký biên bản.
- Quyết định giấy phép mã nguồn.

## 5. Lịch sử kiểm tra

| Ngày (UTC) | Workflow | Kết quả | Ghi chú |
| --- | --- | --- | --- |
| 2026-12-30 | CI (commit đầu) | FAIL | Lỗi biên dịch đầu tiên — đã sửa |
| 2026-12-30 | CI | FAIL | Lint clippy — đã sửa |
| 2026-12-30 | CI | FAIL | 2 lint còn lại trong `node.rs` — đã sửa |
| 2026-12-30 | CI `dc53c61` | FAIL | Unit test: AAD kênh bảo mật, glob loại trừ, kỳ vọng scan — đã sửa |
| 2026-12-30 | CI `ce4f02f` (52774752400) | FAIL | Integration: khóa coordinator không được nhả sau khi phát hành phiên — đã sửa |
| 2026-12-30 | CI `5dda6e8` (52775334121) | FAIL | Integration: kỳ vọng xung đột/đồng thời sai thiết kế; thiếu phục vụ revision cũ — đã sửa |
| 2026-12-30 | CI `1301670` (52776150228) | FAIL | Offline resume: máy nguồn không phục vụ file của revision cũ — đã sửa |
| 2026-12-30 | CI `4798773` (52776968274) | **PASS** | 18 unit + 8 integration PASS, build debug PASS, bench 8 MB PASS |
| 2026-12-30 | Release `v1.0.0` `d9f92af` (52778538694) | FAIL | Inno Setup 6.7.1: directive `AppDisplayName` không hợp lệ — đã bỏ |
| 2026-12-30 | Release `v1.0.0` `efc5c39` (52779170291) | **PASS** | Release x64, test, Inno Setup, smoke test, SHA-256, manifest, GitHub Release thành công |

# Trạng thái dự án — Supra LAN Sync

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

- CI (`push` lên `main`): _xem mục “Lịch sử kiểm tra” bên dưới (cập nhật sau khi workflow hoàn tất)_.
- Release `v1.0.0`: _xem lịch sử bên dưới_.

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
| 2026-12-30 | CI | _đang cập nhật_ | Xem GitHub Actions |

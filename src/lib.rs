//! Supra LAN Sync - thu vien loi cho dong bo du lieu LAN ngang hang tren Windows.
//!
//! Kien truc tong quan:
//! - `model`: kieu du lieu dung chung (manifest, session, thiet bi).
//! - `crypto`: ma nhom, KDF Argon2id, bat tay X25519 + ChaCha20-Poly1305, DPAPI.
//! - `db`: SQLite luu trang thai cuc bo (manifest, session, backup, journal...).
//! - `scan`: quet thu muc, loai tru, bam BLAKE3 co cache.
//! - `backup`: kho backup file bi ghi de/xoa va khoi phuc.
//! - `protocol` / `channel`: khung tin ma hoa qua TCP.
//! - `discovery`: phat hien thiet bi trong LAN qua UDP broadcast + IP thu cong.
//! - `node` / `sync`: bo dieu phoi dong bo, coordinator, pull/push, xu ly xung dot.
//! - `bench`: bo benchmark chay doc lap (`--bench`).
//! - `gui` (cfg windows): giao dien Win32 native.

#![allow(
    clippy::too_many_arguments,
    clippy::type_complexity,
    clippy::redundant_closure,
    clippy::field_reassign_with_default,
    clippy::unnecessary_sort_by,
    clippy::let_unit_value,
    clippy::collapsible_if,
    clippy::manual_range_contains,
    clippy::should_implement_trait,
    clippy::if_same_then_else,
    clippy::match_like_matches_macro
)]

pub mod backup;
pub mod bench;
pub mod channel;
pub mod config;
pub mod crypto;
pub mod db;
pub mod discovery;
#[cfg(windows)]
pub mod gui;
pub mod logging;
pub mod model;
pub mod node;
pub mod protocol;
pub mod pull;
pub mod scan;
pub mod sync;
pub mod util;

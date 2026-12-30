//! Thong diep dieu khien (JSON) va khung du lieu trao doi sau khi ma hoa.

use crate::model::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum Control {
    ClientHello {
        protocol: u32,
        group_id: String,
        device_id: String,
        device_name: String,
        app_version: String,
        revision: u64,
        eph_pub: String,
        nonce: String,
    },
    ServerHello {
        ok: bool,
        #[serde(default)]
        error: Option<String>,
        #[serde(default)]
        device_id: String,
        #[serde(default)]
        device_name: String,
        #[serde(default)]
        app_version: String,
        #[serde(default)]
        revision: u64,
        #[serde(default)]
        eph_pub: Option<String>,
        #[serde(default)]
        nonce: Option<String>,
        #[serde(default)]
        confirm: Option<String>,
    },
    ClientConfirm {
        confirm: String,
    },
    Ping,
    Pong,
    InfoReq,
    InfoResp {
        device_id: String,
        device_name: String,
        app_version: String,
        revision: u64,
        manifest_digest: String,
        active_session: Option<String>,
        folders: Vec<FolderInfo>,
        #[serde(default)]
        group_name: String,
        #[serde(default)]
        coordinator_id: String,
        #[serde(default)]
        coordinator_epoch: u64,
    },
    SessionAvail {
        info: SessionInfo,
    },
    ListSessions {
        after_revision: u64,
    },
    SessionsResp {
        sessions: Vec<SessionInfo>,
        current_revision: u64,
        manifest_digest: String,
        active_session: Option<String>,
    },
    GetSession {
        session_id: String,
    },
    SessionDetailResp {
        detail: Option<SessionDetail>,
    },
    GetManifest {
        revision: u64,
        after_folder: Option<String>,
        after_path: Option<String>,
        limit: u32,
    },
    ManifestPage {
        revision: u64,
        digest: String,
        entries: Vec<FileEntry>,
        folders: Vec<FolderInfo>,
        next: Option<(String, String)>,
        done: bool,
    },
    FetchFile {
        id: u32,
        revision: u64,
        folder_id: String,
        path: String,
        hash: String,
        offset: u64,
    },
    FileStart {
        id: u32,
        size: u64,
        hash: String,
    },
    FileEnd {
        id: u32,
        hash: String,
    },
    FileError {
        id: Option<u32>,
        message: String,
    },
    Error {
        message: String,
    },
    ReportSync {
        session_id: String,
        device_id: String,
        status: String,
        error: Option<String>,
        revision: u64,
        received_bytes: u64,
        total_bytes: u64,
    },
    RequestLock {
        device_id: String,
        base_revision: u64,
        fallback: bool,
        epoch: u64,
    },
    LockResp {
        granted: bool,
        #[serde(default)]
        session_id: String,
        #[serde(default)]
        revision: u64,
        #[serde(default)]
        token: String,
        #[serde(default)]
        coordinator_id: String,
        #[serde(default)]
        epoch: u64,
        #[serde(default)]
        error: Option<String>,
        #[serde(default)]
        active_session: Option<String>,
    },
    CancelLock {
        session_id: String,
    },
    ReserveRevision {
        info: SessionInfo,
    },
    AnnounceSession {
        info: SessionInfo,
    },
    Takeover {
        coordinator_id: String,
        epoch: u64,
    },
}

impl Control {
    /// Thong diep mot chieu (khong co phan hoi).
    pub fn is_notification(&self) -> bool {
        matches!(
            self,
            Control::SessionAvail { .. }
                | Control::ReportSync { .. }
                | Control::CancelLock { .. }
                | Control::AnnounceSession { .. }
                | Control::Takeover { .. }
        )
    }
}

/// Khung da giai ma sau bat tay.
#[derive(Clone, Debug)]
pub enum Frame {
    Ctrl(Control),
    Chunk {
        req_id: u32,
        offset: u64,
        data: Vec<u8>,
    },
}

pub fn encode_ctrl(ctrl: &Control) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(64);
    out.push(0x01);
    serde_json::to_writer(&mut out, ctrl).map_err(|e| format!("encode control loi: {e}"))?;
    Ok(out)
}

pub fn encode_chunk(req_id: u32, offset: u64, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(13 + data.len());
    out.push(0x02);
    out.extend_from_slice(&req_id.to_be_bytes());
    out.extend_from_slice(&offset.to_be_bytes());
    out.extend_from_slice(data);
    out
}

pub fn decode_payload(payload: &[u8]) -> Result<Frame, String> {
    if payload.is_empty() {
        return Err("khung rong".into());
    }
    match payload[0] {
        0x01 => {
            let ctrl: Control = serde_json::from_slice(&payload[1..])
                .map_err(|e| format!("json dieu khien loi: {e}"))?;
            Ok(Frame::Ctrl(ctrl))
        }
        0x02 => {
            if payload.len() < 13 {
                return Err("khung chunk qua ngan".into());
            }
            let req_id = u32::from_be_bytes([payload[1], payload[2], payload[3], payload[4]]);
            let offset = u64::from_be_bytes([
                payload[5],
                payload[6],
                payload[7],
                payload[8],
                payload[9],
                payload[10],
                payload[11],
                payload[12],
            ]);
            Ok(Frame::Chunk {
                req_id,
                offset,
                data: payload[13..].to_vec(),
            })
        }
        b => Err(format!("loai khung khong ho tro: {b}")),
    }
}

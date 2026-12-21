//! Modular MeshCore companion protocol codec and framing (USB serial / TCP / BLE NUS).
//!
//! Security & privacy invariants:
//! - CMD_EXPORT_PRIVATE_KEY (23) and CMD_IMPORT_PRIVATE_KEY (24) are unrepresentable in HostCommand.
//! - MeshCore contact DMs decrypt on the companion radio firmware (no app-layer Noise XX forward
//!   secrecy), so all inbound MeshCore DMs are tagged PrivacyClass::MeshCoreRadioDm (public info
//!   and door-ops only; never private ticket/invite secrets).
//! - Companion radio offline RX buffer defaults to 16 messages; drain_offline_queue polls
//!   SYNC_NEXT_MESSAGE (10) until NO_MORE_MSGS (0x0A).

use thiserror::Error;

pub const BLE_NUS_SERVICE_UUID: &str = "6E400001-B5A3-F393-E0A9-E50E24DCCA9E";
pub const BLE_NUS_RX_UUID: &str = "6E400002-B5A3-F393-E0A9-E50E24DCCA9E";
pub const BLE_NUS_TX_UUID: &str = "6E400003-B5A3-F393-E0A9-E50E24DCCA9E";

pub const SERIAL_HOST_TO_RADIO: u8 = b'<';
pub const SERIAL_RADIO_TO_HOST: u8 = b'>';
pub const MAX_CHANNEL_TEXT_CHARS: usize = 133;
pub const OFFLINE_QUEUE_CAPACITY: usize = 16;
pub const MAX_DRAIN_ITERATIONS: usize = 64;

pub const CMD_APP_START: u8 = 1;
pub const CMD_SEND_TXT_MSG: u8 = 2;
pub const CMD_SEND_CHANNEL_TXT_MSG: u8 = 3;
pub const CMD_GET_CONTACTS: u8 = 4;
pub const CMD_SYNC_NEXT_MESSAGE: u8 = 10;
pub const CMD_EXPORT_PRIVATE_KEY: u8 = 23;
pub const CMD_IMPORT_PRIVATE_KEY: u8 = 24;

pub const RESP_OK: u8 = 0x00;
pub const RESP_ERR: u8 = 0x01;
pub const RESP_CONTACT_START: u8 = 0x02;
pub const RESP_CONTACT: u8 = 0x03;
pub const RESP_CONTACT_END: u8 = 0x04;
pub const RESP_SELF_INFO: u8 = 0x05;
pub const RESP_SENT: u8 = 0x06;
pub const RESP_CONTACT_MSG: u8 = 0x07;
pub const RESP_CHANNEL_MSG: u8 = 0x08;
pub const RESP_NO_MORE_MSGS: u8 = 0x0A;
pub const RESP_CONTACT_MSG_V3: u8 = 0x10;
pub const RESP_CHANNEL_MSG_V3: u8 = 0x11;
pub const PUSH_ACK: u8 = 0x82;
pub const PUSH_MESSAGES_WAITING: u8 = 0x83;
pub const PUSH_ADVERT: u8 = 0x8A;

#[derive(Debug, Error)]
pub enum MeshCoreError {
    #[error("frame truncated")]
    Truncated,
    #[error("invalid serial frame marker 0x{0:02x}")]
    InvalidFrameMarker(u8),
    #[error("frame payload exceeds u16 length limit")]
    FrameTooLarge,
    #[error("unknown radio opcode 0x{0:02x}")]
    UnknownOpcode(u8),
    #[error("invalid UTF-8 in text payload")]
    InvalidUtf8,
    #[error("forbidden key-export/import opcode 0x{0:02x}")]
    ForbiddenKeyOpcode(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameMode {
    SerialTcp,
    BleNus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum TxtType {
    Plain = 0,
    CliData = 1,
    SignedPlain = 2,
    CliCommand = 3,
}

impl TxtType {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::CliData,
            2 => Self::SignedPlain,
            3 => Self::CliCommand,
            _ => Self::Plain,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostCommand {
    AppStart {
        app_ver: u8,
        app_name: String,
    },
    SendTxtMsg {
        txt_type: TxtType,
        attempt: u8,
        timestamp: u32,
        pubkey_prefix: [u8; 6],
        text: String,
    },
    SendChannelTxtMsg {
        channel_idx: u8,
        timestamp: u32,
        text: String,
    },
    GetContacts {
        since: Option<u32>,
    },
    SyncNextMessage,
}

impl HostCommand {
    pub fn encode_payload(&self) -> Result<Vec<u8>, MeshCoreError> {
        let mut out = Vec::new();
        match self {
            Self::AppStart { app_ver, app_name } => {
                out.push(CMD_APP_START);
                out.push(*app_ver);
                out.extend_from_slice(&[0u8; 6]);
                out.extend_from_slice(app_name.as_bytes());
            }
            Self::SendTxtMsg {
                txt_type,
                attempt,
                timestamp,
                pubkey_prefix,
                text,
            } => {
                out.push(CMD_SEND_TXT_MSG);
                out.push(*txt_type as u8);
                out.push(*attempt);
                out.extend_from_slice(&timestamp.to_le_bytes());
                out.extend_from_slice(pubkey_prefix);
                out.extend_from_slice(text.as_bytes());
            }
            Self::SendChannelTxtMsg {
                channel_idx,
                timestamp,
                text,
            } => {
                out.push(CMD_SEND_CHANNEL_TXT_MSG);
                out.push(0x00);
                out.push(*channel_idx);
                out.extend_from_slice(&timestamp.to_le_bytes());
                out.extend_from_slice(text.as_bytes());
            }
            Self::GetContacts { since } => {
                out.push(CMD_GET_CONTACTS);
                if let Some(ts) = since {
                    out.extend_from_slice(&ts.to_le_bytes());
                }
            }
            Self::SyncNextMessage => {
                out.push(CMD_SYNC_NEXT_MESSAGE);
            }
        }
        if out.len() > usize::from(u16::MAX) {
            return Err(MeshCoreError::FrameTooLarge);
        }
        Ok(out)
    }

    pub fn encode_wire(&self, mode: FrameMode) -> Result<Vec<u8>, MeshCoreError> {
        let payload = self.encode_payload()?;
        encode_frame(mode, SERIAL_HOST_TO_RADIO, &payload)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RadioFrame {
    Ok,
    Err {
        code: u8,
    },
    ContactStart {
        count: u32,
    },
    Contact {
        pubkey: [u8; 32],
        name: String,
    },
    ContactEnd {
        last_mod: u32,
    },
    SelfInfo {
        pubkey: [u8; 32],
        name: String,
    },
    Sent {
        flood: bool,
        expected_ack: [u8; 4],
        est_timeout_ms: u32,
    },
    ContactMsg {
        pubkey_prefix: [u8; 6],
        path_len: u8,
        txt_type: TxtType,
        timestamp: u32,
        snr_quarter_db: Option<i8>,
        text: String,
    },
    ChannelMsg {
        channel_idx: u8,
        path_len: u8,
        txt_type: TxtType,
        timestamp: u32,
        snr_quarter_db: Option<i8>,
        text: String,
    },
    NoMoreMsgs,
    PushAck {
        ack: [u8; 4],
    },
    PushMessagesWaiting,
    PushAdvert {
        pubkey: [u8; 32],
    },
}

impl RadioFrame {
    pub fn decode_payload(payload: &[u8]) -> Result<Self, MeshCoreError> {
        let (&opcode, rest) = payload.split_first().ok_or(MeshCoreError::Truncated)?;
        match opcode {
            CMD_EXPORT_PRIVATE_KEY | CMD_IMPORT_PRIVATE_KEY => {
                Err(MeshCoreError::ForbiddenKeyOpcode(opcode))
            }
            RESP_OK => Ok(Self::Ok),
            RESP_ERR => {
                let code = *rest.first().ok_or(MeshCoreError::Truncated)?;
                Ok(Self::Err { code })
            }
            RESP_CONTACT_START => {
                if rest.len() < 4 {
                    return Err(MeshCoreError::Truncated);
                }
                let arr: [u8; 4] = rest[..4].try_into().map_err(|_| MeshCoreError::Truncated)?;
                Ok(Self::ContactStart {
                    count: u32::from_le_bytes(arr),
                })
            }
            RESP_CONTACT => {
                if rest.len() < 32 {
                    return Err(MeshCoreError::Truncated);
                }
                let pubkey: [u8; 32] = rest[..32]
                    .try_into()
                    .map_err(|_| MeshCoreError::Truncated)?;
                let name = decode_cstr(&rest[32..])?;
                Ok(Self::Contact { pubkey, name })
            }
            RESP_CONTACT_END => {
                if rest.len() < 4 {
                    return Err(MeshCoreError::Truncated);
                }
                let arr: [u8; 4] = rest[..4].try_into().map_err(|_| MeshCoreError::Truncated)?;
                Ok(Self::ContactEnd {
                    last_mod: u32::from_le_bytes(arr),
                })
            }
            RESP_SELF_INFO => {
                if rest.len() < 32 {
                    return Err(MeshCoreError::Truncated);
                }
                let pubkey: [u8; 32] = rest[..32]
                    .try_into()
                    .map_err(|_| MeshCoreError::Truncated)?;
                let name = decode_cstr(&rest[32..])?;
                Ok(Self::SelfInfo { pubkey, name })
            }
            RESP_SENT => {
                if rest.len() < 9 {
                    return Err(MeshCoreError::Truncated);
                }
                let flood = rest[0] != 0;
                let expected_ack: [u8; 4] =
                    rest[1..5].try_into().map_err(|_| MeshCoreError::Truncated)?;
                let timeout_bytes: [u8; 4] =
                    rest[5..9].try_into().map_err(|_| MeshCoreError::Truncated)?;
                Ok(Self::Sent {
                    flood,
                    expected_ack,
                    est_timeout_ms: u32::from_le_bytes(timeout_bytes),
                })
            }
            RESP_CONTACT_MSG | RESP_CONTACT_MSG_V3 => {
                let is_v3 = opcode == RESP_CONTACT_MSG_V3;
                let min_len = if is_v3 { 15 } else { 12 };
                if rest.len() < min_len {
                    return Err(MeshCoreError::Truncated);
                }
                let (snr, body) = if is_v3 {
                    (Some(rest[0] as i8), &rest[3..])
                } else {
                    (None, rest)
                };
                let pubkey_prefix: [u8; 6] = body[..6]
                    .try_into()
                    .map_err(|_| MeshCoreError::Truncated)?;
                let path_len = body[6];
                let txt_type = TxtType::from_u8(body[7]);
                let ts_bytes: [u8; 4] = body[8..12]
                    .try_into()
                    .map_err(|_| MeshCoreError::Truncated)?;
                let timestamp = u32::from_le_bytes(ts_bytes);
                let text_start = if txt_type == TxtType::SignedPlain { 16 } else { 12 };
                if body.len() < text_start {
                    return Err(MeshCoreError::Truncated);
                }
                let text = std::str::from_utf8(&body[text_start..])
                    .map_err(|_| MeshCoreError::InvalidUtf8)?
                    .to_string();
                Ok(Self::ContactMsg {
                    pubkey_prefix,
                    path_len,
                    txt_type,
                    timestamp,
                    snr_quarter_db: snr,
                    text,
                })
            }
            RESP_CHANNEL_MSG | RESP_CHANNEL_MSG_V3 => {
                let is_v3 = opcode == RESP_CHANNEL_MSG_V3;
                let min_len = if is_v3 { 10 } else { 7 };
                if rest.len() < min_len {
                    return Err(MeshCoreError::Truncated);
                }
                let (snr, body) = if is_v3 {
                    (Some(rest[0] as i8), &rest[3..])
                } else {
                    (None, rest)
                };
                let channel_idx = body[0];
                let path_len = body[1];
                let txt_type = TxtType::from_u8(body[2]);
                let ts_bytes: [u8; 4] = body[3..7]
                    .try_into()
                    .map_err(|_| MeshCoreError::Truncated)?;
                let timestamp = u32::from_le_bytes(ts_bytes);
                let text = std::str::from_utf8(&body[7..])
                    .map_err(|_| MeshCoreError::InvalidUtf8)?
                    .to_string();
                Ok(Self::ChannelMsg {
                    channel_idx,
                    path_len,
                    txt_type,
                    timestamp,
                    snr_quarter_db: snr,
                    text,
                })
            }
            RESP_NO_MORE_MSGS => Ok(Self::NoMoreMsgs),
            PUSH_ACK => {
                if rest.len() < 4 {
                    return Err(MeshCoreError::Truncated);
                }
                let ack: [u8; 4] = rest[..4].try_into().map_err(|_| MeshCoreError::Truncated)?;
                Ok(Self::PushAck { ack })
            }
            PUSH_MESSAGES_WAITING => Ok(Self::PushMessagesWaiting),
            PUSH_ADVERT => {
                if rest.len() < 32 {
                    return Err(MeshCoreError::Truncated);
                }
                let pubkey: [u8; 32] = rest[..32]
                    .try_into()
                    .map_err(|_| MeshCoreError::Truncated)?;
                Ok(Self::PushAdvert { pubkey })
            }
            other => Err(MeshCoreError::UnknownOpcode(other)),
        }
    }

    pub fn encode_wire(&self, mode: FrameMode) -> Result<Vec<u8>, MeshCoreError> {
        let mut p = Vec::new();
        match self {
            Self::Ok => p.push(RESP_OK),
            Self::Err { code } => {
                p.push(RESP_ERR);
                p.push(*code);
            }
            Self::ContactStart { count } => {
                p.push(RESP_CONTACT_START);
                p.extend_from_slice(&count.to_le_bytes());
            }
            Self::Contact { pubkey, name } => {
                p.push(RESP_CONTACT);
                p.extend_from_slice(pubkey);
                p.extend_from_slice(name.as_bytes());
            }
            Self::ContactEnd { last_mod } => {
                p.push(RESP_CONTACT_END);
                p.extend_from_slice(&last_mod.to_le_bytes());
            }
            Self::SelfInfo { pubkey, name } => {
                p.push(RESP_SELF_INFO);
                p.extend_from_slice(pubkey);
                p.extend_from_slice(name.as_bytes());
            }
            Self::Sent {
                flood,
                expected_ack,
                est_timeout_ms,
            } => {
                p.push(RESP_SENT);
                p.push(u8::from(*flood));
                p.extend_from_slice(expected_ack);
                p.extend_from_slice(&est_timeout_ms.to_le_bytes());
            }
            Self::ContactMsg {
                pubkey_prefix,
                path_len,
                txt_type,
                timestamp,
                snr_quarter_db,
                text,
            } => {
                if let Some(snr) = snr_quarter_db {
                    p.push(RESP_CONTACT_MSG_V3);
                    p.push(*snr as u8);
                    p.extend_from_slice(&[0u8; 2]);
                } else {
                    p.push(RESP_CONTACT_MSG);
                }
                p.extend_from_slice(pubkey_prefix);
                p.push(*path_len);
                p.push(*txt_type as u8);
                p.extend_from_slice(&timestamp.to_le_bytes());
                if *txt_type == TxtType::SignedPlain {
                    p.extend_from_slice(&[0u8; 4]);
                }
                p.extend_from_slice(text.as_bytes());
            }
            Self::ChannelMsg {
                channel_idx,
                path_len,
                txt_type,
                timestamp,
                snr_quarter_db,
                text,
            } => {
                if let Some(snr) = snr_quarter_db {
                    p.push(RESP_CHANNEL_MSG_V3);
                    p.push(*snr as u8);
                    p.extend_from_slice(&[0u8; 2]);
                } else {
                    p.push(RESP_CHANNEL_MSG);
                }
                p.push(*channel_idx);
                p.push(*path_len);
                p.push(*txt_type as u8);
                p.extend_from_slice(&timestamp.to_le_bytes());
                p.extend_from_slice(text.as_bytes());
            }
            Self::NoMoreMsgs => p.push(RESP_NO_MORE_MSGS),
            Self::PushAck { ack } => {
                p.push(PUSH_ACK);
                p.extend_from_slice(ack);
            }
            Self::PushMessagesWaiting => p.push(PUSH_MESSAGES_WAITING),
            Self::PushAdvert { pubkey } => {
                p.push(PUSH_ADVERT);
                p.extend_from_slice(pubkey);
            }
        }
        encode_frame(mode, SERIAL_RADIO_TO_HOST, &p)
    }
}

fn decode_cstr(bytes: &[u8]) -> Result<String, MeshCoreError> {
    let trimmed = bytes.split(|&b| b == 0).next().unwrap_or(bytes);
    std::str::from_utf8(trimmed)
        .map(ToString::to_string)
        .map_err(|_| MeshCoreError::InvalidUtf8)
}

pub fn encode_frame(mode: FrameMode, marker: u8, payload: &[u8]) -> Result<Vec<u8>, MeshCoreError> {
    let len = u16::try_from(payload.len()).map_err(|_| MeshCoreError::FrameTooLarge)?;
    match mode {
        FrameMode::BleNus => Ok(payload.to_vec()),
        FrameMode::SerialTcp => {
            let mut out = Vec::with_capacity(3 + payload.len());
            out.push(marker);
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(payload);
            Ok(out)
        }
    }
}

#[derive(Debug, Default)]
pub struct FrameDecoder {
    buf: Vec<u8>,
}

impl FrameDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    pub fn next_radio_frame(&mut self, mode: FrameMode) -> Result<Option<RadioFrame>, MeshCoreError> {
        match mode {
            FrameMode::BleNus => {
                if self.buf.is_empty() {
                    return Ok(None);
                }
                let raw = std::mem::take(&mut self.buf);
                Ok(Some(RadioFrame::decode_payload(&raw)?))
            }
            FrameMode::SerialTcp => {
                if self.buf.len() < 3 {
                    return Ok(None);
                }
                if self.buf[0] != SERIAL_RADIO_TO_HOST {
                    let bad = self.buf[0];
                    self.buf.clear();
                    return Err(MeshCoreError::InvalidFrameMarker(bad));
                }
                let len = usize::from(u16::from_le_bytes([self.buf[1], self.buf[2]]));
                if self.buf.len() < 3 + len {
                    return Ok(None);
                }
                let payload = self.buf[3..3 + len].to_vec();
                self.buf.drain(..3 + len);
                Ok(Some(RadioFrame::decode_payload(&payload)?))
            }
        }
    }
}

pub fn chunk_channel_text(text: &str) -> Vec<String> {
    if text.chars().count() <= MAX_CHANNEL_TEXT_CHARS {
        return vec![text.to_string()];
    }
    let body_cap = MAX_CHANNEL_TEXT_CHARS.saturating_sub(8);
    let chars: Vec<char> = text.chars().collect();
    let total = chars.len().div_ceil(body_cap);
    chars
        .chunks(body_cap)
        .enumerate()
        .map(|(i, chunk)| {
            let body: String = chunk.iter().collect();
            format!("[{}/{}] {body}", i + 1, total)
        })
        .collect()
}

pub fn drain_offline_queue<F>(mut exchange: F) -> Result<Vec<RadioFrame>, MeshCoreError>
where
    F: FnMut(&HostCommand) -> Result<RadioFrame, MeshCoreError>,
{
    let mut drained = Vec::new();
    for _ in 0..MAX_DRAIN_ITERATIONS {
        let frame = exchange(&HostCommand::SyncNextMessage)?;
        match frame {
            RadioFrame::NoMoreMsgs => break,
            RadioFrame::Ok
            | RadioFrame::Err { .. }
            | RadioFrame::ContactStart { .. }
            | RadioFrame::Contact { .. }
            | RadioFrame::ContactEnd { .. }
            | RadioFrame::SelfInfo { .. }
            | RadioFrame::Sent { .. }
            | RadioFrame::ContactMsg { .. }
            | RadioFrame::ChannelMsg { .. }
            | RadioFrame::PushAdvert { .. }
            | RadioFrame::PushAck { .. }
            | RadioFrame::PushMessagesWaiting => drained.push(frame),
        }
    }
    Ok(drained)
}

//! Bitchat v2.0 binary packet codec, fragmentation, and Noise_XX_25519_ChaChaPoly_SHA256 DM sessions.
//!
//! Wire conventions (verified against permissionlesstech/bitchat & bitchat-android):
//! - Peer ID = first 8 bytes of SHA-256(Noise static X25519 public key).
//! - Packet header (v2):
//!   version(1)=2 | msg_type(1) | ttl(1) | timestamp_ms(8 BE) | flags(1) | payload_len(4 BE)
//!   | sender_id(8) | [recipient_id(8) if HAS_RECIPIENT] | payload | [signature(64) if HAS_SIGNATURE]
//! - Noise XX handshake travels in packet type 0x10; encrypted DMs in 0x11.
//! - Encrypted inner payloads are padded to 256-byte buckets and protected by a
//!   1024-nonce sliding replay window (updated only after AEAD verification succeeds).
//! - Fragments (0x20) cap payload slices at 469 bytes with bounded reassembly (128 active, 30 s TTL, 1 MiB cap).

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use sha2::{Digest, Sha256};
use snow::{Builder, HandshakeState, StatelessTransportState};
use std::collections::HashMap;
use subtle::ConstantTimeEq;
use thiserror::Error;

pub const BITCHAT_VERSION_V2: u8 = 2;
pub const FLAG_HAS_RECIPIENT: u8 = 0x01;
pub const FLAG_HAS_SIGNATURE: u8 = 0x02;
pub const FLAG_IS_COMPRESSED: u8 = 0x04;

pub const PADDING_BUCKET_BYTES: usize = 256;
pub const MAX_FRAGMENT_PAYLOAD: usize = 469;
pub const MAX_HANDSHAKE_BYTES: usize = 2048;
pub const MAX_BLE_CONTENT_UTF8: usize = 255;
pub const MAX_ACTIVE_ASSEMBLIES: usize = 128;
pub const ASSEMBLY_TIMEOUT_MS: u64 = 30_000;
pub const MAX_REASSEMBLED_BYTES: usize = 1024 * 1024;
pub const SESSION_REKEY_AGE_MS: u64 = 24 * 60 * 60 * 1000;
pub const SESSION_REKEY_MESSAGES: u64 = 1_000_000_000;
pub const REPLAY_WINDOW_SIZE: u64 = 1024;

const NOISE_PATTERN: &str = "Noise_XX_25519_ChaChaPoly_SHA256";
const MAX_NOISE_BUF: usize = 65_535;

/// Known Curve25519 low-order points that must be rejected for static public keys.
const LOW_ORDER_POINTS: [[u8; 32]; 7] = [
    [0x00; 32],
    [0x01, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [0xe0, 0xeb, 0x7a, 0x7c, 0x3b, 0x41, 0xb8, 0xae, 0x16, 0x56, 0xe3, 0xfa, 0xf1, 0x9f, 0xc4, 0x6a, 0xda, 0x09, 0x8d, 0xeb, 0x9c, 0x32, 0xb1, 0xfd, 0x86, 0x62, 0x05, 0x16, 0x5f, 0x49, 0xb8, 0x00],
    [0x5f, 0x9c, 0x95, 0xbc, 0xa3, 0x50, 0x8c, 0x24, 0xb1, 0xd0, 0xb1, 0x55, 0x9c, 0x83, 0xef, 0x5b, 0x04, 0x44, 0x5c, 0xc4, 0x58, 0x1c, 0x8e, 0x86, 0xd8, 0x22, 0x4e, 0xdd, 0xd0, 0x9f, 0x11, 0x57],
    [0xec, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f],
    [0xed, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f],
    [0xee, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f],
];

#[derive(Debug, Error)]
pub enum BitchatError {
    #[error("packet truncated")]
    Truncated,
    #[error("unsupported packet version {0}")]
    UnsupportedVersion(u8),
    #[error("unknown packet type 0x{0:02x}")]
    UnknownPacketType(u8),
    #[error("invalid low-order or zero Curve25519 public key")]
    InvalidNoisePubKey,
    #[error("invalid peer id hex")]
    InvalidPeerIdHex,
    #[error("invalid signature")]
    InvalidSignature,
    #[error("peer identity mismatch between sender_id and Noise static key")]
    PeerIdentityMismatch,
    #[error("invalid TLV encoding: {0}")]
    InvalidTlv(&'static str),
    #[error("content exceeds 255-byte BLE UTF-8 cap")]
    ContentTooLong,
    #[error("invalid padding")]
    InvalidPadding,
    #[error("fragment error: {0}")]
    Fragment(&'static str),
    #[error("handshake frame exceeds 2 KiB cap")]
    HandshakeTooLarge,
    #[error("session not established for peer")]
    SessionNotReady,
    #[error("replay or stale nonce rejected: {0}")]
    ReplayRejected(u64),
    #[error("noise protocol error: {0}")]
    Noise(String),
}

/// Parse-don't-validate 32-byte Curve25519 static public key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NoisePubKey([u8; 32]);

impl NoisePubKey {
    pub fn from_bytes(bytes: [u8; 32]) -> Result<Self, BitchatError> {
        let mut bad = 0u8;
        for low in &LOW_ORDER_POINTS {
            bad |= bytes.ct_eq(low).unwrap_u8();
        }
        if bad != 0 {
            return Err(BitchatError::InvalidNoisePubKey);
        }
        Ok(Self(bytes))
    }

    pub fn from_slice(slice: &[u8]) -> Result<Self, BitchatError> {
        let arr: [u8; 32] = slice.try_into().map_err(|_| BitchatError::InvalidNoisePubKey)?;
        Self::from_bytes(arr)
    }

    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

/// Parse-don't-validate 8-byte Bitchat peer ID: SHA-256(noise_static_pub)[0..8].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PeerId([u8; 8]);

impl PeerId {
    pub const fn from_bytes(bytes: [u8; 8]) -> Self {
        Self(bytes)
    }

    pub fn from_noise_pub(pub_key: &NoisePubKey) -> Self {
        let digest = Sha256::digest(pub_key.as_bytes());
        let mut id = [0u8; 8];
        id.copy_from_slice(&digest[..8]);
        Self(id)
    }

    pub fn from_hex(s: &str) -> Result<Self, BitchatError> {
        let raw = hex::decode(s).map_err(|_| BitchatError::InvalidPeerIdHex)?;
        let arr: [u8; 8] = raw.try_into().map_err(|_| BitchatError::InvalidPeerIdHex)?;
        Ok(Self(arr))
    }

    pub const fn as_bytes(&self) -> &[u8; 8] {
        &self.0
    }

    pub fn to_hex(&self) -> String {
        hex::encode(self.0)
    }
}

impl std::fmt::Display for PeerId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// Discriminated union of Bitchat v2.0 packet types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PacketType {
    Announce = 0x01,
    Message = 0x02,
    Leave = 0x03,
    NoiseHandshake = 0x10,
    NoiseEncrypted = 0x11,
    Fragment = 0x20,
    RequestSync = 0x21,
}

impl PacketType {
    pub fn from_u8(v: u8) -> Result<Self, BitchatError> {
        match v {
            0x01 => Ok(Self::Announce),
            0x02 => Ok(Self::Message),
            0x03 => Ok(Self::Leave),
            0x10 => Ok(Self::NoiseHandshake),
            0x11 => Ok(Self::NoiseEncrypted),
            0x20 => Ok(Self::Fragment),
            0x21 => Ok(Self::RequestSync),
            other => Err(BitchatError::UnknownPacketType(other)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BitchatPacket {
    pub msg_type: PacketType,
    pub ttl: u8,
    pub timestamp_ms: u64,
    pub sender_id: PeerId,
    pub recipient_id: Option<PeerId>,
    pub payload: Vec<u8>,
    pub signature: Option<[u8; 64]>,
}

impl BitchatPacket {
    fn signing_preimage(&self) -> Result<Vec<u8>, BitchatError> {
        let payload_len = u32::try_from(self.payload.len()).map_err(|_| BitchatError::Fragment("payload too large"))?;
        let mut flags = 0u8;
        if self.recipient_id.is_some() {
            flags |= FLAG_HAS_RECIPIENT;
        }
        let mut buf = Vec::with_capacity(24 + 8 + self.payload.len());
        buf.push(BITCHAT_VERSION_V2);
        buf.push(self.msg_type as u8);
        buf.push(self.ttl);
        buf.extend_from_slice(&self.timestamp_ms.to_be_bytes());
        buf.push(flags);
        buf.extend_from_slice(&payload_len.to_be_bytes());
        buf.extend_from_slice(self.sender_id.as_bytes());
        if let Some(rcpt) = self.recipient_id {
            buf.extend_from_slice(rcpt.as_bytes());
        }
        buf.extend_from_slice(&self.payload);
        Ok(buf)
    }

    pub fn encode(&self, sign_with: Option<&SigningKey>) -> Result<Vec<u8>, BitchatError> {
        let payload_len = u32::try_from(self.payload.len()).map_err(|_| BitchatError::Fragment("payload too large"))?;
        let sig_bytes = if let Some(key) = sign_with {
            let preimage = self.signing_preimage()?;
            Some(key.sign(&preimage).to_bytes())
        } else {
            self.signature
        };
        let mut flags = 0u8;
        if self.recipient_id.is_some() {
            flags |= FLAG_HAS_RECIPIENT;
        }
        if sig_bytes.is_some() {
            flags |= FLAG_HAS_SIGNATURE;
        }
        let cap = 24 + usize::from(self.recipient_id.is_some()) * 8 + self.payload.len() + usize::from(sig_bytes.is_some()) * 64;
        let mut out = Vec::with_capacity(cap);
        out.push(BITCHAT_VERSION_V2);
        out.push(self.msg_type as u8);
        out.push(self.ttl);
        out.extend_from_slice(&self.timestamp_ms.to_be_bytes());
        out.push(flags);
        out.extend_from_slice(&payload_len.to_be_bytes());
        out.extend_from_slice(self.sender_id.as_bytes());
        if let Some(rcpt) = self.recipient_id {
            out.extend_from_slice(rcpt.as_bytes());
        }
        out.extend_from_slice(&self.payload);
        if let Some(sig) = sig_bytes {
            out.extend_from_slice(&sig);
        }
        Ok(out)
    }

    pub fn decode(wire: &[u8]) -> Result<Self, BitchatError> {
        if wire.len() < 24 {
            return Err(BitchatError::Truncated);
        }
        let version = wire[0];
        if version != BITCHAT_VERSION_V2 {
            return Err(BitchatError::UnsupportedVersion(version));
        }
        let msg_type = PacketType::from_u8(wire[1])?;
        let ttl = wire[2];
        let ts_bytes: [u8; 8] = wire[3..11].try_into().map_err(|_| BitchatError::Truncated)?;
        let timestamp_ms = u64::from_be_bytes(ts_bytes);
        let flags = wire[11];
        let len_bytes: [u8; 4] = wire[12..16].try_into().map_err(|_| BitchatError::Truncated)?;
        let payload_len = u32::from_be_bytes(len_bytes) as usize;
        let sender_bytes: [u8; 8] = wire[16..24].try_into().map_err(|_| BitchatError::Truncated)?;
        let sender_id = PeerId::from_bytes(sender_bytes);

        let mut cursor = 24usize;
        let recipient_id = if (flags & FLAG_HAS_RECIPIENT) != 0 {
            let end = cursor.checked_add(8).ok_or(BitchatError::Truncated)?;
            if wire.len() < end {
                return Err(BitchatError::Truncated);
            }
            let arr: [u8; 8] = wire[cursor..end].try_into().map_err(|_| BitchatError::Truncated)?;
            cursor = end;
            Some(PeerId::from_bytes(arr))
        } else {
            None
        };

        let payload_end = cursor.checked_add(payload_len).ok_or(BitchatError::Truncated)?;
        if wire.len() < payload_end {
            return Err(BitchatError::Truncated);
        }
        let payload = wire[cursor..payload_end].to_vec();
        cursor = payload_end;

        let signature = if (flags & FLAG_HAS_SIGNATURE) != 0 {
            let sig_end = cursor.checked_add(64).ok_or(BitchatError::Truncated)?;
            if wire.len() < sig_end {
                return Err(BitchatError::Truncated);
            }
            let arr: [u8; 64] = wire[cursor..sig_end].try_into().map_err(|_| BitchatError::Truncated)?;
            Some(arr)
        } else {
            None
        };

        Ok(Self {
            msg_type,
            ttl,
            timestamp_ms,
            sender_id,
            recipient_id,
            payload,
            signature,
        })
    }

    pub fn verify_signature(&self, verifying_key: &VerifyingKey) -> Result<(), BitchatError> {
        let sig_bytes = self.signature.ok_or(BitchatError::InvalidSignature)?;
        let sig = Signature::from_bytes(&sig_bytes);
        let preimage = self.signing_preimage()?;
        verifying_key
            .verify(&preimage, &sig)
            .map_err(|_| BitchatError::InvalidSignature)
    }
}

/// Verified Bitchat ANNOUNCE (0x01) TLV payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnnouncePayload {
    pub nickname: String,
    pub noise_pub: NoisePubKey,
    pub signing_pub: [u8; 32],
}

impl AnnouncePayload {
    pub fn encode(&self) -> Result<Vec<u8>, BitchatError> {
        let nick_bytes = self.nickname.as_bytes();
        let nick_len = u8::try_from(nick_bytes.len()).map_err(|_| BitchatError::InvalidTlv("nickname > 255 bytes"))?;
        let mut out = Vec::with_capacity(2 + nick_bytes.len() + 34 + 34);
        out.push(0x01);
        out.push(nick_len);
        out.extend_from_slice(nick_bytes);
        out.push(0x02);
        out.push(32);
        out.extend_from_slice(self.noise_pub.as_bytes());
        out.push(0x03);
        out.push(32);
        out.extend_from_slice(&self.signing_pub);
        Ok(out)
    }

    pub fn decode_and_verify(pkt: &BitchatPacket) -> Result<Self, BitchatError> {
        if pkt.msg_type != PacketType::Announce {
            return Err(BitchatError::InvalidTlv("expected Announce packet"));
        }
        let mut cursor = 0usize;
        let data = &pkt.payload;
        let mut nickname: Option<String> = None;
        let mut noise_pub: Option<NoisePubKey> = None;
        let mut signing_pub: Option<[u8; 32]> = None;

        while cursor < data.len() {
            if cursor + 2 > data.len() {
                return Err(BitchatError::InvalidTlv("truncated TLV header"));
            }
            let tag = data[cursor];
            let len = usize::from(data[cursor + 1]);
            cursor += 2;
            let end = cursor.checked_add(len).ok_or(BitchatError::InvalidTlv("TLV overflow"))?;
            if end > data.len() {
                return Err(BitchatError::InvalidTlv("truncated TLV value"));
            }
            let val = &data[cursor..end];
            cursor = end;
            match tag {
                0x01 => {
                    let s = std::str::from_utf8(val).map_err(|_| BitchatError::InvalidTlv("nickname not UTF-8"))?;
                    nickname = Some(s.to_string());
                }
                0x02 => noise_pub = Some(NoisePubKey::from_slice(val)?),
                0x03 => {
                    let arr: [u8; 32] = val.try_into().map_err(|_| BitchatError::InvalidTlv("signing key != 32 bytes"))?;
                    signing_pub = Some(arr);
                }
                _ => return Err(BitchatError::InvalidTlv("unknown announce TLV tag")),
            }
        }

        let nickname = nickname.ok_or(BitchatError::InvalidTlv("missing nickname"))?;
        let noise_pub = noise_pub.ok_or(BitchatError::InvalidTlv("missing noise pubkey"))?;
        let signing_pub = signing_pub.ok_or(BitchatError::InvalidTlv("missing signing pubkey"))?;

        if PeerId::from_noise_pub(&noise_pub) != pkt.sender_id {
            return Err(BitchatError::PeerIdentityMismatch);
        }
        let vk = VerifyingKey::from_bytes(&signing_pub).map_err(|_| BitchatError::InvalidSignature)?;
        pkt.verify_signature(&vk)?;

        Ok(Self {
            nickname,
            noise_pub,
            signing_pub,
        })
    }
}

/// Inner Noise DM payload discriminated union (carried inside 0x11 NoiseEncrypted).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoisePayload {
    PrivateMessage { message_id: String, content: String },
    Delivered { message_id: String },
    ReadReceipt { message_id: String },
}

impl NoisePayload {
    pub fn encode(&self) -> Result<Vec<u8>, BitchatError> {
        match self {
            Self::PrivateMessage { message_id, content } => {
                if content.len() > MAX_BLE_CONTENT_UTF8 {
                    return Err(BitchatError::ContentTooLong);
                }
                let id_len = u8::try_from(message_id.len()).map_err(|_| BitchatError::InvalidTlv("message_id > 255 bytes"))?;
                let content_len = u8::try_from(content.len()).map_err(|_| BitchatError::ContentTooLong)?;
                let mut out = Vec::with_capacity(1 + 2 + message_id.len() + 2 + content.len());
                out.push(0x01);
                out.push(0x00);
                out.push(id_len);
                out.extend_from_slice(message_id.as_bytes());
                out.push(0x01);
                out.push(content_len);
                out.extend_from_slice(content.as_bytes());
                Ok(out)
            }
            Self::Delivered { message_id } => Self::encode_receipt(0x02, message_id),
            Self::ReadReceipt { message_id } => Self::encode_receipt(0x03, message_id),
        }
    }

    fn encode_receipt(kind: u8, message_id: &str) -> Result<Vec<u8>, BitchatError> {
        let id_len = u8::try_from(message_id.len()).map_err(|_| BitchatError::InvalidTlv("message_id > 255 bytes"))?;
        let mut out = Vec::with_capacity(3 + message_id.len());
        out.push(kind);
        out.push(0x00);
        out.push(id_len);
        out.extend_from_slice(message_id.as_bytes());
        Ok(out)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, BitchatError> {
        let (&kind, rest) = bytes.split_first().ok_or(BitchatError::InvalidTlv("empty noise payload"))?;
        let mut cursor = 0usize;
        let mut message_id: Option<String> = None;
        let mut content: Option<String> = None;

        while cursor < rest.len() {
            if cursor + 2 > rest.len() {
                return Err(BitchatError::InvalidTlv("truncated inner TLV"));
            }
            let tag = rest[cursor];
            let len = usize::from(rest[cursor + 1]);
            cursor += 2;
            let end = cursor.checked_add(len).ok_or(BitchatError::InvalidTlv("TLV overflow"))?;
            if end > rest.len() {
                return Err(BitchatError::InvalidTlv("truncated inner TLV value"));
            }
            let s = std::str::from_utf8(&rest[cursor..end]).map_err(|_| BitchatError::InvalidTlv("inner TLV not UTF-8"))?.to_string();
            cursor = end;
            match tag {
                0x00 => message_id = Some(s),
                0x01 => {
                    if s.len() > MAX_BLE_CONTENT_UTF8 {
                        return Err(BitchatError::ContentTooLong);
                    }
                    content = Some(s);
                }
                _ => return Err(BitchatError::InvalidTlv("unknown BLE inner TLV tag")),
            }
        }

        let message_id = message_id.ok_or(BitchatError::InvalidTlv("missing message_id"))?;
        match kind {
            0x01 => {
                let content = content.ok_or(BitchatError::InvalidTlv("missing content"))?;
                Ok(Self::PrivateMessage { message_id, content })
            }
            0x02 => Ok(Self::Delivered { message_id }),
            0x03 => Ok(Self::ReadReceipt { message_id }),
            _ => Err(BitchatError::InvalidTlv("unknown noise payload kind")),
        }
    }
}

/// Pad plaintext to a multiple of 256 bytes using a 2-byte big-endian length prefix + zero fill.
pub fn pad_bucket(plain: &[u8]) -> Result<Vec<u8>, BitchatError> {
    let len_u16 = u16::try_from(plain.len()).map_err(|_| BitchatError::InvalidPadding)?;
    let raw_len = 2 + plain.len();
    let padded_len = raw_len.div_ceil(PADDING_BUCKET_BYTES) * PADDING_BUCKET_BYTES;
    let mut out = vec![0u8; padded_len];
    out[..2].copy_from_slice(&len_u16.to_be_bytes());
    out[2..2 + plain.len()].copy_from_slice(plain);
    Ok(out)
}

pub fn unpad_bucket(padded: &[u8]) -> Result<Vec<u8>, BitchatError> {
    if padded.len() < 2 || !padded.len().is_multiple_of(PADDING_BUCKET_BYTES) {
        return Err(BitchatError::InvalidPadding);
    }
    let len = usize::from(u16::from_be_bytes([padded[0], padded[1]]));
    if 2 + len > padded.len() {
        return Err(BitchatError::InvalidPadding);
    }
    Ok(padded[2..2 + len].to_vec())
}

/// Split an encoded Bitchat packet into <= 469-byte fragment payloads (type 0x20).
pub fn fragment_packet(
    fragment_id: [u8; 8],
    sender_id: PeerId,
    recipient_id: Option<PeerId>,
    timestamp_ms: u64,
    wire: &[u8],
) -> Result<Vec<BitchatPacket>, BitchatError> {
    if wire.is_empty() || wire.len() > MAX_REASSEMBLED_BYTES {
        return Err(BitchatError::Fragment("invalid wire length"));
    }
    let chunk_data_cap = MAX_FRAGMENT_PAYLOAD.saturating_sub(12);
    let chunks: Vec<&[u8]> = wire.chunks(chunk_data_cap).collect();
    let total = u16::try_from(chunks.len()).map_err(|_| BitchatError::Fragment("too many fragments"))?;
    let mut out = Vec::with_capacity(chunks.len());
    for (idx, chunk) in chunks.into_iter().enumerate() {
        let index = u16::try_from(idx).map_err(|_| BitchatError::Fragment("index overflow"))?;
        let mut payload = Vec::with_capacity(12 + chunk.len());
        payload.extend_from_slice(&fragment_id);
        payload.extend_from_slice(&index.to_be_bytes());
        payload.extend_from_slice(&total.to_be_bytes());
        payload.extend_from_slice(chunk);
        out.push(BitchatPacket {
            msg_type: PacketType::Fragment,
            ttl: 3,
            timestamp_ms,
            sender_id,
            recipient_id,
            payload,
            signature: None,
        });
    }
    Ok(out)
}

struct PendingAssembly {
    created_ms: u64,
    total: usize,
    parts: Vec<Option<Vec<u8>>>,
    received: usize,
    total_bytes: usize,
}

#[derive(Default)]
pub struct FragmentReassembler {
    active: HashMap<[u8; 8], PendingAssembly>,
}

impl FragmentReassembler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn ingest(&mut self, pkt: &BitchatPacket, now_ms: u64) -> Result<Option<Vec<u8>>, BitchatError> {
        if pkt.msg_type != PacketType::Fragment {
            return Err(BitchatError::Fragment("not a fragment packet"));
        }
        self.evict_expired(now_ms);
        if pkt.payload.len() < 12 {
            return Err(BitchatError::Fragment("truncated fragment header"));
        }
        let frag_id: [u8; 8] = pkt.payload[..8].try_into().map_err(|_| BitchatError::Fragment("fragment id"))?;
        let index = usize::from(u16::from_be_bytes([pkt.payload[8], pkt.payload[9]]));
        let total = usize::from(u16::from_be_bytes([pkt.payload[10], pkt.payload[11]]));
        if total == 0 || index >= total {
            return Err(BitchatError::Fragment("invalid fragment bounds"));
        }
        let chunk = &pkt.payload[12..];

        if !self.active.contains_key(&frag_id) && self.active.len() >= MAX_ACTIVE_ASSEMBLIES {
            return Err(BitchatError::Fragment("assembly table full"));
        }
        let entry = self.active.entry(frag_id).or_insert_with(|| PendingAssembly {
            created_ms: now_ms,
            total,
            parts: vec![None; total],
            received: 0,
            total_bytes: 0,
        });
        if entry.total != total {
            return Err(BitchatError::Fragment("mismatched fragment total"));
        }
        if entry.parts[index].is_none() {
            let new_bytes = entry.total_bytes.checked_add(chunk.len()).ok_or(BitchatError::Fragment("size overflow"))?;
            if new_bytes > MAX_REASSEMBLED_BYTES {
                self.active.remove(&frag_id);
                return Err(BitchatError::Fragment("reassembled packet exceeds 1 MiB"));
            }
            entry.total_bytes = new_bytes;
            entry.parts[index] = Some(chunk.to_vec());
            entry.received += 1;
        }

        if entry.received == entry.total {
            if let Some(done) = self.active.remove(&frag_id) {
                let mut assembled = Vec::with_capacity(done.total_bytes);
                for part in done.parts.into_iter().flatten() {
                    assembled.extend_from_slice(&part);
                }
                return Ok(Some(assembled));
            }
        }
        Ok(None)
    }

    fn evict_expired(&mut self, now_ms: u64) {
        self.active.retain(|_, a| now_ms.saturating_sub(a.created_ms) <= ASSEMBLY_TIMEOUT_MS);
    }
}

/// 1024-nonce sliding replay window (RFC 6479 style bitmap).
#[derive(Debug, Clone)]
pub struct ReplayWindow {
    highest: u64,
    initialized: bool,
    bitmap: [u64; 16],
}

impl Default for ReplayWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl ReplayWindow {
    pub const fn new() -> Self {
        Self {
            highest: 0,
            initialized: false,
            bitmap: [0u64; 16],
        }
    }

    pub fn would_accept(&self, nonce: u64) -> bool {
        if !self.initialized || nonce > self.highest {
            return true;
        }
        let delta = self.highest - nonce;
        if delta >= REPLAY_WINDOW_SIZE {
            return false;
        }
        let word = (delta / 64) as usize;
        let bit = delta % 64;
        (self.bitmap[word] & (1u64 << bit)) == 0
    }

    /// Record a nonce AFTER AEAD authentication succeeds.
    pub fn record(&mut self, nonce: u64) -> Result<(), BitchatError> {
        if !self.would_accept(nonce) {
            return Err(BitchatError::ReplayRejected(nonce));
        }
        if !self.initialized {
            self.initialized = true;
            self.highest = nonce;
            self.bitmap = [0u64; 16];
            self.bitmap[0] = 1;
            return Ok(());
        }
        if nonce > self.highest {
            let shift = nonce - self.highest;
            self.shift_left(shift);
            self.highest = nonce;
            self.bitmap[0] |= 1;
        } else {
            let delta = self.highest - nonce;
            let word = (delta / 64) as usize;
            let bit = delta % 64;
            self.bitmap[word] |= 1u64 << bit;
        }
        Ok(())
    }

    fn shift_left(&mut self, shift: u64) {
        if shift >= REPLAY_WINDOW_SIZE {
            self.bitmap = [0u64; 16];
            return;
        }
        let word_shift = (shift / 64) as usize;
        let bit_shift = (shift % 64) as u32;
        let mut next = [0u64; 16];
        for (i, slot) in next.iter_mut().enumerate().skip(word_shift) {
            let src = i - word_shift;
            let mut val = self.bitmap[src] << bit_shift;
            if bit_shift > 0 && src > 0 {
                val |= self.bitmap[src - 1] >> (64 - bit_shift);
            }
            *slot = val;
        }
        self.bitmap = next;
    }
}

/// Local Noise static keypair (Curve25519).
#[derive(Clone)]
pub struct NoiseIdentity {
    private: Vec<u8>,
    public: NoisePubKey,
    peer_id: PeerId,
}

impl NoiseIdentity {
    pub fn generate() -> Result<Self, BitchatError> {
        let params = NOISE_PATTERN.parse().map_err(|e: snow::Error| BitchatError::Noise(e.to_string()))?;
        let kp = Builder::new(params).generate_keypair().map_err(|e| BitchatError::Noise(e.to_string()))?;
        let public = NoisePubKey::from_slice(&kp.public)?;
        let peer_id = PeerId::from_noise_pub(&public);
        Ok(Self { private: kp.private, public, peer_id })
    }

    pub const fn public_key(&self) -> NoisePubKey {
        self.public
    }

    pub const fn peer_id(&self) -> PeerId {
        self.peer_id
    }
}

struct EstablishedSession {
    transport: StatelessTransportState,
    remote_static: NoisePubKey,
    established_ms: u64,
    send_nonce: u64,
    messages_total: u64,
    replay: ReplayWindow,
}

enum PeerSessionState {
    Handshaking(Box<HandshakeState>),
    Established(Box<EstablishedSession>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandshakeOutcome {
    SendMessage(Vec<u8>),
    Established {
        reply: Option<Vec<u8>>,
        remote_static: NoisePubKey,
    },
}

/// Manages Noise_XX_25519_ChaChaPoly_SHA256 DM sessions keyed by 8-byte PeerId.
pub struct NoiseSessionManager {
    local: NoiseIdentity,
    pinned_keys: HashMap<PeerId, NoisePubKey>,
    sessions: HashMap<PeerId, PeerSessionState>,
}

impl NoiseSessionManager {
    pub fn new(local: NoiseIdentity) -> Self {
        Self {
            local,
            pinned_keys: HashMap::new(),
            sessions: HashMap::new(),
        }
    }

    pub const fn local_peer_id(&self) -> PeerId {
        self.local.peer_id()
    }

    pub const fn local_public_key(&self) -> NoisePubKey {
        self.local.public_key()
    }

    pub fn pin_announce(&mut self, announce: &AnnouncePayload) -> Result<PeerId, BitchatError> {
        let peer_id = PeerId::from_noise_pub(&announce.noise_pub);
        if let Some(existing) = self.pinned_keys.get(&peer_id) {
            if existing != &announce.noise_pub {
                return Err(BitchatError::PeerIdentityMismatch);
            }
        }
        self.pinned_keys.insert(peer_id, announce.noise_pub);
        Ok(peer_id)
    }

    pub fn initiate(&mut self, peer: PeerId) -> Result<Vec<u8>, BitchatError> {
        let params = NOISE_PATTERN.parse().map_err(|e: snow::Error| BitchatError::Noise(e.to_string()))?;
        let mut hs = Builder::new(params)
            .local_private_key(&self.local.private)
            .map_err(|e| BitchatError::Noise(e.to_string()))?
            .build_initiator()
            .map_err(|e| BitchatError::Noise(e.to_string()))?;
        let mut out = vec![0u8; MAX_HANDSHAKE_BYTES];
        let len = hs.write_message(&[], &mut out).map_err(|e| BitchatError::Noise(e.to_string()))?;
        out.truncate(len);
        self.sessions.insert(peer, PeerSessionState::Handshaking(Box::new(hs)));
        Ok(out)
    }

    pub fn on_handshake(&mut self, from: PeerId, frame: &[u8], now_ms: u64) -> Result<HandshakeOutcome, BitchatError> {
        if frame.len() > MAX_HANDSHAKE_BYTES {
            return Err(BitchatError::HandshakeTooLarge);
        }
        let mut hs = match self.sessions.remove(&from) {
            Some(PeerSessionState::Handshaking(hs)) => hs,
            Some(PeerSessionState::Established(_)) | None => {
                let params = NOISE_PATTERN.parse().map_err(|e: snow::Error| BitchatError::Noise(e.to_string()))?;
                Box::new(
                    Builder::new(params)
                        .local_private_key(&self.local.private)
                        .map_err(|e| BitchatError::Noise(e.to_string()))?
                        .build_responder()
                        .map_err(|e| BitchatError::Noise(e.to_string()))?,
                )
            }
        };

        let mut payload_buf = vec![0u8; MAX_HANDSHAKE_BYTES];
        hs.read_message(frame, &mut payload_buf).map_err(|e| BitchatError::Noise(e.to_string()))?;

        if hs.is_handshake_finished() {
            let remote_static = self.verify_remote_binding(from, &hs)?;
            let transport = hs.into_stateless_transport_mode().map_err(|e| BitchatError::Noise(e.to_string()))?;
            self.sessions.insert(
                from,
                PeerSessionState::Established(Box::new(EstablishedSession {
                    transport,
                    remote_static,
                    established_ms: now_ms,
                    send_nonce: 0,
                    messages_total: 0,
                    replay: ReplayWindow::new(),
                })),
            );
            return Ok(HandshakeOutcome::Established { reply: None, remote_static });
        }

        let mut out = vec![0u8; MAX_HANDSHAKE_BYTES];
        let len = hs.write_message(&[], &mut out).map_err(|e| BitchatError::Noise(e.to_string()))?;
        out.truncate(len);

        if hs.is_handshake_finished() {
            let remote_static = self.verify_remote_binding(from, &hs)?;
            let transport = hs.into_stateless_transport_mode().map_err(|e| BitchatError::Noise(e.to_string()))?;
            self.sessions.insert(
                from,
                PeerSessionState::Established(Box::new(EstablishedSession {
                    transport,
                    remote_static,
                    established_ms: now_ms,
                    send_nonce: 0,
                    messages_total: 0,
                    replay: ReplayWindow::new(),
                })),
            );
            Ok(HandshakeOutcome::Established { reply: Some(out), remote_static })
        } else {
            self.sessions.insert(from, PeerSessionState::Handshaking(hs));
            Ok(HandshakeOutcome::SendMessage(out))
        }
    }

    fn verify_remote_binding(&self, from: PeerId, hs: &HandshakeState) -> Result<NoisePubKey, BitchatError> {
        let raw = hs.get_remote_static().ok_or(BitchatError::PeerIdentityMismatch)?;
        let remote = NoisePubKey::from_slice(raw)?;
        if PeerId::from_noise_pub(&remote) != from {
            return Err(BitchatError::PeerIdentityMismatch);
        }
        if let Some(pinned) = self.pinned_keys.get(&from) {
            if pinned != &remote {
                return Err(BitchatError::PeerIdentityMismatch);
            }
        }
        Ok(remote)
    }

    pub fn seal_dm(&mut self, to: PeerId, payload: &NoisePayload) -> Result<Vec<u8>, BitchatError> {
        let session = self.sessions.get_mut(&to).ok_or(BitchatError::SessionNotReady)?;
        match session {
            PeerSessionState::Handshaking(_) => Err(BitchatError::SessionNotReady),
            PeerSessionState::Established(s) => {
                let EstablishedSession { transport, send_nonce, messages_total, .. } = s.as_mut();
                let raw = payload.encode()?;
                let padded = pad_bucket(&raw)?;
                let nonce = *send_nonce;
                *send_nonce = send_nonce.checked_add(1).ok_or_else(|| BitchatError::Noise("nonce overflow".into()))?;
                *messages_total = messages_total.saturating_add(1);
                let mut ct = vec![0u8; padded.len() + 32];
                let ct_len = transport.write_message(nonce, &padded, &mut ct).map_err(|e| BitchatError::Noise(e.to_string()))?;
                let mut wire = Vec::with_capacity(8 + ct_len);
                wire.extend_from_slice(&nonce.to_le_bytes());
                wire.extend_from_slice(&ct[..ct_len]);
                Ok(wire)
            }
        }
    }

    pub fn open_dm(&mut self, from: PeerId, wire: &[u8]) -> Result<NoisePayload, BitchatError> {
        if wire.len() < 8 + 16 {
            return Err(BitchatError::Truncated);
        }
        let nonce_bytes: [u8; 8] = wire[..8].try_into().map_err(|_| BitchatError::Truncated)?;
        let nonce = u64::from_le_bytes(nonce_bytes);
        let ct = &wire[8..];
        let session = self.sessions.get_mut(&from).ok_or(BitchatError::SessionNotReady)?;
        match session {
            PeerSessionState::Handshaking(_) => Err(BitchatError::SessionNotReady),
            PeerSessionState::Established(s) => {
                let EstablishedSession { transport, replay, messages_total, .. } = s.as_mut();
                if !replay.would_accept(nonce) {
                    return Err(BitchatError::ReplayRejected(nonce));
                }
                let mut pt = vec![0u8; ct.len().min(MAX_NOISE_BUF)];
                let pt_len = transport.read_message(nonce, ct, &mut pt).map_err(|e| BitchatError::Noise(e.to_string()))?;
                replay.record(nonce)?;
                *messages_total = messages_total.saturating_add(1);
                let unpadded = unpad_bucket(&pt[..pt_len])?;
                NoisePayload::decode(&unpadded)
            }
        }
    }

    pub fn sessions_needing_rekey(&self, now_ms: u64) -> Vec<PeerId> {
        self.sessions
            .iter()
            .filter_map(|(&peer, state)| match state {
                PeerSessionState::Handshaking(_) => None,
                PeerSessionState::Established(s) => {
                    if now_ms.saturating_sub(s.established_ms) >= SESSION_REKEY_AGE_MS || s.messages_total >= SESSION_REKEY_MESSAGES {
                        Some(peer)
                    } else {
                        None
                    }
                }
            })
            .collect()
    }

    pub fn is_established(&self, peer: PeerId) -> bool {
        matches!(self.sessions.get(&peer), Some(PeerSessionState::Established(_)))
    }

    pub fn remote_static_key(&self, peer: PeerId) -> Option<NoisePubKey> {
        match self.sessions.get(&peer) {
            Some(PeerSessionState::Established(s)) => Some(s.remote_static),
            _ => None,
        }
    }

    pub fn drop_peer(&mut self, peer: PeerId) {
        self.sessions.remove(&peer);
    }
}

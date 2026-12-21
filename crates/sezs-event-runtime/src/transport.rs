//! Single lean Transport trait and modular offline implementations:
//! - BitchatBleTransport (wraps NoiseSessionManager + Bitchat v2 codec)
//! - MeshCoreTransport (wraps MeshCore companion framing + privacy tagging)
//! - SimTransport (deterministic in-memory transport for offline E2E tests)

use crate::bitchat::{
    BitchatError, BitchatPacket, HandshakeOutcome, NoisePayload, NoiseSessionManager, PacketType,
    PeerId,
};
use crate::meshcore::{
    FrameDecoder, FrameMode, HostCommand, MeshCoreError, RadioFrame, TxtType,
};
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum TransportError {
    #[error("transport closed")]
    Closed,
    #[error("bitchat protocol error: {0}")]
    Bitchat(#[from] BitchatError),
    #[error("meshcore protocol error: {0}")]
    MeshCore(#[from] MeshCoreError),
    #[error("incompatible peer address for transport")]
    AddressMismatch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransportKind {
    BitchatBle,
    WebChat,
    MeshCoreCompanion,
    #[default]
    Simulator,
}

/// Exhaustive privacy classification enforced by CommandRouter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivacyClass {
    /// Public broadcast channel (#mesh, public LoRa channel).
    PublicMesh,
    /// MeshCore LoRa contact DM (decrypted on radio firmware; no app-layer Noise XX).
    MeshCoreRadioDm,
    /// Bitchat Noise_XX_25519_ChaChaPoly_SHA256 authenticated DM.
    NoiseXxDm,
    /// Authenticated SEZs WebSocket / HTTP web chat session.
    WebAuthenticated,
}

impl PrivacyClass {
    pub const fn allows_private(self) -> bool {
        match self {
            Self::NoiseXxDm | Self::WebAuthenticated => true,
            Self::PublicMesh | Self::MeshCoreRadioDm => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PeerAddress {
    Bitchat(PeerId),
    MeshCore([u8; 6]),
    WebSession(String),
    Channel(String),
}

impl PeerAddress {
    pub fn canonical_id(&self) -> String {
        match self {
            Self::Bitchat(id) => format!("bitchat:{}", id.to_hex()),
            Self::MeshCore(prefix) => format!("meshcore:{}", hex::encode(prefix)),
            Self::WebSession(id) => format!("web:{id}"),
            Self::Channel(name) => format!("chan:{name}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboundEnvelope {
    pub transport: TransportKind,
    pub privacy: PrivacyClass,
    pub sender: PeerAddress,
    pub message_id: Option<String>,
    pub text: String,
    pub timestamp_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundEnvelope {
    pub recipient: PeerAddress,
    pub privacy: PrivacyClass,
    pub reply_to: Option<String>,
    pub text: String,
}

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Single lean async Transport trait shared by Bitchat BLE, WebChat, MeshCore, and Sim.
pub trait Transport: Send + Sync {
    fn kind(&self) -> TransportKind;
    fn send<'a>(&'a self, msg: OutboundEnvelope) -> BoxFuture<'a, Result<(), TransportError>>;
    fn recv<'a>(&'a self) -> BoxFuture<'a, Result<Option<InboundEnvelope>, TransportError>>;
}

/// Deterministic in-memory transport for offline E2E tests.
#[derive(Clone, Default)]
pub struct SimTransport {
    kind: TransportKind,
    inbound: Arc<Mutex<VecDeque<InboundEnvelope>>>,
    outbound: Arc<Mutex<Vec<OutboundEnvelope>>>,
}

impl SimTransport {
    pub fn new(kind: TransportKind) -> Self {
        Self {
            kind,
            inbound: Arc::new(Mutex::new(VecDeque::new())),
            outbound: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn push_inbound(&self, msg: InboundEnvelope) {
        if let Ok(mut q) = self.inbound.lock() {
            q.push_back(msg);
        }
    }

    pub fn take_outbound(&self) -> Vec<OutboundEnvelope> {
        self.outbound
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }
}

impl Transport for SimTransport {
    fn kind(&self) -> TransportKind {
        self.kind
    }

    fn send<'a>(&'a self, msg: OutboundEnvelope) -> BoxFuture<'a, Result<(), TransportError>> {
        Box::pin(async move {
            let mut out = self.outbound.lock().map_err(|_| TransportError::Closed)?;
            out.push(msg);
            Ok(())
        })
    }

    fn recv<'a>(&'a self) -> BoxFuture<'a, Result<Option<InboundEnvelope>, TransportError>> {
        Box::pin(async move {
            let mut q = self.inbound.lock().map_err(|_| TransportError::Closed)?;
            Ok(q.pop_front())
        })
    }
}

/// Bitchat BLE transport adapter bridging raw Bitchat v2 packets & Noise XX sessions
/// into normalized InboundEnvelope / OutboundEnvelope frames.
pub struct BitchatBleTransport {
    sessions: Arc<Mutex<NoiseSessionManager>>,
    inbound: Arc<Mutex<VecDeque<InboundEnvelope>>>,
    outbound_wire: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl BitchatBleTransport {
    fn push_inbound(&self, env: InboundEnvelope) {
        if let Ok(mut q) = self.inbound.lock() {
            q.push_back(env);
        }
    }

    fn push_outbound(&self, bytes: Vec<u8>) {
        if let Ok(mut out) = self.outbound_wire.lock() {
            out.push(bytes);
        }
    }

    pub fn new(sessions: NoiseSessionManager) -> Self {
        Self {
            sessions: Arc::new(Mutex::new(sessions)),
            inbound: Arc::new(Mutex::new(VecDeque::new())),
            outbound_wire: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Feed a raw Bitchat v2 packet received from BLE GATT.
    pub fn ingest_wire(&self, wire: &[u8], now_ms: u64) -> Result<(), TransportError> {
        let pkt = BitchatPacket::decode(wire)?;
        match pkt.msg_type {
            PacketType::NoiseHandshake => {
                let mut mgr = self.sessions.lock().map_err(|_| TransportError::Closed)?;
                let local_id = mgr.local_peer_id();
                let outcome = mgr.on_handshake(pkt.sender_id, &pkt.payload, now_ms)?;
                let maybe_reply = match outcome {
                    HandshakeOutcome::SendMessage(bytes) => Some(bytes),
                    HandshakeOutcome::Established { reply, .. } => reply,
                };
                if let Some(reply_payload) = maybe_reply {
                    let resp = BitchatPacket {
                        msg_type: PacketType::NoiseHandshake,
                        ttl: 3,
                        timestamp_ms: now_ms,
                        sender_id: local_id,
                        recipient_id: Some(pkt.sender_id),
                        payload: reply_payload,
                        signature: None,
                    };
                    let encoded = resp.encode(None)?;
                    self.push_outbound(encoded);
                }
            }
            PacketType::NoiseEncrypted => {
                let mut mgr = self.sessions.lock().map_err(|_| TransportError::Closed)?;
                let payload = mgr.open_dm(pkt.sender_id, &pkt.payload)?;
                if let NoisePayload::PrivateMessage { message_id, content } = payload {
                    self.push_inbound(InboundEnvelope {
                        transport: TransportKind::BitchatBle,
                        privacy: PrivacyClass::NoiseXxDm,
                        sender: PeerAddress::Bitchat(pkt.sender_id),
                        message_id: Some(message_id),
                        text: content,
                        timestamp_ms: pkt.timestamp_ms,
                    });
                }
            }
            PacketType::Message => {
                let text = String::from_utf8_lossy(&pkt.payload).to_string();
                if let Ok(mut q) = self.inbound.lock() {
                    q.push_back(InboundEnvelope {
                        transport: TransportKind::BitchatBle,
                        privacy: PrivacyClass::PublicMesh,
                        sender: PeerAddress::Bitchat(pkt.sender_id),
                        message_id: None,
                        text,
                        timestamp_ms: pkt.timestamp_ms,
                    });
                }
            }
            PacketType::Announce
            | PacketType::Leave
            | PacketType::Fragment
            | PacketType::RequestSync => {}
        }
        Ok(())
    }

    pub fn take_outbound_wire(&self) -> Vec<Vec<u8>> {
        self.outbound_wire
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }
}

impl Transport for BitchatBleTransport {
    fn kind(&self) -> TransportKind {
        TransportKind::BitchatBle
    }

    fn send<'a>(&'a self, msg: OutboundEnvelope) -> BoxFuture<'a, Result<(), TransportError>> {
        Box::pin(async move {
            let mut mgr = self.sessions.lock().map_err(|_| TransportError::Closed)?;
            let local_id = mgr.local_peer_id();
            let pkt = match (msg.recipient, msg.privacy) {
                (PeerAddress::Bitchat(peer), PrivacyClass::NoiseXxDm) => {
                    let payload = NoisePayload::PrivateMessage {
                        message_id: msg.reply_to.unwrap_or_else(|| "reply".into()),
                        content: msg.text,
                    };
                    let sealed = mgr.seal_dm(peer, &payload)?;
                    BitchatPacket {
                        msg_type: PacketType::NoiseEncrypted,
                        ttl: 3,
                        timestamp_ms: 0,
                        sender_id: local_id,
                        recipient_id: Some(peer),
                        payload: sealed,
                        signature: None,
                    }
                }
                (PeerAddress::Bitchat(peer), PrivacyClass::PublicMesh) => BitchatPacket {
                    msg_type: PacketType::Message,
                    ttl: 3,
                    timestamp_ms: 0,
                    sender_id: local_id,
                    recipient_id: Some(peer),
                    payload: msg.text.into_bytes(),
                    signature: None,
                },
                (PeerAddress::Channel(_), PrivacyClass::PublicMesh) => BitchatPacket {
                    msg_type: PacketType::Message,
                    ttl: 3,
                    timestamp_ms: 0,
                    sender_id: local_id,
                    recipient_id: None,
                    payload: msg.text.into_bytes(),
                    signature: None,
                },
                _ => return Err(TransportError::AddressMismatch),
            };
            let encoded = pkt.encode(None)?;
            let mut out = self
                .outbound_wire
                .lock()
                .map_err(|_| TransportError::Closed)?;
            out.push(encoded);
            Ok(())
        })
    }

    fn recv<'a>(&'a self) -> BoxFuture<'a, Result<Option<InboundEnvelope>, TransportError>> {
        Box::pin(async move {
            let mut q = self.inbound.lock().map_err(|_| TransportError::Closed)?;
            Ok(q.pop_front())
        })
    }
}

/// MeshCore LoRa companion transport adapter (Serial/TCP or BLE NUS).
pub struct MeshCoreTransport {
    mode: FrameMode,
    decoder: Arc<Mutex<FrameDecoder>>,
    inbound: Arc<Mutex<VecDeque<InboundEnvelope>>>,
    outbound_wire: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl MeshCoreTransport {
    pub fn new(mode: FrameMode) -> Self {
        Self {
            mode,
            decoder: Arc::new(Mutex::new(FrameDecoder::new())),
            inbound: Arc::new(Mutex::new(VecDeque::new())),
            outbound_wire: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn push_inbound(&self, env: InboundEnvelope) {
        if let Ok(mut q) = self.inbound.lock() {
            q.push_back(env);
        }
    }

    fn push_outbound(&self, bytes: Vec<u8>) {
        if let Ok(mut out) = self.outbound_wire.lock() {
            out.push(bytes);
        }
    }

    /// Feed raw bytes received from the companion radio link (Serial/TCP or BLE NUS).
    pub fn ingest_radio_bytes(&self, bytes: &[u8]) -> Result<(), TransportError> {
        let mut dec = self.decoder.lock().map_err(|_| TransportError::Closed)?;
        dec.push(bytes);
        while let Some(frame) = dec.next_radio_frame(self.mode)? {
            match frame {
                RadioFrame::ContactMsg {
                    pubkey_prefix,
                    timestamp,
                    text,
                    ..
                } => {
                    self.push_inbound(InboundEnvelope {
                        transport: TransportKind::MeshCoreCompanion,
                        privacy: PrivacyClass::MeshCoreRadioDm,
                        sender: PeerAddress::MeshCore(pubkey_prefix),
                        message_id: None,
                        text,
                        timestamp_ms: u64::from(timestamp) * 1000,
                    });
                }
                RadioFrame::ChannelMsg {
                    channel_idx,
                    timestamp,
                    text,
                    ..
                } => {
                    self.push_inbound(InboundEnvelope {
                        transport: TransportKind::MeshCoreCompanion,
                        privacy: PrivacyClass::PublicMesh,
                        sender: PeerAddress::Channel(format!("mc-ch-{channel_idx}")),
                        message_id: None,
                        text,
                        timestamp_ms: u64::from(timestamp) * 1000,
                    });
                }
                RadioFrame::PushMessagesWaiting => {
                    let sync_wire = HostCommand::SyncNextMessage.encode_wire(self.mode)?;
                    self.push_outbound(sync_wire);
                }
                RadioFrame::Ok
                | RadioFrame::Err { .. }
                | RadioFrame::ContactStart { .. }
                | RadioFrame::Contact { .. }
                | RadioFrame::ContactEnd { .. }
                | RadioFrame::SelfInfo { .. }
                | RadioFrame::Sent { .. }
                | RadioFrame::NoMoreMsgs
                | RadioFrame::PushAck { .. }
                | RadioFrame::PushAdvert { .. } => {}
            }
        }
        Ok(())
    }

    pub fn take_outbound_wire(&self) -> Vec<Vec<u8>> {
        self.outbound_wire
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }
}

impl Transport for MeshCoreTransport {
    fn kind(&self) -> TransportKind {
        TransportKind::MeshCoreCompanion
    }

    fn send<'a>(&'a self, msg: OutboundEnvelope) -> BoxFuture<'a, Result<(), TransportError>> {
        Box::pin(async move {
            let cmd = match msg.recipient {
                PeerAddress::MeshCore(prefix) => HostCommand::SendTxtMsg {
                    txt_type: TxtType::Plain,
                    attempt: 0,
                    timestamp: 0,
                    pubkey_prefix: prefix,
                    text: msg.text,
                },
                PeerAddress::Channel(_) => HostCommand::SendChannelTxtMsg {
                    channel_idx: 0,
                    timestamp: 0,
                    text: msg.text,
                },
                PeerAddress::Bitchat(_) | PeerAddress::WebSession(_) => {
                    return Err(TransportError::AddressMismatch);
                }
            };
            let wire = cmd.encode_wire(self.mode)?;
            let mut out = self
                .outbound_wire
                .lock()
                .map_err(|_| TransportError::Closed)?;
            out.push(wire);
            Ok(())
        })
    }

    fn recv<'a>(&'a self) -> BoxFuture<'a, Result<Option<InboundEnvelope>, TransportError>> {
        Box::pin(async move {
            let mut q = self.inbound.lock().map_err(|_| TransportError::Closed)?;
            Ok(q.pop_front())
        })
    }
}
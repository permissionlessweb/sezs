//! Strictly typed Command discriminated union & deterministic CommandRouter.
//!
//! Key interoperability & privacy invariants:
//! - Accepts bare-verb (`ticket buy ev1`), `!verb` (`!ticket buy ev1`), and `/verb` (`/ticket buy ev1`)
//!   because native Bitchat iOS/Android apps intercept leading `/` locally and never transmit it.
//! - Exhaustively enforces PrivacyClass: private commands (`ticket`, `invite`, `refund`, `checkin`,
//!   `door admit`, `admin sync`) succeed ONLY on `NoiseXxDm` or `WebAuthenticated`. On `PublicMesh`
//!   or `MeshCoreRadioDm` they return a safe refusal with ZERO echo of input text or secrets.
//! - Exact commands ALWAYS bypass the local LLM sidecar; only unrecognized free text consults
//!   the advisory sidecar, which fails closed to the deterministic help menu.

use crate::sidecar::{LlmSidecar, SidecarAdvice};
use crate::store::{Nullifier, OfflineStore, StoreError};
use crate::transport::{InboundEnvelope, PrivacyClass};
use serde_json::json;
use std::sync::{Arc, Mutex};

pub const REFUSE_PRIVATE_ON_PUBLIC: &str =
    "Private command refused on this channel. DM @SEZs over Bitchat Noise or use the authenticated SEZs web chat.";

pub const HELP_MENU_BITCHAT: &str =
    "SEZs commands (no leading / in Bitchat): help | events | status | door status [event] | (DM only) ticket buy <event> | ticket status [ref] | invite new <n> | refund <ref> | checkin <event> <nullifier>";

pub const HELP_MENU_WEB: &str =
    "SEZs commands: /help | /events | /status | /door status [event] | /ticket buy <event> | /ticket status [ref] | /invite new <n> | /refund <ref> | /checkin <event> <nullifier>";

/// Strictly typed discriminated union of all SEZs runtime commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Help,
    Events,
    Status,
    DoorStatus {
        event_id: Option<String>,
    },
    TicketBuy {
        event_id: String,
    },
    TicketStatus {
        ticket_ref: Option<String>,
    },
    InviteNew {
        count: u8,
    },
    Refund {
        ticket_ref: String,
    },
    Checkin {
        event_id: String,
        nullifier_hex: String,
    },
    DoorAdmit {
        event_id: String,
        nullifier_hex: String,
    },
    AdminSync,
}

impl Command {
    /// Exhaustive privacy classification for every command variant.
    pub const fn requires_private(&self) -> bool {
        match self {
            Self::Help | Self::Events | Self::Status | Self::DoorStatus { .. } => false,
            Self::TicketBuy { .. }
            | Self::TicketStatus { .. }
            | Self::InviteNew { .. }
            | Self::Refund { .. }
            | Self::Checkin { .. }
            | Self::DoorAdmit { .. }
            | Self::AdminSync => true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseOutcome {
    Parsed(Command),
    Usage(&'static str),
    FreeText,
}

/// Parse bare-verb, `!verb`, or `/verb` commands deterministically.
pub fn parse_command(input: &str) -> ParseOutcome {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return ParseOutcome::FreeText;
    }
    let normalized = trimmed
        .strip_prefix('/')
        .or_else(|| trimmed.strip_prefix('!'))
        .unwrap_or(trimmed);
    let parts: Vec<&str> = normalized.split_whitespace().collect();
    let Some(&verb) = parts.first() else {
        return ParseOutcome::FreeText;
    };

    match verb.to_ascii_lowercase().as_str() {
        "help" | "menu" => ParseOutcome::Parsed(Command::Help),
        "events" => ParseOutcome::Parsed(Command::Events),
        "status" => ParseOutcome::Parsed(Command::Status),
        "door" => match parts.get(1).map(|s| s.to_ascii_lowercase()).as_deref() {
            Some("status") | None => ParseOutcome::Parsed(Command::DoorStatus {
                event_id: parts.get(2).map(|s| (*s).to_string()),
            }),
            Some("admit") => match (parts.get(2), parts.get(3)) {
                (Some(&event_id), Some(&nullifier_hex)) => ParseOutcome::Parsed(Command::DoorAdmit {
                    event_id: event_id.to_string(),
                    nullifier_hex: nullifier_hex.to_string(),
                }),
                _ => ParseOutcome::Usage("Usage: door admit <event_id> <64-hex-nullifier>"),
            },
            _ => ParseOutcome::Usage("Usage: door status [event_id] | door admit <event_id> <nullifier>"),
        },
        "ticket" => match parts.get(1).map(|s| s.to_ascii_lowercase()).as_deref() {
            Some("buy") => match parts.get(2) {
                Some(&event_id) => ParseOutcome::Parsed(Command::TicketBuy {
                    event_id: event_id.to_string(),
                }),
                None => ParseOutcome::Usage("Usage: ticket buy <event_id>"),
            },
            Some("status") => ParseOutcome::Parsed(Command::TicketStatus {
                ticket_ref: parts.get(2).map(|s| (*s).to_string()),
            }),
            _ => ParseOutcome::Usage("Usage: ticket buy <event_id> | ticket status [ref]"),
        },
        "invite" => match parts.get(1).map(|s| s.to_ascii_lowercase()).as_deref() {
            Some("new") => {
                let count = parts
                    .get(2)
                    .and_then(|s| s.parse::<u8>().ok())
                    .filter(|&n| (1..=10).contains(&n))
                    .unwrap_or(1);
                ParseOutcome::Parsed(Command::InviteNew { count })
            }
            _ => ParseOutcome::Usage("Usage: invite new <1..10>"),
        },
        "refund" => match parts.get(1) {
            Some(&ticket_ref) => ParseOutcome::Parsed(Command::Refund {
                ticket_ref: ticket_ref.to_string(),
            }),
            None => ParseOutcome::Usage("Usage: refund <ticket_ref>"),
        },
        "checkin" => match (parts.get(1), parts.get(2)) {
            (Some(&event_id), Some(&nullifier_hex)) => ParseOutcome::Parsed(Command::Checkin {
                event_id: event_id.to_string(),
                nullifier_hex: nullifier_hex.to_string(),
            }),
            _ => ParseOutcome::Usage("Usage: checkin <event_id> <64-hex-nullifier>"),
        },
        "admin" => match parts.get(1).map(|s| s.to_ascii_lowercase()).as_deref() {
            Some("sync") => ParseOutcome::Parsed(Command::AdminSync),
            _ => ParseOutcome::Usage("Usage: admin sync"),
        },
        _ => ParseOutcome::FreeText,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouterReply {
    Ok(String),
    Refused(String),
    Advisory(String),
}

impl RouterReply {
    pub fn text(&self) -> &str {
        match self {
            Self::Ok(s) | Self::Refused(s) | Self::Advisory(s) => s,
        }
    }
}

pub struct CommandRouter {
    store: Arc<Mutex<OfflineStore>>,
    sidecar: Option<LlmSidecar>,
}

impl CommandRouter {
    pub fn new(store: Arc<Mutex<OfflineStore>>, sidecar: Option<LlmSidecar>) -> Self {
        Self { store, sidecar }
    }

    pub async fn handle(&self, env: &InboundEnvelope) -> RouterReply {
        let help = match env.privacy {
            PrivacyClass::WebAuthenticated => HELP_MENU_WEB,
            PrivacyClass::NoiseXxDm | PrivacyClass::PublicMesh | PrivacyClass::MeshCoreRadioDm => {
                HELP_MENU_BITCHAT
            }
        };

        match parse_command(&env.text) {
            ParseOutcome::Usage(msg) => {
                // Even malformed private verbs on public channels must be refused without echoing args.
                let first = env
                    .text
                    .trim()
                    .trim_start_matches(['/', '!'])
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if matches!(first.as_str(), "ticket" | "invite" | "refund" | "checkin" | "admin")
                    && !env.privacy.allows_private()
                {
                    return RouterReply::Refused(REFUSE_PRIVATE_ON_PUBLIC.to_string());
                }
                RouterReply::Ok(msg.to_string())
            }
            ParseOutcome::Parsed(cmd) => {
                if cmd.requires_private() && !env.privacy.allows_private() {
                    return RouterReply::Refused(REFUSE_PRIVATE_ON_PUBLIC.to_string());
                }
                self.execute_command(cmd, env, help)
            }
            ParseOutcome::FreeText => {
                // Deterministic bypass for commands; only free text consults the advisory sidecar.
                let Some(sidecar) = &self.sidecar else {
                    return RouterReply::Advisory(help.to_string());
                };
                match sidecar.advise(&env.text).await {
                    SidecarAdvice::SuggestCommand {
                        command,
                        explanation,
                    } => RouterReply::Advisory(format!("{explanation} (suggested: {command})")),
                    SidecarAdvice::ReadOnlyAnswer(text) => RouterReply::Advisory(text),
                    SidecarAdvice::FallbackMenu => RouterReply::Advisory(help.to_string()),
                }
            }
        }
    }

    fn execute_command(&self, cmd: Command, env: &InboundEnvelope, help: &str) -> RouterReply {
        let Ok(store) = self.store.lock() else {
            return RouterReply::Refused("Offline store unavailable".to_string());
        };
        let peer_key = env.sender.canonical_id();

        match cmd {
            Command::Help => RouterReply::Ok(help.to_string()),
            Command::Events => match store.list_events() {
                Ok(events) if events.is_empty() => {
                    RouterReply::Ok("No events loaded in local offline snapshot.".to_string())
                }
                Ok(events) => {
                    let lines: Vec<String> = events
                        .iter()
                        .map(|e| format!("{} ({}, admitted={})", e.event_id, e.title, e.admitted_count))
                        .collect();
                    RouterReply::Ok(format!("Events: {}", lines.join("; ")))
                }
                Err(_) => RouterReply::Refused("Failed to read local events".to_string()),
            },
            Command::Status => {
                let events_count = store.list_events().map(|v| v.len()).unwrap_or(0);
                let pending = store.pending_intents(256).map(|v| v.len()).unwrap_or(0);
                RouterReply::Ok(format!(
                    "SEZs runtime offline-ready: events={events_count}, queued_intents={pending}"
                ))
            }
            Command::DoorStatus { event_id } => match event_id {
                Some(ev) => match store.admitted_count(&ev) {
                    Ok(n) => RouterReply::Ok(format!("Door {ev}: admitted={n}")),
                    Err(_) => RouterReply::Refused("Failed to read door status".to_string()),
                },
                None => match store.list_events() {
                    Ok(events) => {
                        let summary: Vec<String> = events
                            .iter()
                            .map(|e| format!("{}:{}", e.event_id, e.admitted_count))
                            .collect();
                        RouterReply::Ok(format!("Doors: {}", summary.join(", ")))
                    }
                    Err(_) => RouterReply::Refused("Failed to read door status".to_string()),
                },
            },
            Command::TicketBuy { event_id } => {
                let key = format!("buy:{peer_key}:{event_id}:{}", env.timestamp_ms);
                let payload = json!({ "peer": peer_key, "event_id": event_id }).to_string();
                match store.enqueue_intent(&key, "ticket_buy", &payload, env.timestamp_ms) {
                    Ok(_) => RouterReply::Ok(format!(
                        "Queued offline checkout request for {event_id} (ref: {key})."
                    )),
                    Err(_) => RouterReply::Refused("Failed to queue checkout request".to_string()),
                }
            }
            Command::TicketStatus { ticket_ref } => {
                let pending = store.pending_intents(256).map(|v| v.len()).unwrap_or(0);
                match ticket_ref {
                    Some(r) => RouterReply::Ok(format!(
                        "Ticket ref {r}: local offline mode (pending sync queue={pending})."
                    )),
                    None => RouterReply::Ok(format!(
                        "Local ticket status: offline mode (pending sync queue={pending})."
                    )),
                }
            }
            Command::InviteNew { count } => {
                let key = format!("invite:{peer_key}:{count}:{}", env.timestamp_ms);
                let payload = json!({ "peer": peer_key, "count": count }).to_string();
                match store.enqueue_intent(&key, "invite_new", &payload, env.timestamp_ms) {
                    Ok(_) => RouterReply::Ok(format!(
                        "Queued {count} blinded referral invite(s) offline (ref: {key})."
                    )),
                    Err(_) => RouterReply::Refused("Failed to queue invite request".to_string()),
                }
            }
            Command::Refund { ticket_ref } => {
                let key = format!("refund:{peer_key}:{ticket_ref}");
                let payload = json!({ "peer": peer_key, "ticket_ref": ticket_ref }).to_string();
                match store.enqueue_intent(&key, "refund_95", &payload, env.timestamp_ms) {
                    Ok(_) => RouterReply::Ok(format!(
                        "Queued 95% refund claim for {ticket_ref} offline."
                    )),
                    Err(_) => RouterReply::Refused("Failed to queue refund claim".to_string()),
                }
            }
            Command::Checkin {
                event_id,
                nullifier_hex,
            } => {
                let Ok(nullifier) = Nullifier::from_hex(&nullifier_hex) else {
                    return RouterReply::Refused(
                        "Invalid nullifier hex (expected 64 hex chars).".to_string(),
                    );
                };
                match store.admit_nullifier(&event_id, nullifier, &peer_key, env.timestamp_ms) {
                    Ok(()) => {
                        let key = format!("checkin:{event_id}:{}", nullifier.to_hex());
                        let payload = json!({
                            "event_id": event_id,
                            "nullifier": nullifier.to_hex(),
                            "by": peer_key,
                        })
                        .to_string();
                        let _ = store.enqueue_intent(&key, "door_checkin", &payload, env.timestamp_ms);
                        RouterReply::Ok(format!("Admitted offline for {event_id}."))
                    }
                    Err(StoreError::DuplicateNullifier { .. }) => {
                        RouterReply::Refused("Ticket already admitted (duplicate nullifier).".to_string())
                    }
                    Err(StoreError::UnknownEvent(_)) => {
                        RouterReply::Refused(format!("Unknown event {event_id}."))
                    }
                    Err(_) => RouterReply::Refused("Check-in failed.".to_string()),
                }
            }
            Command::DoorAdmit {
                event_id,
                nullifier_hex,
            } => {
                let Ok(role) = store.role_of(&peer_key) else {
                    return RouterReply::Refused("Role lookup failed.".to_string());
                };
                if !role.can_admit_door() {
                    return RouterReply::Refused("Usher or admin role required.".to_string());
                }
                let Ok(nullifier) = Nullifier::from_hex(&nullifier_hex) else {
                    return RouterReply::Refused("Invalid nullifier hex.".to_string());
                };
                match store.admit_nullifier(&event_id, nullifier, &peer_key, env.timestamp_ms) {
                    Ok(()) => RouterReply::Ok(format!("Usher admitted ticket for {event_id}.")),
                    Err(StoreError::DuplicateNullifier { .. }) => {
                        RouterReply::Refused("Duplicate nullifier rejected.".to_string())
                    }
                    Err(StoreError::UnknownEvent(_)) => {
                        RouterReply::Refused(format!("Unknown event {event_id}."))
                    }
                    Err(_) => RouterReply::Refused("Door admit failed.".to_string()),
                }
            }
            Command::AdminSync => {
                let Ok(role) = store.role_of(&peer_key) else {
                    return RouterReply::Refused("Role lookup failed.".to_string());
                };
                if !role.is_admin() {
                    return RouterReply::Refused("Admin role required.".to_string());
                }
                let pending = store.pending_intents(256).map(|v| v.len()).unwrap_or(0);
                RouterReply::Ok(format!("Sync queue ready: {pending} pending intent(s)."))
            }
        }
    }
}

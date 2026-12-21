//! Local-first LLM routing sidecar client (advisory only, fail-closed).
//!
//! Security & operational invariants:
//! - Exact commands ALWAYS bypass the LLM in CommandRouter.
//! - Free text is scrubbed by `redact_secrets` before leaving the router.
//! - Supports both `POST /v1/systemone` (decision model like kev-4b on llama-swap) and
//!   `POST /v1/chat/completions` (lightweight local model like granite4-3b on llama.cpp / Ollama).
//! - Loopback-only by default (127.0.0.1 / localhost / ::1); cloud endpoints are rejected unless
//!   explicitly permitted.
//! - Models can ONLY emit read-only wording or suggest a command; never mutate state.
//! - Fails closed to `SidecarAdvice::FallbackMenu` on timeout, offline, or invalid output.

use serde::{Deserialize, Serialize};
use serde_json::json;
use std::time::Duration;

pub const MAX_ADVICE_BYTES: usize = 240;

#[derive(Debug, Clone)]
pub struct SidecarConfig {
    pub decision_url: String,
    pub decision_model: String,
    pub chat_url: String,
    pub chat_model: String,
    pub timeout_ms: u64,
    pub allow_non_loopback: bool,
}

impl Default for SidecarConfig {
    fn default() -> Self {
        Self {
            decision_url: "http://127.0.0.1:8790".into(),
            decision_model: "kev-4b".into(),
            chat_url: "http://127.0.0.1:8790".into(),
            chat_model: "granite4-3b".into(),
            timeout_ms: 1500,
            allow_non_loopback: false,
        }
    }
}

/// Strictly typed advisory output from the local LLM sidecar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SidecarAdvice {
    SuggestCommand {
        command: String,
        explanation: String,
    },
    ReadOnlyAnswer(String),
    FallbackMenu,
}

/// Strip ticket memos, hex keys/nullifiers (>= 32 hex chars), shielded addresses,
/// URL #fragments, and bearer tokens before free text is sent to any local model.
pub fn redact_secrets(input: &str) -> String {
    let mut out_tokens = Vec::new();
    for raw in input.split_whitespace() {
        let lower = raw.to_ascii_lowercase();
        if lower.starts_with("sezs1:")
            || lower.starts_with("sezsb1:")
            || lower.starts_with("u1")
            || lower.starts_with("zs1")
            || lower.starts_with("uview1")
            || lower.starts_with("bearer:")
            || lower.starts_with("cookie=")
            || is_long_hex(raw)
        {
            out_tokens.push("[REDACTED]".to_string());
        } else if let Some((base, _frag)) = raw.split_once('#') {
            if base.contains("://") || base.contains('/') {
                out_tokens.push(format!("{base}#[REDACTED]"));
            } else {
                out_tokens.push(raw.to_string());
            }
        } else {
            out_tokens.push(raw.to_string());
        }
    }
    out_tokens.join(" ")
}

fn is_long_hex(token: &str) -> bool {
    let trimmed = token
        .trim_matches(|c: char| !c.is_ascii_alphanumeric())
        .strip_prefix("0x")
        .unwrap_or_else(|| token.trim_matches(|c: char| !c.is_ascii_alphanumeric()));
    trimmed.len() >= 32 && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn is_loopback_url(url: &str) -> bool {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
        .unwrap_or("");
    let host_port = rest.split('/').next().unwrap_or("");
    host_port.starts_with("127.0.0.1")
        || host_port.starts_with("localhost")
        || host_port.starts_with("[::1]")
}

fn sanitize_output(text: &str) -> Option<String> {
    let redacted = redact_secrets(text);
    let cleaned = redacted.trim();
    if cleaned.is_empty() {
        return None;
    }
    let mut clipped = String::new();
    for ch in cleaned.chars() {
        if clipped.len() + ch.len_utf8() > MAX_ADVICE_BYTES {
            break;
        }
        clipped.push(ch);
    }
    Some(clipped)
}

#[derive(Deserialize)]
struct SystemOneResp {
    #[serde(default)]
    intent: String,
    #[serde(default)]
    suggested_command: Option<String>,
    #[serde(default)]
    explanation: Option<String>,
}

#[derive(Deserialize)]
struct ChatCompletionsResp {
    #[serde(default)]
    choices: Vec<ChatChoice>,
}

#[derive(Deserialize)]
struct ChatChoice {
    message: ChatMsg,
}

#[derive(Deserialize)]
struct ChatMsg {
    content: String,
}

#[derive(Clone)]
pub struct LlmSidecar {
    cfg: SidecarConfig,
    http: reqwest::Client,
}

impl LlmSidecar {
    pub fn new(cfg: SidecarConfig) -> Self {
        let timeout = Duration::from_millis(cfg.timeout_ms.max(100));
        let http = reqwest::Client::builder()
            .timeout(timeout)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { cfg, http }
    }

    pub fn config(&self) -> &SidecarConfig {
        &self.cfg
    }

    /// Classify free text via local decision model (/v1/systemone), falling back to
    /// lightweight local chat (/v1/chat/completions), and failing closed to FallbackMenu.
    pub async fn advise(&self, raw_free_text: &str) -> SidecarAdvice {
        let scrubbed = redact_secrets(raw_free_text);
        if scrubbed.trim().is_empty() {
            return SidecarAdvice::FallbackMenu;
        }

        if let Some(advice) = self.query_decision(&scrubbed).await {
            return advice;
        }
        if let Some(advice) = self.query_chat(&scrubbed).await {
            return advice;
        }
        SidecarAdvice::FallbackMenu
    }

    async fn query_decision(&self, scrubbed: &str) -> Option<SidecarAdvice> {
        if !self.cfg.allow_non_loopback && !is_loopback_url(&self.cfg.decision_url) {
            return None;
        }
        let url = format!("{}/v1/systemone", self.cfg.decision_url.trim_end_matches('/'));
        let body = json!({
            "model": self.cfg.decision_model,
            "input": scrubbed,
            "allowed_commands": ["help", "events", "status", "door status", "ticket buy", "ticket status", "invite new", "refund", "checkin"],
        });
        let resp = self.http.post(url).json(&body).send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let parsed: SystemOneResp = resp.json().await.ok()?;
        if let Some(cmd) = parsed.suggested_command {
            let safe_cmd = sanitize_output(&cmd)?;
            let safe_exp = parsed
                .explanation
                .as_deref()
                .and_then(sanitize_output)
                .unwrap_or_else(|| format!("Try running: {safe_cmd}"));
            return Some(SidecarAdvice::SuggestCommand {
                command: safe_cmd,
                explanation: safe_exp,
            });
        }
        if !parsed.intent.trim().is_empty() {
            let safe = sanitize_output(&parsed.intent)?;
            return Some(SidecarAdvice::ReadOnlyAnswer(safe));
        }
        None
    }

    async fn query_chat(&self, scrubbed: &str) -> Option<SidecarAdvice> {
        if !self.cfg.allow_non_loopback && !is_loopback_url(&self.cfg.chat_url) {
            return None;
        }
        let url = format!(
            "{}/v1/chat/completions",
            self.cfg.chat_url.trim_end_matches('/')
        );
        let body = json!({
            "model": self.cfg.chat_model,
            "max_tokens": 80,
            "temperature": 0.0,
            "messages": [
                {
                    "role": "system",
                    "content": "You are a concise read-only SEZs event assistant. Never invent tickets or secrets. Suggest one command from: help, events, status, ticket buy <event>, checkin <event> <nullifier>."
                },
                {
                    "role": "user",
                    "content": scrubbed
                }
            ]
        });
        let resp = self.http.post(url).json(&body).send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let parsed: ChatCompletionsResp = resp.json().await.ok()?;
        let content = parsed.choices.first().map(|c| c.message.content.as_str())?;
        let safe = sanitize_output(content)?;
        Some(SidecarAdvice::ReadOnlyAnswer(safe))
    }
}

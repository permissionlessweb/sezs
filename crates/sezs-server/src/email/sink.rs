//! Provider adapters: file/memory sinks for dev and unit tests, and an SMTP
//! adapter (lettre) that hands mail to an MTA. No vendor SDK in core.

use serde::Serialize;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_EMAIL_FROM: &str = "sezs@permissionless.money";

#[derive(Debug, Clone, Serialize)]
pub struct EmailMessage {
    pub to: String,
    pub from: String,
    pub subject: String,
    pub text: String,
    #[serde(rename = "tokenRef")]
    pub token_ref: Option<String>,
    pub at: i64,
}

pub trait EmailProvider: Send + Sync {
    fn send_email(&self, msg: EmailMessage) -> Result<(), String>;
}

pub fn resolve_email_from(env: &[(&str, String)]) -> String {
    env.iter()
        .find(|(k, _)| *k == "SEZS_EMAIL_FROM")
        .map(|(_, v)| v.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_EMAIL_FROM.into())
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn with_from(mut msg: EmailMessage, from: &str) -> EmailMessage {
    if msg.from.trim().is_empty() {
        msg.from = from.to_string();
    }
    msg
}

pub struct MemorySink {
    pub inbox: Mutex<Vec<EmailMessage>>,
    from: String,
}

impl MemorySink {
    pub fn new() -> Self {
        Self {
            inbox: Mutex::new(Vec::new()),
            from: DEFAULT_EMAIL_FROM.into(),
        }
    }
    pub fn with_from(from: String) -> Self {
        Self {
            inbox: Mutex::new(Vec::new()),
            from,
        }
    }
    pub fn last(&self) -> Option<EmailMessage> {
        self.inbox.lock().unwrap_or_else(|e| e.into_inner()).last().cloned()
    }
    pub fn len(&self) -> usize {
        self.inbox.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Default for MemorySink {
    fn default() -> Self {
        Self::new()
    }
}

impl EmailProvider for MemorySink {
    fn send_email(&self, msg: EmailMessage) -> Result<(), String> {
        let mail = with_from(
            EmailMessage {
                at: if msg.at == 0 { now_ms() } else { msg.at },
                ..msg
            },
            &self.from,
        );
        self.inbox.lock().unwrap_or_else(|e| e.into_inner()).push(mail);
        Ok(())
    }
}

pub struct FileSink {
    dir: PathBuf,
    seq: Mutex<u64>,
    from: String,
}

impl FileSink {
    pub fn new(dir: impl AsRef<Path>) -> std::io::Result<Self> {
        let dir = dir.as_ref().to_path_buf();
        fs::create_dir_all(&dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
        }
        Ok(Self {
            dir,
            seq: Mutex::new(0),
            from: DEFAULT_EMAIL_FROM.into(),
        })
    }
}

impl EmailProvider for FileSink {
    fn send_email(&self, msg: EmailMessage) -> Result<(), String> {
        let mail = with_from(
            EmailMessage {
                at: if msg.at == 0 { now_ms() } else { msg.at },
                ..msg
            },
            &self.from,
        );
        let mut seq = self.seq.lock().unwrap_or_else(|e| e.into_inner());
        let n = *seq;
        *seq += 1;
        drop(seq);
        let ref_id = mail
            .token_ref
            .as_deref()
            .unwrap_or("msg")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .take(64)
            .collect::<String>();
        let ref_id = if ref_id.is_empty() {
            "msg".into()
        } else {
            ref_id
        };
        let name = format!("{}-{}-{}-{}.json", mail.at, std::process::id(), n, ref_id);
        let path = self.dir.join(&name);
        let tmp = self
            .dir
            .join(format!("{}.{}.tmp", name, std::process::id()));
        let body = serde_json::to_vec_pretty(&mail).map_err(|e| e.to_string())?;
        {
            let mut opts = OpenOptions::new();
            opts.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut f = opts.open(&tmp).map_err(|e| e.to_string())?;
            f.write_all(&body).map_err(|e| e.to_string())?;
        }
        fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

/// SMTP adapter: hands each message to an MTA (submission or relay) over SMTP.
///
/// `SEZS_EMAIL_SMTP_URL` takes lettre's URL form: `smtp://host:port` (plain),
/// `smtp://host:port?tls=required` (STARTTLS) or `smtps://host:port`, with
/// optional `user:pass@`. Plain SMTP is only allowed to a loopback MTA (the
/// usher's local relay); anything else must use TLS.
pub struct SmtpSink {
    transport: lettre::SmtpTransport,
}

impl SmtpSink {
    pub fn from_url(url: &str) -> Result<Self, String> {
        let parsed = url::Url::parse(url.trim()).map_err(|_| "SEZS_EMAIL_SMTP_URL is not a URL".to_string())?;
        let host = parsed.host_str().unwrap_or("").trim_matches(|c| c == '[' || c == ']').to_string();
        let loopback = matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1");
        let tls = parsed.scheme() == "smtps"
            || parsed
                .query_pairs()
                .any(|(k, v)| k == "tls" && v == "required");
        if !matches!(parsed.scheme(), "smtp" | "smtps") {
            return Err("SEZS_EMAIL_SMTP_URL must be smtp:// or smtps://".into());
        }
        if !tls && !loopback {
            return Err("plain SMTP is only allowed to a loopback MTA; use smtps:// or ?tls=required".into());
        }
        let transport = lettre::SmtpTransport::from_url(url.trim())
            .map_err(|e| format!("SEZS_EMAIL_SMTP_URL: {e}"))?
            .timeout(Some(std::time::Duration::from_secs(10)))
            .build();
        Ok(Self { transport })
    }
}

impl EmailProvider for SmtpSink {
    fn send_email(&self, msg: EmailMessage) -> Result<(), String> {
        use lettre::Transport;
        let from: lettre::message::Mailbox = msg.from.parse().map_err(|_| "bad from address".to_string())?;
        let to: lettre::message::Mailbox = msg.to.parse().map_err(|_| "bad to address".to_string())?;
        let mail = lettre::Message::builder()
            .from(from)
            .to(to)
            .subject(msg.subject)
            .header(lettre::message::header::ContentType::TEXT_PLAIN)
            .body(msg.text)
            .map_err(|e| format!("build message: {e}"))?;
        self.transport
            .send(&mail)
            .map(|_| ())
            .map_err(|e| format!("smtp: {e}"))
    }
}

pub struct UnavailableSink;

impl EmailProvider for UnavailableSink {
    fn send_email(&self, _msg: EmailMessage) -> Result<(), String> {
        Err("email_provider_not_configured".into())
    }
}

/// Resolve the provider from env. Production never uses the file sink.
/// No vendor SDK is selected here.
pub fn create_email_provider_from_env(
    env: &[(&str, String)],
    fallback_dir: Option<&Path>,
) -> Box<dyn EmailProvider> {
    let from = resolve_email_from(env);
    let mode = env
        .iter()
        .find(|(k, _)| *k == "SEZS_EMAIL_PROVIDER")
        .map(|(_, v)| v.trim().to_lowercase())
        .unwrap_or_else(|| {
            let prod = env
                .iter()
                .any(|(k, v)| (*k == "NODE_ENV" || *k == "SEZS_ENV") && v == "production");
            if prod {
                "none".into()
            } else {
                "file".into()
            }
        });
    let prod = env
        .iter()
        .any(|(k, v)| (*k == "NODE_ENV" || *k == "SEZS_ENV") && v == "production");
    if mode == "smtp" {
        let url = env
            .iter()
            .find(|(k, _)| *k == "SEZS_EMAIL_SMTP_URL")
            .map(|(_, v)| v.trim().to_string())
            .unwrap_or_default();
        match SmtpSink::from_url(&url) {
            Ok(sink) => return Box::new(Prefixed { inner: sink, from }),
            Err(e) => eprintln!("sezs-server: SEZS_EMAIL_PROVIDER=smtp refused ({e}); email sign-in is unavailable"),
        }
    }
    if mode == "file" && !prod {
        let dir = env
            .iter()
            .find(|(k, _)| *k == "SEZS_EMAIL_OUTBOX_DIR")
            .map(|(_, v)| PathBuf::from(v))
            .or_else(|| fallback_dir.map(|p| p.to_path_buf()));
        if let Some(dir) = dir {
            if let Ok(sink) = FileSink::new(dir) {
                return Box::new(Prefixed { inner: sink, from });
            }
        }
    }
    Box::new(Prefixed {
        inner: UnavailableSink,
        from,
    })
}

struct Prefixed<T> {
    inner: T,
    from: String,
}

impl<T: EmailProvider> EmailProvider for Prefixed<T> {
    fn send_email(&self, mut msg: EmailMessage) -> Result<(), String> {
        if msg.from.trim().is_empty() {
            msg.from = self.from.clone();
        }
        self.inner.send_email(msg)
    }
}

#[cfg(test)]
mod smtp_tests {
    use super::*;

    #[test]
    fn smtp_url_policy() {
        assert!(SmtpSink::from_url("smtp://127.0.0.1:2525").is_ok());
        assert!(SmtpSink::from_url("smtp://localhost:25").is_ok());
        assert!(SmtpSink::from_url("smtp://mail.example.org:25").is_err());
        assert!(SmtpSink::from_url("smtp://mail.example.org:587?tls=required").is_ok());
        assert!(SmtpSink::from_url("smtps://mail.example.org:465").is_ok());
        assert!(SmtpSink::from_url("http://127.0.0.1:25").is_err());
        assert!(SmtpSink::from_url("not a url").is_err());
    }

    #[test]
    fn smtp_provider_is_selected_by_env() {
        let env = vec![
            ("SEZS_EMAIL_PROVIDER", "smtp".to_string()),
            ("SEZS_EMAIL_SMTP_URL", "smtp://mail.example.org:25".to_string()),
        ];
        // Refused URL: falls back to unavailable, never to the file sink.
        let p = create_email_provider_from_env(&env, Some(std::path::Path::new("/nonexistent/outbox")));
        let msg = EmailMessage { to: "a@b.example".into(), from: String::new(), subject: "s".into(), text: "t".into(), token_ref: None, at: 0 };
        assert_eq!(p.send_email(msg).unwrap_err(), "email_provider_not_configured");
    }
}

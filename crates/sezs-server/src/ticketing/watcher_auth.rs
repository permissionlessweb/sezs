//! The payment watcher's channel into sezs-server.
//!
//! Only the watcher may report a payment (`POST /sezs/v2/paid`, `/sezs/v2/seen`).
//! It authenticates with a bearer token read from `SEZS_WATCHER_TOKEN_FILE`
//! (mode 0600, owned by the service user) and must call the loopback port
//! directly. A request that carries proxy headers came through nginx from
//! the public internet and is refused even with a valid token. Without a
//! configured token the channel is closed: both routes answer 404.

use sha2::{Digest, Sha256};
use std::path::Path;
use subtle::ConstantTimeEq;

pub const MIN_TOKEN_LEN: usize = 32;

/// Headers nginx adds on the public path. Their presence means "not the watcher".
const PROXY_HEADERS: &[&str] = &[
    "x-forwarded-for",
    "x-real-ip",
    "forwarded",
    "x-forwarded-host",
    "x-forwarded-proto",
];

/// Holds only a digest of the token; the token itself is not kept or printed.
pub struct WatcherToken {
    digest: [u8; 32],
}

impl std::fmt::Debug for WatcherToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WatcherToken(<redacted>)")
    }
}

impl WatcherToken {
    pub fn new(token: &str) -> anyhow::Result<Self> {
        let t = token.trim();
        anyhow::ensure!(
            t.len() >= MIN_TOKEN_LEN,
            "watcher token must be at least {MIN_TOKEN_LEN} characters"
        );
        Ok(Self {
            digest: Sha256::digest(t.as_bytes()).into(),
        })
    }

    /// Refuses a file that group or others can read.
    pub fn from_file(path: &Path) -> anyhow::Result<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(path)
                .map_err(|e| anyhow::anyhow!("watcher token file {}: {}", path.display(), e.kind()))?
                .permissions()
                .mode();
            anyhow::ensure!(
                mode & 0o077 == 0,
                "watcher token file {} must not be readable by group or others (chmod 600)",
                path.display()
            );
        }
        let raw = std::fs::read_to_string(path)
            .map_err(|e| anyhow::anyhow!("watcher token file {}: {}", path.display(), e.kind()))?;
        Self::new(&raw)
    }

    /// `SEZS_WATCHER_TOKEN_FILE` unset → `None` (channel closed).
    pub fn from_env() -> anyhow::Result<Option<Self>> {
        match std::env::var("SEZS_WATCHER_TOKEN_FILE") {
            Ok(p) if !p.trim().is_empty() => Ok(Some(Self::from_file(Path::new(p.trim()))?)),
            _ => Ok(None),
        }
    }

    pub fn authorizes(&self, headers: &[(String, String)]) -> bool {
        let mut bearer: Option<String> = None;
        for (k, v) in headers {
            let k = k.to_ascii_lowercase();
            if PROXY_HEADERS.contains(&k.as_str()) {
                return false;
            }
            if k == "authorization" {
                bearer = v.strip_prefix("Bearer ").map(|s| s.trim().to_string());
            }
        }
        let Some(b) = bearer else {
            return false;
        };
        let d: [u8; 32] = Sha256::digest(b.as_bytes()).into();
        d.ct_eq(&self.digest).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: &str = "0123456789abcdef0123456789abcdef";

    fn h(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn short_tokens_are_refused() {
        assert!(WatcherToken::new("short").is_err());
    }

    #[test]
    fn bearer_must_match() {
        let w = WatcherToken::new(T).unwrap();
        assert!(w.authorizes(&h(&[("authorization", &format!("Bearer {T}"))])));
        assert!(!w.authorizes(&h(&[("authorization", "Bearer wrong-token-wrong-token-wrong-tok")])));
        assert!(!w.authorizes(&h(&[])));
        assert!(!w.authorizes(&h(&[("authorization", T)])));
    }

    #[test]
    fn proxied_requests_are_refused_even_with_the_token() {
        let w = WatcherToken::new(T).unwrap();
        for p in PROXY_HEADERS {
            assert!(!w.authorizes(&h(&[
                ("authorization", &format!("Bearer {T}")),
                (p, "203.0.113.9"),
            ])));
        }
    }

    #[test]
    fn debug_does_not_print_the_token() {
        let w = WatcherToken::new(T).unwrap();
        assert!(!format!("{w:?}").contains("0123"));
    }

    #[cfg(unix)]
    #[test]
    fn world_readable_token_file_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::TempDir::new().unwrap();
        let p = dir.path().join("tok");
        std::fs::write(&p, T).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(WatcherToken::from_file(&p).is_err());
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(WatcherToken::from_file(&p).is_ok());
    }
}

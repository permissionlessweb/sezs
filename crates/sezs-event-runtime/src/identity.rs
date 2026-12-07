//! Node identity. A 32-byte ed25519 public key.
//!
//! QUESTIONS.md F1 still names an iroh endpoint as the default wide-area
//! identity. This skeleton keeps the same public-key length and does not
//! open an iroh socket. The seed is written only when the operator passes
//! a path, mode 0600, and it is never printed.
use ed25519_dalek::{SigningKey, VerifyingKey};
use rand::rngs::OsRng;
use std::path::Path;

#[derive(Clone)]
pub struct NodeIdentity {
    verifying: VerifyingKey,
}

impl NodeIdentity {
    pub fn generate() -> Self {
        let signing = SigningKey::generate(&mut OsRng);
        Self {
            verifying: signing.verifying_key(),
        }
    }

    /// Load a 32-byte seed, or create one. The seed bytes stay in this
    /// function. Callers receive the public key only.
    pub fn load_or_create(path: &Path) -> std::io::Result<Self> {
        if path.exists() {
            let bytes = std::fs::read(path)?;
            let seed: [u8; 32] = bytes.try_into().map_err(|_| {
                std::io::Error::new(std::io::ErrorKind::InvalidData, "identity seed")
            })?;
            let signing = SigningKey::from_bytes(&seed);
            return Ok(Self {
                verifying: signing.verifying_key(),
            });
        }
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let signing = SigningKey::generate(&mut OsRng);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        use std::io::Write;
        let mut file = options.open(path)?;
        file.write_all(&signing.to_bytes())?;
        Ok(Self {
            verifying: signing.verifying_key(),
        })
    }

    pub fn node_id(&self) -> String {
        hex::encode(self.verifying.as_bytes())
    }
}

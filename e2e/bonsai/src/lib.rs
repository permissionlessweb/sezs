//! Regular-mode ZPQ-SHA2-160 signer for the sezs e2e.
//!
//! The counter is written and synced before a signature is released, so a
//! crash cannot reuse a count. The default stop is 2^20. A caller may set a
//! lower ceiling and cannot set a higher one. ZPQ-SHA2-160 is research code.
//! Do not protect anything of value with it.

mod bpq;
mod chain;
mod scenario;

pub use bpq::run as run_bpq;
pub use scenario::run;

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use zeroize::Zeroizing;
use zpq_sha2_160::{KeyMode, SigningKey};

pub const DEFAULT_HARD_STOP: u64 = 1 << 20;
pub const PUBLIC_KEY_LEN: usize = 40;
pub const SIGNATURE_LEN: usize = 7812;
const SEED_LEN: usize = 20;

#[derive(Debug)]
pub enum SignError {
    Budget,
    /// The two signatures computed before release did not match.
    Disagree,
    Io(io::Error),
    Ceiling,
}

impl std::fmt::Display for SignError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SignError::Budget => write!(f, "bonsai signature budget exhausted"),
            SignError::Disagree => write!(f, "bonsai sign disagreed with itself"),
            SignError::Io(err) => write!(f, "bonsai signer io: {err}"),
            SignError::Ceiling => write!(f, "bonsai ceiling must be 1..=2^20"),
        }
    }
}

impl std::error::Error for SignError {}

impl From<SignError> for String {
    fn from(err: SignError) -> Self {
        err.to_string()
    }
}

impl From<io::Error> for SignError {
    fn from(err: io::Error) -> Self {
        SignError::Io(err)
    }
}

/// On-disk regular key. `dir` holds `seeds` (60 bytes, mode 0600) and
/// `state` (counter, ceiling).
pub struct Signer {
    dir: PathBuf,
    seeds: Zeroizing<[u8; SEED_LEN * 3]>,
    counter: u64,
    ceiling: u64,
}

impl Signer {
    pub fn keygen(dir: &Path, ceiling: u64) -> Result<Self, SignError> {
        let ceiling = check_ceiling(ceiling)?;
        fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        let mut seeds = Zeroizing::new([0u8; SEED_LEN * 3]);
        getrandom::getrandom(seeds.as_mut())
            .map_err(|err| SignError::Io(io::Error::other(err.to_string())))?;
        write_secret(&dir.join("seeds"), seeds.as_ref())?;
        let signer = Signer {
            dir: dir.to_path_buf(),
            seeds,
            counter: 0,
            ceiling,
        };
        signer.store_state()?;
        Ok(signer)
    }

    pub fn open(dir: &Path) -> Result<Self, SignError> {
        let raw = fs::read(dir.join("seeds"))?;
        if raw.len() != SEED_LEN * 3 {
            return Err(SignError::Io(io::Error::other("seeds file length")));
        }
        let mut seeds = Zeroizing::new([0u8; SEED_LEN * 3]);
        seeds.copy_from_slice(&raw);
        let state = fs::read(dir.join("state"))?;
        if state.len() != 16 {
            return Err(SignError::Io(io::Error::other("state file length")));
        }
        let counter = u64::from_le_bytes(state[0..8].try_into().unwrap());
        let ceiling = u64::from_le_bytes(state[8..16].try_into().unwrap());
        check_ceiling(ceiling)?;
        Ok(Signer {
            dir: dir.to_path_buf(),
            seeds,
            counter,
            ceiling,
        })
    }

    pub fn counter(&self) -> u64 {
        self.counter
    }

    pub fn ceiling(&self) -> u64 {
        self.ceiling
    }

    pub fn public_key(&self) -> [u8; PUBLIC_KEY_LEN] {
        self.signing_key().public_key()
    }

    /// Releases one signature, or refuses once `counter` has reached the ceiling.
    pub fn sign(&mut self, message: &[u8]) -> Result<[u8; SIGNATURE_LEN], SignError> {
        if self.counter >= self.ceiling {
            return Err(SignError::Budget);
        }
        self.counter += 1;
        // Count is consumed before the signature exists.
        self.store_state()?;
        let key = self.signing_key();
        let first = key.sign(message);
        let second = key.sign(message);
        if first != second {
            return Err(SignError::Disagree);
        }
        Ok(first)
    }

    fn signing_key(&self) -> SigningKey {
        let sk_seed: [u8; SEED_LEN] = self.seeds[0..SEED_LEN].try_into().unwrap();
        let sk_prf: [u8; SEED_LEN] = self.seeds[SEED_LEN..SEED_LEN * 2].try_into().unwrap();
        let pk_seed: [u8; SEED_LEN] = self.seeds[SEED_LEN * 2..].try_into().unwrap();
        SigningKey::from_seeds(KeyMode::Regular, sk_seed, sk_prf, pk_seed)
    }

    fn store_state(&self) -> Result<(), SignError> {
        let mut buf = [0u8; 16];
        buf[..8].copy_from_slice(&self.counter.to_le_bytes());
        buf[8..].copy_from_slice(&self.ceiling.to_le_bytes());
        write_secret(&self.dir.join("state"), &buf)?;
        File::open(&self.dir)?.sync_all()?;
        Ok(())
    }
}

pub fn check_ceiling(ceiling: u64) -> Result<u64, SignError> {
    if (1..=DEFAULT_HARD_STOP).contains(&ceiling) {
        Ok(ceiling)
    } else {
        Err(SignError::Ceiling)
    }
}

pub const CHECKIN_CONTEXT: &[u8] = b"SEZS-USHER-CHECKIN-V1";

pub fn canonical_checkin(event_id: &str, usher_hex: &str, ticket_id: &str, nonce: u64) -> String {
    format!(
        "SEZS-USHER-CHECKIN-V1\nevent: {event_id}\nusher: {usher_hex}\nticket: {ticket_id}\nnonce: {nonce}"
    )
}

/// Zakura frame for a check-in: `[len] || SEZS-USHER-CHECKIN-V1 || text`.
/// The text is the canonical body. Bonsai then signs these exact bytes.
pub fn frame_checkin(message: &[u8]) -> Result<Vec<u8>, String> {
    let length = u8::try_from(CHECKIN_CONTEXT.len()).map_err(|_| "bonsai context".to_string())?;
    let mut bytes = Vec::with_capacity(1 + CHECKIN_CONTEXT.len() + message.len());
    bytes.push(length);
    bytes.extend_from_slice(CHECKIN_CONTEXT);
    bytes.extend_from_slice(message);
    Ok(bytes)
}

fn write_secret(path: &Path, bytes: &[u8]) -> Result<(), SignError> {
    let tmp = path.with_extension("tmp");
    {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch() -> PathBuf {
        let n = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("bonsai-signer-{n}"));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn ceiling_one_refuses_the_second_signature() {
        let dir = scratch();
        let mut signer = Signer::keygen(&dir, 1).unwrap();
        let pk = signer.public_key();
        let first = signer.sign(b"one").unwrap();
        assert_eq!(signer.counter(), 1);
        assert!(zpq_sha2_160::verify(&pk, b"one", &first));
        let err = signer.sign(b"two").unwrap_err();
        assert!(matches!(err, SignError::Budget));
        let reopened = Signer::open(&dir).unwrap();
        assert_eq!(reopened.counter(), 1);
        assert_eq!(reopened.public_key(), pk);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ceiling_above_the_stop_is_rejected() {
        assert!(check_ceiling(DEFAULT_HARD_STOP).is_ok());
        assert!(check_ceiling(DEFAULT_HARD_STOP + 1).is_err());
        assert!(check_ceiling(0).is_err());
    }

    #[test]
    fn checkin_text_matches_the_contract_layout() {
        let hex = "ab".repeat(40);
        let text = canonical_checkin("evt", &hex, "tkt", 7);
        assert_eq!(
            text,
            format!("SEZS-USHER-CHECKIN-V1\nevent: evt\nusher: {hex}\nticket: tkt\nnonce: 7")
        );
        assert!(!text.ends_with('\n'));
        let framed = frame_checkin(text.as_bytes()).unwrap();
        assert_eq!(framed[0], CHECKIN_CONTEXT.len() as u8);
        assert_eq!(&framed[1..1 + CHECKIN_CONTEXT.len()], CHECKIN_CONTEXT);
        assert_eq!(&framed[1 + CHECKIN_CONTEXT.len()..], text.as_bytes());
    }
}

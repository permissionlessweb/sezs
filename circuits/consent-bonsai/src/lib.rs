//! Guest consent for Track A and Track B.
//!
//! Austin, 2026-12-05: consent is a pure Bonsai signature (ZPQ-SHA2-160,
//! `valargroup/bonsai` @ `995e708`), regular key mode, stateless. No ed25519
//! hybrid. The signer is stateless: this crate does not keep a signature
//! counter. The per-key budget (~2^21 signatures in regular mode) is a
//! signer-side limit, not a circuit input.
//!
//! The CosmWasm host function `bonsai_verify(message, signature, public_key)`
//! belongs to the sezs-bonsai-cosmwasm instance. This crate is the byte
//! binding that host must use, and the in-circuit commitment each track
//! publishes so the host can tie that signature to the ticket statement.
//!
//! The 7,812-byte signature is not verified inside either circuit. A Bonsai
//! public key is a 20-byte seed plus a hypertree root; recomputing that root
//! inside Halo2, Ragu or Flock is not the consent check. Each circuit instead
//! commits the 40-byte public key into a public digest the host recomputes
//! from the key and the public statement. The formulas live in the track
//! crates (`tachyon-pcd` Poseidon, `ligerito-tree` BLAKE3). Usher Bonsai
//! signatures stay out of the ticket circuit (Austin, earlier the same day).
//!
//! Austin, 2026-12-08: do not pass a spend secret in. `from_seeds` signs
//! whatever three 20-byte arrays it is given and does not notice if they
//! were hashed from a spend secret. This crate does not store the print-time
//! key. The host has to. One key for the run means the ~2^21 signature
//! budget is that key's budget.

use zpq_sha2_160::{
    verify as bonsai_verify, KeyMode, SigningKey, PUBLIC_KEY_BYTES, SIGNATURE_BYTES,
};

/// Domain tag. A door consent cannot be replayed as any other Bonsai message
/// this program builds, because every message starts with these bytes.
pub const DOMAIN_TAG: &[u8] = b"sezs-guest-consent-v1\0";

pub const PK_BYTES: usize = PUBLIC_KEY_BYTES;
pub const SIG_BYTES: usize = SIGNATURE_BYTES;

/// Regular Bonsai key from three caller-supplied seeds. No constructor takes
/// a spend secret. Nothing here rejects seeds that were derived from one,
/// and nothing here stores the key designated at print.
pub struct EventKey {
    pk: [u8; PK_BYTES],
    signing: SigningKey,
}

impl EventKey {
    pub fn from_seeds(sk_seed: [u8; 20], prf_seed: [u8; 20], pk_seed: [u8; 20]) -> Self {
        let signing = SigningKey::from_seeds(KeyMode::Regular, sk_seed, prf_seed, pk_seed);
        let pk = signing.public_key();
        Self { pk, signing }
    }

    pub fn public_key(&self) -> [u8; PK_BYTES] {
        self.pk
    }

    pub fn sign(&self, message: &[u8]) -> [u8; SIG_BYTES] {
        self.signing.sign(message)
    }
}

/// Bytes the host passes to `bonsai_verify` as the message.
///
/// ```text
/// b"sezs-guest-consent-v1\0" || pk || nullifier || event || domain || root
/// ```
///
/// Each of `nullifier`, `event`, `domain` and `root` is 32 bytes in that
/// track's own encoding (Poseidon field little-endian, or BLAKE3 digest /
/// word padded with zeros up to 32). The public key is inside the message so
/// a signature under a different key cannot be swapped onto this statement.
pub fn message(
    pk: &[u8; PK_BYTES],
    nullifier: &[u8; 32],
    event: &[u8; 32],
    domain: &[u8; 32],
    root: &[u8; 32],
) -> Vec<u8> {
    let mut m = Vec::with_capacity(DOMAIN_TAG.len() + PK_BYTES + 128);
    m.extend_from_slice(DOMAIN_TAG);
    m.extend_from_slice(pk);
    m.extend_from_slice(nullifier);
    m.extend_from_slice(event);
    m.extend_from_slice(domain);
    m.extend_from_slice(root);
    m
}

/// Stateless verify. Same function the host must run. Key mode is not an
/// argument: regular and custody signatures verify the same way.
pub fn verify(pk: &[u8], message: &[u8], signature: &[u8]) -> bool {
    pk.len() == PK_BYTES && signature.len() == SIG_BYTES && bonsai_verify(pk, message, signature)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regular_signature_verifies_and_is_bound_to_the_statement() {
        let key = EventKey::from_seeds([1u8; 20], [2u8; 20], [3u8; 20]);
        let nf = [1u8; 32];
        let event = [2u8; 32];
        let domain = [3u8; 32];
        let root = [4u8; 32];
        let msg = message(&key.public_key(), &nf, &event, &domain, &root);
        let sig = key.sign(&msg);
        assert!(verify(&key.public_key(), &msg, &sig));
        let mut other = msg.clone();
        let last = other.len() - 1;
        other[last] ^= 1;
        assert!(!verify(&key.public_key(), &other, &sig));
        let mut wrong_key = key.public_key();
        wrong_key[0] ^= 1;
        assert!(!verify(&wrong_key, &msg, &sig));
        let other = EventKey::from_seeds([4u8; 20], [5u8; 20], [6u8; 20]);
        assert_ne!(other.public_key(), key.public_key());
        assert!(!verify(&key.public_key(), &msg, &other.sign(&msg)));
    }
}

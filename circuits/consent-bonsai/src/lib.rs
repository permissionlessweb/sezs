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

use zpq_sha2_160::{
    verify as bonsai_verify, KeyMode, SigningKey, PUBLIC_KEY_BYTES, SIGNATURE_BYTES,
};

/// Domain tag. A door consent cannot be replayed as any other Bonsai message
/// this program builds, because every message starts with these bytes.
pub const DOMAIN_TAG: &[u8] = b"sezs-guest-consent-v1\0";

pub const PK_BYTES: usize = PUBLIC_KEY_BYTES;
pub const SIG_BYTES: usize = SIGNATURE_BYTES;

/// Ticket-scoped regular key. One key per ticket secret. The public key is
/// what the circuit binds; the seeds never leave this type.
pub struct TicketKey {
    pk: [u8; PK_BYTES],
    signing: SigningKey,
}

impl TicketKey {
    /// Derive a regular Bonsai key from the 32-byte ticket secret.
    ///
    /// The three seeds are BLAKE3 prefixes, not the secret itself, so a
    /// leaked public key does not show the secret. The circuit does not
    /// recompute this derivation.
    pub fn from_ticket_secret(secret: &[u8; 32]) -> Self {
        let signing = SigningKey::from_seeds(
            KeyMode::Regular,
            seed20(b"sezs-bonsai-sk-seed-v1\0", secret),
            seed20(b"sezs-bonsai-sk-prf-v1\0", secret),
            seed20(b"sezs-bonsai-pk-seed-v1\0", secret),
        );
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

fn seed20(tag: &[u8], secret: &[u8; 32]) -> [u8; 20] {
    let mut h = blake3::Hasher::new();
    h.update(tag);
    h.update(secret);
    let out = h.finalize();
    out.as_bytes()[..20].try_into().unwrap()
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
        let secret = [7u8; 32];
        let key = TicketKey::from_ticket_secret(&secret);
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
    }
}

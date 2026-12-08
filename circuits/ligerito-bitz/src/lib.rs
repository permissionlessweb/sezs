//! Bit-decomposed ticket witness, packed into F<sub>2</sub><sup>128</sup> and
//! proved with Flock Ligerito @ `b684b12`.
//!
//! The native ring is F<sub>2</sub>. [`pack_witness`] groups 128 witness bits
//! into one `F128` (the inclusion of F<sub>2</sub> into F<sub>2</sub><sup>128</sup>,
//! Flock's DP24 ring-switch). The smallest embedded `LigeritoProfile::Fast`
//! config at this pin is `m = 22`, so the committed witness is `2^22` bits
//! even though the relation uses 256 of them.
//!
//! `verify_ligerito` accepts only `C = I` (the product is the witness bit
//! itself). Each nullifier bit is pinned that way: a set bit is the product
//! of the constant-one column with itself, and a clear bit is the product of
//! the zero row with that column. A private 256-bit string sits in the next
//! columns under the idempotent gate `x * 1 = x`, so it is committed and not
//! checked against a hash. A variable AND cannot also be pinned to a public
//! bit: one row per bit, and `C` cannot name a third column. Event, domain,
//! nonce, consent key, and root are absorbed into the transcript only.
//!
//! The matrices depend on the nullifier, so each statement is a different
//! circuit. That is not a single footer registration. The proof object is
//! `R1csProofLigerito` (the host's version-2 type), not the version-3 union
//! proof `ligerito-tree` produces.

use flock_prover::challenger::{Challenger, FsChallenger};
use flock_prover::pcs::pack::pack_witness;
use flock_prover::pcs::{Commitment, PcsParams};
use flock_prover::proof::R1csProofLigerito;
use flock_prover::prover::prove_ligerito;
use flock_prover::r1cs::{BlockR1cs, SparseBinaryMatrix, WitnessLayout};
use flock_prover::verifier::verify_ligerito;
use std::sync::OnceLock;

pub const FLOCK_REV: &str = "b684b1258e4b1f202bec24afd660ace851b09e5e";
pub const DOMAIN_SEP: &[u8] = b"sezs-ticket-bitz-v0";

/// Smallest `m` with an embedded Fast config (`configs/ligerito/m22_fast.toml`).
pub const M: usize = 22;
pub const K_LOG: usize = 10;
pub const K_SKIP: usize = 6;
pub const NULLIFIER_BITS: usize = 256;
/// Column pinned to 1 in every block. Public bits are products of this wire.
pub const CONST_COL: usize = 512;
pub const LOG_PACKING: usize = 7;

const K: usize = 1 << K_LOG;

pub type Digest = [u8; 32];
pub type Word = [u8; 16];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Statement {
    pub event: Word,
    pub domain: Word,
    pub nonce: Word,
    pub nullifier: Digest,
    pub consent_key: Digest,
    pub root: Digest,
}

impl Statement {
    /// Public bytes absorbed before the R1CS binding. The secret is absent.
    pub fn transcript_bytes(&self) -> [u8; 144] {
        let mut out = [0u8; 144];
        out[0..16].copy_from_slice(&self.event);
        out[16..32].copy_from_slice(&self.domain);
        out[32..48].copy_from_slice(&self.nonce);
        out[48..80].copy_from_slice(&self.nullifier);
        out[80..112].copy_from_slice(&self.consent_key);
        out[112..144].copy_from_slice(&self.root);
        out
    }
}

#[derive(Clone, Debug)]
pub struct Ticket {
    pub statement: Statement,
    pub secret: Digest,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct TicketProof {
    pub proof: R1csProofLigerito,
    pub commitment: Commitment,
}

impl TicketProof {
    pub fn to_bytes(&self) -> Vec<u8> {
        bincode::serialize(self).expect("proof bytes")
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum VerifyError {
    Proof,
}

pub fn nullifier_bit(nullifier: &Digest, i: usize) -> bool {
    (nullifier[i / 8] >> (i % 8)) & 1 == 1
}

fn secret_bit(secret: &Digest, i: usize) -> bool {
    (secret[i / 8] >> (i % 8)) & 1 == 1
}

pub fn pcs_params() -> PcsParams {
    use flock_prover::pcs::ligerito::LigeritoProfile;
    PcsParams {
        m: M,
        log_inv_rate: 1,
        log_batch_size: 6,
        profile: LigeritoProfile::Fast,
        num_lanes: None,
        merkle_hash: Default::default(),
    }
}

/// Base matrix for one block. `C` is the identity, which `verify_ligerito` requires.
///
/// Row `i < 256` forces witness bit `i` to nullifier bit `i`. Rows
/// `256..512` are `x * 1 = x` for the private string. Row [`CONST_COL`] forces
/// that column to 1. Every other row forces its bit to 0.
pub fn r1cs(statement: &Statement) -> BlockR1cs {
    let mut a_rows = vec![Vec::new(); K];
    let mut b_rows = vec![Vec::new(); K];
    for i in 0..NULLIFIER_BITS {
        if nullifier_bit(&statement.nullifier, i) {
            a_rows[i] = vec![CONST_COL];
            b_rows[i] = vec![CONST_COL];
        } else {
            b_rows[i] = vec![CONST_COL];
        }
        let s = 256 + i;
        a_rows[s] = vec![s];
        b_rows[s] = vec![CONST_COL];
    }
    a_rows[CONST_COL] = vec![CONST_COL];
    b_rows[CONST_COL] = vec![CONST_COL];
    let c_rows: Vec<Vec<usize>> = (0..K).map(|i| vec![i]).collect();
    BlockR1cs {
        m: M,
        k_log: K_LOG,
        k_skip: K_SKIP,
        useful_bits: K,
        a_0: SparseBinaryMatrix::new(K, K, a_rows),
        b_0: SparseBinaryMatrix::new(K, K, b_rows),
        c_0: SparseBinaryMatrix::new(K, K, c_rows),
        layout: WitnessLayout::RowMajor,
        const_pin: Some(CONST_COL),
        digest_cache: OnceLock::new(),
        csc_cache: OnceLock::new(),
    }
}

fn set_col(z: &mut [bool], block: usize, col: usize, value: bool) {
    z[(block << K_LOG) | col] = value;
}

/// `2^M` bits. The same factors are repeated in every block, because the
/// base matrix is tiled.
pub fn witness(ticket: &Ticket) -> Vec<bool> {
    let n_blocks = 1usize << (M - K_LOG);
    let mut z = vec![false; 1usize << M];
    for block in 0..n_blocks {
        for i in 0..NULLIFIER_BITS {
            set_col(
                &mut z,
                block,
                i,
                nullifier_bit(&ticket.statement.nullifier, i),
            );
            set_col(&mut z, block, 256 + i, secret_bit(&ticket.secret, i));
        }
        set_col(&mut z, block, CONST_COL, true);
    }
    z
}

fn challenger(statement: &Statement) -> FsChallenger {
    let mut ch = FsChallenger::new(DOMAIN_SEP);
    ch.observe_label(b"sezs-ticket-statement");
    ch.observe_bytes(&statement.transcript_bytes());
    ch
}

pub fn prove(ticket: &Ticket) -> TicketProof {
    let built = r1cs(&ticket.statement);
    let z = witness(ticket);
    assert!(
        built.satisfies(&z),
        "witness must satisfy the pinned-bit relation"
    );
    let packed = pack_witness(&z, M);
    assert_eq!(packed.len(), 1usize << (M - LOG_PACKING));
    let params = pcs_params();
    let mut ch = challenger(&ticket.statement);
    let (proof, commitment, _) = prove_ligerito(&built, packed, &params, &mut ch);
    TicketProof { proof, commitment }
}

pub fn verify(proof: &TicketProof, statement: &Statement) -> Result<(), VerifyError> {
    let built = r1cs(statement);
    let params = pcs_params();
    let lc = built.sparse_lincheck_circuit();
    let mut ch = challenger(statement);
    verify_ligerito(
        &built,
        &proof.commitment,
        &proof.proof,
        &lc,
        &params,
        &mut ch,
    )
    .map(|_| ())
    .map_err(|_| VerifyError::Proof)
}

fn word(label: &str) -> Word {
    let mut h = blake3::Hasher::new();
    h.update(b"sezs-bitz-word-v0");
    h.update(label.as_bytes());
    let d = h.finalize();
    d.as_bytes()[0..16].try_into().unwrap()
}

fn digest(label: &str) -> Digest {
    let mut h = blake3::Hasher::new();
    h.update(b"sezs-bitz-digest-v0");
    h.update(label.as_bytes());
    *h.finalize().as_bytes()
}

pub fn fixture() -> Ticket {
    Ticket {
        statement: Statement {
            event: word("speakez-sessions"),
            domain: word("http://127.0.0.1:3051"),
            nonce: word("nonce"),
            nullifier: digest("nullifier"),
            consent_key: digest("consent"),
            root: digest("root"),
        },
        secret: digest("secret"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn honest_proof_verifies_and_rejects_a_flipped_statement() {
        let ticket = fixture();
        let built = r1cs(&ticket.statement);
        // `verify_ligerito` returns `NonIdentityC` for any other `c_0`.
        // An AND of two private columns is that shape, and the release test
        // used to report it only as `VerifyError::Proof`.
        assert!(
            built.c0_is_identity(),
            "verify_ligerito rejects a non-identity C"
        );
        assert!(built.satisfies(&witness(&ticket)));
        let proof = prove(&ticket);
        let params = pcs_params();
        let lc = built.sparse_lincheck_circuit();
        let mut ch = challenger(&ticket.statement);
        verify_ligerito(
            &built,
            &proof.commitment,
            &proof.proof,
            &lc,
            &params,
            &mut ch,
        )
        .expect("honest proof");
        assert_eq!(verify(&proof, &ticket.statement), Ok(()));

        let mut bad_root = ticket.statement.clone();
        bad_root.root[0] ^= 1;
        assert_eq!(verify(&proof, &bad_root), Err(VerifyError::Proof));

        let mut bad_null = ticket.statement.clone();
        bad_null.nullifier[0] ^= 1;
        assert_eq!(verify(&proof, &bad_null), Err(VerifyError::Proof));
    }
}

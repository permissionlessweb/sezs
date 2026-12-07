//! Ticket words opened by [rotkonetworks/ligerito](https://github.com/rotkonetworks/ligerito)
//! @ `88edd7bb` (v0.9.0). This is the polynomial commitment only.
//!
//! The committed polynomial is the depth-10 ticket opening, packed one `u32`
//! per `GF(2^32)` coefficient. `prove` / `verify` open the public coefficients
//! (event, domain, nonce, nullifier, consent key, root). They do not constrain
//! the BLAKE3 compressions. A prover who knows the public words can commit to
//! them without a real path. `ligerito-tree` is the circuit that proves the
//! relation, with Flock's Ligerito as the PCS under the R1CS.
//!
//! The native hashes below use the same IV, flags, and QMDB level tweak as
//! `ligerito-tree`. The compression is `blake3` 1.5's, not `flock_hash`.

use ligerito::eval_proof::EvalClaim;
use ligerito::{
    hardcoded_config_12, hardcoded_config_12_verifier, hardcoded_config_20,
    hardcoded_config_20_verifier, prove_with_evaluations, verify_with_evaluations, FiatShamir,
    FinalizedLigeritoProof, ProverConfig, VerifierConfig,
};
use ligerito_binary_fields::{BinaryElem128, BinaryElem32};
use std::marker::PhantomData;

/// Detached commit of `~/abstract/_agent-tmp/circuits-refs/ligerito`.
pub const REV: &str = "88edd7bb95267aaf149d74493e6f0bb921e71313";
pub const DOMAIN_SEP: &[u8] = b"sezs-ticket-rotko-ligerito-v0";
pub const DEPTH: usize = 10;

/// `hardcoded_config_12`: 4096 coefficients. The ticket opening fits.
pub const TICKET_LOG: usize = 12;
/// Upstream's advertised size. Not a ticket witness.
pub const RAW_LOG: usize = 20;

const IV: [u32; 8] = [
    0x6A09_E667,
    0xBB67_AE85,
    0x3C6E_F372,
    0xA54F_F53A,
    0x510E_527F,
    0x9B05_688C,
    0x1F83_D9AB,
    0x5BE0_CD19,
];
const FLAG_COMMIT: u32 = 1;
const FLAG_NULLIFIER: u32 = 2;
const FLAG_PK: u32 = 12;
const FLAG_CONSENT: u32 = 11;
const QMDB_NODE_FLAGS: u32 = 27;

pub type Digest = [u32; 8];
pub type Word = [u32; 4];

/// Coefficient index of the first public word. Layout is 36 little-endian
/// `u32`s: event, domain, nonce, nullifier, consent key, root.
pub const PUBLIC_WORDS: usize = 36;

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
    pub fn words(&self) -> [u32; PUBLIC_WORDS] {
        let mut w = [0u32; PUBLIC_WORDS];
        w[0..4].copy_from_slice(&self.event);
        w[4..8].copy_from_slice(&self.domain);
        w[8..12].copy_from_slice(&self.nonce);
        w[12..20].copy_from_slice(&self.nullifier);
        w[20..28].copy_from_slice(&self.consent_key);
        w[28..36].copy_from_slice(&self.root);
        w
    }
}

#[derive(Clone, Debug)]
pub struct Ticket {
    pub statement: Statement,
    poly: Vec<BinaryElem32>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct TicketProof {
    pub proof: FinalizedLigeritoProof<BinaryElem32, BinaryElem128>,
}

impl TicketProof {
    pub fn to_bytes(&self) -> Vec<u8> {
        bincode::serialize(self).expect("proof bytes")
    }
    /// Library byte count, without the bincode framing.
    pub fn structured_bytes(&self) -> usize {
        self.proof.size_of()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum VerifyError {
    Proof,
}

pub fn ticket_prover_config() -> ProverConfig<BinaryElem32, BinaryElem128> {
    hardcoded_config_12(PhantomData, PhantomData)
}

pub fn ticket_verifier_config() -> VerifierConfig {
    hardcoded_config_12_verifier()
}

pub fn raw20_prover_config() -> ProverConfig<BinaryElem32, BinaryElem128> {
    hardcoded_config_20(PhantomData, PhantomData)
}

pub fn raw20_verifier_config() -> VerifierConfig {
    hardcoded_config_20_verifier()
}

fn transcript() -> FiatShamir {
    FiatShamir::new_blake3_with_domain(DOMAIN_SEP)
}

fn claims(st: &Statement) -> Vec<EvalClaim<BinaryElem32>> {
    st.words()
        .into_iter()
        .enumerate()
        .map(|(index, w)| EvalClaim {
            index,
            value: BinaryElem32::from(w),
        })
        .collect()
}

/// Open the 36 public words. The verifier passes the statement it expects.
pub fn prove(ticket: &Ticket) -> TicketProof {
    let proof = prove_with_evaluations(
        &ticket_prover_config(),
        &ticket.poly,
        &claims(&ticket.statement),
        transcript(),
    )
    .expect("ticket opening");
    TicketProof { proof }
}

pub fn verify(p: &TicketProof, expected: &Statement) -> Result<(), VerifyError> {
    let ok = verify_with_evaluations::<BinaryElem32, BinaryElem128>(
        &ticket_verifier_config(),
        &p.proof,
        &claims(expected),
        transcript(),
    )
    .map_err(|_| VerifyError::Proof)?;
    if ok {
        Ok(())
    } else {
        Err(VerifyError::Proof)
    }
}

/// One commitment of a `2^20` polynomial of `i` at coefficient `i`, with no
/// evaluation claims. This is the upstream bench shape, not a ticket.
pub fn prove_raw_20() -> FinalizedLigeritoProof<BinaryElem32, BinaryElem128> {
    let poly: Vec<BinaryElem32> = (0..(1usize << RAW_LOG))
        .map(|i| BinaryElem32::from(i as u32))
        .collect();
    ligerito::prove_blake3(&raw20_prover_config(), &poly).expect("raw 2^20")
}

pub fn verify_raw_20(p: &FinalizedLigeritoProof<BinaryElem32, BinaryElem128>) -> bool {
    ligerito::verify_blake3::<BinaryElem32, BinaryElem128>(&raw20_verifier_config(), p)
        .expect("raw 2^20 verify")
}

fn compress(cv: &[u32; 8], m: &[u32; 16], flags: u32) -> Digest {
    let mut cv = *cv;
    let mut block = [0u8; 64];
    for (i, w) in m.iter().enumerate() {
        block[4 * i..4 * i + 4].copy_from_slice(&w.to_le_bytes());
    }
    blake3::platform::Platform::detect().compress_in_place(
        &mut cv,
        &block,
        64,
        0,
        flags as u8,
    );
    cv
}

fn msg(parts: &[&[u32]]) -> [u32; 16] {
    let mut m = [0u32; 16];
    let mut i = 0;
    for p in parts {
        m[i..i + p.len()].copy_from_slice(p);
        i += p.len();
    }
    m
}

fn node(level: usize, l: &Digest, r: &Digest) -> Digest {
    let mut cv = IV;
    cv[0] ^= level as u32;
    compress(&cv, &msg(&[l, r]), QMDB_NODE_FLAGS)
}

fn commitment(secret: &Digest, sku: &Word, event: &Word) -> Digest {
    compress(&IV, &msg(&[secret, sku, event]), FLAG_COMMIT)
}

fn nullifier(secret: &Digest, event: &Word) -> Digest {
    compress(&IV, &msg(&[secret, event]), FLAG_NULLIFIER)
}

fn consent_key(nf: &Digest, pk: &[u8; 40]) -> Digest {
    let mut block = [0u32; 16];
    for i in 0..10 {
        block[i] = u32::from_le_bytes(pk[4 * i..4 * i + 4].try_into().unwrap());
    }
    let pkd = compress(&IV, &block, FLAG_PK);
    compress(&IV, &msg(&[nf, &pkd]), FLAG_CONSENT)
}

/// Depth-10 tree, four leaves, opening at index 1. Public words match the
/// native hashes. Private coefficients sit after `PUBLIC_WORDS` and are not
/// opened.
pub fn fixture() -> Ticket {
    let event = [1, 2, 3, 4];
    let domain = [5, 6, 7, 8];
    let nonce = [9, 10, 11, 12];
    let sku = [13, 14, 15, 16];
    let secret = [21u32, 22, 23, 24, 25, 26, 27, 28];
    let pk = [0xABu8; 40];
    let mut leaves = Vec::new();
    for i in 0..4u32 {
        let mut s = secret;
        s[0] ^= i;
        leaves.push(commitment(&s, &sku, &event));
    }
    let mut levels = vec![leaves];
    for h in 0..DEPTH {
        let cur = &levels[h];
        let mut empty = [0u32; 8];
        for k in 0..h {
            empty = node(k, &empty, &empty);
        }
        let next = cur
            .chunks(2)
            .map(|p| node(h, &p[0], p.get(1).unwrap_or(&empty)))
            .collect();
        levels.push(next);
    }
    let index = 1usize;
    let mut opened_secret = secret;
    opened_secret[0] ^= 1;
    let mut siblings = [[0u32; 8]; DEPTH];
    let mut i = index;
    for h in 0..DEPTH {
        let mut empty = [0u32; 8];
        for k in 0..h {
            empty = node(k, &empty, &empty);
        }
        siblings[h] = levels[h].get(i ^ 1).copied().unwrap_or(empty);
        i >>= 1;
    }
    let mut cur = commitment(&opened_secret, &sku, &event);
    for (l, s) in siblings.iter().enumerate() {
        cur = if (index >> l) & 1 == 1 {
            node(l, s, &cur)
        } else {
            node(l, &cur, s)
        };
    }
    assert_eq!(cur, levels[DEPTH][0], "opened path must be the tree root");
    let nf = nullifier(&opened_secret, &event);
    let statement = Statement {
        event,
        domain,
        nonce,
        nullifier: nf,
        consent_key: consent_key(&nf, &pk),
        root: cur,
    };
    let mut poly = vec![BinaryElem32::from(0u32); 1 << TICKET_LOG];
    for (i, w) in statement.words().into_iter().enumerate() {
        poly[i] = BinaryElem32::from(w);
    }
    let mut at = PUBLIC_WORDS;
    let private: Vec<u32> = opened_secret
        .into_iter()
        .chain(sku)
        .chain(pk.chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())))
        .chain(std::iter::once(index as u32))
        .chain(siblings.into_iter().flatten())
        .collect();
    for w in private {
        poly[at] = BinaryElem32::from(w);
        at += 1;
    }
    Ticket { statement, poly }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn honest_opening_verifies_and_a_flipped_root_does_not() {
        let ticket = fixture();
        let proof = prove(&ticket);
        verify(&proof, &ticket.statement).unwrap();
        let mut bad = ticket.statement.clone();
        bad.root[0] ^= 1;
        assert_eq!(verify(&proof, &bad), Err(VerifyError::Proof));
    }
}

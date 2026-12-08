//! Track B: the ticket consume statement over a BLAKE3 tree, proved with
//! Ligerito as implemented by Succinct's Flock (R1CS over GF(2), multilinear
//! PCS over F2^128, no trusted setup, hash-only assumptions).
//!
//! One BLAKE3 compression is one row of Flock's shipped BLAKE3 table. One
//! Merkle level is one row of Flock's `SwapTable` (the conditional swap from
//! `merkle_glue`) followed by one BLAKE3 row. The swap reads a private bit
//! word, so the leaf index is a witness and the circuit shape is the same for
//! every leaf: unlike the headstash claim (which wires the index into the
//! shape and therefore publishes it), this keeps the ticket position private,
//! as sezs-0001 requires.
//!
//! ```text
//! C    = B3(secret ‖ sku ‖ event,         FLAG_COMMIT)     leaf
//! N    = B3(secret ‖ event ‖ 0,           FLAG_NULLIFIER)  public
//! pkd  = B3(bonsai_pk ‖ 0,                FLAG_PK)         private
//! ck   = B3(N ‖ pkd,                      FLAG_CONSENT)    public consent binding
//! node = QMDB keyed BLAKE3(left ‖ right) at the child level
//! root = node after D levels                               public
//! ```
//!
//! Leaf, nullifier and consent compressions use the BLAKE3 IV, counter 0,
//! block_len 64, and a flag for domain separation. Tree nodes use QMDB's
//! form: `blake3::keyed_hash` with the IV's first byte xored by the child
//! level, which is one compression with flags 27. `secret` is 256 bits;
//! `sku`, `event`, `nonce`, `domain` are 128-bit words. The Bonsai signature
//! is not verified in this circuit; `ck` binds the 40-byte event public key
//! designated at print. That key is not derived from the spend secret. The
//! contract must require the key stored at print.

use flock_core::circuit::builder::{BuiltCircuit, CircuitBuilder, GateType, SlotId, SlotWitness};
use flock_core::field::F128;
use flock_core::r1cs::BlockR1cs;
use flock_core::schedule::TableType;
use flock_hash::blake3_compress;
use flock_prover::r1cs_hashes::blake3::{build_block_r1cs, io_schema, Compression};
use flock_prover::r1cs_hashes::merkle_glue::{SwapInput, SwapTable};
use std::sync::OnceLock;

mod host_blob;
pub use host_blob::{on_chain_ticket, OnChainTicket};

pub const IV: [u32; 8] = [
    0x6A09_E667,
    0xBB67_AE85,
    0x3C6E_F372,
    0xA54F_F53A,
    0x510E_527F,
    0x9B05_688C,
    0x1F83_D9AB,
    0x5BE0_CD19,
];

/// Same capacity as the Halo2 baseline (1,024 tickets per root).
pub const DEPTH: usize = 10;

pub const FLAG_COMMIT: u32 = 1;
pub const FLAG_NULLIFIER: u32 = 2;
pub const FLAG_PK: u32 = 12;
pub const FLAG_CONSENT: u32 = 11;
/// CHUNK_START | CHUNK_END | ROOT | KEYED_HASH. QMDB's node compression.
pub const QMDB_NODE_FLAGS: u32 = 27;

/// Row capacity per slot: `2^NU` rows. A depth-`D` proof uses `4 + D` BLAKE3
/// rows (commit, nullifier, Bonsai key, consent, one per level) and `D` swap rows.
pub const NU: usize = 8;
pub(crate) const DOMAIN_SEP: &[u8] = b"sezs-ticket-ligerito-v0";

pub type Digest = [u32; 8];
pub type Word = [u32; 4];

/// 128-bit encodings. Domain-separated BLAKE3 of the string, truncated.
pub fn word_of(tag: &str, s: &str) -> Word {
    let mut h = blake3::Hasher::new();
    h.update(tag.as_bytes());
    h.update(&[0]);
    h.update(s.as_bytes());
    let b = h.finalize();
    let b = b.as_bytes();
    core::array::from_fn(|i| u32::from_le_bytes(b[4 * i..4 * i + 4].try_into().unwrap()))
}
pub fn event_word(event: &str) -> Word {
    word_of("sezs-event-v3", event)
}
pub fn sku_word(sku: &str) -> Word {
    word_of("sezs-sku-v3", sku)
}
pub fn domain_word(domain: &str) -> Word {
    word_of("sezs-domain-v3", domain)
}

pub fn compress(m: &[u32; 16], flags: u32) -> Digest {
    blake3_compress(&IV, m, 0, 64, flags)[0..8]
        .try_into()
        .unwrap()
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

pub fn commitment(secret: &Digest, sku: &Word, event: &Word) -> Digest {
    compress(&msg(&[secret, sku, event]), FLAG_COMMIT)
}
pub fn nullifier(secret: &Digest, event: &Word) -> Digest {
    compress(&msg(&[secret, event]), FLAG_NULLIFIER)
}
/// IV with the child level xored into byte 0, matching QMDB
/// `blake3_keyed_hash_inplace` (qmdb @ 9d00cf70, hasher.rs).
pub fn level_cv(level: u8) -> [u32; 8] {
    let mut cv = IV;
    cv[0] ^= u32::from(level);
    cv
}

pub fn node(level: usize, l: &Digest, r: &Digest) -> Digest {
    let cv = level_cv(level as u8);
    blake3_compress(&cv, &msg(&[l, r]), 0, 64, QMDB_NODE_FLAGS)[0..8]
        .try_into()
        .unwrap()
}

/// One compression of the 40-byte Bonsai public key (the rest of the block is zero).
pub fn pk_block(pk: &[u8; 40]) -> [u32; 16] {
    let mut m = [0u32; 16];
    for i in 0..10 {
        m[i] = u32::from_le_bytes(pk[4 * i..4 * i + 4].try_into().unwrap());
    }
    m
}

pub fn pk_binding(pk: &[u8; 40]) -> Digest {
    compress(&pk_block(pk), FLAG_PK)
}

/// `ck = B3(nullifier ‖ pk_binding(pk))`. The host recomputes both hashes
/// from the public nullifier and the public key on the transaction.
pub fn consent_key(nullifier: &Digest, pk: &[u8; 40]) -> Digest {
    let d = pk_binding(pk);
    compress(&msg(&[nullifier, &d]), FLAG_CONSENT)
}

pub fn digest_bytes(d: &Digest) -> [u8; 32] {
    let mut b = [0u8; 32];
    for (i, w) in d.iter().enumerate() {
        b[4 * i..4 * i + 4].copy_from_slice(&w.to_le_bytes());
    }
    b
}

pub fn word_bytes(w: &Word) -> [u8; 32] {
    let mut b = [0u8; 32];
    for (i, word) in w.iter().enumerate() {
        b[4 * i..4 * i + 4].copy_from_slice(&word.to_le_bytes());
    }
    b
}

/// Append-only BLAKE3 guest tree, empty leaf = all-zero digest.
#[derive(Clone, Debug, Default)]
pub struct Blake3Tree<const D: usize> {
    leaves: Vec<Digest>,
}

impl<const D: usize> Blake3Tree<D> {
    pub fn new() -> Self {
        Self { leaves: vec![] }
    }
    pub fn append(&mut self, c: Digest) -> usize {
        assert!(self.leaves.len() < (1 << D), "tree full");
        self.leaves.push(c);
        self.leaves.len() - 1
    }
    pub fn len(&self) -> usize {
        self.leaves.len()
    }
    pub fn is_empty(&self) -> bool {
        self.leaves.is_empty()
    }
    fn empty(level: usize) -> Digest {
        let mut e = [0u32; 8];
        for h in 0..level {
            e = node(h, &e, &e);
        }
        e
    }
    fn levels(&self) -> Vec<Vec<Digest>> {
        let mut levels = vec![self.leaves.clone()];
        for h in 0..D {
            let cur = &levels[h];
            let e = Self::empty(h);
            let next = cur
                .chunks(2)
                .map(|p| node(h, &p[0], p.get(1).unwrap_or(&e)))
                .collect();
            levels.push(next);
        }
        levels
    }
    pub fn root(&self) -> Digest {
        if self.leaves.is_empty() {
            return Self::empty(D);
        }
        self.levels()[D][0]
    }
    /// Siblings bottom-up and the index.
    pub fn path(&self, index: usize) -> ([Digest; D], u32) {
        let levels = self.levels();
        let mut sib = [[0u32; 8]; D];
        let mut i = index;
        for h in 0..D {
            sib[h] = levels[h]
                .get(i ^ 1)
                .copied()
                .unwrap_or_else(|| Self::empty(h));
            i >>= 1;
        }
        (sib, index as u32)
    }
}

/// Holder witness for one consume proof.
#[derive(Clone, Debug)]
pub struct Opening<const D: usize> {
    pub secret: Digest,
    pub sku: Word,
    pub index: u32,
    pub siblings: [Digest; D],
    /// Bonsai verifying key bound into `ck`. The signature is not a witness.
    pub bonsai_pk: [u8; 40],
}

/// Public statement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Statement {
    pub event: Word,
    pub domain: Word,
    pub nonce: Word,
    pub root: Digest,
    pub nullifier: Digest,
    pub consent_key: Digest,
}

pub fn derive<const D: usize>(
    o: &Opening<D>,
    event: &Word,
    domain: &Word,
    nonce: &Word,
) -> Statement {
    let mut cur = commitment(&o.secret, &o.sku, event);
    let nf = nullifier(&o.secret, event);
    for (l, s) in o.siblings.iter().enumerate() {
        cur = if (o.index >> l) & 1 == 1 {
            node(l, s, &cur)
        } else {
            node(l, &cur, s)
        };
    }
    Statement {
        event: *event,
        domain: *domain,
        nonce: *nonce,
        root: cur,
        nullifier: nf,
        consent_key: consent_key(&nf, &o.bonsai_pk),
    }
}

// --- packing (same conventions as headstash-claim) -------------------------

fn pack4(w: [u32; 4]) -> F128 {
    F128::new(
        w[0] as u64 | ((w[1] as u64) << 32),
        w[2] as u64 | ((w[3] as u64) << 32),
    )
}
fn unpack4(v: F128) -> [u32; 4] {
    [
        v.lo as u32,
        (v.lo >> 32) as u32,
        v.hi as u32,
        (v.hi >> 32) as u32,
    ]
}
fn pack8(w: &[u32; 8]) -> [F128; 2] {
    [
        pack4([w[0], w[1], w[2], w[3]]),
        pack4([w[4], w[5], w[6], w[7]]),
    ]
}
fn unpack8(a: F128, b: F128) -> [u32; 8] {
    let (x, y) = (unpack4(a), unpack4(b));
    [x[0], x[1], x[2], x[3], y[0], y[1], y[2], y[3]]
}
fn pack_params(flags: u32) -> F128 {
    F128::new(0, 64u64 | ((flags as u64) << 32))
}
fn unpack_params(v: F128) -> (u64, u32, u32) {
    (v.lo, v.hi as u32, (v.hi >> 32) as u32)
}

// --- gates ------------------------------------------------------------------

struct Blake3Gate;

impl GateType for Blake3Gate {
    type Row = Compression;
    type Hint = ();
    fn table(&self) -> TableType {
        TableType::from_block_r1cs(&build_block_r1cs(NU)).with_io_schema(io_schema())
    }
    fn eval(&self, inputs: &[F128], _: &(), outputs: &mut Vec<F128>) -> Compression {
        let cv = unpack8(inputs[0], inputs[1]);
        let mut m = [0u32; 16];
        for i in 0..4 {
            m[4 * i..4 * i + 4].copy_from_slice(&unpack4(inputs[2 + i]));
        }
        let (counter, block_len, flags) = unpack_params(inputs[6]);
        let out = blake3_compress(&cv, &m, counter, block_len, flags);
        let lo = pack8(&out[0..8].try_into().unwrap());
        let hi = pack8(&out[8..16].try_into().unwrap());
        outputs.extend_from_slice(&[lo[0], lo[1], hi[0], hi[1]]);
        (cv, m, counter, block_len, flags)
    }
    fn witness(&self, _: &[Compression], _: usize) -> SlotWitness {
        SlotWitness::DeferredToRows
    }
}

/// Flock's conditional swap. Inputs: private bit word, running digest.
/// Hint: the sibling (free witness, bound through the compression it feeds).
struct SwapGate;

impl GateType for SwapGate {
    type Row = SwapInput;
    type Hint = Digest;
    fn table(&self) -> TableType {
        TableType::from_block_r1cs(&SwapTable::build_block_r1cs(NU))
            .with_io_schema(SwapTable::io_schema())
    }
    fn eval(&self, inputs: &[F128], sib: &Digest, outputs: &mut Vec<F128>) -> SwapInput {
        let bit_word = inputs[0].lo as u128 | ((inputs[0].hi as u128) << 64);
        let row = SwapInput {
            bit_word,
            prev: unpack8(inputs[1], inputs[2]),
            sib: *sib,
        };
        let (l, r) = SwapTable::outputs(&row);
        let (l, r) = (pack8(&l), pack8(&r));
        outputs.extend_from_slice(&[l[0], l[1], r[0], r[1]]);
        row
    }
    fn witness(&self, _: &[SwapInput], _: usize) -> SlotWitness {
        SlotWitness::DeferredToRows
    }
}

/// Positions of the statement words in the public segment.
#[derive(Clone, Copy, Debug)]
struct Layout {
    event: usize,
    domain: usize,
    nonce: usize,
    nullifier: usize,
    consent: usize,
    root: usize,
}

pub struct Built {
    pub circuit: BuiltCircuit,
    blake: SlotId,
    swap: SlotId,
    layout: Layout,
}

/// Build the consume circuit. Private: secret, sku, index bits, siblings.
pub fn build<const D: usize>(o: &Opening<D>, event: &Word, domain: &Word, nonce: &Word) -> Built {
    let mut b = Pb {
        b: CircuitBuilder::new(NU),
        n: 0,
    };
    let g = b.b.slot(Blake3Gate);
    let sw = b.b.slot(SwapGate);
    let iv = pack8(&IV);
    let cv = [b.public_value(iv[0]), b.public_value(iv[1])];
    let zero = b.public_value(F128::ZERO);

    let secret = pack8(&o.secret);
    let secret = [b.b.value(secret[0]), b.b.value(secret[1])];
    let sku = b.b.value(pack4(o.sku));
    let event_at = b_public_len(&b);
    let ev = b.public_value(pack4(*event));
    let domain_at = b_public_len(&b);
    let _dom = b.public_value(pack4(*domain));
    let nonce_at = b_public_len(&b);
    let _non = b.public_value(pack4(*nonce));

    let p_commit = b.public_value(pack_params(FLAG_COMMIT));
    let leaf =
        b.b.gate(g, &[cv[0], cv[1], secret[0], secret[1], sku, ev, p_commit]);

    let p_nf = b.public_value(pack_params(FLAG_NULLIFIER));
    let nf =
        b.b.gate(g, &[cv[0], cv[1], secret[0], secret[1], ev, zero, p_nf]);
    let nullifier_at = b_public_len(&b);
    b.publish(nf[0]);
    b.publish(nf[1]);

    let pk_m = pk_block(&o.bonsai_pk);
    let pk0 = b.b.value(pack4([pk_m[0], pk_m[1], pk_m[2], pk_m[3]]));
    let pk1 = b.b.value(pack4([pk_m[4], pk_m[5], pk_m[6], pk_m[7]]));
    let pk2 = b.b.value(pack4([pk_m[8], pk_m[9], pk_m[10], pk_m[11]]));
    let p_pk = b.public_value(pack_params(FLAG_PK));
    let pk_out = b.b.gate(g, &[cv[0], cv[1], pk0, pk1, pk2, zero, p_pk]);
    let p_ck = b.public_value(pack_params(FLAG_CONSENT));
    let ck =
        b.b.gate(g, &[cv[0], cv[1], nf[0], nf[1], pk_out[0], pk_out[1], p_ck]);
    let consent_at = b_public_len(&b);
    b.publish(ck[0]);
    b.publish(ck[1]);

    let p_node = b.public_value(pack_params(QMDB_NODE_FLAGS));
    let mut running = [leaf[0], leaf[1]];
    for l in 0..D {
        let cv_l = pack8(&level_cv(l as u8));
        let cv0 = b.public_value(cv_l[0]);
        let cv1 = b.public_value(cv_l[1]);
        let bit = b.b.value(F128::new(((o.index >> l) & 1) as u64, 0));
        let lr =
            b.b.gate_with_hint(sw, &[bit, running[0], running[1]], o.siblings[l]);
        let out = b.b.gate(g, &[cv0, cv1, lr[0], lr[1], lr[2], lr[3], p_node]);
        running = [out[0], out[1]];
    }
    let root_at = b_public_len(&b);
    b.publish(running[0]);
    b.publish(running[1]);

    let circuit = b.b.finish().expect("ticket circuit");
    Built {
        circuit,
        blake: g,
        swap: sw,
        layout: Layout {
            event: event_at,
            domain: domain_at,
            nonce: nonce_at,
            nullifier: nullifier_at,
            consent: consent_at,
            root: root_at,
        },
    }
}

/// `CircuitBuilder` at the pinned Flock revision has no public-length
/// accessor (the headstash claim relies on an uncommitted local patch that
/// adds one). The public segment grows by exactly one word per
/// `public_value` and per `publish`, so this wrapper counts them.
struct Pb {
    b: CircuitBuilder,
    n: usize,
}

impl Pb {
    fn public_value(&mut self, v: F128) -> flock_core::circuit::builder::Wire {
        self.n += 1;
        self.b.public_value(v)
    }
    fn publish(&mut self, w: flock_core::circuit::builder::Wire) {
        self.n += 1;
        self.b.publish(w)
    }
}

fn b_public_len(b: &Pb) -> usize {
    b.n
}

pub fn statement_of(public: &[F128], built: &Built) -> Statement {
    let l = built.layout;
    Statement {
        event: unpack4(public[l.event]),
        domain: unpack4(public[l.domain]),
        nonce: unpack4(public[l.nonce]),
        nullifier: unpack8(public[l.nullifier], public[l.nullifier + 1]),
        consent_key: unpack8(public[l.consent], public[l.consent + 1]),
        root: unpack8(public[l.root], public[l.root + 1]),
    }
}

/// What a verifier receives.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct TicketProof {
    pub proof: flock_core::proof::R1csProofCircuitMerged,
    pub commitment: flock_core::pcs::Commitment,
    pub public: Vec<F128>,
}

impl TicketProof {
    pub fn to_bytes(&self) -> Vec<u8> {
        bincode::serialize(self).expect("proof bytes")
    }
    pub fn proof_only_bytes(&self) -> usize {
        bincode::serialize(&self.proof).expect("proof bytes").len()
    }
}

fn pcs_params(union: &flock_core::union::UnionInstance) -> flock_core::pcs::PcsParams {
    use flock_core::pcs::ligerito::LigeritoProfile;
    flock_core::pcs::PcsParams {
        m: union.dense_m(),
        log_inv_rate: 1,
        log_batch_size: 6,
        profile: LigeritoProfile::Fast,
        num_lanes: union.commit_lanes(6),
        merkle_hash: Default::default(),
    }
}

/// The BLAKE3 and swap tables do not depend on the witness. Building either
/// one is most of a cold `prove`/`verify`, so both stay process-local.
fn cached_blake3() -> &'static BlockR1cs {
    static T: OnceLock<BlockR1cs> = OnceLock::new();
    T.get_or_init(|| build_block_r1cs(NU))
}

fn cached_swap() -> &'static BlockR1cs {
    static T: OnceLock<BlockR1cs> = OnceLock::new();
    T.get_or_init(|| SwapTable::build_block_r1cs(NU))
}

pub fn prove(built: &Built) -> TicketProof {
    use flock_core::union::UnionInstance;
    use flock_prover::challenger::FsChallenger;
    use flock_prover::prover::{self, UnionSlotProverInput};
    use flock_prover::r1cs_hashes::blake3::generate_witness_batch_major_partial;

    let c = &built.circuit;
    let union = UnionInstance::new(&c.shape.registry, c.shape.counts.clone());
    let params = pcs_params(&union);
    let b3 = cached_blake3();
    let sw = cached_swap();
    let b3_rows = c.rows::<Blake3Gate>(built.blake).to_vec();
    let sw_rows = c.rows::<SwapGate>(built.swap).to_vec();
    let mut inputs = vec![
        (
            c.registry_slot(built.blake),
            UnionSlotProverInput::new(
                generate_witness_batch_major_partial(&b3_rows, NU),
                b3.csc_lincheck_circuit(),
            ),
        ),
        (
            c.registry_slot(built.swap),
            UnionSlotProverInput::new(
                SwapTable::generate_witness_batch_major(&sw_rows, NU),
                sw.csc_lincheck_circuit(),
            ),
        ),
    ];
    inputs.sort_by_key(|(i, _)| *i);
    let mut ch = FsChallenger::new(DOMAIN_SEP);
    let (proof, commitment, _) = prover::prove_fast_ligerito_union_circuit(
        &union,
        &c.shape.circuit,
        &c.witness.public,
        &params,
        inputs.into_iter().map(|(_, x)| x).collect(),
        Vec::new(),
        &mut ch,
    );
    TicketProof {
        proof,
        commitment,
        public: c.witness.public.clone(),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum VerifyError {
    /// The public segment is not the verifier's circuit constants plus a statement.
    Public,
    /// The statement is not the one the verifier expects.
    Statement,
    /// The Ligerito proof does not verify.
    Proof,
}

/// The verifying shape. Private values are zero; the shape does not depend on
/// them or on the leaf index.
pub fn verifier_shape<const D: usize>() -> Built {
    let z = Opening::<D> {
        secret: [0; 8],
        sku: [0; 4],
        index: 0,
        siblings: [[0; 8]; D],
        bonsai_pk: [0; 40],
    };
    build(&z, &[0; 4], &[0; 4], &[0; 4])
}

/// Verify against an expected root, event, domain and nonce. Returns the
/// nullifier and the consent-key commitment the verifier must act on.
pub fn verify<const D: usize>(
    shape: &Built,
    p: &TicketProof,
    root: &Digest,
    event: &Word,
    domain: &Word,
    nonce: &Word,
) -> Result<Statement, VerifyError> {
    use flock_core::union::UnionInstance;
    use flock_prover::challenger::FsChallenger;
    use flock_prover::verifier;

    let skel = &shape.circuit.witness.public;
    if p.public.len() != skel.len() {
        return Err(VerifyError::Public);
    }
    let l = shape.layout;
    let statement_words = [
        l.event,
        l.domain,
        l.nonce,
        l.nullifier,
        l.nullifier + 1,
        l.consent,
        l.consent + 1,
        l.root,
        l.root + 1,
    ];
    for (i, (a, b)) in p.public.iter().zip(skel).enumerate() {
        if !statement_words.contains(&i) && a != b {
            return Err(VerifyError::Public);
        }
    }
    let st = statement_of(&p.public, shape);
    if st.root != *root || st.event != *event || st.domain != *domain || st.nonce != *nonce {
        return Err(VerifyError::Statement);
    }
    let c = &shape.circuit;
    let union = UnionInstance::new(&c.shape.registry, c.shape.counts.clone());
    let params = pcs_params(&union);
    let b3 = cached_blake3();
    let sw = cached_swap();
    let mut lcs: Vec<(usize, &dyn flock_core::lincheck::LincheckCircuit)> = vec![
        (c.registry_slot(shape.blake), b3.csc_lincheck_circuit()),
        (c.registry_slot(shape.swap), sw.csc_lincheck_circuit()),
    ];
    lcs.sort_by_key(|(i, _)| *i);
    let lcs: Vec<&dyn flock_core::lincheck::LincheckCircuit> =
        lcs.into_iter().map(|(_, x)| x).collect();
    let mut ch = FsChallenger::new(DOMAIN_SEP);
    verifier::verify_ligerito_union_circuit(
        &union,
        &c.shape.circuit,
        &p.public,
        &lcs,
        &p.commitment,
        &p.proof,
        &params,
        &mut ch,
    )
    .map_err(|_| VerifyError::Proof)?;
    Ok(st)
}

/// Row counts of one proof: (BLAKE3 rows, swap rows).
pub fn rows(built: &Built) -> (usize, usize) {
    (
        built.circuit.rows::<Blake3Gate>(built.blake).len(),
        built.circuit.rows::<SwapGate>(built.swap).len(),
    )
}

/// Fixture shared by the report, the criterion bench and the tests.
pub struct Fixture<const D: usize> {
    pub tree: Blake3Tree<D>,
    pub opening: Opening<D>,
    pub event: Word,
    pub domain: Word,
    pub nonce: Word,
}

impl<const D: usize> Fixture<D> {
    pub fn new(leaves: usize, index: usize) -> Self {
        let rnd = || {
            let mut b = [0u8; 32];
            getrandom::fill(&mut b).unwrap();
            let d: Digest = core::array::from_fn(|i| {
                u32::from_le_bytes(b[4 * i..4 * i + 4].try_into().unwrap())
            });
            d
        };
        let event = event_word("speakez-sessions");
        let domain = domain_word("http://127.0.0.1:3051");
        let sku = sku_word("ga");
        let secret = rnd();
        let mut tree = Blake3Tree::<D>::new();
        for i in 0..leaves {
            tree.append(if i == index {
                commitment(&secret, &sku, &event)
            } else {
                rnd()
            });
        }
        let (siblings, idx) = tree.path(index);
        let n = rnd();
        Self {
            opening: Opening {
                secret,
                sku,
                index: idx,
                siblings,
                bonsai_pk: [0x42; 40],
            },
            tree,
            event,
            domain,
            nonce: [n[0], n[1], n[2], n[3]],
        }
    }
    pub fn build(&self) -> Built {
        build(&self.opening, &self.event, &self.domain, &self.nonce)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_statement_matches_tree() {
        let f = Fixture::<4>::new(11, 6);
        let st = derive(&f.opening, &f.event, &f.domain, &f.nonce);
        assert_eq!(st.root, f.tree.root());
        let built = f.build();
        assert_eq!(statement_of(&built.circuit.witness.public, &built), st);
        assert_eq!(rows(&built), (4 + 4, 4));
    }

    #[test]
    fn shape_does_not_depend_on_index_or_secret() {
        let a = Fixture::<4>::new(11, 6).build();
        let b = Fixture::<4>::new(11, 3).build();
        assert_eq!(
            a.circuit.shape.circuit.digest(),
            b.circuit.shape.circuit.digest(),
            "leaf index is private"
        );
        assert_eq!(
            a.circuit.shape.circuit.digest(),
            verifier_shape::<4>().circuit.shape.circuit.digest()
        );
    }

    #[test]
    fn prove_verify_and_reject() {
        let f = Fixture::<4>::new(11, 5);
        let p = prove(&f.build());
        let shape = verifier_shape::<4>();
        let root = f.tree.root();
        let st = verify::<4>(&shape, &p, &root, &f.event, &f.domain, &f.nonce)
            .expect("honest proof verifies");
        assert_eq!(st.nullifier, nullifier(&f.opening.secret, &f.event));
        assert_eq!(
            verify::<4>(
                &shape,
                &p,
                &root,
                &f.event,
                &domain_word("https://evil.example"),
                &f.nonce
            ),
            Err(VerifyError::Statement)
        );
        let mut bad = TicketProof {
            proof: p.proof.clone(),
            commitment: p.commitment.clone(),
            public: p.public.clone(),
        };
        let nf = shape.layout.nullifier;
        bad.public[nf] += F128::ONE;
        assert_eq!(
            verify::<4>(&shape, &bad, &root, &f.event, &f.domain, &f.nonce),
            Err(VerifyError::Proof),
            "a flipped nullifier must fail"
        );
        let mut bad_iv = TicketProof {
            proof: p.proof.clone(),
            commitment: p.commitment.clone(),
            public: p.public.clone(),
        };
        bad_iv.public[0] += F128::ONE;
        assert_eq!(
            verify::<4>(&shape, &bad_iv, &root, &f.event, &f.domain, &f.nonce),
            Err(VerifyError::Public)
        );
    }

    #[test]
    fn wrong_sku_cannot_open_the_root() {
        let f = Fixture::<4>::new(11, 5);
        let mut o = f.opening.clone();
        o.sku[0] ^= 1;
        let p = prove(&build(&o, &f.event, &f.domain, &f.nonce));
        let shape = verifier_shape::<4>();
        assert_eq!(
            verify::<4>(&shape, &p, &f.tree.root(), &f.event, &f.domain, &f.nonce),
            Err(VerifyError::Statement)
        );
    }
}

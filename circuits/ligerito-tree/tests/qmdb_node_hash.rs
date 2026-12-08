//! Evidence for circuits/docs/tree-backends.md: QMDB's Merkle node hash is
//! exactly one BLAKE3 compression, so a Flock BLAKE3 row can prove it.
//!
//! The function below is a verbatim copy of `blake3_keyed_hash_inplace` from
//! LayerZero-Labs/qmdb @ 9d00cf703a2480d3280294cebaef59c61627ffc6,
//! crates/qmdb-common/src/utils/hasher.rs:66-83 (IV table at :104-114), used
//! for every tree node by crates/qmdb-common/src/merkletree/hash.rs:8-15.
//! We do not depend on qmdb; we copy the 10 lines.

use flock_hash::blake3_compress;

const BLAKE3_IV: [u32; 8] = [
    0x6A09E667, 0xBB67AE85, 0x3C6EF372, 0xA54FF53A, 0x510E527F, 0x9B05688C, 0x1F83D9AB, 0x5BE0CD19,
];

fn iv_u8() -> [u8; 32] {
    let mut b = [0u8; 32];
    for (i, w) in BLAKE3_IV.iter().enumerate() {
        b[4 * i..4 * i + 4].copy_from_slice(&w.to_le_bytes());
    }
    b
}

/// qmdb-common hasher.rs:66 `blake3_keyed_hash_inplace`, verbatim semantics.
fn qmdb_node(level: u8, left: &[u8; 32], right: &[u8; 32]) -> [u8; 32] {
    let mut iv = iv_u8();
    iv[0] ^= level;
    let mut input = [0u8; 64];
    input[..32].copy_from_slice(left);
    input[32..].copy_from_slice(right);
    *blake3::keyed_hash(&iv, &input).as_bytes()
}

// BLAKE3 flag bits.
const CHUNK_START: u32 = 1;
const CHUNK_END: u32 = 2;
const ROOT: u32 = 8;
const KEYED_HASH: u32 = 16;

/// The same value as a single compression: cv = level-tweaked IV (a public
/// per-level constant in the circuit), counter 0, block_len 64, flags 27.
fn as_one_compression(level: u8, left: &[u8; 32], right: &[u8; 32]) -> [u8; 32] {
    let k = {
        let mut iv = iv_u8();
        iv[0] ^= level;
        iv
    };
    let cv: [u32; 8] =
        core::array::from_fn(|i| u32::from_le_bytes(k[4 * i..4 * i + 4].try_into().unwrap()));
    let mut m = [0u32; 16];
    for i in 0..8 {
        m[i] = u32::from_le_bytes(left[4 * i..4 * i + 4].try_into().unwrap());
        m[8 + i] = u32::from_le_bytes(right[4 * i..4 * i + 4].try_into().unwrap());
    }
    let out = blake3_compress(&cv, &m, 0, 64, CHUNK_START | CHUNK_END | ROOT | KEYED_HASH);
    let mut b = [0u8; 32];
    for i in 0..8 {
        b[4 * i..4 * i + 4].copy_from_slice(&out[i].to_le_bytes());
    }
    b
}

#[test]
fn track_b_node_uses_the_qmdb_keyed_hash() {
    for level in [0u8, 1, 10, 63] {
        let left: [u8; 32] = core::array::from_fn(|i| (i as u8).wrapping_mul(3) ^ level);
        let right: [u8; 32] = core::array::from_fn(|i| {
            (i as u8)
                .wrapping_add(9)
                .wrapping_mul(level.wrapping_add(1))
        });
        let ld = core::array::from_fn(|i| {
            u32::from_le_bytes(left[4 * i..4 * i + 4].try_into().unwrap())
        });
        let rd = core::array::from_fn(|i| {
            u32::from_le_bytes(right[4 * i..4 * i + 4].try_into().unwrap())
        });
        let got = sezs_circuit_ligerito_tree::digest_bytes(&sezs_circuit_ligerito_tree::node(
            level as usize,
            &ld,
            &rd,
        ));
        assert_eq!(got, qmdb_node(level, &left, &right), "level {level}");
    }
}

#[test]
fn qmdb_node_hash_is_one_blake3_compression() {
    for level in [0u8, 1, 10, 11, 12, 13, 40, 63] {
        let left: [u8; 32] = core::array::from_fn(|i| (i as u8).wrapping_mul(7) ^ level);
        let right: [u8; 32] =
            core::array::from_fn(|i| (i as u8).wrapping_mul(13).wrapping_add(level));
        assert_eq!(
            qmdb_node(level, &left, &right),
            as_one_compression(level, &left, &right),
            "level {level}"
        );
    }
}

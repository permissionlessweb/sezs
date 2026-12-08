# Tree backends for SEZS tickets (SZ-27)

Status: research note, 2026-12-05. Written on branch `feat/circuits-workspace`. Every claim about outside code cites a
file and line at a pinned commit. Anything not checked against source is marked **unverified**.

Pinned sources (read-only clones in `~/abstract/_agent-tmp/circuits-refs/`, JMT in `~/abstract/_worktrees/jmt`):

| Source | Commit |
|---|---|
| LayerZero-Labs/qmdb | `9d00cf703a2480d3280294cebaef59c61627ffc6` (2026-10-30) |
| succinctlabs/flock (the rev headstash pins) | `b684b1258e4b1f202bec24afd660ace851b09e5e` |
| JMT (local worktree) | `~/abstract/_worktrees/jmt` working tree |
| Current tree | `circuits/sezs-ticket-v2` (production `sezs_consume_v2`) |

## 1. What the ticket system needs from a tree

From SEZS-0001 and `~/hermes-ops/sezs/design/ticket-transfer-pq-handshake.md` (sections 2, 7.1, 7.2):

| Need | Where it comes from |
|---|---|
| Membership of `C` under a published root, with the leaf index private | consume and rotate statement 1 |
| Nullifier non-membership (`N` unspent) | consume; rotate spends `N_old` into the **same** `NULLIFIERS` map |
| Append | `RegisterPaidLeaf` (paid leaves) and `RotateTicket` (appends `C_new` to `ROTATED_LEAVES`) |
| Leaf non-membership at append | rotate check "new_leaf canonical and not already present" |
| Historical roots | `UpdateGuestRoot` keeps every root; rotate needs `root_age >= delta_rot` |
| In-circuit path | the proof must open the path, so the hash must be cheap in the proof system |
| Capacity | 2^10 today (depth 10, 1,024 leaves per root epoch); C2 asks for 2^16 and 2^20 |

Today the nullifier and "already present" checks are contract map lookups, not tree proofs. That works for every backend
below, because the contract sees `N` and `C_new` in the clear. A tree-level non-membership proof is only needed if a
nullifier check has to happen inside a proof (for example in the Track A usher aggregate, where the chain sees only a
batch accumulator).

## 2. Capability matrix

| | Current GuestTree | Ligerito/BLAKE3 tree (Track B) | QMDB | JMT |
|---|---|---|---|---|
| Node hash | Poseidon P128Pow5T3 over Pasta Fp | QMDB keyed BLAKE3 (flags 27, child level in byte 0 of the IV). Adopted 2026-12-05 | BLAKE3 `keyed_hash`, key = IV with level XORed into byte 0 (hasher.rs:66-83, hash.rs:8-15) | `H("JMT::IntrnalNode" ‖ l ‖ r)`, `H` any `SimpleHasher` (lib.rs:316, proof.rs:23-24) |
| Leaf hash | `C` itself | `C` itself | BLAKE2b-512 truncated to 32 bytes over the whole entry (entry.rs:455-458) | `H("JMT::LeafNode" ‖ key_hash ‖ value_hash)` |
| Hash pluggable? | no (fixed to the circuit) | yes, our code | **no**: free functions, not a trait | **yes**: generic `SimpleHasher` |
| Arity / shape | binary, fixed depth 10 | binary, fixed depth D (10/16/20 measured) | binary; twigs of 2^11 leaves plus a 3-level active-bits subtree joined at level 11, then an upper tree (def.rs:146-194, twig.rs:171) | binary sparse Merkle tree over 256-bit key hashes, with leaf shortcuts |
| Membership | path of 10 | path of D | entry path 11 + 1 join + upper levels (`SingleProof`, singleproof.rs:1-15, verify at :88) | sparse path, variable length |
| Non-membership | no (contract map) | no (contract map) | yes natively: entries form a sorted list by key hash (`next_key_hash`, entry.rs:50) plus active bits; in a circuit this needs a 256-bit less-than and an active-bit opening | yes natively (exclusion proofs, ICS23 nonexistence in ics23_impl.rs:81) |
| Append | yes (incremental) | yes (incremental) | yes, append-only serial numbers is its design | insert anywhere (sparse) |
| Historical roots | kept by the contract | kept by the contract | **unverified** for old-root proofs; `SingleProof` is meant for "historical-existence proofs" (singleproof.rs:4-5) | versioned tree, old versions readable |
| Cost per level in Flock | n/a (field hash, millions of GF(2) constraints) | 1 BLAKE3 row + 1 swap row | 1 BLAKE3 row + 1 swap row (proved equal, see section 3) | 2 BLAKE3 compressions (80-byte input spans 2 blocks) + swap |
| Cost per level in Halo2/Ragu | 1 Poseidon (cheap) | BLAKE3 is very expensive | same as BLAKE3 | same as its hash |
| Native throughput | Poseidon is slow natively; fine at 2^10 | BLAKE3 is fast | built for 10^9 entries (README, `speed` benchmark) | good; RocksDB-style |

## 3. Verdict on "Ligerito over BLAKE3 can be supported in QMDB"

**Mostly true for the tree, false for the leaves out of the box, and it is not a Ligerito "backend".**

1. **True: QMDB already hashes every tree node with BLAKE3.** `merkle_node_hash_inplace` (crates/qmdb-common/src/merkletree/hash.rs:8-15)
   calls `blake3_keyed_hash_inplace` (crates/qmdb-common/src/utils/hasher.rs:66-83). That is `blake3::keyed_hash(key, left ‖ right)`
   where `key` is the BLAKE3 IV with the child level XORed into the first byte. A keyed hash of exactly 64 bytes is a single BLAKE3
   compression with `cv = key`, `counter = 0`, `block_len = 64`, `flags = CHUNK_START|CHUNK_END|ROOT|KEYED_HASH = 27`.
   I checked this in code, not just on paper: `circuits/ligerito-tree/tests/qmdb_node_hash.rs` copies QMDB's function and
   asserts it equals `flock_hash::blake3_compress` with those parameters at levels 0 to 63. The Flock BLAKE3 row we already use
   takes `cv` and the flags as inputs (`ligerito-tree/src/lib.rs`, `Blake3Gate`), so a QMDB node costs one row per level, exactly
   like our Track B tree.
2. **False out of the box: the leaf is BLAKE2b.** `EntryBz::hash` is `blake2b_hash_inplace` (entry.rs:455-458; hasher.rs:86-91),
   BLAKE2b-512 truncated to 32 bytes over the variable-length entry (key, value, `next_key_hash`, version, serial number,
   deactivated serial numbers). Flock has no BLAKE2b table (it has BLAKE3 and SHA-256), so a stock QMDB inclusion proof cannot be
   fully checked in a Ligerito circuit. Two ways out: fork QMDB so `EntryBz::hash` uses BLAKE3 (one call to change, but it changes the
   commitment format), or write a BLAKE2b gate for Flock (64-bit arithmetic over GF(2); large work).
3. **Not pluggable.** The hashes are hard-coded functions with a `default = ["dep:blake2", "dep:blake3"]` feature
   (crates/qmdb-common/Cargo.toml), not a generic hasher trait. JMT is the one with a generic `SimpleHasher` (jmt src/lib.rs:316).
   So "QMDB supports BLAKE3" is right for the nodes because it already chose BLAKE3, not because a hasher can be swapped in.
4. **Ligerito does not run on QMDB.** Ligerito is the polynomial commitment inside the proof system; its Merkle commitments are
   internal to Flock. QMDB would be the authenticated store whose paths our circuit opens. The right sentence is
   "a Ligerito/BLAKE3 circuit can verify QMDB node paths".
5. **Non-membership in a circuit is extra work.** QMDB proves absence with the sorted `next_key_hash` link and the active bits. A circuit
   would need a 256-bit comparison and an opening of the active-bits subtree (the `SingleProof` format ignores activeness,
   singleproof.rs:1-5). Neither gadget exists in Flock today. Our nullifiers do not need this while the contract keeps them in a map.
6. **Shape cost.** A twig is 2^11 leaves plus the active-bits join, so even a 1,024-ticket event pays at least 12 levels (11 + join)
   plus the upper tree, against 10 for the current tree. At Flock costs that is a few extra rows (see bench-results: depth 10 to 20
   adds about 8 KB and about 15 ms).

## 4. Decision (Austin, 2026-12-05)

- Keep the current Poseidon GuestTree for the Halo2 baseline and the Poseidon Track A crate. Existing roots stay valid. The BLAKE3 Track A variant (`circuits/tachyon-pcd-blake3`) uses the Track B tree for the guest proof.
- Track B **uses QMDB's node hash** (level-keyed BLAKE3, flags 27). `node(level, left, right)` is that compression. Equality with the copied QMDB function is `circuits/ligerito-tree/tests/qmdb_node_hash.rs`.
- Leaves stay our own `C` (a 64-byte BLAKE3 block). **No QMDB fork.** A fork would be required only if leaves had to be QMDB `EntryBz` values, and that work is not started.
- **Nullifiers stay in contract maps.** Tree non-membership is not built. Revisit it only if an aggregate must prove nullifier freshness inside a proof.
- JMT stays the better pick if a pluggable hasher plus ICS23-style proofs matter later. It costs about 2x per level in Flock because of the 16-byte domain prefix. It is not the Track B hash.

## 5. Not verified

- QMDB proofs against an old root (historical root reads). The doc comment says historical existence, but I did not trace the code path.
- QMDB throughput at our scale (the README benchmarks are about 10^9 entries on 128 threads).
- The exact JMT leaf preimage layout (only the domain separators were read).

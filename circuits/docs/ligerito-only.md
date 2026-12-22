# Ligerito-only ticketing (Austin, 2026-12-08 13:49 Dakar)

The session-chain demo is specified to use the depth-10 Flock circuit in `circuits/ligerito-tree` as the ticket proof. This commit does not add a prover and does not compile a verifier. Ragu and Halo2 stay in the tree and are not extended. The 178082816-byte verifying key cannot be one block body: CometBFT v0.40 rejects a block above 104857600 bytes. The design below puts that verifier in wasmvm instead of in state. The VM change is not implemented.

## Goals that stay

- The spend secret is not the consent key. Print designates the event key. A paper ticket carries the secret and the event-key consent signature, so the guest does not sign at the door.
- Two pending sets. The egress checks chain nullifiers, the chain mempool, and the sqlite pool in one immediate transaction. `Admitted` is after commit. Restart reopens the file.
- The usher signature is checked at egress over `sezs-usher-egress-v1`, the ticket, the event, and the body. A bad signature does not roll back a ticket already committed in that call.
- One bad ticket does not block a valid one. There is no Ragu fuse on this path. `admit` skips a claim that fails, and the epoch posts only the ids that were admitted.
- The epoch posts the admitted nullifiers and a new root. In the model, `commitEpoch` is the only action that increments `root`. `rootTracksChain` says a zero root is an empty chain. A second commit leaves the root at 2, so the invariant does not count commits.
- The phone target is a proof under one second. No phone was run. The laptop setup sample is 2049.958 ms, which is not that target.

## The ticket statement

`circuits/ligerito-tree` (Flock `b684b1258e4b1f202bec24afd660ace851b09e5e`, depth 10):

```text
C  = B3(secret ‖ sku ‖ event, FLAG 1)          private leaf
N  = B3(secret ‖ event ‖ 0,   FLAG 2)          public nullifier
ck = B3(N ‖ B3(event_pk ‖ 0, FLAG 12), FLAG 11) public consent binding
root = QMDB keyed BLAKE3 path, flags 27         public
```

`word_bytes` in `circuits/ligerito-tree/src/lib.rs` writes a `[u32; 4]` into 32 bytes and leaves the tail zero. The consent `message()` takes those padded slices. The six logical fields, packed tight, are `event` 16, `domain` 16, `nonce` 16, `root` 32, `nullifier` 32, `ck` 32, which is 144 bytes and nine 16-byte words. The measured on-chain instance is 592 bytes (`circuits/docs/dedicated-chain-bounds.md`). Those 144 bytes are nine words inside that instance, not the instance. `domain` and `nonce` are published with `public_value` and no gate reads them. `verify` still compares those words, so a different domain or nonce fails that compare. The 40-byte event key is a witness. This host does not see it and does not call `bonsai_verify`. The contract still has to require the key stored at print.

The Quint file names this path and does not run Flock. `admit` has no proof-system argument.

## Veil

Source read: `rotkonetworks/ligerito` `ligerito-veil/src/protocol.rs` at `main`. This session did not compile it. `/tmp/sezs-build.lock` was held by `sezs-unified` `scripts/build/pipeline.sh`. The Ryzen table is the upstream README, not a run on this machine. The Lean suite was not executed here. The query table was not recomputed here.

The secret is `PREFIX_LEN = 2` elements of GF(2^128), 256 bits, written into the last two coefficients (`w_rev[pad_len..]`). `delta_tail` is the pad difference. The verifier sets the secret coefficients of that difference to zero. The domain string is `veil-ligerito-prefix-reveal-v1`. The public key is 33 bytes: a profile tag and a BLAKE3 Merkle root. The message is absorbed in that Fiat-Shamir transcript. It is not a circuit statement. The rate in the source is `2^{-4}`.

| Profile | README bytes | README sign ms (plain, Ryzen 9 7945HX) | README verify ms | Uses |
|---|---:|---:|---:|---:|
| Slim128 | 16167 | 0.097 | 0.026 | 1 |
| Udr128 | 31175 | 0.106 | 0.044 | 1 |
| FastUdr128 | 45559 | 0.155 | 0.072 | 1 |
| Multi4Udr128 | 58471 | 0.351 | 0.122 | 4 |

`Udr128`, `FastUdr128`, and `Slim128` are one signature. That signature is not the membership show. A failed door still needs another opening of the same spend secret. The nullifier is what makes admission once. `Multi4Udr128` stops at 4 because `4 * 123 = 492` queried points must stay within `k = 510`. That is a query budget, not a ticket lifetime.

What `protocol.rs` checks: BLAKE3 Fiat-Shamir over the profile, both roots, and the message, a proof-of-work grind, a linear combination of the key polynomial, the fresh polynomial, and a mask, out-of-domain points on Slim128, and Merkle openings of the queried leaves. The README calls the security figures 128-bit UDR. Those figures stay the README's claim.

A fresh veil key verifies a signature on the public ticket words for a signer who does not know the spend secret. Using the spend secret as the veil prefix still does not prove `C`, `N`, `ck`, or the path. Publishing a Flock proof beside a veil signature does not redact the Flock bytes. The upstream simulator file claims `real_view` equals `sim_view` for two secrets. That test was not run here, and it is not a simulator for the Flock witness. No Flock simulator was run. `circuits/ligerito-rotko` (rev `88edd7bb`) opens public words and does not constrain the BLAKE3 relation. It is not veil.

The ticket check stays the depth-10 Flock proof. The host does not verify a veil signature.

## Static verifier (design only)

Owner of the image remains `sezs-bonsai-cosmwasm`. This instance does not edit `terp-core` or `cosmwasm`.

```text
capability: ligerito_ticket
import: env.ligerito_ticket_verify(proof, statement) -> u32
return: 0 accept, nonzero reject
```

No verifying-key argument. The depth-10 matrices would be compiled into libwasmvm. They are not compiled in this commit. The measured ticket bincode is 116547 bytes and already carries the public words. The e2e split of that object was a 115955-byte proof and a 592-byte instance. The host rejects a blob this binary was not built to read. The byte length is fixed when that binary is built. It is not in the pin string.

The pin string, hashed in the VM commit that builds the verifier, not hashed here:

```text
ligerito-ticket-v1
flock=b684b1258e4b1f202bec24afd660ace851b09e5e
depth=10
domain=sezs-ticket-ligerito-v0
rows=14-blake3+10-swap
statement=event16|domain16|nonce16|root32|nullifier32|ck32
```

Changing the verifier is a software upgrade. `MsgStoreCircuit` is not on this path. The generic host and the Ragu host stay for the circuits they already verify. Ticket traffic does not call them. This import does not call `bonsai_verify`.

Determinism: one thread, no clock, no RNG, canonical lengths, trailing bytes rejected. The verifier does not use a cache filled by a previous call's bytes. Runtime AVX/NEON dispatch stays out until that backend is shown bit-identical to the scalar accept bit. Veil's tests are not a Flock result, and they were not re-run here.

Gas is unmeasured. The Bonsai schedule comparison was `(82 - 56) * 1000000 / 140000 = 26000000 / 140000`, which is 185.714… SDK gas, so one microsecond is `1000000 / 140000` SDK gas in that comparison. Applied to the native times in `circuits/docs/dedicated-chain-bounds.md`: the 6.287 ms flock verify (circuit already built, 10 threads) projects to 44907.142… SDK gas, written 44907 when truncated; the 39.452 ms host wrapper projects to 281800 SDK gas exactly. Neither is chain gas for `ligerito_ticket_verify`. The 178 MB upload was not repeated.

State: one 32-byte nullifier per admitted guest, one 32-byte root per committed epoch. IAVL overhead was not measured. The 178082816-byte body is not a state write on this design. The growth of libwasmvm was not measured.

Block caps and the upper bounds on a 115955-byte body are in `circuits/docs/dedicated-chain-bounds.md`. `116547 * 189` is 22027383, which is above the 22020096-byte fixture, so that count is not a count of this ticket. Transaction overhead was not measured. `max_gas = -1` in that fixture, so gas does not cap it.

## What was measured, and what was not

Depth-10 laptop figures, Apple M1 Pro, 2026-12-05, are in `circuits/docs/bench-results.md`: prove 18.564 ms, one thread 50.521 ms, verify 6.287 ms, 116547 bytes, peak 711.5 MiB, setup 2049.958 ms. The one-thread figure is `RAYON_NUM_THREADS=1` if Flock's pool reads it.

No phone and no emulator. The Android SDK license was not accepted. Estimate, not a measurement: 50.521 ms times an unmeasured factor of ten is about 0.5 s. A device that cannot allocate 712 MiB does not finish. The factor was not measured. The 712 MiB figure is the laptop prover.

## Left in place

`circuits/tachyon-pcd`, `circuits/baseline-halo2`, and `circuits/sezs-ticket-v2` are unchanged. `crates/sezs-server` egress is unchanged. `feat/unified` `476a1e79` still has the in-memory outpost pool. No image was built.

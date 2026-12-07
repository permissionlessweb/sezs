# Ticket BLE mesh relay simulation

**This document is a simulation.** It is not end-to-end evidence,
not a chain run, and not a Bluetooth hardware run. The radio, the
uplink, and the contract sink are the copied BitChat simulator plus
a length check that frames the check-in the way zigner `verify` does.
`bonsai_verify` and `zpq_verify` do not run here.

Generated 2026-12-07T08:40:35.566Z by `npm run ticket` in `tools/relay-sim`.
Seed 1337. TX strength pinned at 50 (the engine baseline).
Android mesh policy. Nodes stand still.

## How an usher signature reaches the contract

1. The guest shows a `sezs3` QR. `guest-qr.mjs` sizes that at
   42 raw bytes typical, 90 characters budget.
   The QR is the ticket opening. It is not the signature.
2. The usher phone builds `SEZS-USHER-CHECKIN-V1`
   (`zigner` `rust/bonsai_pq/src/checkin.rs`: five lines, LF, no
   trailing newline). The golden text is event `e2e-night`, ticket
   `ticket-1`, nonce 0, public key 40 bytes of `0xab`. Its SHA-256 is
   `151d292964b8ed9015a325616e5bb308aff57b45101b79b80ee181513e0e2c67`.
3. The signer attaches a 40-byte public key and a
   7812-byte signature (`SIGNATURE_LEN`).
   `sign_checkin` on `0ac6daa00` returns the unframed text as
   `Checkin.message`. The signature covers
   `[context.len() as u8] || context || text`, with context
   `SEZS-USHER-CHECKIN-V1` (21 bytes, length byte
   `0x15`). That prefix is 22 bytes.
   The mesh still carries the unframed `message || public key || signature`,
   because that is the returned message. The signature bytes are a
   stand-in of that length. No GATT schema for the triple is in the
   tree yet, so there is no extra header: the two tail lengths are
   constant. The public key is 40 bytes of `0xab`, the layout fixture
   in `checkin.rs`. This tree stores no key derived from
   `SEZS-BONSAI-*` or `ZIGNER-BONSAI-*`, and no seed, so nothing was
   re-derived.
4. The phone sends that buffer over BLE. The copied engine
   (`SimulationEngine` MTU 517, `FragmentManager` threshold
   512, data cap 469, pace
   20 ms) splits the BitChat FILE_TRANSFER
   that wraps the buffer. Fragments flood. Each hop applies the
   engine's log-distance path loss (exponent 2.5), building wall loss
   (15 dB plus material loss), TTL decrement, and FNV-1a packet-id
   dedupe. A fragment set that is missing a piece is not a check-in.
5. The relay node is the unicast destination with role `outpost`
   (sezs-outpost). It reassembles. Guest phones only relay.
6. If that outpost has an uplink, the simulation adds the scenario's
   uplink delay and may drop the buffer with the scenario's uplink
   loss. That hop is a knob. It is not BLE and it is not a chain.
7. The contract sink parses the unframed triple, then frames the text
   the way `bonsai_pq::verify` does. It accepts only
   `SEZS-USHER-CHECKIN-V1`. A Zcash spend context
   (`ZCASH/PQ/OUT/test` plus the two context bytes), an empty
   context, or a context longer than 255 bytes is refused. A buffer
   that already starts with the frame is not the returned message,
   so the sink refuses that too. A door frame or a transfer capsule
   is not a check-in. This is still not `bonsai_verify`.

A signature can cross the room and still miss the contract. That
happens when the outpost has no uplink, when the uplink drop hits,
or when the mesh never reassembles the fragments.

## Sizes

| Object | Bytes | Source |
|---|---:|---|
| Bonsai public key | 40 | `bonsai_pq` `PUBLIC_KEY_LEN` |
| Bonsai signature | 7812 | `bonsai_pq` `SIGNATURE_LEN` |
| Emulator message.bin | 152 | artifact `ls` |
| Emulator public_key.bin | 40 | artifact `ls` |
| Emulator signature.bin | 7812 | artifact `ls` |
| Emulator triple | 8004 | sum of the three files |
| Golden check-in triple in this run | 8004 | unframed text + 40 + 7812 |
| Framed signed message | 174 | length byte + context + unframed text |
| Door frame bundle in this run | 393 | `SEZS-TICKET-FRAME-V1` text + 64-byte sig slot |
| Transfer plaintext, ga + refund token | 94 | design doc §5.1 |
| Transfer gift capsule | 148 | design doc §5.2 |
| Transfer KEM capsule | 1268 | design doc §5.2 |

The transfer sizes are the design note's formulas. There is no
shipped capsule encoder in this tree. The door frame layout is the
shipped `encodeFrame` text. The check-in layout is the shipped
`canonical_checkin` text. The golden text is 152 bytes, the same
length as `message.bin`. The artifact file was not opened. The match
is the length, not the contents.

## Fragmentation

Two different cuts, both labeled:

- Default ATT payload, from the zigner door note: 20 bytes.
  The golden triple would take 401 writes
  at that size. The emulator triple (8004 bytes) would take
  401 writes. The door note says
  the link has to request a large MTU, because 20 bytes fragments even the QR.
- Copied engine, the "MTU raised" case this pack actually runs: ATT MTU 517,
  application frames split above 512 bytes. The count below
  includes the BitChat header and its 64-byte packet signature. SEZS does
  not put that header on the door frame. It is the engine's wrapper.

Golden check-in in the engine: parent encoded 8100 bytes,
18 fragments, largest encoded fragment 496 bytes,
pace 20 ms between fragments.

## Scenarios

| Scenario | Mesh | Contract | Contract fraction | Mesh p50 ms | Contract p50 ms | Per sim minute | Fragments | Links | Drops |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---|
| `checkin-direct` | 1/1 | 1/1 | 100% | 500 | 550 | — | 18 | 2 | none |
| `checkin-wall` | 0/1 | 0/1 | 0% | — | — | — | 18 | 0 | none |
| `checkin-three-hop` | 1/1 | 1/1 | 100% | 700 | 750 | — | 19 | 6 | duplicate 25 |
| `checkin-ttl-1` | 0/1 | 0/1 | 0% | — | — | — | 19 | 6 | duplicate 9, ttl_expired 29 |
| `checkin-no-relay` | 0/1 | 0/1 | 0% | — | — | — | 18 | 0 | none |
| `checkin-no-uplink` | 1/1 | 0/1 | 0% | 500 | — | — | 18 | 2 | none |
| `checkin-uplink-loss` | 8/8 | 2/8 | 25% | 700 | 700 | 61.5 | 18 | 2 | none |
| `checkin-burst` | 4/4 | 4/4 | 100% | 1850 | 1900 | 126.3 | 18 | 2 | duplicate 3 |
| `door-frame-direct` | — | — | — | — | — | — | 1 | 2 | none |
| `transfer-gift` | — | — | — | — | — | — | 1 | 2 | none |
| `transfer-kem` | — | — | — | — | — | — | 4 | 2 | none |

Mesh is reassembled delivery to the named destination. Contract is
that delivery plus an uplink plus the check-in layout check.
Door frames and transfer capsules are not check-ins, so their
contract columns are empty. Their mesh fate is below.

| Scenario | Kind | Mesh delivered | Latency ms | Hops | Reason |
|---|---|---:|---:|---:|---|
| `checkin-direct` | checkin | yes | 500 | 1 | contract |
| `checkin-wall` | checkin | no | — | — | mesh_incomplete |
| `checkin-three-hop` | checkin | yes | 700 | 3 | contract |
| `checkin-ttl-1` | checkin | no | — | — | mesh_incomplete |
| `checkin-no-relay` | checkin | no | — | — | mesh_incomplete |
| `checkin-no-uplink` | checkin | yes | 500 | 1 | no_uplink |
| `checkin-uplink-loss` | check-in x8 | 8 | p50 700 |  | uplink_lost 6, contract 2 |
| `checkin-burst` | check-in x4 | 4 | p50 1850 |  | contract 4 |
| `door-frame-direct` | door | yes | 50 | 1 | mesh_only |
| `transfer-gift` | transfer-gift | yes | 50 | 1 | mesh_only |
| `transfer-kem` | transfer-kem | yes | 100 | 1 | mesh_only |

## Reading the pack

- `checkin-direct` is the door: one usher, one outpost, uplink on.
- `checkin-wall` puts the engine's building material between them.
- `checkin-three-hop` is relay placement along a line the direct radio cannot cross.
- `checkin-ttl-1` is that line with the flood stopped early.
- `checkin-no-relay` is the outpost in the far corner with nobody in between.
- `checkin-no-uplink` is a healthy BLE hop that never becomes a contract write.
- `checkin-uplink-loss` keeps BLE healthy and drops the upstream hop with probability 0.5. The fraction in the table is this seed, not a measurement of that probability.
- `checkin-burst` queues four signatures at once and reports the rate on the simulated clock.
- `door-frame-direct` is the shipped ticket frame, which is small next to the signature.
- `transfer-gift` and `transfer-kem` use the design-doc sizes. They end at the other phone.

Per-sim-minute is contract arrivals divided by the simulated span from
the first send to the last contract time, times 60 seconds. It is not
a wall-clock benchmark and it is not a chain gas number.

## What this run does not show

- No real radio, no btleplug, no GATT central, no phone.
- No `bonsai_verify` and no `zpq_verify`. The sink builds the zakura
  frame and checks the context. It does not check a signature.
- No derived Bonsai key. The `0xab` key is the layout fixture.
- No transaction and no chain.
- No Noise XX framing. The door note wraps ticket bytes in Noise.
  That overhead is not specified for the Bonsai triple, so it is not added.
- The BitChat packet header is the engine's wrapper. It is not the SEZS frame.
- Uplink delay is the scenario knob (50 ms unless a scenario says otherwise).
- `npm test` on Node 26: 154 pass, 3 fail. The failures are
  `LineOfSight` tests in the copied tree. That file matches upstream
  `be4efe52`. The ticket tests pass.

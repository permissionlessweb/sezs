# Ephemeral full e2e environment

One entry point spins up a complete, throwaway SEZS stack. The **same** env
serves both the test suites and the walkthrough recordings, and leaves nothing
behind when it is torn down.

**Baseline: nothing in this env is mocked or simulated.** Payments are real
shielded Zcash transfers on a local regtest chain, detected by the real
watcher. Sign-in mail goes over SMTP between two real MTAs. A piece that can't
run for real is listed as a gap; it is never faked.

```sh
just e2e-env            # up -> test -> record -> down (down runs even on failure;
                        # recordings + reports kept in ~/.cache/sezs-e2e/runs/<id>)
just e2e-up             # or step by step
just e2e-test
just e2e-record         # default scenarios: zec-purchase email-signin tickets-page
just e2e-down
scripts/e2e/env.sh status
```

You need these first:
- Docker, plus the `terp-core:local-arm64` and `alpine:3.20` images.
- The host `terpd` build (`~/abstract/terp-core/build/terpd`).
- Release builds of `sezs-orch-deploy` and `sezs-server` (`crates/target/release`).
- The watcher **with the regtest feature**:
  `cd crates/sezs-zec-watcher && cargo build --release --features regtest`.
  This builds `sezs-zec-watcher` and `sezs-zec-regtest-wallet`.
- `zakurad` and `lightwalletd` in `~/.ict-rs/bins` (or set `ZAKURAD_BIN` / `LIGHTWALLETD_BIN`).
- Installed `node_modules` for `apps/sezs`.
- `ICT_RS_SRC`, a clean checkout of `ICT_RS_REV`. e2e compiles that checkout. A prebuilt chain binary is not the pin.

On the first run the env builds the browser ticket wasm from `circuits/sezs-ticket-v2`, which takes about 50 s.

## What runs

| Piece | How | Where |
|---|---|---|
| Chain `sezs-local-1` | **ict-rs** `TestChain::setup` (Docker, terp-core v6.5, legacy genesis); binary `e2e/ict-chain` | random 127.0.0.1 host ports |
| cw-orch bridge | `ict_rs_cw_orch::daemon_builder_from_chain`: before the chain binary reports ready, it proves a cw-orch `Daemon` can query height and balance | in `chain.json` (`bridge`) |
| Contracts | `sezs-orch-deploy` (cw-orch Daemon, `NETWORK=local`, `SEZS_MINIMAL_STACK=1`): event manifold + cw420 coordinator/usher groups | manifest `contracts` |
| **Zcash regtest** | `zakurad` (Zebra-based, `network = "Regtest"`, NU5+NU6 at height 1, ephemeral state) + `lightwalletd`; a block every 2 s (`scripts/e2e/env-zec.sh`) | loopback ephemeral ports |
| Buyer wallet | `sezs-zec-regtest-wallet`: coinbase is mined to its transparent receiver and then shielded into Orchard (ZIP 213); payments are Orchard transfers with real proofs and a `sezs1:<commitment>` memo | `<root>/zec/buyer` (seed 0600) |
| Watcher | the real `sezs-zec-watcher` (regtest build). Its only key is a UFVK generated in the env for the event's `uregtest1` address. After `min_conf` 2 it reports to the server's loopback watcher channel (bearer token file) | `<root>/zec/watcher` |
| Backend | `sezs-server` (release): `SEZS_TICKET_RAILS=zec`, `SEZS_TICKET_ZEC_DEST=<event UA>`, `SEZS_ZEC_PRICE_SOURCE=fixed:40` (regtest coins have no market price), `SEZS_EMAIL_PROVIDER=smtp` | loopback ephemeral port |
| **Usher MTA** | Postfix (`e2e/mail`, `MAIL_ROLE=usher`, `mail.usher.e2e.local`). sezs-server submits over SMTP, and the MTA relays only to `*.guest.e2e.local`; everything else gets a 550 | Docker, published 127.0.0.1:<port> |
| **Guest MX** | Postfix (`MAIL_ROLE=guest`, `mx.guest.e2e.local`). It accepts any `<name>.guest.e2e.local` and a pipe(8) agent delivers to `<domain>/<local>/` Maildir | Docker network `sezs-e2e-<id>-mail`; Maildirs bind-mounted at `<root>/mail/guest` |
| Webapp | Next dev (`apps/sezs`), with `/sezs` proxied to the env backend | loopback ephemeral port |
| Docs | static `websites/sezs-docs/out` served read-only (`SEZS_E2E_DOCS_OUT`) | loopback ephemeral port |
| Keys | host `terpd` test keyring (curator coord service usher artist guest, all funded in genesis), regtest wallet seeds, event UFVK, watcher token | `<root>/keys`, `<root>/zec` (0700, files 0600, never printed) |

Each guest has its own mail domain, `alice@alice.guest.e2e.local`, so a sign-in
code travels sezs-server → usher MTA → (SMTP) → guest MX → the guest's Maildir.
The suites read it from there, the way a mail client would. Every delivered message carries both
`Received:` hops.

Env root: `$TMPDIR/sezs-e2e-<id>` (0700). `~/.cache/sezs-e2e/current` points at it.
Nothing binds a lab port (3051/3058/3158/26657, 18232/19067 …) and nothing touches a public chain.

## Seeded scenarios (`e2e/env/seed.mjs`)

| id | status | what is real | gap |
|---|---|---|---|
| `event-created` | ready | contract on chain (LCD `contract_info`), event `e2e-night` | it's created by the deploy CLI; there's no create-event UI to record |
| `artist-registration` | ready | coord invite → one-time key → register. The ZEC payout address is a **real regtest wallet**. Reusing the key returns `key_consumed` | the Penumbra address is well-formed but generated, because there's no Penumbra chain in the env |
| `artist-payout` | prepared | amounts set for two artists → one batch `proposed` | approval must be the multi-admin Zigner QR flow (SZ-17), which isn't built (see below). The env no longer calls the server's in-process ceremony. Execution fails closed (`chain_unavailable`) |
| `tickets-purchased` | ready | 3 × invoice → **shielded regtest payment** → watcher report → `paid` → in `/sezs/v2/leaves` | — |
| `ticket-transfer` | prepared | a ticket paid for real, for the recorder to transfer | transfer is client-side (passkey + friend ZID); it needs a virtual-authenticator flow |
| `cancel-refund` | ready | refund 80/20 on a ticket paid for real; cancel removes it from the valid set | sezs-server has no refund spender yet, so there's no refund tx to send; the UI has no "refund pending" message |
| `email-signin` | ready | request → code delivered **over SMTP** to `guest-*@guest-*.guest.e2e.local` → verify → session | — |

`manifest.payments[]` lists every seeded payment with its `txid`, amount, memo, destination, and how long detection took.

## Manifest (`<root>/manifest.json`, schema `sezs-e2e-env/1`)

- `urls`: `backend`, `web`, `docs`, `rpc`, `grpc`, `lcd` (all 127.0.0.1)
- `mode`: one line per subsystem saying what runs
- `chain`, `contracts`, `event`, `accounts` (addresses only), `keyring` (paths only)
- `zec`: `rpc`, `lightwalletd`, `eventUa`, `buyer` (dir, UA, balance), `fundingTxids`
- `mail`: `smtpUrl`, `from`, `usherMta`, `guestMx`, `guestDomain`, `guestMaildir`
- `payments[]`, `scenarios.<id>` = `{status, walkthrough[], data, gaps[]}`, `viewports`, `timings`

`manifest.public.json` is the same file without `keyring`. It's safe to keep with recordings.

## Tests (`just e2e-test`; report at `<root>/test-report.json`)

1. `apps/sezs/e2e/user-journeys.e2e.mjs` runs against the env (`SEZS_E2E_MANIFEST`). Each payment is a real
   regtest transfer that waits for the watcher, and email sign-in reads the code from the guest Maildir.
   Outside the env the suite behaves as before.
2. `e2e/env/scenarios.e2e.mjs`:
   - every seeded scenario is live
   - every payment txid is on the regtest chain with at least 2 confirmations and no transparent outputs
   - the sign-in mail shows both the usher MTA and guest MX hops
   - payroll returns 403 to anonymous callers
   - the watcher channel refuses requests without the token
3. `cargo test -p sezs-orch --test e2e_env` uses a cw-orch `Daemon` against the env chain.

## Recordings (`just e2e-record [scenario…]`)

`e2e/recorder/record.mjs` (playwright-core) drives the real webapp in desktop and mobile contexts. A recording is marked failed
unless every step passes. Output goes to `<root>/recordings/<scenario>/<viewport>/{<viewport>.webm, NN-step.png, steps.json}`.
Steps can attach evidence (txids, mail hops) in `steps.json`.

- `zec-purchase`: /tickets → Shielded ZEC → checkout → the ZIP-321 request is issued → the env buyer wallet pays
  that exact invoice (real proof, broadcast) → the page reaches "Accepted — on the guest list" only after the
  watcher has reported the payment.
- `email-signin`: Sign in → Email (guest subdomain address) → the code arrives over SMTP in the guest Maildir →
  verified session, asserted via `/sezs/auth/email/session`.
- `tickets-page`.

## Payout approval with Zigner (SZ-17): not built yet

What exists on groot-wan:
- Android emulator 37.3 and an `android-34 google_apis arm64-v8a` image (Hypervisor.framework; no KVM needed).
- AVD `sezs-e2e-zigner` in `~/.cache/sezs-m3/avd` (port 5682, virtual-scene camera for QR injection).
- Zigner **v0.15.0** release APK, verified against the release `SHA256SUMS`, installs and launches in the emulator.
- Trailblaze (block/trailblaze 2026.11.20, `brew install block/tap/trailblaze`) can save sessions as trails and
  replay them deterministically with no LLM.

What's missing, so the flow can't run end to end:
1. The webapp has no QR display/scan flow for payout approval (SZ-17 backlog). There's no request/response QR
   payload contract with Zigner.
2. There's no FROST inbox for the shares (SZ-02). The only signing path is sezs-server's in-process ceremony
   (`POST /sezs/payroll/batches/frost`, 2-of-3 simulated signers). The webapp's "Sign batch" button still calls it,
   and the env doesn't.
3. Zigner's FROST signing is a spend (PCZT) signature, so a real approval needs a FROST-held treasury and a payout
   PCZT on regtest. sezs-server's batch execution fails closed today.

## Teardown

`down` saves the MTA logs, kills the env's process trees (zakurad, lightwalletd, miner, watcher, server, web, docs) and
port listeners, and sends SIGTERM to the chain binary. It then removes every container/network/volume named
`sezs-e2e-<id>` (chain and both MTAs), deletes the env root and pointer, and verifies all of that.
`SEZS_E2E_KEEP_ARTIFACTS=<dir>` copies recordings, the test report, the public manifest and logs out first.

## Knobs

- Chain and contracts: `ICT_RS_SRC` (clean checkout of `ICT_RS_REV`), `SEZS_CONTRACT_ARTIFACTS` (dir with `cw_event_manifold.wasm`), `SEZS_CW_AVE_ARTIFACTS`, `SEZS_E2E_CIRCUIT=1`
- Docs and event: `SEZS_E2E_DOCS_OUT`, `SEZS_E2E_EVENT_ID`
- Env home: `SEZS_E2E_HOME`, `SEZS_E2E_KEEP_ARTIFACTS`
- Zcash: `SEZS_ZEC_BIN_DIR`, `ZAKURAD_BIN`, `LIGHTWALLETD_BIN`, `SEZS_E2E_ZEC_BLOCK_SECS` (2), `SEZS_E2E_ZEC_MIN_CONF` (2), `SEZS_E2E_WATCHER_POLL_SECS` (2), `SEZS_E2E_ZEC_PRICE` (`fixed:40`)
- Mail: `SEZS_E2E_MAIL_IMAGE`, `SEZS_E2E_GUEST_DOMAIN` (`guest.e2e.local`)

## Measured on groot-wan (M1 Pro, 10 CPU, 16 GB)

- `just e2e-env` (up → test → record → down) takes **2 min 30 s**, all green: tests 9 + 11 + 1 with 0 skipped, 6/6 recordings, clean down.
- `up` takes 74 s. Zcash funding runs in parallel with the chain and deploy: 110 blocks, then one Orchard shielding proof. Each seeded
  payment takes about 6–8 s from send to the watcher's report (2 confirmations at 2 s blocks).
- `test` about 37 s, including 4 more real payments. `record` (3 scenarios × 2 viewports) about 40 s.
- First run only: the ticket wasm (about 50 s) and the Postfix image (about 10 s).

## Circuit consume (`SEZS_E2E_CIRCUIT=1`, `just e2e-circuit`)

`up` uploads `sezs_consume_v2` (`MsgStoreCircuit`) and sets the event zkid.
The test suite then runs `e2e/env/circuit-scenario.mjs`, which:

1. Builds Poseidon commitments from fresh secrets (kept under the env root, mode 0600, never printed).
2. Buys those tickets with shielded regtest ZEC, the same path as `tickets-purchased`.
3. Proves one consume with the production Halo2 circuit, publishes the guest-list root under a real 2-of-3 frost-ed25519 signature (`set_guest_root_vk` + `UpdateGuestRoot`), and submits `ConsumeTicket` as the usher. The chain's zk-wasmvm verifies the proof. Gas and the tx hashes land in `<root>/circuit-report.json`.
4. Runs Track A (Ragu usher accumulation over the same tickets, `verify_compressed`) and Track B (Ligerito consume over a BLAKE3 tree of the same secrets, native verify).

Track A and Track B have no verifier host function on this chain. The report records that as `blocked` with the reason. It does not stub a verifier or invent gas. The scenario fails if the production on-chain consume fails or either native verifier rejects.

The prover binary is `circuit-e2e` from `just pipeline` (`SEZS_CIRCUIT_E2E_BIN` in `build/out/pipeline.env`). The meter wasm is `pq_host_meter.wasm` in `SEZS_CONTRACT_ARTIFACTS`. A missing binary is a failure. Without `SEZS_E2E_CIRCUIT=1` the scenario is not part of the suite, because circuit upload itself is off.

## Known limits / remaining work

- SZ-17/SZ-02 (above): the multi-admin Zigner approval flow, a FROST inbox, and real payout and refund spends.
- The worktree has no optimized contract wasm, so pass `SEZS_CONTRACT_ARTIFACTS` (the sha256 is recorded in the manifest).
- Penumbra isn't in the env, so the UM rail and UM payout addresses can't be exercised.
- Two cargo graphs (ict-rs fork vs sezs crates) mean a two-process deploy design.
- Recordings still to add: artist registration UI, payroll desk, transfer (virtual authenticator).

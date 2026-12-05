# Ephemeral full e2e environment

One entry point spins up a complete, throwaway SEZS stack. The **same** env
serves both the test suites and the walkthrough recordings, and leaves nothing
behind when it is torn down.

```sh
just e2e-env            # up -> test -> record -> down (down runs even on failure;
                        # recordings + reports kept in ~/.cache/sezs-e2e/runs/<id>)
just e2e-up             # or step by step
just e2e-test
just e2e-record         # default scenarios: email-signin tickets-page
just e2e-down
scripts/e2e/env.sh status
```

You need these first: Docker, the `terp-core:local-arm64` image, the host `terpd` build
(`~/abstract/terp-core/build/terpd`), a release `sezs-orch-deploy` + `sezs-server`
(`crates/target/release`), installed `node_modules` for `apps/sezs`, and the chain
binary (`scripts/e2e/ict-chain-build.sh`; it prints its path, export it as
`SEZS_ICT_CHAIN_BIN`).

## What runs

| Piece | How | Where |
|---|---|---|
| Chain `sezs-local-1` | **ict-rs** `TestChain::setup` (Docker, terp-core v6.5, legacy genesis); binary `e2e/ict-chain` | random 127.0.0.1 host ports |
| cw-orch bridge | `ict_rs_cw_orch::daemon_builder_from_chain`: the chain binary proves a cw-orch `Daemon` can query height + balance before it reports ready | in `chain.json` (`bridge`) |
| Contracts | `sezs-orch-deploy` (cw-orch Daemon, `NETWORK=local`, `SEZS_MINIMAL_STACK=1`): event manifold + cw420 coordinator/usher groups | manifest `contracts` |
| Backend | `sezs-server` (release), email file sink, payments mock channel | loopback ephemeral port |
| Webapp | Next dev (`apps/sezs`), `/sezs` proxied to the env backend | loopback ephemeral port |
| Docs | static `websites/sezs-docs/out` served read-only (`SEZS_E2E_DOCS_OUT`) | loopback ephemeral port |
| Mail catcher | `SEZS_EMAIL_OUTBOX_DIR=<root>/mail` (one JSON per message) | file |
| Keys | host `terpd` test keyring: curator coord service usher artist guest, all funded in genesis | `<root>/keys` (0700, mnemonics 0600, never printed) |

Env root: `$TMPDIR/sezs-e2e-<id>` (0700). `~/.cache/sezs-e2e/current` points at it.
Nothing binds a lab port (3051/3058/3158/26657 …) and nothing touches a public chain.

## Seeded scenarios (`e2e/env/seed.mjs`)

All seeding goes through real surfaces: the sezs-server HTTP API, an ADR-36 staff
login whose role is read **live** from the event contract on the env chain,
the in-process FROST ceremony, and the email outbox.

| id | status | what is real | gap / stub |
|---|---|---|---|
| `event-created` | ready | contract on chain (LCD `contract_info`), event `e2e-night` | created by the deploy CLI; there's no create-event UI to record |
| `artist-registration` | ready | coord invite → one-time key → register (zec + penumbra addrs) → reusing the key returns `key_consumed` | — |
| `artist-payout` | ready | amounts → batch 1 FROST-approved (`signed`) → artist 2 batch `proposed` (pending) | FROST runs in-process (2-of-3 simulated); there's no Zigner QR (SZ-12); batches aren't executed (no spend) |
| `tickets-purchased` | ready | 3 × invoice → paid → in `/sezs/v2/leaves` | **mock**: the env watcher token reports the payment; no ZEC moves, no viewing key |
| `ticket-transfer` | prepared | a paid ticket for the recorder to transfer | transfer is client-side only (passkey + friend ZID); this needs a Playwright virtual-authenticator flow, not recorded yet |
| `cancel-refund` | ready | refund 80/20 (1600/400 cents), cancel takes the ticket out of the valid set | **GAP, not faked:** the UI has no "ticket refund pending" message; the refund payout isn't executed |
| `email-signin` | ready | request → code from the outbox → verify → session | file sink; the SMTP provider path isn't exercised |

## Manifest (`<root>/manifest.json`, schema `sezs-e2e-env/1`)

The recorder and the tests read only this file.

- `urls`: `backend`, `web`, `docs`, `rpc`, `grpc`, `lcd` (all 127.0.0.1)
- `chain`: `chainId`, `image`, `containers`, `bridge`
- `contracts`: `event`, `coordinators`, `ushers`, `eventWasmSha256`, `artifactsDir`
- `event`, `accounts` (addresses only), `keyring` (home + backend), `secrets` (paths only)
- `mailOutbox`, `viewports` (`desktop` 1440×900; `mobile` 390×844 dsf 3, touch)
- `scenarios.<id>` = `{status, walkthrough[], data, gaps[]}`
- `timings`

`manifest.public.json` is the same file without `keyring`/`secrets`. It's safe to keep with recordings.

## Tests (`just e2e-test`; report at `<root>/test-report.json`)

1. `apps/sezs/e2e/user-journeys.e2e.mjs` runs against the env backend (it uses the env watcher token for the mock payment rail).
2. `e2e/env/scenarios.e2e.mjs` runs live assertions on every seeded scenario, plus negative checks: payroll returns 403 to anonymous callers, and the paid channel refuses requests without the token.
3. `cargo test -p sezs-orch --test e2e_env` uses a cw-orch `Daemon` against the env chain: blocks advance, the guest is funded, the event `contract_info` exists, `{"roles":{}}` names the coordinator group, and coord is in cw420 `list_members`.

## Recordings (`just e2e-record [scenario…]`)

`e2e/recorder/record.mjs` (playwright-core, cached Chromium) drives the real
webapp in both desktop and mobile contexts. Each step must pass or the recording is marked failed.
Output goes to `<root>/recordings/<scenario>/<viewport>/{<viewport>.webm, NN-step.png, steps.json}` plus
`recordings/summary.json`. The video size equals the viewport.

Scenarios today: `email-signin` (rail Sign in → Email → outbox code → verified
session asserted via `/sezs/auth/email/session`) and `tickets-page`.

## Teardown

`down` kills the env's process trees and port listeners and sends SIGTERM to the chain
binary (it runs ict-rs `cleanup` plus a Docker sweep). It then removes any container,
network or volume named `sezs-e2e-<id>` and deletes the env root and pointer,
then verifies all of that. `SEZS_E2E_KEEP_ARTIFACTS=<dir>` copies recordings, the test report,
the public manifest and logs out first. If `up` fails, it tears itself down and keeps logs in
`~/.cache/sezs-e2e/last-failed-logs`.

## Knobs

`SEZS_ICT_CHAIN_BIN`, `SEZS_CONTRACT_ARTIFACTS` (dir with `cw_event_manifold.wasm`;
default `contracts/artifacts`), `SEZS_CW_AVE_ARTIFACTS`, `SEZS_E2E_DOCS_OUT`,
`SEZS_E2E_EVENT_ID`, `SEZS_E2E_CIRCUIT=1` (upload the ZK circuit; off by default),
`SEZS_E2E_HOME`, `SEZS_E2E_KEEP_ARTIFACTS`, `SEZS_E2E_GENESIS_STYLE=modern`.

## Measured on groot-wan (M-series, 10 CPU, 16 GB, Docker ~8 GB)

- Cold builds: sezs release crates about 14 min, chain binary about 12 min (debug). Both are one-time.
- `up` takes about 30 s: chain 5–10 s, deploy about 17 s, server/web/docs/seeds the rest.
- `test` takes about 22 s (about 7 s with the Rust test already built). `record` with 2 scenarios × 2 viewports takes about 10 s. `down` takes about 4 s.
- Footprint: one validator container, sezs-server, Next dev, a static docs server.

## Known limits / remaining work

- The worktree has no built wasm, so the run uses the main checkout's
  `contracts/artifacts` (sha256 is recorded in the manifest). Next: `just optimize` inside the env build.
- ict-rs (local-path cw-orch fork) and sezs crates (git-rev fork, same rev) are
  separate cargo graphs. That's why there's a two-process design (chain binary → chain.json →
  sezs-orch-deploy). Next: unify into one graph so `sezs-orch` deploys in-process.
- Circuit upload is skipped. The DAO / terp-rs stack is off (`SEZS_MINIMAL_STACK=1`).
- Recordings still to add: ticket purchase UI, artist registration UI, the payroll desk,
  and transfer (virtual authenticator). Hand recordings to `e2e/walkthroughs` render.
- Containerize (compose / k8s / Akash) for CI and remote runs.

# SEZS stack inventory (2026-12-08, sezs-deploy)

Branch `feat/containerize-backends` at `711e3f2` (from `feat/unified`). Read from this worktree, `docs/E2E-ENV.md`, `scripts/build/pipeline.sh`, `scripts/e2e/env.sh`, `scripts/e2e/env-zec.sh`, `build/pins`, `deploy/BINARIES.toml`, and the groot2 survey of 2026-12-05. Nothing here was started. Secret values are not recorded.

`just pipeline` copies release bins and wasm into `build/out`. It does not build images. e2e reads `build/out/pipeline.env` and refuses to start without those files. This inventory does not add a second pipeline.

## What `just pipeline` actually emits

Bins: `sezs-server`, `sezs-orch-deploy`, `sezs-zec-watcher` and `sezs-zec-regtest-wallet` (watcher workspace, `--features regtest`), `circuit-e2e`.

Wasm: `cw_event_manifold.wasm`, `pq_host_meter.wasm`.

Not copied: `sezs-event-runtime`, `sezs-outpost`, `sezs-frost-payroll`, `sezs-orch-roles`, `sezs-orch-curate`, `sezs-orch-kms-approve`, `sezs-ict-chain`. The chain driver stays out until `ICT_RS_SRC` is pinned. That pin is still open.

## Services

| Service | Process today | Listen | Health | In `just pipeline` |
|---|---|---|---|---|
| Backend API, ticket runtime, auction book, payroll | `sezs-server` (one process) | `127.0.0.1:3058` (`SEZS_BIND` or `SEZS_SESSION_PORT`) | `GET /sezs/session/health` | yes |
| ZEC watcher | `sezs-zec-watcher` `run` | none | `status` (no HTTP port) | yes, regtest feature |
| Event runtime | `sezs-event-runtime` | `127.0.0.1:3062` | `GET /health` | no |
| Relay (door radio) | `sezs-outpost` | `127.0.0.1:3061` | `GET /health` | no |
| Chain node | `sezs-ict-chain` starts the pinned image | ephemeral `127.0.0.1` RPC, gRPC, LCD | ict-rs ready file | no (image is pinned, not built) |
| Zcash node, local | host `zakurad` | ephemeral `127.0.0.1` RPC | RPC `getblockcount` | no |
| lightwalletd, local | host `lightwalletd` | ephemeral `127.0.0.1` gRPC and HTTP | process up | no |
| SMTP | `e2e/mail` Postfix, roles `usher` and `guest` | ephemeral `127.0.0.1` submission; guest MX stays on the compose network | SMTP banner | no (Dockerfile already in `e2e/mail`) |
| Web, e2e | `next dev` | ephemeral `127.0.0.1` | HTTP `/` | no |
| Docs, e2e | `python3 -m http.server` of `websites/sezs-docs/out` | ephemeral `127.0.0.1` | HTTP `/` | no |
| Static edge | host nginx configs in `deploy/release/nginx/` | groot2 host nginx | — | no |

`sezs-server` is the ticket runtime (`src/ticketing`, `TicketV2`), the auction book (`src/auction`), the payroll desk (`/sezs/payroll`), and the email SMTP client. The auction signer is zafu `frostd`. This repo does not run that process. `broadcast` returns `chain_unavailable`. `sezs-frost-payroll` is a stdin/stdout helper called in-process. The Node `frostd-lite` listener is gone. A second frost listener is not added.

The watcher holds a UFVK file (`SEZS_ZEC_UFVK_FILE`) and reads the bearer token from `SEZS_WATCHER_TOKEN_FILE`. It never holds a spend key. `SEZS_SERVER_URL` must be loopback. A regtest build also requires a loopback lightwalletd URL. Code defaults for the two files are `/etc/sezs/zec-ufvk` and `/etc/sezs/watcher-token`. The manifest names the secrets and does not store host paths.

`sezs-event-runtime` keeps its ed25519 seed in `SEZS_EVENT_RUNTIME_IDENTITY` (mode 0600). Wide-area iroh is not opened. Prepay and chain submit stay blocked. The door radio is `sezs-outpost`, not this process.

`sezs-outpost` is the GATT central when built with `--features gatt`. `SEZS_OUTPOST_TRANSPORT=test` is the in-memory unit-test double and is not a stack setting. On this machine the controller is BCM_4387 and its state is Off, so scan and connect stay blocked. The process still serves `/health` and reports the radio blocked. It does not invent a peripheral.

Production `sezs-server` refuses to boot without `SEZS_SESSION_SECRET` or `SEZS_SESSION_SECRET_FILE`. Email, when `SEZS_EMAIL_ENABLE=1`, can use `SEZS_EMAIL_SESSION_SECRET`. The e2e path sets `SEZS_EMAIL_PROVIDER=smtp` and an SMTP URL. It does not set an SMTP password.

## Provers

No prover daemon.

`circuit-e2e` is a one-shot pipeline bin (`SEZS_CIRCUIT_E2E_BIN`). The browser ticket prover is the wasm asset built from `circuits/sezs-ticket-v2` into `apps/sezs/public/zk` on first e2e-up. Circuit report bins under `circuits/*/src/bin/report.rs` are benches. `sezs-orch-deploy` runs once per e2e env and exits. `sezs-zec-regtest-wallet` is the e2e buyer tool, not a service.

## SMTP, nginx, silo

SMTP in this repo is the e2e Postfix image (`e2e/mail`, `alpine:3.20`) plus the server's SMTP client. There is no production MTA here.

nginx in this repo is vhost config for the signed static releases. e2e does not run nginx. `nginx:1.27-alpine` is present on this machine as a local image id. That id is not a registry manifest digest and is not selected as a pin. groot2's host nginx is production and is not a unit this stack starts.

No silo upload adapter exists in this repo. The groot2 `silo` container and its policies are out of scope.

## Images and binaries that already have a pin

| Piece | Pin | What the pin is |
|---|---|---|
| `terp-core:v6.5.0-pqhosts.1-arm64` | `sha256:6019a1664fba0ad751eef38d2f3c8904c2c955043c8d731e93e1bfb2796efa61` | Local image id in `build/pins`. This is the pipeline pin. Not a registry digest. Not rebuilt here. |
| `terp-core:v6.5.0-pqhosts.2-arm64` | `sha256:06b6a3a435cfacd40453129d396c36a89de875a8192c1e3de988a22ae1eae3fc` | Present locally. Not selected. |
| `terp-core:v6.5.0-pqhosts.3-arm64` | `sha256:a093697605a6979658d924f6811274c48aaa49535aca9e85045e0b208beb1d3c` | Present locally. Same id as `terpnetwork/terp-core:local-alpine`. Not selected. |
| `zakurad` | `1.8.9`, file sha256 `9f066937a5a56729c8613b1b6b782988be2929e73ef44cb6a0ac1b9de188bfb0` | darwin-arm64 host bin in `deploy/BINARIES.toml`. No zakura image on this machine. |
| `lightwalletd` | `0.6.2`, file sha256 `548d790829f2b47d3a0f7e56bba2606f2599794d55034b69bc21cd6702af2bd0` | darwin-arm64 host bin in `deploy/BINARIES.toml`. No lightwalletd image on this machine. |

groot2's compose project `zakura-mainnet` is a different pair: `terp/zakura:1.8.4-portable` (`zakura-lab`) and `electriccoinco/lightwalletd:v0.5.3` (`lwd-lab` on `127.0.0.1:9067`). Those tags have no digest in this repo. They are not the BINARIES.toml files, and they are not copied into the manifest as if they were.

`scripts/e2e/env-zec.sh` passes `--rpcuser` and `--rpcpassword` on the lightwalletd argv. The manifest has no argv for that, and it will not grow one. groot2 has the same class of bug on the running lwd (password in process arguments). This stack does not record or repeat it.

The chain container is started by `sezs-ict-chain`, which checks the tag still points at the pinned local id and then runs that id. Compose does not start a second node.

## Profiles

`local` is the stack `just stack-up` will be allowed to start. Published ports are loopback. The chain stays with `sezs-ict-chain` until e2e is pointed at compose, so compose does not start `terp-core`.

`groot2` records the production binds and does not start them. Production `sezs-server` is `127.0.0.1:3058`. Staging `3158`, host nginx, silo, the broker, and the zot registry are out of scope. `stack-up groot2` refuses.

`hosted` is generate-only. No deploy, no spend, no registry push. A local image id cannot be named as a pullable Akash image. The registry digest for each hosted image is still missing. The zot push in SZ-10 is the thing that would create it.

## Manifest

`deploy/stack.json` is the selection. `deploy/stackcheck.py` is the closed union (`just stack-check`). Ports, health, volumes, and mounts are functions of `kind`, printed by that check, not a second copy. `terp` reads `build/pins`. `zakurad` and `lightwalletd` read `deploy/BINARIES.toml`. Review notes are in `deploy/REVIEW.md`.

`sezs-event-runtime` is not a manifest service. It is a local skeleton. `outpost` is a manifest service and is not started. nginx is not a manifest service: no digest is pinned, and the groot2 host nginx is not ours.

## Asked of sezs-relay-sim

`sezs-outpost` is already in `scripts/deploy/backend.sh` and `deploy/release/systemd/sezs-outpost.service`, and it is not copied by `just pipeline`. This instance will not cargo-build it inside a Dockerfile. Add it to `just pipeline`, or say it stays out of the container set.

Hosted lightwalletd and a container digest for zakura are not pinnable from this repo. A registry digest has to land in `build/pins` before an SDL service can name a pullable image. The pqhosts.1 id is a local image id.

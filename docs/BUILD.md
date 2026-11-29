# Building SEZS

This repository is meant to build from a clean clone. You do not need a
local crates checkout (optional; see `just deps-patch-local`).

## Tooling

| Tool | Pin |
| --- | --- |
| Node.js | `.nvmrc` (`24.18.0`) |
| pnpm | `package.json` `packageManager` field (Corepack) |
| Rust | `rust-toolchain.toml` (`1.97.1`, plus `wasm32-unknown-unknown`) |
| Contract optimizer | terp-optimizer Docker image, see below |

```bash
just install          # Corepack + pnpm install --frozen-lockfile
just typecheck
just build            # Next.js production export
just test             # app unit tests
just check-crates     # cargo check for orch crates
just test-crates
just build-contracts  # cargo test/check of the contracts workspace
just optimize         # terp-optimizer (Docker) + checksums
```

`just install` uses `--frozen-lockfile`. To refresh the lockfile after a
dependency change, run `just install-update`.

## Rust dependencies

Host crates (`crates/`) and the ticket circuit (`circuits/sezs-ticket-v2`)
use crates.io versions plus a generated `[patch.crates-io]` table of
published git revisions of our forks (cw-orchestrator, cosmwasm,
cosmos-rust, zakura common). The table is produced by:

```bash
just deps-validate
just deps-branch-check
just deps-patch-git          # committed default
```

Developers who have a local crates checkout can point `SEZS_CRATES_ROOT` at
it and run `just deps-patch-local`. That rewrite is for local use only; do
not commit it. CI expects `patch-git`.

`cw-orch-kms` is not on crates.io; `crates/sezs-orch` depends on it by git
revision (the same SHA as the other cw-orch crates).

### Where legacy crypto comes from

`curve25519-dalek 4.1.3` is in the shipped graph and is flagged by
RUSTSEC-2026-0620 (AVX-512 backend scalar multiplication). It resolves once,
but four requirements keep it on the 4.x line:

- `sezs-server` → `hash-market` (`permissionlessweb/terp-rs`, rev
  `b782ea404049d87fabd4f72510136fd1a16198b4`, declared in
  `crates/sezs-server/Cargo.toml`) → `cosmwasm-std 4.1.0` →
  `cosmwasm-crypto 4.1.0` (`permissionlessweb/cosmwasm`, rev
  `adace180be362e03c5aabed4b705c37c7f633d94`) → `curve25519-dalek "4.1.3"`.
- `sezs-server` → `ed25519-dalek 2.2.0` → `curve25519-dalek "4"`.
- `cosmwasm-crypto 4.1.0` → `ed25519-zebra 4.2.0` →
  `curve25519-dalek ">=4.0, <4.2"`.
- `sezs-server` → `sezs-frost-payroll` → `frost-ed25519 2.2.0` →
  `curve25519-dalek "=4.1.3"` (an exact pin).

The cosmwasm fork's `packages/crypto/Cargo.toml` inherits
`curve25519-dalek = "4.1.3"` from its workspace `Cargo.toml` (visible under
`~/.cargo/git/checkouts/cosmwasm-*/adace18/` after a build). No branch of the
fork (`main`, `security/advisory-bumps`, `pin/v6.4.0`, ...) and no upstream
`CosmWasm/cosmwasm` branch requires 5.x, and `ed25519-dalek` /
`frost-ed25519` would keep 4.1.3 in the graph even if one did. The fix ships
only in `curve25519-dalek 5.1.0`; `4.2.0` is yanked, so there is no 4.x patch.

The resolved version is asserted by `scripts/ci/check-ship-safe.sh` (exact
`curve25519-dalek v4.1.3`), and the advisory ignore in `deny.toml` records why
the AVX-512 backend is never selected. The fork revision itself is defined in
`tools/deps/_devops/dependency-matrix.toml` (`[crates.cosmwasm-*]`, branch
`security/advisory-bumps`) and materialises in the generated
`[patch.crates-io]` blocks of `crates/Cargo.toml` and
`circuits/sezs-ticket-v2/Cargo.toml`.

## Contract artifacts

`just optimize` builds in-repo contracts (`contracts/cw-event-manifold`)
with [terp-optimizer](https://github.com/permissionlessweb/terp-optimizer).
The project is mounted at the canonical path `/src` so checksums do not
depend on where you cloned the repo.

Images (override with `TERP_OPTIMIZER_IMAGE`):

| Arch | Image |
| --- | --- |
| linux/amd64 | `terpnetwork/optimizer:0.17.0-rust1.97` |
| linux/arm64 | `terpnetwork/optimizer-arm64:0.17.0-rust1.97` |

Set `TERP_OPTIMIZER_DIGEST=sha256:…` to pin the image by digest when you
have resolved it (`docker buildx imagetools inspect`).

Checksums are written to `contracts/artifacts/checksums.txt`.

### External contracts (not vendored)

These are referenced, never copied into this repo. Point the orchestrator
at prebuilt wasm with environment variables (or a documented sibling
checkout). No absolute machine paths are hardcoded.

| Contracts | Repository | Pin | Lookup |
| --- | --- | --- | --- |
| `cw-ave`, `cw-ave-factory`, `cw420` | [permissionlessweb/cw-ave](https://github.com/permissionlessweb/cw-ave) | `218aab19dba78bc9a1ba05097d16c1a7253bc983` (main, Apache-2.0) | `CW_AVE_ROOT` or `SEZS_CW_AVE_ARTIFACTS` |
| `dao-dao-core`, `dao-voting-cw4`, `dao-proposal-single`, `cw4-group` | [permissionlessweb/dao-contracts](https://github.com/permissionlessweb/dao-contracts) (DAO DAO fork) | official / fork artifacts | `DAO_CONTRACTS_ROOT` or `SEZS_DAO_ARTIFACTS` |
| `dao-calendar` | same repo, `feat/calander` @ `af4651407425bfa2b32cb51b03e559f631257e5b` | stays in that repo | same as DAO artifacts |
| `terp-beacon`, `nftfi-raffle` | [permissionlessweb/terp-rs](https://github.com/permissionlessweb/terp-rs) | built with terp-optimizer in that repo | `TERP_RS_ROOT` or `SEZS_TERP_RS_ARTIFACTS` |

In-repo wasm is also found at `contracts/artifacts/<stem>.wasm`.

## Local development (optional)

`just env-up`, `just env-down`, `just deploy-local`, and the studio /
walkthrough recipes are conveniences for a loopback chain. They are not
required to typecheck, build, or unit-test the app, and they must not
assume a sibling monorepo layout.

## Optional Zafu wasm

Frost relay cipher tests load a Zafu wasm package. On a clean clone they
are skipped unless you set `SEZS_ZAFU_WASM` to a built package directory.

## Circuit artifacts

The optional `just circuits` recipe builds the ticket-circuit params and
verification-key blob under `circuits/sezs-ticket-v2/artifacts/`. Those
files are gitignored because they are derived; rebuild with
`SEZS_REBUILD_CIRCUITS=1`. Crate tests that inspect the production blob
skip when the files are absent, so a clean clone does not require a prior
keygen. They are not copied from a developer workspace.

## Usher phone app (not vendored)

The normative usher phone application is
[permissionlessweb/zigner](https://github.com/permissionlessweb/zigner/tree/sezs/usher-ble)
on the `sezs/usher-ble` branch, at commit
`bf41e6162d09394a5e0ad567f982f5335f762f16`. That branch is built on
rotkonetworks zigner v0.15.0. It derives SEZS device keys from the zigner
key set, presents an usher tab, pairs over Bluetooth Low Energy on a TICKET
GATT characteristic with device-key frames, and scans tickets for admission
at the door. The design document in that repository is
`docs/sezs-usher-ble-camera.md`.

This repository does not vendor or modify that tree. The wire protocol is
specified in `docs/specs/sezs-0020-zigner-usher-bluetooth.md`. The door-side
outpost is specified in `docs/specs/sezs-0021-bluetooth-outpost.md`.

## hash-market (sezs-server)

`crates/sezs-server` depends on `hash-market` from the terp-rs git repo at
the SHA in `tools/deps/_devops/dependency-matrix.toml`. That SHA lives on
the local `sezs/service-trait` branch until it is pushed. Until then,
`just deps-patch-git` cannot resolve it.

For a local build, point `SEZS_CRATES_ROOT` at a directory that contains a
`terp-rs` checkout of that branch and run `SEZS_DEPS_GIT_ONLY=1 just deps-patch-local`
(so only the git-only path patch is written; crates.io pins stay on patch-git). Do not
commit the resulting `[patch."https://github.com/permissionlessweb/terp-rs"]`
block. Switch back with `just deps-patch-git` before committing
`crates/Cargo.toml`.

## Third-party license exceptions

`deny.toml` is enforced in CI (`just deny`) for both Rust workspaces. Two
crates need a crate-scoped exception because our forks are the only way they
enter the graph:

| Crate | License | Path | Why it is tolerated |
| --- | --- | --- | --- |
| `uid 0.1.9` | GPL-3.0-or-later | `cw-orch-daemon` | Used only for its `Uid` newtype in the deploy harness. Not in `sezs-server`. |
| `wasmer-compiler-singlepass 7.5.0` | BUSL-1.1 | `cw-orch-core/zk` -> `zk-cosmwasm` | The zk circuit deploy path. `Change License: MPL-2.0` four years after publication; production use today needs a paid Wasmer sponsorship. Not in `sezs-server`. |

`hash-market` (permissionlessweb/terp-rs, `tools/hash-market`) declares no
`license` field at all, so `deny.toml` clarifies it as BSD-3-Clause. The fork
should add a `LICENSE` file and the field; then delete that clarify block.

`just check-ship-safe` asserts the important
half of this: `sezs-server` and `sezs-frost-payroll` never link `uid`,
`wasmer*`, `dotenv`, `h2 0.3`, `rustls 0.21`, or `rustls-webpki 0.101`.
Two legacy crates are reachable from the server through upstream pins and are
version-pinned by that check: `tracing-subscriber 0.2.25` (via
`hash-market -> cosmwasm-crypto -> ark-groth16`; no subscriber is installed, so
the vulnerable `fmt` layer never renders a record) and `crypto-bigint 0.5.5`
(via `k256`/`p256` signature verification, where all operands are public).

Advisory ignores in `deny.toml` carry the same reasoning per RUSTSEC id.

## Supply chain notes

* `rusqlite` 0.43 bundles `libsqlite3-sys` 0.40, which fixes
  CVE-2026-119375. Do not move it back below 0.37.
* `dotenv` is replaced by `dotenvy` in `sezs-orch` (RUSTSEC-2021-0141).
* Wildcard dependencies are denied. Fork-only crates must carry
  `version = "0.1.0", git = ...`; path deps must carry `version` too.

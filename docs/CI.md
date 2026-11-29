# CI

`.github/workflows/ci.yml` is the only workflow. It is designed so that every
push/PR job is green from a clean clone, and everything that needs a lab chain
is opt-in.

## Jobs

| Job | Runs on | What it proves |
| --- | --- | --- |
| `js` | push, PR | `tsc --noEmit`, 112 node unit tests, `next build` production export. |
| `rust` | push, PR | `cargo test --workspace` in `crates/` (82 tests), clippy (report-only), and a release `sezs-frost-payroll` binary uploaded as an artifact. |
| `contracts` | push, PR | `cargo test` in `contracts/` plus a `wasm32-unknown-unknown` check. |
| `deny` | push, PR | `cargo deny check` in both workspaces and `scripts/ci/check-ship-safe.sh`. |
| `specs` | push, PR | Quint typecheck + tests + invariant runs (`just specs-quint`), narration lint. |
| `e2e-unit` | push, PR | The FROST DKG ceremony actually runs (no silent skip), then `scripts/e2e/run.sh mock`. |
| `ict-ci` | dispatch, nightly | Resolves the pooled `ict-ci` binary from `deploy/BINARIES.toml [ict_ci]`. Best effort: never fails the pipeline. |
| `e2e-chain` | dispatch, nightly | `scripts/e2e/run.sh chain` against a loopback session. Skips what the runner cannot provide unless `e2e_strict` is checked. |

`e2e-chain` needs `ict-ci` only for the interchain suites; the terpd session
itself comes from `scripts/env/sezs_session_env.sh`.

## Caches

| Cache | Key | Contents |
| --- | --- | --- |
| pnpm store | `setup-node` `cache: pnpm` | `pnpm-lock.yaml` keyed store. |
| `crates` rust cache | `Swatinem/rust-cache` `workspaces: crates -> crates/target` | Compiler artifacts for the host workspace. |
| `contracts` rust cache | `workspaces: contracts -> contracts/target` | Compiler artifacts for the wasm workspace. |
| `ict-ci` | `ict-ci-${{ runner.os }}-${{ commit }}` | Extracted `ict-ci` + `examples/` from the pinned release asset. |

The two Rust workspaces have separate lockfiles and target dirs; sharing one
cache key would thrash.

## Pooled ict-ci (why we do not compile it in CI)

`ict-ci` links the full ICTRS stack (docker, terp, testing features) and takes
minutes to build. `crates/ict-rs` already publishes a commit-keyed tarball:

```
/releases/ict-rs/commits/<sha>/ict-ci-linux-x86_64.tar.gz
```

`scripts/e2e/fetch-ict-ci.sh` resolves that pin from
`deploy/BINARIES.toml [ict_ci]`, checks the sha256, and extracts into
`$ICT_CI_DEST` (`~/.ict-rs/ict-ci` by default). Resolution order:

1. `$ICT_CI_DEST/ict-ci` already executable (cache hit)
2. `ICT_CI_TARBALL=/path/to.tar.gz` (local file, still sha256-checked)
3. `ICT_CI_TARBALL_URL=https://...` (mirror)
4. the pinned `url` in `deploy/BINARIES.toml` (release asset), else
   `$ICT_CI_BASE_URL/commits/<sha>/<tarball>`
5. `SEZS_ICT_CI_REBUILD=1` + `ICT_RS_SRC` (Docker build, opt-in only)

The current pin is published as an immutable release asset:

```
https://github.com/permissionlessweb/sezs/releases/download/ict-ci-8a37a5ab5490/ict-ci-linux-x86_64.tar.gz
sha256 e383c5fea2dbd04fc6f6c40596b6e8bbc2bc88edb1b521f71f7d005b1b6a6c41
```

Rotation procedure when the harness changes:

```bash
cd crates/ict-rs
just ci-build            # or just ci-build-docker for linux/amd64
just ci-pack             # dist/ict-ci-linux-x86_64.tar.gz + .sha256
gh release create ict-ci-<sha12> dist/ict-ci-linux-x86_64.tar.gz -t "..." -n "..."
# then update commit/sha256/url in deploy/BINARIES.toml
```

Never edit a published asset in place: bump the tag and the sha256 together so
a stale cache entry fails verification instead of silently running old code.

## Running e2e locally

```bash
just e2e-preflight            # what can this machine run?
just e2e                      # == just e2e-unit, green with no chains
just e2e-chain                # loopback terpd session, skips what is missing
just e2e-full                 # + zcash + penumbra + hermes
just e2e-strict chain         # turns skips into failures
just frost-bin                # builds the FROST desk the JS test needs
```

Results are written to `e2e-artifacts/report.json` (per-file status plus the
missing capability that caused a skip). In CI the log artifact is
`e2e-chain-artifacts`.

Capabilities are detected, not assumed: `app` (front end on `SEZS_APP`),
`chain` (terpd RPC), `lcd`, `server` (sezs-server health), `outpost`,
`minirelay`, `session` (`session.json`), `chrome`. A file runs only when all of
its declared capabilities are present.

## Current gaps (tracked, not hidden)

1. Most `apps/sezs/e2e/*.e2e.mjs` files still target the retired Next API
   routes on `127.0.0.1:3051`/`3052`. The Rust server binds `3058` and
   intentionally 404s `/sezs/frost/admin-set` and `/sezs/frost/jobs`, so those
   files skip in `mock` and fail in `chain` without a front-end proxy. This is
   the main reason `e2e-chain` is not gating yet.
2. `apps/sezs/dev/minirelay-loopback` has the `minirelay` dependency commented
   out. Its e2e now reports a skip with the exact remedy instead of a cargo
   build failure.
3. `apps/sezs/dev/splash/*` (the old Node splash) is still referenced by
   `scripts/env/sezs_payroll_drive.mjs` and `ticket-v2-flow.e2e.mjs`.
4. `cargo fmt` is not enforced: `sezs-orch` and `sezs-circuit-orch` have
   hand-formatted tables that rustfmt would reflow. Split that into its own
   mechanical commit before enabling the gate.
5. `cargo clippy` reports ~45 pre-existing warnings; the CI step is
   `continue-on-error` until that reaches zero, then flip it to `-D warnings`.
6. SEZS-0007 (private auction) has no implementation and no wire messages; do
   not add an e2e for it until the spec unblocks.

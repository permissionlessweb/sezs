# CI

`.github/workflows/ci.yml` is the test workflow; `.github/workflows/deploy.yml`
handles static and backend deploys. Every push/PR job is designed to be green
from a clean clone, and everything that needs a lab chain is opt-in.

## Jobs

The `changes` job diffs the push (or the PR base) and gates the expensive Rust
lanes. A docs, guide, or app-UI commit does not rebuild `crates/` or
`contracts/`; a Rust-only commit still runs the mock e2e so the rebuilt binary
is exercised. `apps/sezs/e2e/` and `scripts/e2e/` changes count as Rust
changes, because those suites consume the binary artifact.

| Job | Runs on | What it proves |
| --- | --- | --- |
| `changes` | push, PR | Which of `rust`, `contracts`, `supply` this commit touches. |
| `js` | push, PR | `tsc --noEmit`, 112 node unit tests, `next build` production export. |
| `rust` | when `crates/`, root Cargo files, or the e2e suites change | `cargo test --workspace` in `crates/` (82 tests), clippy (report-only), and release `sezs-frost-payroll`/`sezs-server`/`sezs-outpost` binaries as an artifact. |
| `contracts` | when `contracts/` changes | `cargo test` in `contracts/` plus a `wasm32-unknown-unknown` check. |
| `deny` | when Rust, contracts, or supply-chain pins change | `cargo deny check` in both workspaces and `scripts/ci/check-ship-safe.sh`. |
| `specs` | push, PR | Quint typecheck + tests + invariant runs, the full guide pipeline (including trail audit), and the static deploy plan against a stub `aws`. |
| `e2e-unit` | when Rust changes | The FROST DKG ceremony actually runs (no silent skip), then `scripts/e2e/run.sh mock` including `user-journeys`. |
| `ict-ci` | dispatch, nightly | Resolves the pooled `ict-ci` binary from `deploy/BINARIES.toml [ict_ci]`. Best effort: never fails the pipeline. |
| `e2e-chain` | dispatch, nightly | `scripts/e2e/run.sh chain` against a loopback session. Skips what the runner cannot provide unless `e2e_strict` is checked. |

Superseded runs are cancelled (`concurrency.cancel-in-progress: true`), so a
docs follow-up does not leave a half-hour Rust lane running on the old commit.

`e2e-chain` needs `ict-ci` only for the interchain suites; the terpd session
itself comes from `scripts/env/sezs_session_env.sh`.

## Cold-signed static release (not wired into a workflow)

`deploy.yml` has one static job, the legacy direct upload. It is gated by
`vars.SEZS_ALLOW_DIRECT_UPLOAD == '1'` and needs an S3 credential in the
runner, so it is off by default. The sanctioned path is the release broker:
CI (or a person) builds a manifest, the cold signer authorizes that exact
manifest, and the broker writes the objects. No runner and no device ever hold
a bucket key.

The scriptable ceremony is three commands (details in `docs/DEPLOY.md`):

```bash
scripts/deploy/release-site.sh --component sezs-docs --channel beta --prepare
scripts/deploy/release-site.sh --component sezs-docs --channel beta \
  --manifest .release/sezs-docs-<version>.release.json \
  --sign-out .release/sezs-docs.sig.json --no-build
scripts/deploy/release-site.sh --component sezs-docs --channel beta \
  --manifest .release/sezs-docs-<version>.release.json \
  --sig .release/sezs-docs.sig.json --no-build
```

The middle step is the only one that needs the device. The last step only needs
the saved envelope, and refuses to upload if the signature does not verify
against `/v1/keys`.

Gaps before a workflow can run this unattended:

| Gap | Current state |
| --- | --- |
| Signature transport | not wired; the plan is the `--sign-out` envelope as an artifact or a dispatch input |
| Runner -> broker | undecided (hosted + SSH tunnel, self-hosted on the deploy host, or a tailnet); the broker stays loopback-only until one is chosen |
| Key registry | `scripts/deploy/publish-release-keys.sh` and the policy exist, but the bucket object is not published and the broker still runs with the file allowlist |
| Trigger | no workflow calls `release-site.sh`; `deploy.yml` only has the legacy direct upload |
| Rollback | `release-site.sh` promotes but has no channel rollback wrapper; the CLI `rollback` works |

`ci.yml` already exercises the full path against the fs store and a dev key on
every push (`scripts/deploy/test-release-site.sh`), including `--prepare`,
`--sign-out`, `--verify-only`, `--sig`, and tamper refusal, so the scripting
stays covered without a credential or a device.

## Pre-push gate (fast)

Do not push to find out. `scripts/ci/local.sh` runs the same command lines as
the workflow, on this host, against warm caches:

```bash
just ci-local                    # js, contracts, deny, specs, guides, deploy, rust, e2e-unit
just ci-local js deny            # named jobs only
scripts/ci/local.sh --fast       # lint + unit only, no build, no e2e
scripts/ci/local.sh all          # adds e2e-chain (real terpd session)
```

Typical warm run: **~30 s for the whole push matrix**, versus minutes-to-
tens-of-minutes for a containerised run. It catches the failures that actually
block a push: stale lockfile, wildcard dep, red unit test, missing e2e binary,
failing Quint invariant, ship-safe violation, red mock e2e.

`scripts/ci/act.sh` (act) remains available for what only a real workflow run
can prove: artifact handoff between jobs, action versions, runner-image
packages. It is intentionally *not* the inner loop:

* act copies the workspace per job; this checkout is 14 GB of
  `node_modules`/`target`, so act.sh builds a pruned tree first,
* on Apple Silicon an emulated amd64 container cannot untar
  (`tar: Cannot open: Function not implemented`), so it runs linux/arm64 by
  default; `ACT_ARCH=linux/amd64` matches CI when needed,
* Docker Desktop must be reachable at `~/.docker/run/docker.sock`.

Both paths found real problems during this work: act caught the `specs` job
depending on the runner image shipping PyYAML, and a `runner.temp` artifact
path that only exists inside the job that created it.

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
just e2e                      # == just e2e-unit: 4 pass, 0 fail on a clean clone
just e2e-chain                # loopback terpd session, skips what is missing
just e2e-full                 # + zcash + penumbra + hermes
just e2e-strict chain         # turns skips into failures
just frost-bin                # builds the FROST desk the JS test needs
```

`just e2e` starts the already-built `crates/target/release/sezs-server`
(never compiles, email auth on with the dev file sink), runs
`e2e/user-journeys.e2e.mjs` against it, and stops it again. Journeys are the
client-contract suite: invoice → paid → leaf, door refusal/forged authority,
payroll refusal, cancel/refund, retired admin routes, payment-rail policy and
email sign-in (request → code → verify → session → logout).
See `docs/E2E-FLOWS.md` for the full matrix.

Chain runs resolve their inputs instead of assuming them:

- `scripts/e2e/lab-env.sh` → `SEZS_V2_TERPD` and the assembled cw-ave root
- `scripts/e2e/assemble-cw-ave.sh` → symlink root with `contracts/cw420`
- `scripts/e2e/lab-assets.sh` → `cw_event_manifold.wasm`, `cw420.wasm`,
  `sezs_consume_v2.{params,vkbody}`

If the assets are missing the event contract is not instantiated; the runner
says so and sets `SEZS_E2E_NO_CONTRACT=1` so role-gated legs skip with a real
reason instead of failing.

Results are written to `e2e-artifacts/report.json` (per-file status plus the
missing capability that caused a skip). In CI the log artifact is
`e2e-chain-artifacts`.

Capabilities are detected, not assumed: `server` (sezs-server health on
`SEZS_BACKEND`), `chain` (terpd RPC), `lcd`, `contract` (instantiated event),
`minirelay`, `session` (`session.json`), `chrome`, and `splash` (never
available; the removed Node desk).

## Current gaps (tracked, not hidden)

1. ~~Five e2e files target the removed Node splash.~~ Deleted: their
   guarantees live in `user-journeys`, the Rust parity suites, and the
   `src/pay/invoice.test.mjs` contract guard. See `docs/E2E-FLOWS.md`.
2. `apps/sezs/dev/minirelay-loopback` has the `minirelay` dependency commented
   out. Its e2e reports a skip with the exact remedy instead of a cargo build
   failure.
3. `cargo fmt` is not enforced: `sezs-orch` and `sezs-circuit-orch` have
   hand-formatted tables that rustfmt would reflow. Split that into its own
   mechanical commit before enabling the gate.
4. `cargo clippy` reports ~45 pre-existing warnings; the CI step is
   `continue-on-error` until that reaches zero, then flip it to `-D warnings`.
5. SEZS-0007 (private auction) now specifies the implemented auction book.
   `crates/sezs-server/tests/auction_http.rs` covers the HTTP book; there is
   no chain e2e because spend routes return `chain_unavailable` until the
   frostd PCZT exists.
6. `src/auth/e2e-{node,http}.mjs`, `src/gallery/e2e-node.mjs` and
   `src/event/door-e2e.mjs` need the front end on `:3051`. They are excluded
   from the unit set (`*.test.mjs` only) and are not yet in CI.
7. `e2e-chain` on GitHub's runners has Docker but no `terpd`, so the usher
   admit leg skips there (it passes locally: `SEZS_E2E_USHER=1 just
   e2e-chain`). Pooling a terpd binary the way `ict-ci` is pooled would close
   it; the binary is ~250 MB, so it needs the MinIO bucket rather than a
   release asset.

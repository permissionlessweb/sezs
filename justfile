# Speak-Ez Sessions. The only operator entry point.
# Defaults are reproducible on a clean clone. Local-dev recipes are optional.
set shell := ["bash", "-eu", "-c"]
set dotenv-load := false

root := justfile_directory()
app := root / "apps/sezs"
dep := "python3 " + quote(root / "tools/deps/dep.py")

# ---------------------------------------------------------------------------
# Help (default)
# ---------------------------------------------------------------------------

default: help

help:
    @echo "Reproducible (clean clone):"
    @echo "  just install            Corepack + pnpm install --frozen-lockfile"
    @echo "  just typecheck          tsc --noEmit"
    @echo "  just build              typecheck + Next.js production build"
    @echo "  just test               app unit tests"
    @echo "  just check-crates       cargo check --workspace (crates/)"
    @echo "  just test-crates        cargo test  --workspace (crates/)"
    @echo "  just sezs-server        run sezs-server on 127.0.0.1:3058 (one bind)"
    @echo "  just sezs-outpost       run sezs-outpost on 127.0.0.1:3061"
    @echo "  just sezs-event-runtime run sezs-event-runtime on 127.0.0.1:3062"
    @echo "  just build-contracts    cargo test/check of contracts/"
    @echo "  just optimize           terp-optimizer (Docker) + checksums"
    @echo "  just check              typecheck + lint + unit tests + cargo check"
    @echo "  just docs               sync specs and guides, build the docs site"
    @echo "  just guides             capture guide stills from the production app export"
    @echo "  just deps-validate | deps-branch-check | deps-patch-git"
    @echo ""
    @echo "Optional local-dev (loopback; not required for a clean build):"
    @echo "  just env-up env-down env-fund env-seed env-health"
    @echo "  just deploy-local event-roles event-curate e2e"
    @echo "  just circuits           rebuild ticket circuit artifacts"
    @echo "  just pipeline           bins, wasm, and circuits for e2e"
    @echo "  just stack-check        check deploy/stack.json (does not start it)"
    @echo "  just stack-diff         regenerate compose/k8s/SDL and fail on drift"
    @echo "  just stack-up local     start the local profile (groot2 and hosted refuse)"
    @echo "  just circuits-bench     bench circuit variants -> circuits/docs/bench-results.md"
    @echo "  just deps-patch-local   requires SEZS_CRATES_ROOT; do not commit"

# ---------------------------------------------------------------------------
# Install / JS
# ---------------------------------------------------------------------------

install:
    cd "{{root}}" && corepack enable
    cd "{{root}}" && corepack prepare pnpm@10.18.3 --activate
    cd "{{root}}" && pnpm install --frozen-lockfile

install-update:
    cd "{{root}}" && corepack enable
    cd "{{root}}" && corepack prepare pnpm@10.18.3 --activate
    cd "{{root}}" && pnpm install --no-frozen-lockfile

typecheck:
    cd "{{app}}" && pnpm exec tsc --noEmit --pretty false

build: typecheck
    cd "{{app}}" && NODE_ENV=production NEXT_TELEMETRY_DISABLED=1 NEXT_PUBLIC_BASE_PATH=/alpha/sezs pnpm exec next build

# Every app unit test, not a hand-picked subset: a stale golden in an
# unlisted file stayed red for weeks (src/ticket/ticket.test.mjs).
test:
    cd "{{app}}" && node --test $(git ls-files | grep -E '\.test\.mjs$')

# Rust session/ticketing/email/payroll loopback parity lives in crates/sezs-server.

lint:
    cd "{{root}}" && pnpm exec turbo run lint --continue --filter=@sezs/app... || true

# ---------------------------------------------------------------------------
# Rust crates (orch)
# ---------------------------------------------------------------------------

check-crates:
    cargo check --manifest-path "{{root}}/crates/Cargo.toml" --workspace

test-crates:
    cargo test --manifest-path "{{root}}/crates/Cargo.toml" --workspace -- --nocapture

sezs-server:
    cargo run --manifest-path "{{root}}/crates/Cargo.toml" -p sezs-server --release

sezs-outpost:
    cargo run --manifest-path "{{root}}/crates/Cargo.toml" -p sezs-outpost --features gatt --release

sezs-event-runtime:
    cargo run --manifest-path "{{root}}/crates/Cargo.toml" -p sezs-event-runtime --release

# ---------------------------------------------------------------------------
# Contracts
# ---------------------------------------------------------------------------

build-contracts:
    cargo test --manifest-path "{{root}}/contracts/Cargo.toml" --workspace --lib
    cargo check --manifest-path "{{root}}/contracts/Cargo.toml" --workspace --lib --target wasm32-unknown-unknown

optimize:
    bash "{{root}}/tools/optimize.sh"

# Alias used in docs
build-contracts-optimized: optimize

# ---------------------------------------------------------------------------
# Dep switcher
# ---------------------------------------------------------------------------

deps-config:
    {{dep}} config

deps-status:
    {{dep}} status

deps-validate:
    {{dep}} validate

deps-branch-check:
    {{dep}} branch-check

deps-patch-git:
    {{dep}} switch patch-git

deps-patch-git-dry-run:
    {{dep}} switch patch-git --dry-run

# Opt-in. Requires SEZS_CRATES_ROOT. Do not commit the result.
deps-patch-local:
    {{dep}} switch patch-local

deps-patch-local-dry-run:
    {{dep}} switch patch-local --dry-run

# ---------------------------------------------------------------------------
# Aggregate check
# ---------------------------------------------------------------------------

check: typecheck test check-crates build-contracts deny check-ship-safe

# ---------------------------------------------------------------------------
# Supply chain
# ---------------------------------------------------------------------------

# cargo-deny over both Rust workspaces (licenses, bans, sources, advisories).
# Policy and the per-crate exceptions live in deny.toml.
deny:
    cargo deny --manifest-path "{{root}}/crates/Cargo.toml" check
    cargo deny --manifest-path "{{root}}/contracts/Cargo.toml" check

# Assert the shipped binaries (sezs-server, sezs-frost-payroll) do not link
# copyleft/BUSL crates or the legacy vulnerable TLS stack. Counterpart to the
# deliberately permissive deny.toml exceptions.
check-ship-safe:
    bash "{{root}}/scripts/ci/check-ship-safe.sh"

# Pre-push gate: the same commands as .github/workflows/ci.yml, on this host,
# with warm caches (~1 min). Pass job names: js contracts deny specs rust
# e2e-unit e2e-chain. `scripts/ci/local.sh --fast` skips builds and e2e.
ci-local *jobs:
    bash "{{root}}/scripts/ci/local.sh" {{jobs}}

# Faithful but slow: runs the workflow in a container via act. Use it only to
# validate GitHub-specific plumbing (artifacts between jobs, action versions).
ci-act *args:
    bash "{{root}}/scripts/ci/act.sh" {{args}}

# ---------------------------------------------------------------------------
# Docs site
# ---------------------------------------------------------------------------

# Build the docs site. The walkthrough pages and media are generated from
# docs/guides/narration, docs/guides/shots, docs/guides/renders, and trails/.
docs:
    cd "{{root}}/websites/sezs-docs" && python3 scripts/sync-from-source.py
    cd "{{root}}/websites/sezs-docs" && pnpm build

# Dev server for the docs; predev regenerates specs and walkthroughs.
docs-dev:
    cd "{{root}}/websites/sezs-docs" && pnpm dev

# Fail if a narration guide has no docs walkthrough page or a media ref is dead.
docs-check:
    python3 "{{root}}/scripts/guides/docs-check.py"

# Serve the built docs at the production path (/alpha/sezs/docs/...).
docs-preview:
    python3 "{{root}}/scripts/guides/preview-docs.py"

# Capture guide stills from the production app export (apps/sezs/out, or
# SEZS_GUIDES_APP_OUT) on 127.0.0.1, then sync them into the docs site.
# See docs/tooling/guide-pipeline.md.
guides:
    python3 "{{root}}/websites/sezs-docs/scripts/guides/run.py"

# ---------------------------------------------------------------------------
# Circuits (optional; needs the zakura git pins and Rust)
# ---------------------------------------------------------------------------

circuits:
    #!/usr/bin/env bash
    set -euo pipefail
    CIRCUIT_DIR="{{root}}/circuits/sezs-ticket-v2"
    if [[ -f "$CIRCUIT_DIR/artifacts/sezs_consume_v2.params" && -f "$CIRCUIT_DIR/artifacts/sezs_consume_v2.vkbody" && "${SEZS_REBUILD_CIRCUITS:-}" != "1" ]]; then
      echo "in-tree circuit artifacts already present (set SEZS_REBUILD_CIRCUITS=1 to rebuild)"
      ls -l "$CIRCUIT_DIR/artifacts/sezs_consume_v2.params" "$CIRCUIT_DIR/artifacts/sezs_consume_v2.vkbody"
    else
      echo "building sezs-v2-keygen (feature keygen) in-tree"
      cargo build --manifest-path "$CIRCUIT_DIR/Cargo.toml" --release -p sezs-ticket-v2 --features keygen --bin sezs-v2-keygen
      cargo run --manifest-path "$CIRCUIT_DIR/Cargo.toml" --release -p sezs-ticket-v2 --features keygen --bin sezs-v2-keygen -- "$CIRCUIT_DIR/artifacts"
    fi
    test -f "$CIRCUIT_DIR/artifacts/sezs_consume_v2.params"
    test -f "$CIRCUIT_DIR/artifacts/sezs_consume_v2.vkbody"

# Bench every circuit variant (baseline Halo2, Track A tachyon-pcd, Track B ligerito-tree) and write
# circuits/docs/bench-results.md. Release builds, one at a time (heavy). CRITERION=1 also runs the criterion benches.
# Pass variant names to run a subset, e.g. `just circuits-bench baseline-halo2`.
circuits-bench *variants:
    #!/usr/bin/env bash
    set -euo pipefail
    cd "{{root}}/circuits"
    want="{{variants}}"
    [[ -z "$want" ]] && want="baseline-halo2 ligerito-tree ligerito-rotko ligerito-bitz tachyon-pcd tachyon-pcd-blake3"
    for v in $want; do
      case "$v" in
        baseline-halo2) pkg=sezs-circuit-baseline-halo2 ;;
        ligerito-tree)  pkg=sezs-circuit-ligerito-tree ;;
        ligerito-rotko) pkg=sezs-circuit-ligerito-rotko ;;
        ligerito-bitz)  pkg=sezs-circuit-ligerito-bitz ;;
        tachyon-pcd)    pkg=sezs-circuit-tachyon-pcd ;;
        tachyon-pcd-blake3) pkg=sezs-circuit-tachyon-pcd-blake3 ;;
        *) echo "unknown variant: $v" >&2; exit 2 ;;
      esac
      echo "== $v"
      cargo run --release -p "$pkg" --bin "$v-report"
      if [[ "${CRITERION:-}" == "1" ]]; then cargo bench -p "$pkg"; fi
    done
    cargo run --release -p sezs-circuits-bench-report --bin bench-table
    echo "wrote circuits/docs/bench-results.md"

# ---------------------------------------------------------------------------
# Schema / codegen
# ---------------------------------------------------------------------------

schema:
    bash "{{root}}/scripts/schema.sh"

codegen: schema
    node "{{root}}/scripts/codegen.mjs"

# ---------------------------------------------------------------------------
# Optional loopback deploy (not the default build path)
# ---------------------------------------------------------------------------

deploy-local:
    NETWORK="${NETWORK:-local}" bash "{{root}}/scripts/deploy.sh"

NETWORK := "local"

deploy:
    NETWORK="{{NETWORK}}" bash "{{root}}/scripts/deploy.sh"

event-roles:
    NETWORK="${NETWORK:-local}" bash "{{root}}/scripts/event-roles.sh"

event-curate:
    NETWORK="${NETWORK:-local}" bash "{{root}}/scripts/event-curate.sh"

test-orch: test-crates

test-kms-local:
    bash "{{root}}/scripts/kms-local-test.sh"

# ---------------------------------------------------------------------------
# Optional loopback session environment
# ---------------------------------------------------------------------------

env-up:
    bash "{{root}}/scripts/env/sezs_session_env.sh" up
    bash "{{root}}/scripts/env/sezs_session_fund.sh"

env-fund:
    bash "{{root}}/scripts/env/sezs_session_fund.sh"

env-seed:
    bash "{{root}}/scripts/env/sezs_session_env.sh" seed

env-down:
    SEZS_SESSION_FORCE_DOWN="${SEZS_SESSION_FORCE_DOWN:-1}" bash "{{root}}/scripts/env/sezs_session_env.sh" down
    bash "{{root}}/scripts/env/sezs_session_env.sh" teardown-check || true

env-health:
    bash "{{root}}/scripts/env/sezs_session_env.sh" health

# Build the FROST payroll desk. src/frost/admin-set.test.mjs skips its DKG
# ceremony unless crates/target/release/sezs-frost-payroll exists.
frost-bin:
    cargo build --release -p sezs-frost-payroll --manifest-path "{{root}}/crates/Cargo.toml"

# Pooled ict-ci binary (commit-keyed). Does not compile unless
# SEZS_ICT_CI_REBUILD=1 is set; see scripts/e2e/fetch-ict-ci.sh.
ict-ci:
    bash "{{root}}/scripts/e2e/fetch-ict-ci.sh" --dest "${HOME}/.ict-rs/ict-ci"

# What can this machine actually run? Exit 1 when a required profile dep is
# missing (use --json in scripts for automation).
e2e-preflight profile="mock":
    bash "{{root}}/scripts/e2e/preflight.sh" --profile "{{profile}}"

# Green by default: no chains, no Docker, no lab binaries. Missing
# capabilities are reported as skips in e2e-artifacts/report.json.
e2e-unit:
    bash "{{root}}/scripts/e2e/run.sh" mock

e2e: e2e-unit

# Brings up a loopback ict-rs session and runs everything it supports.
e2e-chain:
    bash "{{root}}/scripts/e2e/run.sh" chain

# chain + zcash + penumbra + hermes.
e2e-full:
    bash "{{root}}/scripts/e2e/run.sh" full

# CI mode: a skip is a failure.
e2e-strict profile="mock":
    SEZS_E2E_STRICT=1 bash "{{root}}/scripts/e2e/run.sh" "{{profile}}"

# Ephemeral full env (docs/E2E-ENV.md): one stack for tests and recordings.
e2e-up:
    bash "{{root}}/scripts/e2e/env.sh" up

e2e-test:
    bash "{{root}}/scripts/e2e/env.sh" test

e2e-record *scenarios:
    bash "{{root}}/scripts/e2e/env.sh" record {{scenarios}}

e2e-down:
    bash "{{root}}/scripts/e2e/env.sh" down

# Release bins, contract wasm, and circuit artifacts.
# e2e-env reads build/out/pipeline.env and does not pick ad-hoc paths.
# sezs-ict-chain stays outside this recipe. e2e compiles ICT_RS_REV.
pipeline:
    bash "{{root}}/scripts/build/pipeline.sh"

# Closed check of the one stack manifest. Does not start a container.
stack-check:
    python3 "{{root}}/deploy/stackcheck.py"

# Regenerates compose, k8s, and SDL from deploy/stack.json and fails on drift.
stack-diff:
    python3 "{{root}}/deploy/stackgen.py" --check

# Start the local profile. groot2 and hosted refuse.
stack-up profile:
    bash "{{root}}/deploy/stackup.sh" {{profile}}

e2e-env:
    bash "{{root}}/scripts/e2e/env.sh" all

# Same env, with sezs_consume_v2 uploaded and the circuit-consume scenario
# (real tickets, on-chain Halo2 consume, native Track A and Track B verify).
e2e-circuit:
    SEZS_E2E_CIRCUIT=1 bash "{{root}}/scripts/e2e/env.sh" all

# ---------------------------------------------------------------------------
# Optional narration / studio / walkthroughs (local only)
# ---------------------------------------------------------------------------

narration-lint:
    python3 "{{root}}/scripts/narration-lint.py" "{{root}}/docs/guides/narration"

narration-validate:
    python3 "{{root}}/scripts/narration-validate.py" "{{root}}/docs/guides/narration"

diagrams:
    bash "{{root}}/scripts/diagrams-render.sh"

flows-derive:
    bash "{{root}}/scripts/flows-derive.sh"
    just diagrams

# Guides: schema + voice lint + transcripts + studio manifest.
guide-pipeline *args:
    bash "{{root}}/scripts/guides/pipeline.sh" {{args}}

guide-check:
    python3 "{{root}}/scripts/narration-validate.py"
    python3 "{{root}}/scripts/narration-lint.py" "{{root}}/docs/guides/narration"

# Render per-step TTS. Uses Say It when a model is installed, else macOS say.
guide-tts *guides:
    python3 "{{root}}/scripts/render-guide-tts.py" {{guides}}

# One-time: install/upgrade the Say It TTS runtime.
guide-voice-setup *args:
    bash "{{root}}/scripts/guides/sayit-setup.sh" {{args}}

# ---------------------------------------------------------------------------
# Deploy
# ---------------------------------------------------------------------------

# Upload the built static surfaces to S3 (never mutates the live backend).
# ---------------------------------------------------------------------------
# Ops: tunnel to the deploy host
# ---------------------------------------------------------------------------

# Open/close the loopback tunnel the release flow needs (LAN or WAN jump).
ops-tunnel *args:
    bash "{{root}}/tools/ops/tunnel.sh" {{args}}

# Route-selection tests for the tunnel (stub ssh, no network).
ops-tunnel-test:
    bash "{{root}}/tools/ops/test-tunnel.sh"

# Symlink the ops CLIs into ~/.local/bin.
ops-install:
    bash "{{root}}/tools/ops/install.sh"

# ---------------------------------------------------------------------------
# Release authorization (cold signer)
# ---------------------------------------------------------------------------

# Unit tests for the manifest, verifier, broker, and pointer.
release-test:
    node --test "{{root}}/tools/release/test/*.test.mjs"

# End-to-end exercise with an S3 stub: sign, upload, verify, promote, roll back.
release-exercise:
    node "{{root}}/tools/release/local/exercise.mjs"

# Same flow against a real MinIO (needs the image); skips if unavailable.
release-exercise-minio:
    bash "{{root}}/tools/release/local/minio-exercise.sh"

deploy-static *args:
    bash "{{root}}/scripts/deploy/static-site.sh" {{args}}

# Atomic backend swap with a health gate and rollback.
deploy-backend *args:
    bash "{{root}}/scripts/deploy/backend.sh" {{args}}

# Cold-signed static deploy. Builds docs/app, then prints a signing URL for the
# zigner. Re-run with --sig once the envelope is saved. The broker must be
# reachable on 127.0.0.1:9444 (ssh -L 9444:127.0.0.1:9444 <host>).
deploy-docs *args:
    bash "{{root}}/scripts/deploy/release-site.sh" --component sezs-docs {{args}}

deploy-app *args:
    bash "{{root}}/scripts/deploy/release-site.sh" --component sezs-app {{args}}

# Exercise manifest -> signing UI -> signed upload -> promote with a dev key.
release-site-test:
    bash "{{root}}/scripts/deploy/test-release-site.sh"

# Load the Zafu extension into a reusable full-Chromium profile (headless shell
# cannot load extensions). Finish onboarding once with --headed --onboarding.
extension-preflight *args:
    node "{{root}}/scripts/guides/extension-preflight.mjs" {{args}}

# Prove what a bucket credential can do (PUT/GET/HEAD/DELETE on a scratch key).
# Uses SEZS_S3_* or SEZS_S3_CREDENTIAL_CMD; never prints the credential.
bucket-probe *args:
    node "{{root}}/scripts/deploy/bucket-probe.mjs" {{args}}

guide-transcripts:
    python3 "{{root}}/scripts/guides/transcript.py"

studio:
    python3 "{{root}}/scripts/studio-generate.py"
    python3 "{{root}}/scripts/studio-lint.py"

studio-lint:
    python3 "{{root}}/scripts/studio-lint.py"

studio-serve:
    bash "{{root}}/scripts/studio-serve.sh"

studio-takes:
    bash "{{root}}/scripts/studio-takes.sh"
    just studio

# Walkthrough video (Remotion, 1920x1080 @ 30 fps, Ficus-style two-column).
# This package is deliberately not in the pnpm workspace; render.sh installs it
# on first use with `pnpm install --ignore-workspace`. Renders land in
# docs/guides/renders/ (gitignored).
guide-timeline GUIDE="all":
    cd "{{root}}/e2e/walkthroughs" && pnpm exec tsx scripts/build-timeline.ts --guide={{GUIDE}}

guide-render GUIDE="install":
    bash "{{root}}/e2e/walkthroughs/scripts/render.sh" {{GUIDE}}

guide-preview:
    bash "{{root}}/e2e/walkthroughs/scripts/preview.sh"

# Walkthrough capture. The app (pnpm dev, :3051) and the backend (:3058) must
# be running; these drive the already-installed Playwright Chromium over CDP,
# so there is no package install and no `--screenshot` race with hydration.
guide-shots *args:
    python3 "{{root}}/scripts/guides/capture-shots.py" {{args}}

guide-video *args:
    python3 "{{root}}/scripts/guides/record-video.py" {{args}}

# Replay a deterministic trail (trails/guides/<id>/trail.yaml) against the app
# and fill the guide's still slots with what the run actually showed.
guide-trail *args:
    python3 "{{root}}/scripts/guides/trail-capture.py" {{args}}

# One unified Trailblaze recipe (trails/guides/<id>/recipe.trail.yaml) ->
# functional replay + visual-model critique + recorded walkthrough/transcript.
#   just guide-visual-qa --guide registration-and-purchase --video
guide-visual-qa *args:
    node "{{root}}/scripts/guides/trailblaze-qa.ts" {{args}}

# Unit tests for the Trailblaze visual QA bridge (recipe, verdicts, transcript).
guide-visual-qa-test:
    bun test "{{root}}/scripts/guides/trailblaze-qa.test.ts"

# Loopback session (Terp + optional Zakura/Zcash regtest + Penumbra). Reuses
# scripts/env/sezs_session_env.sh; loopback only, never a public endpoint.
guide-session action="status":
    eval "$(bash "{{root}}/scripts/e2e/lab-env.sh")" && SEZS_APP="{{root}}/apps/sezs" bash "{{root}}/scripts/env/sezs_session_env.sh" {{action}}

# ZIP-style specs: typecheck and simulate Quint models (P1, P2, P3, auctions).
# Quint 0.32 runs a `run` only when its name ends in `Test`, unless --match is set.
# The older modules keep their original run names and pass an explicit --match.
# Symbolic verify (`quint verify`) needs Apalache and is optional.
# `quint run --invariants` is an array: the spec path must come first or it is eaten.
specs-quint:
    quint typecheck docs/specs/quint/ticket_lifecycle.qnt
    quint typecheck docs/specs/quint/usher_authority.qnt
    quint typecheck docs/specs/quint/door_consume.qnt
    quint typecheck docs/specs/quint/ragu_epoch.qnt
    quint typecheck docs/specs/quint/auction_lifecycle.qnt
    quint typecheck docs/specs/quint/spend_request.qnt
    quint typecheck docs/specs/quint/escrow_keys.qnt
    quint test --match 'AdmitsOnce|AdmitFails|ClearsValid|RefundFails|CannotIssue|CannotForge|IssuesUsher|doorHappy|DoubleConsume' docs/specs/quint/ticket_lifecycle.qnt
    quint test --match 'AdmitsOnce|AdmitFails|ClearsValid|RefundFails|CannotIssue|CannotForge|IssuesUsher|doorHappy|DoubleConsume' docs/specs/quint/usher_authority.qnt
    quint test --match 'AdmitsOnce|AdmitFails|ClearsValid|RefundFails|CannotIssue|CannotForge|IssuesUsher|doorHappy|DoubleConsume' docs/specs/quint/door_consume.qnt
    quint test docs/specs/quint/ragu_epoch.qnt
    quint run docs/specs/quint/ragu_epoch.qnt --init=initAustin --step=stepAustin --invariants noDoubleAdmission noSilentDrop noBadPosted signatureVerified secretIsNotConsent rootTracksChain --max-steps=30
    quint test docs/specs/quint/auction_lifecycle.qnt
    quint test docs/specs/quint/spend_request.qnt
    quint test docs/specs/quint/escrow_keys.qnt
    quint run docs/specs/quint/ticket_lifecycle.qnt --invariants P1_admit_at_most_once P1_count_agrees P3_cancel_refund_exclusive --max-steps=30
    quint run docs/specs/quint/usher_authority.qnt --init=initAuth --step=stepAuth --invariants P2_ushers_cannot_issue_or_forge --max-steps=30
    quint run docs/specs/quint/door_consume.qnt --init=initDoor --step=stepDoor --invariants P1_door_consume_once P2_door_not_issued_by_usher --max-steps=30
    quint run docs/specs/quint/auction_lifecycle.qnt --max-steps=30 --max-samples=2000 --invariants inv_one_winner inv_never_refund_winner inv_pay_after_winner_final inv_refund_idempotent inv_gas_withheld inv_paid_from_present inv_terminates inv_bidder_flag inv_accumulated_equals_memos inv_uncounted_full_value inv_otp_single_use inv_dust_not_counted inv_counted_subset_applied inv_open_empty_bidding_nonempty inv_snipe_not_modeled
    quint run docs/specs/quint/escrow_keys.qnt --init=initKeys --step=stepKeys --max-steps=20 --max-samples=1000 --invariants inv_artist_once inv_threshold inv_label_not_a_key inv_share_count inv_bidder_threshold
    quint run docs/specs/quint/spend_request.qnt --init=initInbox --step=stepInbox --max-steps=40 --max-samples=1500 --invariants inv_inbox_pay_after_winner inv_inbox_refund_not_winner inv_vendor_threshold inv_pay_only_through_inbox inv_approval_once inv_auction_still_holds

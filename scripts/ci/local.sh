#!/usr/bin/env bash
# Fast pre-push gate: run the same commands as .github/workflows/ci.yml, on
# this host, with the local caches warm.
#
#   scripts/ci/local.sh                 # all push jobs except the heavy chain e2e
#   scripts/ci/local.sh js rust         # named jobs only
#   scripts/ci/local.sh all             # everything, including e2e-chain
#   scripts/ci/local.sh --fast          # skip build/e2e, only lint+unit
#   scripts/ci/local.sh --install       # allow pnpm install to run
#   scripts/ci/local.sh --keep-going    # run every job, report all failures
#
# Jobs: js contracts deny specs guides deploy release rust e2e-unit e2e-chain
#
# Why this exists: act runs the workflow in a container, which means a full
# workspace copy plus (on Apple Silicon) emulation or an arm64 rebuild. That is
# minutes-to-tens-of-minutes per iteration. This runs the identical command
# lines against the warm local toolchains: seconds, and it still catches the
# failures that matter before a push (stale lockfile, wildcard deps, red unit
# test, missing artifact, red e2e profile).
#
# Use scripts/ci/act.sh only when you need to validate GitHub-specific
# plumbing (artifacts between jobs, action versions, runner images).
set -uo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
cd "$root"

mode_install=0
keep_going=0
fast=0
jobs=()

for arg in "$@"; do
  case "$arg" in
    --install) mode_install=1 ;;
    --keep-going) keep_going=1 ;;
    --fast) fast=1 ;;
    -h|--help) sed -n '2,24p' "$0"; exit 0 ;;
    all) jobs=(js contracts deny specs guides rust e2e-unit e2e-chain) ;;
    js|contracts|deny|specs|guides|deploy|release|rust|e2e-unit|e2e-chain) jobs+=("$arg") ;;
    *) echo "unknown argument: $arg" >&2; exit 2 ;;
  esac
done
if [ ${#jobs[@]} -eq 0 ]; then
  jobs=(js contracts deny specs guides deploy release rust e2e-unit)
fi

declare -a results=()
failures=0
started_all=$(date +%s)

say() { printf '\n\033[1m== %s\033[0m\n' "$*"; }
ok() { printf '  \033[32mok\033[0m   %s (%ss)\n' "$1" "$2"; }
bad() { printf '  \033[31mFAIL\033[0m %s (%ss)\n' "$1" "$2"; }

step() { # name command...
  local name="$1"; shift
  local t0 t1
  t0=$(date +%s)
  printf '  ... %s\n' "$name"
  if "$@"; then
    t1=$(date +%s)
    results+=("ok|$name|$((t1 - t0))")
    return 0
  else
    t1=$(date +%s)
    results+=("fail|$name|$((t1 - t0))")
    printf '  \033[31mFAIL\033[0m %s\n' "$name" >&2
    return 1
  fi
}

job_start() { JOB_T0=$(date +%s); }
job_end() { # job status
  local status="$1" t1
  t1=$(date +%s)
  if [ "$status" -eq 0 ]; then
    ok "$JOB" "$((t1 - JOB_T0))"
  else
    bad "$JOB" "$((t1 - JOB_T0))"
    failures=$((failures + 1))
  fi
}

run_job() {
  JOB="$1"
  job_start
  case "$JOB" in
    js)
      if [ "$mode_install" = "1" ]; then
        step "pnpm install --frozen-lockfile" pnpm install --frozen-lockfile || { job_end 1; return; }
      else
        step "pnpm lockfile in sync" pnpm install --frozen-lockfile --lockfile-only --offline \
          || { echo "  hint: run with --install to refresh, or check pnpm-lock.yaml" >&2; job_end 1; return; }
      fi
      step "tsc --noEmit" pnpm --filter @sezs/app exec tsc --noEmit --pretty false || { job_end 1; return; }
      step "unit tests (all *.test.mjs)" bash -c \
        'cd apps/sezs && node --test $(git ls-files | grep -E "\.test\.mjs$")' || { job_end 1; return; }
      if [ "$fast" = "1" ]; then
        step "next build (skipped: --fast)" true
      else
        step "next build" bash -c 'NEXT_PUBLIC_BASE_PATH=/alpha/sezs pnpm build' || { job_end 1; return; }
      fi
      ;;
    contracts)
      step "cargo test --lib" cargo test --locked --manifest-path contracts/Cargo.toml --workspace --lib || { job_end 1; return; }
      step "wasm32 check" cargo check --locked --manifest-path contracts/Cargo.toml --workspace --lib --target wasm32-unknown-unknown || { job_end 1; return; }
      ;;
    deny)
      step "dep matrix validate" python3 tools/deps/dep.py validate || { job_end 1; return; }
      step "cargo deny (crates)" cargo deny --locked --manifest-path crates/Cargo.toml check || { job_end 1; return; }
      step "cargo deny (contracts)" cargo deny --locked --manifest-path contracts/Cargo.toml check || { job_end 1; return; }
      step "ship-safe" bash scripts/ci/check-ship-safe.sh || { job_end 1; return; }
      ;;
    specs)
      step "ci lane classifier" python3 scripts/ci/changed-areas.py --self-test || { job_end 1; return; }
      step "quint typecheck/tests/invariants" bash -c '
        set -e
        quint typecheck docs/specs/quint/ticket_lifecycle.qnt
        quint typecheck docs/specs/quint/usher_authority.qnt
        quint typecheck docs/specs/quint/door_consume.qnt
        quint test docs/specs/quint/ticket_lifecycle.qnt >/dev/null
        quint test docs/specs/quint/usher_authority.qnt >/dev/null
        quint test docs/specs/quint/door_consume.qnt >/dev/null
        quint run --invariants P1_admit_at_most_once P1_count_agrees P3_cancel_refund_exclusive --max-steps=30 docs/specs/quint/ticket_lifecycle.qnt >/dev/null
        quint run --init=initAuth --step=stepAuth --invariants P2_ushers_cannot_issue_or_forge --max-steps=30 docs/specs/quint/usher_authority.qnt >/dev/null
        quint run --init=initDoor --step=stepDoor --invariants P1_door_consume_once P2_door_not_issued_by_usher --max-steps=30 docs/specs/quint/door_consume.qnt >/dev/null
      ' || { job_end 1; return; }
      step "narration lint" bash -c 'python3 -c "import yaml" 2>/dev/null && python3 scripts/narration-lint.py docs/guides/narration' \
        || { echo "  hint: python3 -m pip install --user pyyaml" >&2; job_end 1; return; }
      ;;
    guides)
      step "guide pipeline (validate, lint, transcripts, studio)" \
        bash scripts/guides/pipeline.sh --check || { job_end 1; return; }
      step "docs walkthrough pages" \
        python3 scripts/guides/docs-check.py || { job_end 1; return; }
      ;;
    deploy)
      step "static deploy plan (stub aws)" \
        bash scripts/deploy/test-static-site.sh || { job_end 1; return; }
      step "cold-signed static release (fs store)" \
        bash scripts/deploy/test-release-site.sh || { job_end 1; return; }
      step "tunnel route selection" \
        bash tools/ops/test-tunnel.sh || { job_end 1; return; }
      ;;
    release)
      step "release authorization tests" \
        node --test tools/release/test/release.test.mjs || { job_end 1; return; }
      step "release exercise (s3 stub)" \
        node tools/release/local/exercise.mjs || { job_end 1; return; }
      ;;
    rust)
      step "cargo test --workspace" cargo test --locked --manifest-path crates/Cargo.toml --workspace || { job_end 1; return; }
      step "build e2e binaries" cargo build --locked --release \
        -p sezs-frost-payroll -p sezs-server -p sezs-outpost --manifest-path crates/Cargo.toml || { job_end 1; return; }
      ;;
    e2e-unit)
      if [ ! -x crates/target/release/sezs-server ] || [ ! -x crates/target/release/sezs-frost-payroll ]; then
        step "build e2e binaries first" cargo build --locked --release \
          -p sezs-frost-payroll -p sezs-server -p sezs-outpost --manifest-path crates/Cargo.toml || { job_end 1; return; }
      fi
      step "frost ceremony runs (not skipped)" bash -c '
        cd apps/sezs
        out=$(node --test src/frost/admin-set.test.mjs 2>&1) || { echo "$out"; exit 1; }
        printf "%s\n" "$out" | tail -4
        printf "%s\n" "$out" | grep -q "pass 2"
        printf "%s\n" "$out" | grep -q "skipped 0"
      ' || { job_end 1; return; }
      step "e2e mock profile" bash scripts/e2e/run.sh mock || { job_end 1; return; }
      ;;
    e2e-chain)
      if [ "$fast" = "1" ]; then
        step "chain e2e (skipped: --fast)" true
      else
        step "e2e chain profile" env SEZS_E2E_USHER="${SEZS_E2E_USHER:-1}" bash scripts/e2e/run.sh chain || { job_end 1; return; }
      fi
      ;;
  esac
  job_end 0
}

for j in "${jobs[@]}"; do
  say "job: $j"
  run_job "$j"
  if [ "$failures" -gt 0 ] && [ "$keep_going" != "1" ]; then
    break
  fi
done

say "summary"
for r in "${results[@]}"; do
  IFS='|' read -r status name secs <<< "$r"
  if [ "$status" = "ok" ]; then ok "$name" "$secs"; else bad "$name" "$secs"; fi
done
total=$(( $(date +%s) - started_all ))
printf '\ntotal %ss, %d failure(s)\n' "$total" "$failures"
[ "$failures" -eq 0 ]

#!/usr/bin/env bash
# Run every suite against a running e2e env. Usage: env-test.sh <manifest.json>
# Writes <root>/test-report.json. Exit 1 if any suite fails.
set -uo pipefail
m="${1:?manifest}"
repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
j() { python3 -c 'import json,sys; d=json.load(open(sys.argv[1]))
for k in sys.argv[2].split("."): d=d.get(k) if isinstance(d,dict) else None
print(d if d is not None else "")' "$m" "$1"; }
root=$(j root)
results=()
run() { # name cmd...
  local name="$1"; shift
  local logf="$root/logs/test-$name.log" t0 rc
  t0=$(date +%s)
  "$@" >"$logf" 2>&1; rc=$?
  local summary; summary=$(grep -E "^(# |ℹ )(tests|pass|fail|skipped) |test result:" "$logf" | tr '\n' ' ')
  printf '  %-16s %s  (%ss) %s\n' "$name" "$([ $rc = 0 ] && echo PASS || echo FAIL)" "$(( $(date +%s) - t0 ))" "$summary" >&2
  results+=("{\"suite\":\"$name\",\"ok\":$([ $rc = 0 ] && echo true || echo false),\"summary\":\"$summary\",\"log\":\"$logf\"}")
  return $rc
}
fail=0
echo "[e2e-env] tests against $(j urls.backend) / chain $(j chain.chainId)" >&2

# 1. Client-contract journeys (existing suite), pointed at this env.
run user-journeys env -C "$repo/apps/sezs" \
  SEZS_BACKEND="$(j urls.backend)" SEZS_APP="$(j urls.web)" SEZS_EVENT_ID="$(j event.id)" \
  SEZS_E2E_MANIFEST="$m" \
  SEZS_E2E_USHER=1 SEZS_EVENT_CONTRACT="$(j contracts.event)" \
  SEZS_V2_KEYRING_HOME="$(j keyring.home)" SEZS_V2_TERPD="${SEZS_V2_TERPD:-$HOME/abstract/terp-core/build/terpd}" \
  node --test e2e/user-journeys.e2e.mjs || fail=1

# 2. Seeded scenarios are live.
run scenarios env SEZS_E2E_MANIFEST="$m" node --test "$repo/e2e/env/scenarios.e2e.mjs" || fail=1

# 3. Rust: cw-orch Daemon against the env chain + deployed contracts.
run rust-e2e-env env SEZS_E2E_MANIFEST="$m" \
  cargo test --release --manifest-path "$repo/crates/Cargo.toml" -p sezs-orch --test e2e_env -- --nocapture || fail=1

# 4. Bonsai authenticator and usher attestation. Stock runs leave this out.
# When SEZS_E2E_BONSAI=1 a missing binary or a skip is a failure.
if [ "${SEZS_E2E_BONSAI:-0}" = 1 ]; then
  bonsai_bin="$repo/e2e/bonsai/target/release/bonsai-e2e"
  if [ ! -x "$bonsai_bin" ]; then
    echo "bonsai-e2e is not built at $bonsai_bin" >&2
    results+=("{\"suite\":\"bonsai\",\"ok\":false,\"summary\":\"missing binary\",\"log\":\"\"}")
    fail=1
  else
    run bonsai env SEZS_E2E_MANIFEST="$m" \
      "$bonsai_bin" run \
      --manifest "$m" \
      --artifacts "${SEZS_BONSAI_ARTIFACTS:-${SEZS_CONTRACT_ARTIFACTS:-$repo/contracts/artifacts}}" \
      --terpd "${TERPD:-${SEZS_V2_TERPD:-$HOME/abstract/terp-core/build/terpd}}" || fail=1
  fi
fi

# 5. Real circuit consume. Opt-in: the default env skips circuit upload.
#    With SEZS_E2E_CIRCUIT=1 this suite must pass; a missing prover is a failure.
if [ "${SEZS_E2E_CIRCUIT:-0}" = 1 ]; then
  run circuit-scenario env \
    SEZS_E2E_MANIFEST="$m" SEZS_E2E_CIRCUIT=1 \
    SEZS_V2_TERPD="${SEZS_V2_TERPD:-$HOME/abstract/terp-core/build/terpd}" \
    SEZS_CIRCUITS_SRC="${SEZS_CIRCUITS_SRC:-$HOME/abstract/_worktrees/sezs-circuits}" \
    SEZS_CIRCUIT_E2E_BIN="${SEZS_CIRCUIT_E2E_BIN:-}" \
    node "$repo/e2e/env/circuit-scenario.mjs" || fail=1
fi

printf '{"manifest":"%s","ok":%s,"suites":[%s]}\n' "$m" "$([ $fail = 0 ] && echo true || echo false)" \
  "$(IFS=,; echo "${results[*]}")" >"$root/test-report.json"
echo "[e2e-env] report: $root/test-report.json" >&2
exit $fail

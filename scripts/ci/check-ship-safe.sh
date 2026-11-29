#!/usr/bin/env bash
# Assert that the shipped SEZS binaries do not link anything that makes them
# undistributable, knowingly vulnerable, or dependent on a legacy TLS stack.
#
# This is the positive counterpart to deny.toml's crate-scoped exceptions and
# advisory ignores. deny.toml has to tolerate what the *deploy harness*
# (sezs-orch, sezs-circuit-orch) drags in; the shipped binaries must not
# inherit it. Checked crate sets: sezs-server and sezs-frost-payroll.
#
# Usage: scripts/ci/check-ship-safe.sh [--manifest-path crates/Cargo.toml]
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
manifest="$root/crates/Cargo.toml"

while [ $# -gt 0 ]; do
  case "$1" in
    --manifest-path) manifest="$2"; shift 2 ;;
    -h|--help) sed -n '2,12p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

# 1. Licenses that make a binary undistributable.
forbidden_license=(
  '^uid v[0-9].*'                        # GPL-3.0-or-later (cw-orch-daemon)
  '^wasmer v[0-9].*'                     # BUSL-1.1 (zk-cosmwasm)
  '^wasmer-compiler-singlepass v[0-9].*' # BUSL-1.1
)

# 2. Crates whose vulnerable version must never be reachable from a shipped
#    binary, regardless of the advisory ignore list (which is crate-scoped,
#    not version-scoped).
forbidden_version=(
  '^h2 v0\.3\.'                          # RUSTSEC-2026-0258
  '^rustls v0\.21\.'                     # RUSTSEC-2026-0346/-0349
  '^rustls-webpki v0\.101\.'             # RUSTSEC-2026-0098/-0099/-0104/-0382
  '^dotenv v[0-9].*'                     # RUSTSEC-2021-0141 (use dotenvy)
)

# 3. Legacy crates that ARE reachable from sezs-server because an upstream
#    pin drags them in, next to the modern line we actually selected. The old
#    version is accepted only at the exact pin below; newer lines are always
#    accepted. See deny.toml for the reachability argument.
#      tracing-subscriber 0.2.25 <- hash-market -> cosmwasm-crypto
#                                   -> poseidon377 -> ark-groth16
#      crypto-bigint      0.5.5  <- k256/p256 (secp256k1, P-256 verify)
legacy_pinned=(
  '^tracing-subscriber v0\.2\.25$'
  '^crypto-bigint v0\.5\.5$'
  '^curve25519-dalek v4\.1\.3$'
)
legacy_modern=(
  '^tracing-subscriber v0\.([3-9]|[1-9][0-9])\.[0-9]+'
  '^crypto-bigint v(0\.([6-9]|[1-9][0-9])|[1-9])\.'
)

status=0
for pkg in sezs-server sezs-frost-payroll; do
  # Keep only `crate vX.Y.Z`. cargo tree appends markers such as `(*)`,
  # `(proc-macro)`, and a `(git+…)` source; the column count and spacing differ
  # between cargo versions, so take the first two fields instead of trimming
  # the tail.
  graph=$(cargo tree --manifest-path "$manifest" -p "$pkg" -e normal --prefix none 2>/dev/null \
          | sed -E 's/^[^a-zA-Z0-9]+//' \
          | awk 'NF >= 2 { print $1 " " $2 }' | sort -u)
  if [ -z "$graph" ]; then
    echo "FAIL: could not resolve the dependency graph for $pkg" >&2
    status=1
    continue
  fi

  for pat in "${forbidden_license[@]}"; do
    hits=$(printf '%s\n' "$graph" | grep -E "$pat" || true)
    if [ -n "$hits" ]; then
      echo "FAIL: $pkg links a non-distributable crate:" >&2
      printf '  %s\n' "$hits" >&2
      status=1
    fi
  done

  for pat in "${forbidden_version[@]}"; do
    hits=$(printf '%s\n' "$graph" | grep -E "$pat" || true)
    if [ -n "$hits" ]; then
      echo "FAIL: $pkg links a knowingly vulnerable crate:" >&2
      printf '  %s\n' "$hits" >&2
      status=1
    fi
  done

  # Legacy crates that are reachable today must be an accepted pin, so a
  # silent version move cannot slip through with an ignore entry.
  for crate in tracing-subscriber crypto-bigint curve25519-dalek; do
    while IFS= read -r line; do
      [ -z "$line" ] && continue
      ok=0
      for pat in "${legacy_pinned[@]}" "${legacy_modern[@]}"; do
        if printf '%s\n' "$line" | grep -qE "$pat"; then ok=1; fi
      done
      if [ "$ok" -eq 0 ]; then
        echo "FAIL: $pkg links an unreviewed $crate version:" >&2
        printf '  %s\n' "$line" >&2
        echo "  update scripts/ci/check-ship-safe.sh and deny.toml together" >&2
        status=1
      fi
    done < <(printf '%s\n' "$graph" | grep -E "^${crate} v" || true)
  done
done

if [ "$status" -eq 0 ]; then
  echo "ship-safe: sezs-server and sezs-frost-payroll link only reviewed crates"
fi
exit "$status"

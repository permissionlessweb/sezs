#!/usr/bin/env bash
# Report whether this machine can run each e2e profile.
#
#   scripts/e2e/preflight.sh                      # human table, exit 0
#   scripts/e2e/preflight.sh --profile chain      # exit 1 if chain deps are missing
#   scripts/e2e/preflight.sh --profile full --json
#
# Profiles
#   mock   - node + cargo + the frost payroll helper. No chains, no Docker.
#   chain  - mock + a single-node terpd (contract tests, ticket v2 flows).
#   full   - chain + zakurad/lightwalletd + penumbra (pd/pcli) + hermes + ict-ci.
#
# Pins for the external binaries live in deploy/BINARIES.toml. Nothing here
# downloads anything; see scripts/e2e/fetch-ict-ci.sh for the one prebuilt.
set -uo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
profile="mock"
json=0

while [ $# -gt 0 ]; do
  case "$1" in
    --profile) profile="${2:-}"; shift 2 ;;
    --json) json=1; shift ;;
    -h|--help) sed -n '2,18p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

bins="${SEZS_BINS:-$HOME/.ict-rs/bins}"
ict_ci_dir="${ICT_CI_BIN_DIR:-}"

have_cmd() { command -v "$1" >/dev/null 2>&1; }
have_file() { [ -n "${1:-}" ] && [ -x "$1" ]; }

probe() { # name required_for(profile:mock|chain|full) check...
  local name="$1" min="$2"; shift 2
  if "$@" >/dev/null 2>&1; then
    printf 'ok\t%s\t%s\n' "$name" "$min"
  else
    printf 'missing\t%s\t%s\n' "$name" "$min"
  fi
}

rows=""
add_row() { rows+="$1"$'\n'; }

add_row "$(probe node mock have_cmd node)"
add_row "$(probe cargo mock have_cmd cargo)"
add_row "$(probe python3 mock have_cmd python3)"
add_row "$(probe docker chain have_cmd docker)"
add_row "$(probe terpd chain have_file "${SEZS_V2_TERPD:-${TERPD:-$bins/terpd}}")"
add_row "$(probe frost-payroll mock have_file "$root/crates/target/release/sezs-frost-payroll")"
add_row "$(probe ict-ci full have_file "$ict_ci_dir/ict-ci")"
add_row "$(probe zakurad full have_file "${ZAKURAD_BIN:-$bins/zakurad}")"
add_row "$(probe lightwalletd full have_file "${LIGHTWALLETD_BIN:-$bins/lightwalletd}")"
add_row "$(probe pd full have_file "${PD_BIN:-$bins/pd}")"
add_row "$(probe pcli full have_file "${PCLI_BIN:-$bins/pcli}")"
add_row "$(probe cometbft full have_file "${COMETBFT_BIN:-$bins/cometbft}")"
add_row "$(probe hermes full have_file "${HERMES_BIN:-$bins/hermes}")"

# Optional: contract wasm artifacts consumed by sezs-orch.
for var in SEZS_CONTRACT_ARTIFACTS SEZS_CW_AVE_ARTIFACTS CW_AVE_ROOT \
           SEZS_DAO_ARTIFACTS DAO_CONTRACTS_ROOT SEZS_TERP_RS_ARTIFACTS TERP_RS_ROOT; do
  val="${!var:-}"
  if [ -n "$val" ]; then
    add_row "$(probe "$var" chain have_file "$val")"
  fi
done

# Docker may be installed but not running; that is what usually bites.
if have_cmd docker; then
  if command -v timeout >/dev/null 2>&1; then
    docker_ok() { timeout 10 docker info >/dev/null 2>&1; }
  else
    docker_ok() { docker info >/dev/null 2>&1; }
  fi
  if docker_ok; then
    add_row "$(printf 'ok\tdocker-daemon\tchain')"
  else
    add_row "$(printf 'missing\tdocker-daemon\tchain')"
  fi
fi

rank() { case "$1" in mock) echo 0 ;; chain) echo 1 ;; full) echo 2 ;; *) echo 9 ;; esac; }
want=$(rank "$profile")

missing_required=0
table=""
while IFS=$'\t' read -r state name min; do
  [ -z "${name:-}" ] && continue
  case "$(rank "$min")" in
    ''|9) continue ;;
  esac
  if [ "$want" -ge "$(rank "$min")" ] && [ "$state" = "missing" ]; then
    missing_required=$((missing_required + 1))
    mark="REQUIRED"
  elif [ "$state" = "missing" ]; then
    mark="optional"
  else
    mark=""
  fi
  table+=$(printf '%-8s %-32s %-9s %s\n' "$state" "$name" "$min" "$mark")$'\n'
done <<< "$rows"

if [ "$json" -eq 1 ]; then
  printf '%s' "$rows" | awk -F'\t' 'NF==3{printf "%s{\"state\":\"%s\",\"name\":\"%s\",\"min_profile\":\"%s\"}", (n++?",":""), $1,$2,$3}
    END{printf "\n"}' | sed 's/^/{"profile":"'"$profile"'","checks":[/; s/$/]}/'
else
  echo "e2e preflight (profile: $profile)"
  printf '%s' "$table"
fi

if [ "$missing_required" -gt 0 ]; then
  [ "$json" -eq 0 ] && echo "=> $missing_required required dependency/dependencies missing for profile '$profile'"
  exit 1
fi
[ "$json" -eq 0 ] && echo "=> profile '$profile' is runnable"
exit 0

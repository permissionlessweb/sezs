#!/usr/bin/env bash
# Print `export ...` lines for the wasm/circuit artifacts `upgrade-v2.mjs`
# needs to instantiate an event contract.
#
#   eval "$(scripts/e2e/lab-assets.sh)"
#
# Without these, `sezs_session_env.sh up` still starts terpd and the backends
# but leaves terp-boot.json contract="" and every role-gated door flow is
# refused. Resolution searches, in order:
#   $SEZS_E2E_ASSETS, this repo, a sibling sezs-app checkout, terp-core cw-ave.
#
# Never downloads. Prints only what it found.
set -uo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
search="${SEZS_E2E_CHECKOUTS:-$HOME/abstract}"
assets="${SEZS_E2E_ASSETS:-}"

find_first() { # name extra-search-dirs...
  local name="$1"; shift
  local d
  for d in "$@"; do
    [ -z "$d" ] && continue
    [ -f "$d" ] && { printf '%s\n' "$d"; return 0; }
  done
  return 1
}

manifold=$(find_first manifold \
  "${SEZS_MANIFOLD_WASM:-}" \
  "$root/contracts/cw-ave/artifacts/cw_event_manifold.wasm" \
  "$assets/cw_event_manifold.wasm" \
  "$search/sezs-app/contracts/cw-ave/artifacts/cw_event_manifold.wasm" \
  "${TERP_CORE_ROOT:-}/crates/cw-ave/artifacts/cw_event_manifold.wasm" \
  "$search/terp-core/crates/cw-ave/artifacts/cw_event_manifold.wasm" || true)

cw420=$(find_first cw420 \
  "${SEZS_CW420_WASM:-}" \
  "$root/contracts/cw-ave/artifacts/cw420.wasm" \
  "$assets/cw420.wasm" \
  "$search/sezs-app/contracts/cw-ave/artifacts/cw420.wasm" \
  "${TERP_CORE_ROOT:-}/crates/cw-ave/artifacts/cw420.wasm" \
  "$search/terp-core/crates/cw-ave/artifacts/cw420.wasm" || true)

params=$(find_first params \
  "${SEZS_CONSUME_PARAMS:-}" \
  "$root/circuits/sezs-ticket-v2/artifacts/sezs_consume_v2.params" \
  "$assets/sezs_consume_v2.params" \
  "$search/sezs-app/circuits/sezs-ticket-v2/artifacts/sezs_consume_v2.params" || true)

vkbody=$(find_first vkbody \
  "${SEZS_CONSUME_VKBODY:-}" \
  "$root/circuits/sezs-ticket-v2/artifacts/sezs_consume_v2.vkbody" \
  "$assets/sezs_consume_v2.vkbody" \
  "$search/sezs-app/circuits/sezs-ticket-v2/artifacts/sezs_consume_v2.vkbody" || true)

[ -n "$manifold" ] && printf 'export SEZS_MANIFOLD_WASM=%s\n' "$manifold"
[ -n "$cw420" ] && printf 'export SEZS_CW420_WASM=%s\n' "$cw420"
[ -n "$params" ] && printf 'export SEZS_CONSUME_PARAMS=%s\n' "$params"
[ -n "$vkbody" ] && printf 'export SEZS_CONSUME_VKBODY=%s\n' "$vkbody"

if [ -z "$manifold" ] || [ -z "$params" ] || [ -z "$vkbody" ]; then
  {
    echo "lab-assets: incomplete (event contract cannot be instantiated)"
    [ -z "$manifold" ] && echo "  missing cw_event_manifold.wasm  (just optimize)"
    [ -z "$cw420" ] && echo "  missing cw420.wasm               (terp-core cw-ave)"
    [ -z "$params" ] && echo "  missing sezs_consume_v2.params   (just circuits)"
    [ -z "$vkbody" ] && echo "  missing sezs_consume_v2.vkbody   (just circuits)"
  } >&2
  exit 1
fi
exit 0

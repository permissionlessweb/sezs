#!/usr/bin/env bash
# Locate (or assemble) the cw-ave root that localterp needs.
#
# apps/sezs/dev/localterp/start.sh requires SEZS_CONTRACTS_CW_AVE to be a
# directory containing:
#   contracts/cw-event-manifold   (this repo)
#   contracts/cw420               (terp-core/crates/cw-ave)
#
# Nothing in this repo vendors either one, so a clean clone cannot start a
# chain. This script prints an export line for that root:
#
#   eval "$(scripts/e2e/assemble-cw-ave.sh)"
#
# Resolution order:
#   1. $SEZS_CONTRACTS_CW_AVE if it already has both directories
#   2. $CW_AVE_ROOT / $TERP_RS_ROOT / $TERP_CORE_ROOT/crates/cw-ave
#   3. a sibling checkout search under $SEZS_E2E_CHECKOUTS (default ~/abstract)
#   4. assemble a temp root of symlinks from (1)/(2) + this repo
#
# Exit 1 when cw420 cannot be found; cw-event-manifold is always ours.
set -uo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
ave_root="${SEZS_E2E_AVE_ROOT:-${TMPDIR:-/tmp}/sezs-e2e-cw-ave}"
search_root="${SEZS_E2E_CHECKOUTS:-$HOME/abstract}"
manifold="$root/contracts/cw-event-manifold"

has_both() { [ -d "$1/contracts/cw-event-manifold" ] && [ -d "$1/contracts/cw420" ]; }

if [ -n "${SEZS_CONTRACTS_CW_AVE:-}" ] && has_both "$SEZS_CONTRACTS_CW_AVE"; then
  printf 'export SEZS_CONTRACTS_CW_AVE=%s\n' "$SEZS_CONTRACTS_CW_AVE"
  exit 0
fi

cw420=""
for candidate in "${CW_AVE_ROOT:-}" "${TERP_RS_ROOT:-}" "${TERP_CORE_ROOT:+$TERP_CORE_ROOT/crates/cw-ave}"; do
  [ -z "$candidate" ] && continue
  if [ -d "$candidate/contracts/cw420" ]; then cw420="$candidate/contracts/cw420"; break; fi
done

if [ -z "$cw420" ] && [ -d "$search_root" ]; then
  found=$(find "$search_root" -maxdepth 5 \( -name sezs-app -o -name node_modules \) -prune -o -type d -path "*/contracts/cw420" -print 2>/dev/null | head -1)
  [ -n "$found" ] && cw420="$found"
fi

if [ -z "$cw420" ]; then
  cat >&2 <<EOF
ERROR: no cw-ave checkout with contracts/cw420 found.
  Set CW_AVE_ROOT (or SEZS_CONTRACTS_CW_AVE) to a terp-core/crates/cw-ave tree.
  The local chain cannot instantiate an event contract without it.
EOF
  exit 1
fi

mkdir -p "$ave_root/contracts"
ln -sfn "$manifold" "$ave_root/contracts/cw-event-manifold"
ln -sfn "$cw420" "$ave_root/contracts/cw420"

if ! has_both "$ave_root"; then
  echo "ERROR: failed to assemble $ave_root" >&2
  exit 1
fi

printf 'export SEZS_CONTRACTS_CW_AVE=%s\n' "$ave_root"
printf 'export SEZS_E2E_CW420=%s\n' "$cw420"

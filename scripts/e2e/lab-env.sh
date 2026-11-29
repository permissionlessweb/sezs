#!/usr/bin/env bash
# Print `export ...` lines for the lab chain binaries the session env needs.
#
#   eval "$(scripts/e2e/lab-env.sh --terp-only)"   # chain profile
#   eval "$(scripts/e2e/lab-env.sh)"               # full profile
#
# Resolves:
#   SEZS_V2_TERPD            terpd (terp-core build, PATH, or ~/.ict-rs/bins)
#   SEZS_CONTRACTS_CW_AVE    via assemble-cw-ave.sh
#   SEZS_SKIP_OPTIONAL_CHAINS=1 when --terp-only
#
# Never downloads anything. Prints nothing it could not resolve; the caller's
# preflight decides whether that is fatal.
set -uo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
terp_only=0
for arg in "$@"; do
  case "$arg" in
    --terp-only) terp_only=1 ;;
    -h|--help) sed -n '2,14p' "$0"; exit 0 ;;
  esac
done

if [ "$terp_only" = "1" ]; then
  echo "export SEZS_SKIP_OPTIONAL_CHAINS=1"
fi

# 1. terpd
if [ -n "${SEZS_V2_TERPD:-}" ] && [ -x "${SEZS_V2_TERPD}" ]; then
  printf 'export SEZS_V2_TERPD=%s\n' "$SEZS_V2_TERPD"
elif [ -n "${TERPD:-}" ] && [ -x "${TERPD}" ] && command -v "$TERPD" >/dev/null 2>&1; then
  printf 'export TERPD=%s\n' "$TERPD"
else
  terpd=""
  for candidate in \
      "${SEZS_BINS:-$HOME/.ict-rs/bins}/terpd" \
      "${TERP_CORE_ROOT:-}/build/terpd" \
      "$HOME/abstract/terp-core/build/terpd" \
      "$HOME/abstract/terp-core/build/stage-v65/terpd"; do
    if [ -n "$candidate" ] && [ -x "$candidate" ]; then terpd="$candidate"; break; fi
  done
  if [ -z "$terpd" ] && command -v terpd >/dev/null 2>&1; then
    terpd=$(command -v terpd)
  fi
  [ -n "$terpd" ] && printf 'export SEZS_V2_TERPD=%s\n' "$terpd"
fi

# 2. cw-ave root (best effort; chain can start without it but cannot
#    instantiate an event contract).
if [ -z "${SEZS_CONTRACTS_CW_AVE:-}" ]; then
  if ave=$(bash "$root/scripts/e2e/assemble-cw-ave.sh" 2>/dev/null); then
    printf '%s\n' "$ave"
  fi
fi

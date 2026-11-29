#!/usr/bin/env bash
# Run the SEZS e2e suite for a profile, skipping (not failing) everything the
# machine cannot support. Set SEZS_E2E_STRICT=1 (or pass --strict) to turn
# skips into failures, which is what CI does on a provisioned chain runner.
#
#   scripts/e2e/run.sh mock     # clean-clone safe: no chains, no Docker
#   scripts/e2e/run.sh chain    # single-node terpd session (contract + ticket v2)
#   scripts/e2e/run.sh full     # chain + zcash + penumbra + hermes
#
# Teardown is trap-based: a session this run started is stopped on exit, a
# session that was already up is left alone (the session env script reuses it).
#
# Artifacts: e2e-artifacts/report.json plus per-file logs.
set -uo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
app="$root/apps/sezs"
profile="${1:-mock}"
shift || true
strict="${SEZS_E2E_STRICT:-0}"
for arg in "$@"; do
  case "$arg" in
    --strict) strict=1 ;;
    *) echo "unknown argument: $arg" >&2; exit 2 ;;
  esac
done

case "$profile" in
  mock|chain|full) ;;
  *) echo "usage: $0 <mock|chain|full> [--strict]" >&2; exit 2 ;;
esac

art="$root/e2e-artifacts"
mkdir -p "$art"
report="$art/report.json"

log() { printf '[e2e] %s\n' "$*"; }

declare -a results=()
fail=0
skip=0
passed=0

record() { # status file reason
  results+=("{\"file\":\"$2\",\"status\":\"$1\",\"reason\":\"${3:-}\"}")
  case "$1" in
    pass) passed=$((passed + 1)); printf '  PASS  %s\n' "$2" ;;
    fail) fail=$((fail + 1)); printf '  FAIL  %s  (%s)\n' "$2" "${3:-}" ;;
    skip) skip=$((skip + 1)); printf '  SKIP  %s  (%s)\n' "$2" "${3:-}" ;;
  esac
}

http_up() { curl -sf --max-time 2 "$1" >/dev/null 2>&1; }
tcp_up() {
  python3 - "$1" "$2" <<'PY' >/dev/null 2>&1
import socket, sys
s = socket.socket(); s.settimeout(0.4)
try:
    s.connect((sys.argv[1], int(sys.argv[2]))); sys.exit(0)
except Exception:
    sys.exit(1)
PY
}

SEZS_APP="${SEZS_APP:-http://127.0.0.1:3051}"
SEZS_NEXT_PORT="${SEZS_NEXT_PORT:-3051}"
SEZS_SERVER_PORT="${SEZS_BIND:-3058}"
SEZS_SERVER_PORT="${SEZS_SERVER_PORT##*:}"
SEZS_OUTPOST_PORT="${SEZS_OUTPOST_PORT:-3061}"
SEZS_RELAY_PORT="${SEZS_RELAY_PORT:-3053}"
TERP_RPC_PORT="${SEZS_RPC_PORT:-26657}"
TERP_LCD_PORT="${SEZS_LCD_PORT:-1317}"
export SEZS_APP

cap_app() { http_up "$SEZS_APP/" ; }
cap_chain() { tcp_up 127.0.0.1 "$TERP_RPC_PORT"; }
cap_lcd() { http_up "http://127.0.0.1:$TERP_LCD_PORT/cosmos/base/tendermint/v1beta1/node_info"; }
cap_server() { http_up "http://127.0.0.1:$SEZS_SERVER_PORT/sezs/session/health"; }
cap_outpost() { http_up "http://127.0.0.1:$SEZS_OUTPOST_PORT/health"; }
cap_minirelay() { http_up "http://127.0.0.1:$SEZS_RELAY_PORT/health"; }
cap_session() { [ -f "${SEZS_SESSION_ROOT:-/tmp/sezs-session/current}/session.json" ] || [ -f /tmp/sezs-session/current/session.json ]; }
cap_chrome() {
  local c="${SEZS_CHROME:-}"
  if [ -n "$c" ] && [ -x "$c" ]; then return 0; fi
  command -v chromium >/dev/null 2>&1 || command -v google-chrome >/dev/null 2>&1
}

cap_ok() { "cap_$1"; }

# file -> comma separated capabilities. Keep in sync with the imports in each
# e2e file; a wrong entry shows up as a skip, never as a silent pass.
capability_table() {
  cat <<'TABLE'
local-env.e2e.mjs|
ticket-proof.e2e.mjs|
admin-gate.e2e.mjs|app
guest-flow.e2e.mjs|app,chrome
minirelay-zirc.e2e.mjs|
ticket-consume-v3.e2e.mjs|app,lcd,server,session
ticket-v2-chain.e2e.mjs|app,chain
ticket-v2-flow.e2e.mjs|chain,app
usher-ble-device.e2e.mjs|app,lcd,server,outpost,session
TABLE
}

run_one() { # file
  local file="$1" needs="$2" miss="" cap log_file
  if [ -n "$needs" ]; then
    IFS=',' read -ra caps <<< "$needs"
    for cap in "${caps[@]}"; do
      cap_ok "$cap" || miss+="$cap "
    done
  fi
  if [ -n "$miss" ]; then
    if [ "$strict" = "1" ]; then
      record fail "$file" "missing capabilities: ${miss% }"
    else
      record skip "$file" "missing capabilities: ${miss% }"
    fi
    return
  fi
  log_file="$art/${file%.mjs}.log"
  if ( cd "$app" && node --test "e2e/$file" ) >"$log_file" 2>&1; then
    record pass "$file"
  else
    record fail "$file" "see $log_file"
  fi
}

started_session=0
cleanup() {
  if [ "$started_session" = "1" ] && [ "${SEZS_E2E_KEEP_SESSION:-0}" != "1" ]; then
    log "tearing down the session this run started"
    SEZS_SESSION_FORCE_DOWN=1 SEZS_APP="$app" \
      bash "$root/scripts/env/sezs_session_env.sh" down >/dev/null 2>&1 || true
  fi
}
trap cleanup EXIT INT TERM

if [ "$profile" != "mock" ]; then
  if cap_session && cap_chain; then
    log "reusing the session already up on 127.0.0.1"
  else
    log "starting a loopback session (profile: $profile)"
    started_session=1
    SEZS_APP="$app" bash "$root/scripts/env/sezs_session_env.sh" up || \
      log "session came up incomplete; per-file capability checks decide what runs"
    SEZS_APP="$app" bash "$root/scripts/env/sezs_session_env.sh" health || true
  fi
  if [ "$profile" = "full" ]; then
    SEZS_APP="$app" bash "$root/scripts/env/sezs_session_env.sh" seed || true
  fi
fi

log "running profile: $profile (strict=$strict)"
while IFS='|' read -r file needs; do
  [ -z "$file" ] && continue
  [ -f "$app/e2e/$file" ] || { record skip "$file" "file not found"; continue; }
  run_one "$file" "$needs"
done <<< "$(capability_table)"

printf '{"profile":"%s","strict":%s,"passed":%d,"failed":%d,"skipped":%d,"files":[%s]}\n' \
  "$profile" "$([ "$strict" = 1 ] && echo true || echo false)" \
  "$passed" "$fail" "$skip" "$(IFS=,; echo "${results[*]}")" >"$report"

log "passed=$passed failed=$fail skipped=$skip  report=$report"
if [ "$fail" -gt 0 ]; then exit 1; fi
if [ "$strict" = "1" ] && [ "$skip" -gt 0 ]; then
  log "strict mode: $skip skipped file(s)"
  exit 1
fi
exit 0

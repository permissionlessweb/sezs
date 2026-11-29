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
export SEZS_BACKEND="http://127.0.0.1:$SEZS_SERVER_PORT"

cap_app() { http_up "$SEZS_APP/" ; }
cap_chain() { tcp_up 127.0.0.1 "$TERP_RPC_PORT"; }
cap_lcd() { http_up "http://127.0.0.1:$TERP_LCD_PORT/cosmos/base/tendermint/v1beta1/node_info"; }
cap_server() { http_up "http://127.0.0.1:$SEZS_SERVER_PORT/sezs/session/health"; }
cap_outpost() { http_up "http://127.0.0.1:$SEZS_OUTPOST_PORT/health"; }
cap_minirelay() { http_up "http://127.0.0.1:$SEZS_RELAY_PORT/health"; }
cap_session() { [ -f "${SEZS_SESSION_ROOT:-/tmp/sezs-session/current}/session.json" ] || [ -f /tmp/sezs-session/current/session.json ]; }
# A session that actually instantiated an event contract; role-gated door
# flows need the on-chain groups, not just a listening server.
cap_contract() {
  local boot="${SEZS_SESSION_ROOT:-/tmp/sezs-session/current}/terp-boot.json"
  [ -f "$boot" ] || boot=/tmp/sezs-session/current/terp-boot.json
  [ -f "$boot" ] || return 1
  python3 -c 'import json,sys; print(bool(json.load(open(sys.argv[1])).get("contract")))' "$boot" 2>/dev/null | grep -q True
}
cap_chrome() {
  local c="${SEZS_CHROME:-}"
  if [ -n "$c" ] && [ -x "$c" ]; then return 0; fi
  command -v chromium >/dev/null 2>&1 || command -v google-chrome >/dev/null 2>&1
}
# Legacy files that only speak to the removed Node splash (/__splash/*, 3051
# proxying, 3052 session). They are never "available" until rewritten; the
# report says so instead of failing a flow nobody can run.
cap_splash() { return 1; }

cap_ok() { "cap_$1"; }

# file -> comma separated capabilities. Keep in sync with the imports in each
# e2e file; a wrong entry shows up as a skip, never as a silent pass.
capability_table() {
  cat <<'TABLE'
local-env.e2e.mjs|
ticket-proof.e2e.mjs|
user-journeys.e2e.mjs|server
admin-gate.e2e.mjs|splash
guest-flow.e2e.mjs|splash
minirelay-zirc.e2e.mjs|
ticket-consume-v3.e2e.mjs|splash
ticket-v2-chain.e2e.mjs|splash
ticket-v2-flow.e2e.mjs|splash
usher-ble-device.e2e.mjs|splash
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

load_session_env() {
  local js="${SEZS_SESSION_ROOT:-/tmp/sezs-session/current}/session.json"
  [ -f "$js" ] || js="/tmp/sezs-session/current/session.json"
  [ -f "$js" ] || return 1
  local root_dir
  root_dir=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("root",""))' "$js" 2>/dev/null || true)
  [ -n "$root_dir" ] || return 1
  export SEZS_SESSION_ROOT="$root_dir"
  export SEZS_LOCALTERP_HOME="${SEZS_LOCALTERP_HOME:-$root_dir/terp}"
  export SEZS_V2_KEYRING_HOME="${SEZS_V2_KEYRING_HOME:-$root_dir/terp}"
  eval "$(python3 - "$js" <<'PY'
import json, shlex, sys
d = json.load(open(sys.argv[1]))
terp = d.get("terp") or {}
def ex(k, v):
    if v:
        print(f"export {k}={shlex.quote(str(v))}")
ex("SEZS_V2_NODE", terp.get("rpc"))
ex("SEZS_LCD", terp.get("lcd"))
ex("SEZS_V2_CHAIN_ID", terp.get("chain_id"))
PY
)"
  if [ -f "$root_dir/terp-boot.json" ]; then
    eval "$(python3 - "$root_dir/terp-boot.json" <<'PY'
import json, shlex, sys
d = json.load(open(sys.argv[1]))
for k, v in (("SEZS_V2_ROOT_CONTRACT", d.get("contract")),
             ("SEZS_EVENT_CONTRACT", d.get("contract")),
             ("SEZS_COORD_GROUP", d.get("coordinators")),
             ("SEZS_USHER_GROUP", d.get("ushers"))):
    if v:
        print(f"export {k}={shlex.quote(str(v))}")
PY
)"
  fi
  return 0
}

started_session=0
started_server=0
cleanup() {
  if [ "$started_server" = "1" ]; then
    log "stopping the standalone sezs-server this run started"
    kill "$started_server_pid" 2>/dev/null || true
  fi
  if [ "$started_session" = "1" ] && [ "${SEZS_E2E_KEEP_SESSION:-0}" != "1" ]; then
    log "tearing down the session this run started"
    SEZS_SESSION_FORCE_DOWN=1 SEZS_APP="$app" \
      bash "$root/scripts/env/sezs_session_env.sh" down >/dev/null 2>&1 || true
  fi
}
trap cleanup EXIT INT TERM

# Mock profile: the user-journey suite only needs the backend, so start the
# already-built binary (never compile in the runner) when 3058 is free.
if [ "$profile" = "mock" ] && ! cap_server; then
  server_bin="${SEZS_SERVER_BIN:-$root/crates/target/release/sezs-server}"
  if [ -x "$server_bin" ]; then
    state_dir="${SEZS_STATE_DIR:-${TMPDIR:-/tmp}/sezs-e2e-state-$$}"
    mkdir -p "$state_dir"
    log "starting sezs-server on 127.0.0.1:$SEZS_SERVER_PORT (state: $state_dir)"
    # Email auth is off unless asked; the journey suite drives the dev file
    # sink, which is how SEZS-0012 sign-in is exercised without SMTP.
    export SEZS_EMAIL_ENABLE=1
    export SEZS_E2E_EMAIL_OUTBOX="$state_dir/email-outbox"
    SEZS_BIND="$SEZS_SERVER_PORT" SEZS_SESSION_HOST=127.0.0.1 SEZS_STATE_DIR="$state_dir" \
      SEZS_EMAIL_ENABLE=1 "$server_bin" >"$art/sezs-server.log" 2>&1 &
    started_server=1
    started_server_pid=$!
    for _ in $(seq 1 50); do
      cap_server && break
      sleep 0.2
    done
    if ! cap_server; then
      log "sezs-server did not become healthy; see $art/sezs-server.log"
    fi
  else
    log "no sezs-server binary at $server_bin; the server-gated journeys will skip"
  fi
fi

if [ "$profile" != "mock" ]; then
  if [ -z "${SEZS_CONTRACTS_CW_AVE:-}" ] || { [ -z "${SEZS_V2_TERPD:-}" ] && [ -z "${TERPD:-}" ]; }; then
    log "resolving lab binaries (terpd, cw-ave root)"
    if [ "$profile" = "chain" ]; then
      eval "$(bash "$root/scripts/e2e/lab-env.sh" --terp-only)"
    else
      eval "$(bash "$root/scripts/e2e/lab-env.sh")"
    fi
  fi
  # wasm + circuit artifacts: without them upgrade-v2 cannot instantiate an
  # event contract, terp-boot.json stays contract="" and every role-gated
  # door flow is refused. Announce the gap instead of hiding it.
  if [ -z "${SEZS_MANIFOLD_WASM:-}" ] || [ -z "${SEZS_CONSUME_PARAMS:-}" ]; then
    assets_out=$(bash "$root/scripts/e2e/lab-assets.sh" 2>/dev/null) || true
    [ -n "$assets_out" ] && eval "$assets_out"
  fi
  if [ -z "${SEZS_MANIFOLD_WASM:-}" ] || [ -z "${SEZS_CONSUME_PARAMS:-}" ] || [ -z "${SEZS_CONSUME_VKBODY:-}" ]; then
    log "lab artifacts incomplete: the event contract will not be instantiated (run 'just optimize' + 'just circuits')"
    export SEZS_E2E_NO_CONTRACT=1
  fi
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
  # Session login reads roles from the LCD, so wait for it instead of racing
  # the spawner's backend-only health gate.
  for _ in $(seq 1 60); do
    cap_lcd && break
    sleep 0.5
  done
  cap_lcd || log "terp LCD (:${TERP_LCD_PORT}) did not answer; role-gated flows will skip"
  if load_session_env; then
    log "session env loaded (root=$SEZS_SESSION_ROOT, node=${SEZS_V2_NODE:-?})"
  else
    log "no session.json; chain-gated flows will rely on defaults"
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

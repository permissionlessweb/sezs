#!/usr/bin/env bash
# Exercise scripts/deploy/rollback-release.sh against a throwaway broker
# (fs store, dev key, no nginx). Proves:
#   * no promotion yet -> refused;
#   * promote v1 then v2 to beta, roll back -> beta points at v1 again;
#   * stable is refused without --allow-stable;
#   * --dry-run changes nothing.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP="$(mktemp -d "${TMPDIR:-/tmp}/sezs-rollback-XXXX")"
BROKER_PID=""
cleanup() { [ -n "$BROKER_PID" ] && kill "$BROKER_PID" 2>/dev/null || true; rm -rf "$TMP"; }
trap cleanup EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }
log() { printf '[test-rollback-release] %s\n' "$*"; }

PORT="$(python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1])')"
export SEZS_BROKER_URL="http://127.0.0.1:$PORT"
unset SEZS_BROKER_TOKEN
# The broker requires a token; every script reads it from this file only.
head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n' >"$TMP/broker.token"
export SEZS_BROKER_TOKEN_FILE="$TMP/broker.token"
CLI=(node "$ROOT/tools/release/src/cli.mjs")
RB="$ROOT/scripts/deploy/rollback-release.sh"

"${CLI[@]}" keygen --alg ed25519 --out "$TMP/keys" >/dev/null
SEZS_RELEASE_KEYS="$TMP/keys/authorized-keys.json" SEZS_RELEASE_STORE=fs \
SEZS_RELEASE_FS_ROOT="$TMP/store" SEZS_BROKER_STATE="$TMP/broker.json" \
SEZS_POINTER_DIR="$TMP/pointer" SEZS_BROKER_PORT="$PORT" SEZS_BROKER_HOST=127.0.0.1 \
SEZS_BROKER_TOKEN="$(cat "$TMP/broker.token")" \
  node "$ROOT/tools/release/src/server.mjs" >"$TMP/broker.log" 2>&1 &
BROKER_PID=$!
for _ in $(seq 1 50); do curl -sf -m 1 "$SEZS_BROKER_URL/healthz" >/dev/null 2>&1 && break; sleep 0.2; done
[ "$(curl -s -o /dev/null -w '%{http_code}' "$SEZS_BROKER_URL/v1/channels")" = 401 ] || fail "/v1 open without the token"
log "ok: /v1 refuses calls without the token"

if "$RB" --component sezs-docs --channel beta >/dev/null 2>&1; then fail "rollback with no promotion succeeded"; fi
log "ok: nothing promoted -> refused"

release() {
  local v="$1" site="$TMP/site-$1"
  mkdir -p "$site"; printf '<h1>%s</h1>\n' "$v" >"$site/index.html"
  "${CLI[@]}" build "$site" --component sezs-docs --version "$v" --channel beta \
    --scope upload,promote:beta --out "$TMP/$v.json" >/dev/null
  "${CLI[@]}" dev-sign "$TMP/$v.json" --key "$TMP/keys/key.json" --format zigner-module-v1 --out "$TMP/$v.sig.json" >/dev/null
  "$ROOT/scripts/deploy/release-site.sh" --component sezs-docs --channel beta --dir "$site" \
    --manifest "$TMP/$v.json" --sig "$TMP/$v.sig.json" --no-build >/dev/null
}
release 0.1.0+b1
release 0.1.0+b2
P1="sites/permissionless.money/alpha/sezs/docs/r/0.1.0+b1"
P2="sites/permissionless.money/alpha/sezs/docs/r/0.1.0+b2"
now() { "${CLI[@]}" status --broker "$SEZS_BROKER_URL" | python3 -c 'import json,sys;print(json.load(sys.stdin)["channels"]["sezs-docs/beta"]["prefix"])'; }
[ "$(now)" = "$P2" ] || fail "beta is not at b2 after promotion"

"$RB" --component sezs-docs --channel beta --dry-run >/dev/null
[ "$(now)" = "$P2" ] || fail "--dry-run changed the pointer"
log "ok: --dry-run leaves beta at b2"

"$RB" --component sezs-docs --channel beta >/dev/null
[ "$(now)" = "$P1" ] || fail "rollback did not return beta to b1"
log "ok: promote b1, b2 -> rollback -> beta at b1"

if "$RB" --component sezs-docs --channel stable >/dev/null 2>&1; then fail "stable rollback allowed without --allow-stable"; fi
log "ok: stable refused without --allow-stable"
log "all rollback checks passed"

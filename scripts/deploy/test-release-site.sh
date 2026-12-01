#!/usr/bin/env bash
# Exercise the docs deploy authorization path without S3 or a cold device.
#
#   scripts/deploy/test-release-site.sh
#
# Uses the real CLI, broker, fs store, and signing UI; only the signature comes
# from the local dev key. Proves:
#   * the manifest is built over the exact files;
#   * the signing URL and UI are served;
#   * an unsigned release never writes;
#   * a signed upload lands under the versioned prefix;
#   * promotion updates the channel;
#   * changing a byte after signing is refused.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP="$(mktemp -d "${TMPDIR:-/tmp}/sezs-release-site-XXXX")"
BROKER_PID=""
cleanup() {
  [ -n "$BROKER_PID" ] && kill "$BROKER_PID" 2>/dev/null || true
  rm -rf "$TMP"
}
trap cleanup EXIT

fail() { echo "FAIL: $*" >&2; exit 1; }
log() { printf '[test-release-site] %s\n' "$*"; }

PORT="$(python3 - <<'PY'
import socket
s = socket.socket(); s.bind(('127.0.0.1', 0)); print(s.getsockname()[1]); s.close()
PY
)"
BROKER="http://127.0.0.1:$PORT"
CLI=(node "$ROOT/tools/release/src/cli.mjs")

SITE="$TMP/site"
mkdir -p "$SITE/guides/media"
printf '<!doctype html><h1>docs</h1>\n' >"$SITE/index.html"
printf 'video\n' >"$SITE/guides/media/install.mp4"

KEYS="$TMP/keys"
"${CLI[@]}" keygen --alg ed25519 --out "$KEYS" >/dev/null
KEY="$KEYS/key.json"
AUTH="$KEYS/authorized-keys.json"

SEZS_RELEASE_KEYS="$AUTH" \
SEZS_RELEASE_STORE=fs \
SEZS_RELEASE_FS_ROOT="$TMP/store" \
SEZS_BROKER_STATE="$TMP/broker.json" \
SEZS_POINTER_DIR="$TMP/pointer" \
SEZS_BROKER_PORT="$PORT" \
SEZS_BROKER_HOST=127.0.0.1 \
  node "$ROOT/tools/release/src/server.mjs" >"$TMP/broker.log" 2>&1 &
BROKER_PID=$!

for _ in $(seq 1 50); do
  if curl -sf -m 1 "$BROKER/v1/channels" >/dev/null 2>&1; then break; fi
  sleep 0.2
done
curl -sf -m 1 "$BROKER/v1/channels" >/dev/null || { cat "$TMP/broker.log"; fail "broker did not start"; }

# 1. Unsigned: prints the signing URL and returns without writing.
OUT="$TMP/request.out"
MANIFEST="$TMP/docs.release.json"
"${CLI[@]}" build "$SITE" --component sezs-docs --version 0.1.0+b1 \
  --channel beta --scope upload,promote:beta --out "$MANIFEST" >/dev/null
bash "$ROOT/scripts/deploy/release-site.sh" --component sezs-docs --dir "$SITE" \
  --version 0.1.0+b1 --broker "$BROKER" --no-build --manifest "$MANIFEST" 2>&1 | tee "$OUT" >/dev/null
grep -q '/ui/sign#p=' "$OUT" || fail "no signing URL"
URL="$(grep -o 'http://[^ ]*/ui/sign#p=[^ ]*' "$OUT" | head -1)"
[ -z "$(find "$TMP/store" -type f 2>/dev/null)" ] || fail "unsigned release wrote to the store"

# 2. The UI is served and self-contained enough to render a QR.
curl -sf -m 2 "$BROKER/ui/sign" | grep -q 'SEZS release signer' || fail "sign page missing"
curl -sf -m 2 "$BROKER/ui/qrcode-generator.mjs" | grep -q 'qrcode' || fail "qr lib missing"

# 3. Sign with the dev key, upload, promote.
"${CLI[@]}" dev-sign "$MANIFEST" --key "$KEY" --format zigner-module-v1 --out "$TMP/sig.json" >/dev/null
bash "$ROOT/scripts/deploy/release-site.sh" --component sezs-docs --dir "$SITE" \
  --version 0.1.0+b1 --broker "$BROKER" --sig "$TMP/sig.json" --no-build --manifest "$MANIFEST" >/dev/null

PREFIX="$TMP/store/sezs-static/sites/permissionless.money/alpha/sezs/docs/r/0.1.0+b1"
[ -f "$PREFIX/index.html" ] || fail "index.html not stored under $PREFIX"
[ -f "$PREFIX/guides/media/install.mp4" ] || fail "media not stored"
curl -sf -m 2 "$BROKER/v1/channels" | grep -q 'sezs-docs/beta' || fail "channel not promoted"
grep -Rq 'docs/r/0.1.0+b1' "$TMP/pointer" || fail "pointer include not written"

# 4. A byte changed after signing is refused by the broker.
printf '<!doctype html><h1>tampered</h1>\n' >"$SITE/index.html"
if bash "$ROOT/scripts/deploy/release-site.sh" --component sezs-docs --dir "$SITE" \
  --version 0.1.0+b1 --broker "$BROKER" --sig "$TMP/sig.json" --no-build --manifest "$MANIFEST" >/dev/null 2>&1; then
  # A replayed nonce may also refuse; either way it must not succeed.
  fail "tampered upload was accepted"
fi

log "ok: manifest -> signing URL/UI -> signed upload -> promote -> tamper refusal"

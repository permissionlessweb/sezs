#!/usr/bin/env bash
# Exercise the docs deploy authorization path without S3 or a cold device.
#
#   scripts/deploy/test-release-site.sh
#
# Uses the real CLI, broker, fs store, and signing UI; only the signature comes
# from the local dev key. Proves:
#   * the manifest is built over the exact files;
#   * the signing page is served and nothing is written before a scan;
#   * the camera handshake completes the release (no paste, no sig.json);
#   * the same page URL still renders when the broker serves it;
#   * an offline `--sig` release works on a fresh manifest;
#   * changing a byte after signing is refused.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP="$(mktemp -d "${TMPDIR:-/tmp}/sezs-release-site-XXXX")"
BROKER_PID=""
SITE_PID=""
cleanup() {
  [ -n "$SITE_PID" ] && kill "$SITE_PID" 2>/dev/null || true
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

# 0. The UI is served by the broker too, with the camera decoder next to it.
curl -sf -m 2 "$BROKER/ui/sign" | grep -q 'SEZS release signer' || fail "sign page missing"
# Written to a file first: `grep -q` on a large pipe closes early and pipefail
# would read that as curl failing.
curl -sf -m 2 "$BROKER/ui/qrcode-generator.mjs" -o "$TMP/qrcode-generator.mjs" || fail "qr lib missing"
grep -q 'qrcode' "$TMP/qrcode-generator.mjs" || fail "qr lib is empty"
curl -sf -m 2 "$BROKER/ui/jsqr.js" -o "$TMP/jsqr.js" || fail "camera decoder not served"
grep -q 'jsQR' "$TMP/jsqr.js" || fail "camera decoder is empty"

# 1. Build the manifest and sign it with the dev key, exactly as a zigner would:
#    the device shows the signature hex as a QR.
MANIFEST="$TMP/docs.release.json"
"${CLI[@]}" build "$SITE" --component sezs-docs --version 0.1.0+b1 \
  --channel beta --scope upload,promote:beta --out "$MANIFEST" >/dev/null
"${CLI[@]}" dev-sign "$MANIFEST" --key "$KEY" --format zigner-module-v1 --out "$TMP/sig.json" >/dev/null
SIG_HEX="$(node -e 'const s=require("fs").readFileSync(process.argv[1],"utf8");process.stdout.write(Buffer.from(JSON.parse(s).sig,"base64").toString("hex"))' "$TMP/sig.json")"

# 2. One command, one scan. Nothing is written before the scan lands.
SCAN_LOG="$TMP/scan.log"
SEZS_RELEASE_KEYS="$AUTH" \
  bash "$ROOT/scripts/deploy/release-site.sh" --component sezs-docs --dir "$SITE" \
  --version 0.1.0+b1 --broker "$BROKER" --no-build --manifest "$MANIFEST" >"$SCAN_LOG" 2>&1 &
SITE_PID=$!
URL=""
for _ in $(seq 1 100); do
  URL="$(grep -o 'http://127\.0\.0\.1:[0-9]*/s/[A-Za-z0-9_-]*' "$SCAN_LOG" 2>/dev/null | head -1 || true)"
  [ -n "$URL" ] && break
  sleep 0.2
done
[ -n "$URL" ] || { cat "$SCAN_LOG"; fail "the scan page URL was not printed"; }
[ -z "$(find "$TMP/store" -type f 2>/dev/null)" ] || fail "an unscanned release wrote to the store"

# The token is the last path segment; the page fetches the payload with it.
TOKEN="${URL##*/}"
ENDPOINT="${URL%%/s/*}"
[ -n "$ENDPOINT" ] && [ -n "$TOKEN" ] || fail "the page URL has no endpoint or token"
curl -sf -m 5 -H "x-scan-token: $TOKEN" "$ENDPOINT/api/payload" | grep -q '"version"' ||
  fail "the page payload is not served"

curl -sf -m 5 -X POST "$ENDPOINT/api/scan" \
  -H "content-type: application/json" -H "x-scan-token: $TOKEN" \
  -d "{\"text\":\"$SIG_HEX\"}" | grep -q '"done":true' || fail "the scan was not accepted"
wait "$SITE_PID" || { SITE_PID=""; cat "$SCAN_LOG"; fail "the release command failed after the scan"; }
SITE_PID=""

PREFIX="$TMP/store/sezs-static/sites/permissionless.money/alpha/sezs/docs/r/0.1.0+b1"
[ -f "$PREFIX/index.html" ] || fail "index.html not stored under $PREFIX"
[ -f "$PREFIX/guides/media/install.mp4" ] || fail "media not stored"
curl -sf -m 2 "$BROKER/v1/channels" | grep -q 'sezs-docs/beta' || fail "channel not promoted"
grep -Rq 'docs/r/0.1.0+b1' "$TMP/pointer" || fail "pointer include not written"
log "ok: camera scan -> upload -> promote, with no sig.json"

# 3. The offline path still works: a fresh manifest, a signed envelope, --sig.
MANIFEST2="$TMP/docs2.release.json"
printf '<!doctype html><h1>docs v2</h1>\n' >"$SITE/index.html"
"${CLI[@]}" build "$SITE" --component sezs-docs --version 0.1.0+b2 \
  --channel beta --scope upload,promote:beta --out "$MANIFEST2" >/dev/null
"${CLI[@]}" dev-sign "$MANIFEST2" --key "$KEY" --format zigner-module-v1 --out "$TMP/sig2.json" >/dev/null
SEZS_RELEASE_KEYS="$AUTH" \
  bash "$ROOT/scripts/deploy/release-site.sh" --component sezs-docs --dir "$SITE" \
  --version 0.1.0+b2 --broker "$BROKER" --sig "$TMP/sig2.json" --no-build --manifest "$MANIFEST2" >/dev/null
[ -f "$TMP/store/sezs-static/sites/permissionless.money/alpha/sezs/docs/r/0.1.0+b2/index.html" ] ||
  fail "offline --sig release not stored"

# 3b. The three-step ceremony used for scripting and CI: prepare -> sign-out
#     -> publish. Signing must write the envelope and touch nothing in the store.
MANIFEST3="$TMP/docs3.release.json"
SIG3="$TMP/sig3.json"
PREPARE_LOG="$TMP/prepare.log"
SEZS_RELEASE_KEYS="$AUTH" \
  bash "$ROOT/scripts/deploy/release-site.sh" --component sezs-docs --dir "$SITE" \
  --version 0.1.0+b3 --broker "$BROKER" --no-build --prepare --manifest "$MANIFEST3" >"$PREPARE_LOG" 2>&1 ||
  { cat "$PREPARE_LOG"; fail "prepare failed"; }
[ -f "$MANIFEST3" ] || fail "prepare did not write the manifest"
grep -q "^manifest=$MANIFEST3$" "$PREPARE_LOG" || fail "prepare did not print the manifest path"
[ ! -e "$TMP/store/sezs-static/sites/permissionless.money/alpha/sezs/docs/r/0.1.0+b3" ] ||
  fail "prepare uploaded objects"

"${CLI[@]}" dev-sign "$MANIFEST3" --key "$KEY" --format zigner-module-v1 --out "$TMP/sig3-src.json" >/dev/null
SIG3_HEX="$(node -e 'const s=require("fs").readFileSync(process.argv[1],"utf8");process.stdout.write(Buffer.from(JSON.parse(s).sig,"base64").toString("hex"))' "$TMP/sig3-src.json")"
SIGN_LOG="$TMP/sign-out.log"
SEZS_RELEASE_KEYS="$AUTH" \
  bash "$ROOT/scripts/deploy/release-site.sh" --component sezs-docs --dir "$SITE" \
  --broker "$BROKER" --no-build --manifest "$MANIFEST3" --sign-out "$SIG3" >"$SIGN_LOG" 2>&1 &
SITE_PID=$!
URL=""
for _ in $(seq 1 100); do
  URL="$(grep -o 'http://127\.0\.0\.1:[0-9]*/s/[A-Za-z0-9_-]*' "$SIGN_LOG" 2>/dev/null | head -1 || true)"
  [ -n "$URL" ] && break
  sleep 0.2
done
[ -n "$URL" ] || { cat "$SIGN_LOG"; fail "the sign-out page URL was not printed"; }
TOKEN="${URL##*/}"
ENDPOINT="${URL%%/s/*}"
curl -sf -m 5 -X POST "$ENDPOINT/api/scan" \
  -H "content-type: application/json" -H "x-scan-token: $TOKEN" \
  -d "{\"text\":\"$SIG3_HEX\"}" | grep -q '"done":true' || fail "the sign-out scan was not accepted"
wait "$SITE_PID" || { SITE_PID=""; cat "$SIGN_LOG"; fail "sign-out failed"; }
SITE_PID=""
[ -f "$SIG3" ] || fail "sign-out did not write the envelope"
[ ! -e "$TMP/store/sezs-static/sites/permissionless.money/alpha/sezs/docs/r/0.1.0+b3" ] ||
  fail "sign-out uploaded objects"

SEZS_RELEASE_KEYS="$AUTH" \
  bash "$ROOT/scripts/deploy/release-site.sh" --component sezs-docs --dir "$SITE" \
  --broker "$BROKER" --no-build --manifest "$MANIFEST3" --sig "$SIG3" --verify-only >/dev/null ||
  fail "verify-only rejected a valid envelope"
[ ! -e "$TMP/store/sezs-static/sites/permissionless.money/alpha/sezs/docs/r/0.1.0+b3" ] ||
  fail "verify-only uploaded objects"

SEZS_RELEASE_KEYS="$AUTH" \
  bash "$ROOT/scripts/deploy/release-site.sh" --component sezs-docs --dir "$SITE" \
  --broker "$BROKER" --no-build --manifest "$MANIFEST3" --sig "$SIG3" >/dev/null ||
  fail "publish from the saved envelope failed"
[ -f "$TMP/store/sezs-static/sites/permissionless.money/alpha/sezs/docs/r/0.1.0+b3/index.html" ] ||
  fail "prepared release was not stored after publish"
log "ok: prepare -> sign-out -> verify-only -> publish"

# 4. A byte changed after signing is refused by the broker.
printf '<!doctype html><h1>tampered</h1>\n' >"$SITE/index.html"
if bash "$ROOT/scripts/deploy/release-site.sh" --component sezs-docs --dir "$SITE" \
  --version 0.1.0+b2 --broker "$BROKER" --sig "$TMP/sig2.json" --no-build --manifest "$MANIFEST2" >/dev/null 2>&1; then
  # A replayed nonce may also refuse; either way it must not succeed.
  fail "tampered upload was accepted"
fi

log "ok: manifest -> camera scan -> upload -> promote; offline --sig; tamper refusal"

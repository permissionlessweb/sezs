#!/usr/bin/env bash
# Exercise the release flow against a real S3 API (MinIO in Docker), no cloud.
#
#   tools/release/local/minio-exercise.sh
#
# Proves the pieces that unit tests cannot: SigV4 against a real server, the
# object layout under the prefix, and an end-to-end CLI release through the
# broker. Leaves nothing running.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
TOOL="$ROOT/tools/release"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/sezs-rel-ex-XXXX")"
NAME="sezs-rel-minio-$$"
PORT="${SEZS_REL_MINIO_PORT:-19000}"
BROKER_PORT="${SEZS_REL_BROKER_PORT:-19444}"
BUCKET="sezs-static"

cleanup() {
  set +e
  [ -n "${BROKER_PID:-}" ] && kill "$BROKER_PID" 2>/dev/null
  docker rm -f "$NAME" >/dev/null 2>&1
  rm -rf "$WORK"
}
trap cleanup EXIT INT TERM

log() { printf '[release-exercise] %s\n' "$*"; }
fail() { echo "[release-exercise] FAIL: $*" >&2; exit 1; }

command -v docker >/dev/null || fail "docker is required"
docker info >/dev/null 2>&1 || fail "docker daemon is not running"
command -v mc >/dev/null || fail "mc (MinIO client) is required"

if ! docker image inspect minio/minio:latest >/dev/null 2>&1; then
  if ! docker pull minio/minio:latest >/dev/null 2>&1; then
    cat >&2 <<'MSG'
[release-exercise] MinIO image is not available in this registry.
  Use the Docker-free exercise instead: tools/release/local/exercise.sh
  This script is for hosts that can pull minio/minio.
MSG
    exit 0
  fi
fi

log "starting MinIO on 127.0.0.1:$PORT"
docker run -d --rm --name "$NAME" \
  -p "127.0.0.1:$PORT:9000" \
  -e MINIO_ROOT_USER=sezs-release \
  -e MINIO_ROOT_PASSWORD=sezs-release-secret \
  minio/minio:latest server /data >/dev/null

for _ in $(seq 1 60); do
  if curl -fsS --max-time 1 "http://127.0.0.1:$PORT/minio/health/live" >/dev/null 2>&1; then break; fi
  sleep 0.5
done
curl -fsS --max-time 2 "http://127.0.0.1:$PORT/minio/health/live" >/dev/null || fail "MinIO did not start"

mc alias set sezsrel "http://127.0.0.1:$PORT" sezs-release sezs-release-secret >/dev/null
mc mb --ignore-existing "sezsrel/$BUCKET" >/dev/null
log "bucket $BUCKET ready"

# ---- keys, site, broker ------------------------------------------------
mkdir -p "$WORK/keys" "$WORK/nginx" "$WORK/dist/assets"
node "$TOOL/src/cli.mjs" keygen --alg ed25519 --out "$WORK/keys" >/dev/null
log "dev zigner key: $(node -e "console.log(require('$WORK/keys/authorized-keys.json')[0].pubkey.slice(0,16)+'…')")"

printf '<!doctype html><title>alpha</title><h1>release v1</h1>\n' >"$WORK/dist/index.html"
printf 'console.log("asset v1")\n' >"$WORK/dist/assets/app.js"

SEZS_RELEASE_KEYS="$WORK/keys/authorized-keys.json" \
SEZS_RELEASE_STORE=s3 \
SEZS_S3_ENDPOINT="http://127.0.0.1:$PORT" \
SEZS_S3_ACCESS_KEY=sezs-release \
SEZS_S3_SECRET_KEY=sezs-release-secret \
SEZS_BROKER_PORT="$BROKER_PORT" \
SEZS_BROKER_STATE="$WORK/state.json" \
SEZS_POINTER_DIR="$WORK/nginx" \
node "$TOOL/src/server.mjs" >"$WORK/broker.log" 2>&1 &
BROKER_PID=$!

for _ in $(seq 1 40); do
  if curl -fsS --max-time 1 "http://127.0.0.1:$BROKER_PORT/healthz" >/dev/null 2>&1; then break; fi
  sleep 0.25
done
curl -fsS --max-time 2 "http://127.0.0.1:$BROKER_PORT/healthz" >/dev/null || {
  cat "$WORK/broker.log" >&2
  fail "broker did not start"
}

BROKER="http://127.0.0.1:$BROKER_PORT"
MANIFEST="$WORK/release.json"
SIG="$WORK/release.sig.json"

log "build + sign"
node "$TOOL/src/cli.mjs" build "$WORK/dist" \
  --component sezs-app --version 0.1.0+b1 --out "$MANIFEST" >/dev/null
node "$TOOL/src/cli.mjs" dev-sign "$MANIFEST" --key "$WORK/keys/key.json" --out "$SIG" >/dev/null

log "upload (SigV4 -> MinIO) and verify from the store"
node "$TOOL/src/cli.mjs" upload "$MANIFEST" --dir "$WORK/dist" --broker "$BROKER" --sig "$SIG" >/dev/null

PREFIX="sites/permissionless.money/alpha/sezs/r/0.1.0+b1"
mc stat "sezsrel/$BUCKET/$PREFIX/index.html" >/dev/null || fail "index.html is not in the bucket"
mc stat "sezsrel/$BUCKET/$PREFIX/assets/app.js" >/dev/null || fail "asset is not in the bucket"
GOT=$(mc cat "sezsrel/$BUCKET/$PREFIX/index.html" | shasum -a 256 | awk '{print $1}')
WANT=$(node -e "const m=require('$MANIFEST');console.log(m.objects.find(o=>o.path==='index.html').sha256)")
[ "$GOT" = "$WANT" ] || fail "stored bytes do not match the manifest ($GOT != $WANT)"

log "promote beta"
node "$TOOL/src/cli.mjs" promote "$MANIFEST" --sig "$SIG" --channel beta --broker "$BROKER" >/dev/null
grep -q "set \$sezs_app_beta \"$PREFIX\";" "$WORK/nginx/sezs-channels.conf" \
  || fail "channel include was not written"

log "second release + rollback"
mkdir -p "$WORK/dist2"
printf '<!doctype html><h1>release v2</h1>\n' >"$WORK/dist2/index.html"
MANIFEST2="$WORK/release2.json"
SIG2="$WORK/release2.sig.json"
node "$TOOL/src/cli.mjs" build "$WORK/dist2" \
  --component sezs-app --version 0.1.0+b2 --out "$MANIFEST2" >/dev/null
node "$TOOL/src/cli.mjs" dev-sign "$MANIFEST2" --key "$WORK/keys/key.json" --out "$SIG2" >/dev/null
node "$TOOL/src/cli.mjs" upload "$MANIFEST2" --dir "$WORK/dist2" --broker "$BROKER" --sig "$SIG2" >/dev/null
node "$TOOL/src/cli.mjs" promote "$MANIFEST2" --sig "$SIG2" --channel beta --broker "$BROKER" >/dev/null
grep -q "0.1.0+b2" "$WORK/nginx/sezs-channels.conf" || fail "beta did not move to b2"
node "$TOOL/src/cli.mjs" rollback --component sezs-app --channel beta --broker "$BROKER" >/dev/null
grep -q "0.1.0+b1" "$WORK/nginx/sezs-channels.conf" || fail "rollback did not restore b1"

log "replay is refused"
set +e
node "$TOOL/src/cli.mjs" upload "$MANIFEST" --dir "$WORK/dist" --broker "$BROKER" --sig "$SIG" >"$WORK/replay.log" 2>&1
STATUS=$?
set -e
[ "$STATUS" -ne 0 ] || fail "a replayed manifest was accepted"
grep -q "nonce already used" "$WORK/replay.log" || fail "replay failed for the wrong reason"

log "PASS: $BUCKET layout, digest, promotion, rollback, replay"

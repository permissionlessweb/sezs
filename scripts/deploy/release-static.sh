#!/usr/bin/env bash
# Publish the static surfaces through the cold-signer flow.
#
#   scripts/deploy/release-static.sh prepare --version 0.1.0+b1
#   scripts/deploy/release-static.sh sign --version 0.1.0+b1
#   scripts/deploy/release-static.sh publish --version 0.1.0+b1
#
# `prepare` builds what is missing and writes one manifest per component.
# `sign` serves the camera page for each manifest and writes the envelopes
# (one scan per component; stable needs two distinct devices).
# `publish` verifies each envelope against the broker's keys, uploads, waits
# for the broker to re-hash the store (`complete`), then promotes. Explicit
# --sig-app / --sig-docs still override the saved envelope paths. `--keys
# <authorized-keys.json>` lets `sign` run without a broker tunnel; the broker
# still re-verifies on upload.
#
# No store credential is used here: the broker owns the write path.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

CLI="node $ROOT/tools/release/src/cli.mjs"
OUT="${SEZS_RELEASE_OUT:-.release}"
BROKER="${SEZS_BROKER_URL:-http://127.0.0.1:9444}"
VERSION=""
CHANNEL="beta"
SKIP_BUILD=0
SIG_APP=""
SIG_DOCS=""
KEYS=""
CMD="${1:-}"; shift || true

while [ $# -gt 0 ]; do
  case "$1" in
    --version) VERSION="${2:?}"; shift 2 ;;
    --channel) CHANNEL="${2:?}"; shift 2 ;;
    --broker) BROKER="${2:?}"; shift 2 ;;
    --sig-app) SIG_APP="${2:?}"; shift 2 ;;
    --sig-docs) SIG_DOCS="${2:?}"; shift 2 ;;
    --keys) KEYS="${2:?}"; shift 2 ;;
    --skip-build) SKIP_BUILD=1; shift ;;
    -h|--help) sed -n '2,17p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

log() { printf '[release-static] %s\n' "$*"; }
need_version() {
  [ -n "$VERSION" ] || { echo "--version is required (e.g. 0.1.0+b412)" >&2; exit 2; }
  case "$VERSION" in *+b[0-9]*) ;; *) echo "--version needs a +b<counter> suffix for the zigner format" >&2; exit 2 ;; esac
}

build() {
  [ "$SKIP_BUILD" = "1" ] && { log "skip build"; return; }
  if [ ! -d websites/sezs-docs/dist/public ] || [ -n "${SEZS_REBUILD_DOCS:-}" ]; then
    log "build docs"
    ( cd websites/sezs-docs && pnpm install --frozen-lockfile && pnpm build )
  fi
  if [ ! -d apps/sezs/out ] || [ -n "${SEZS_REBUILD_APP:-}" ]; then
    log "build app export"
    NEXT_PUBLIC_BASE_PATH=/alpha/sezs pnpm build
  fi
}

prepare() {
  need_version
  build
  mkdir -p "$OUT"
  for pair in "sezs-app:apps/sezs/out" "sezs-docs:websites/sezs-docs/dist/public"; do
    component="${pair%%:*}"; dir="${pair#*:}"
    [ -d "$dir" ] || { echo "missing build output: $dir" >&2; exit 1; }
    log "manifest $component from $dir"
    # The manifest has to name the promotion scope up front: `sign` and
    # `publish` ask for `promote:$CHANNEL`, and a beta-scoped manifest cannot
    # authorize a stable promotion.
    $CLI build "$dir" --component "$component" --version "$VERSION" \
      --channel "$CHANNEL" --scope "upload,promote:$CHANNEL" \
      --out "$OUT/$component.json" >/dev/null
    $CLI sign-request "$OUT/$component.json" --format zigner-module-v1 > "$OUT/$component.request.json"
    python3 - "$OUT/$component.request.json" "$OUT/$component.json" <<'PYEOF'
import json, sys
req = json.load(open(sys.argv[1]))
man = json.load(open(sys.argv[2]))
show = req["device_will_show"]
print("  component:", req["summary"]["component"])
print("  objects:  ", len(man["objects"]), "total bytes:", sum(o["bytes"] for o in man["objects"]))
print("  prefix:   ", req["summary"]["prefix"])
print("  device shows:", show["description"], "hash", show["moduleHashHex"][:16] + "…")
PYEOF
    echo
  done
  log "manifests: $OUT/sezs-app.json $OUT/sezs-docs.json"
  log "next: scripts/deploy/release-static.sh sign --version $VERSION"
}

sign() {
  need_version
  required=$([ "$CHANNEL" = "stable" ] && echo 2 || echo 1)
  for pair in "sezs-app:apps/sezs/out" "sezs-docs:websites/sezs-docs/dist/public"; do
    component="${pair%%:*}"
    man="$OUT/$component.json"
    [ -f "$man" ] || { echo "missing $man; run prepare first" >&2; exit 1; }
    log "sign $component: open the page and scan with the zigner"
    sign_args=(sign-request "$man" --format zigner-module-v1 --wait
      --out "$OUT/$component.sig.json" --broker "$BROKER"
      --action "promote:$CHANNEL" --channel "$CHANNEL" --required "$required")
    [ -n "$KEYS" ] && sign_args+=(--keys "$KEYS")
    $CLI "${sign_args[@]}"
  done
  log "envelopes: $OUT/sezs-app.sig.json $OUT/sezs-docs.sig.json"
  log "next: scripts/deploy/release-static.sh publish --version $VERSION --channel $CHANNEL"
}

publish() {
  need_version
  SIG_APP="${SIG_APP:-$OUT/sezs-app.sig.json}"
  SIG_DOCS="${SIG_DOCS:-$OUT/sezs-docs.sig.json}"
  [ -f "$SIG_APP" ] || { echo "missing $SIG_APP; run sign first" >&2; exit 1; }
  [ -f "$SIG_DOCS" ] || { echo "missing $SIG_DOCS; run sign first" >&2; exit 1; }
  required=$([ "$CHANNEL" = "stable" ] && echo 2 || echo 1)

  for pair in "sezs-app:$SIG_APP:apps/sezs/out" "sezs-docs:$SIG_DOCS:websites/sezs-docs/dist/public"; do
    component="${pair%%:*}"; rest="${pair#*:}"; sig="${rest%%:*}"; dir="${rest#*:}"
    log "verify $component"
    verify_args=(verify "$OUT/$component.json" --sig "$sig" --broker "$BROKER"
      --action "promote:$CHANNEL" --channel "$CHANNEL" --required "$required")
    [ -n "$KEYS" ] && verify_args+=(--keys "$KEYS")
    $CLI "${verify_args[@]}" >/dev/null ||
      { echo "the envelope does not authorize $component -> $CHANNEL" >&2; exit 1; }
    log "upload $component"
    upload_args=(upload "$OUT/$component.json" --dir "$dir" --broker "$BROKER" --sig "$sig")
    [ -n "$KEYS" ] && upload_args+=(--keys "$KEYS")
    $CLI "${upload_args[@]}"
  done

  # Docs are safe to promote first: an app release links to docs by version.
  for component in sezs-docs sezs-app; do
    log "promote $component -> $CHANNEL"
    promote_args=(promote "$OUT/$component.json" \
      --sig "$( [ "$component" = sezs-app ] && echo "$SIG_APP" || echo "$SIG_DOCS" )" \
      --channel "$CHANNEL" --broker "$BROKER")
    [ -n "$KEYS" ] && promote_args+=(--keys "$KEYS")
    $CLI "${promote_args[@]}"
  done

  log "channels:"
  $CLI status --broker "$BROKER" | sed 's/^/  /'
}

case "$CMD" in
  prepare) prepare ;;
  sign) sign ;;
  publish) publish ;;
  *) sed -n '2,17p' "$0"; exit 2 ;;
esac

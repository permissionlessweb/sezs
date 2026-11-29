#!/usr/bin/env bash
# Publish the static surfaces through the cold-signer flow.
#
#   scripts/deploy/release-static.sh prepare --version 0.1.0+b1
#   # scan the two printed prefixes on the zigner, collect envelopes, then:
#   scripts/deploy/release-static.sh publish --version 0.1.0+b1 \
#     --sig-app .release/sezs-app.sig.json --sig-docs .release/sezs-docs.sig.json \
#     --channel beta
#
# `prepare` builds what is missing, writes one manifest per component, and
# prints the exact payload the device must sign (ZIGM base64 for the zigner
# release screen). `publish` uploads, waits for the broker to re-hash the store
# (`complete`), then promotes.
#
# No store credential is used here: the broker owns the write path.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

CLI="node $ROOT/tools/release/src/cli.mjs"
OUT=".release"
BROKER="${SEZS_BROKER_URL:-http://127.0.0.1:9444}"
VERSION=""
CHANNEL="beta"
SKIP_BUILD=0
SIG_APP=""
SIG_DOCS=""
CMD="${1:-}"; shift || true

while [ $# -gt 0 ]; do
  case "$1" in
    --version) VERSION="${2:?}"; shift 2 ;;
    --channel) CHANNEL="${2:?}"; shift 2 ;;
    --broker) BROKER="${2:?}"; shift 2 ;;
    --sig-app) SIG_APP="${2:?}"; shift 2 ;;
    --sig-docs) SIG_DOCS="${2:?}"; shift 2 ;;
    --skip-build) SKIP_BUILD=1; shift ;;
    -h|--help) sed -n '2,18p' "$0"; exit 0 ;;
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
    $CLI build "$dir" --component "$component" --version "$VERSION" \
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
print("  SCAN:     ", req["scan_this_base64"])
PYEOF
    echo
  done
  log "scan both payloads, sign each on the zigner, and save the envelopes:"
  log "  $OUT/sezs-app.sig.json   and   $OUT/sezs-docs.sig.json"
  log "then: scripts/deploy/release-static.sh publish --version $VERSION --sig-app … --sig-docs … --channel $CHANNEL"
}

publish() {
  need_version
  [ -n "$SIG_APP" ] || { echo "--sig-app is required" >&2; exit 2; }
  [ -n "$SIG_DOCS" ] || { echo "--sig-docs is required" >&2; exit 2; }

  for pair in "sezs-app:$SIG_APP:apps/sezs/out" "sezs-docs:$SIG_DOCS:websites/sezs-docs/dist/public"; do
    component="${pair%%:*}"; rest="${pair#*:}"; sig="${rest%%:*}"; dir="${rest#*:}"
    log "upload + verify $component"
    $CLI upload "$OUT/$component.json" --dir "$dir" --broker "$BROKER" --sig "$sig"
  done

  # Docs are safe to promote first: an app release links to docs by version.
  for component in sezs-docs sezs-app; do
    log "promote $component -> $CHANNEL"
    $CLI promote "$OUT/$component.json" --sig "$( [ "$component" = sezs-app ] && echo "$SIG_APP" || echo "$SIG_DOCS" )" \
      --channel "$CHANNEL" --broker "$BROKER"
  done

  log "channels:"
  $CLI status --broker "$BROKER" | sed 's/^/  /'
}

case "$CMD" in
  prepare) prepare ;;
  publish) publish ;;
  *) sed -n '2,18p' "$0"; exit 2 ;;
esac

#!/usr/bin/env bash
# Publish the docs or the app through the cold-signer broker.
#
#   scripts/deploy/release-site.sh --component sezs-docs
#   scripts/deploy/release-site.sh --component sezs-docs --sig /tmp/sig.json
#   scripts/deploy/release-site.sh --component sezs-app --channel beta
#
# Without --sig the script builds the manifest and prints a signing URL. The
# operator opens it through the loopback tunnel, scans the QR with the zigner,
# pastes the returned envelope, saves sig.json, and re-runs with --sig. No CI
# job holds an S3 credential; the broker writes only after verifying the
# signature over this exact object tree.
#
#   ssh -N -L 9444:127.0.0.1:9444 <deploy-host>    # then open the URL
#
# Env: SEZS_BROKER_URL (default http://127.0.0.1:9444),
#      SEZS_BROKER_TOKEN, SEZS_RELEASE_VERSION, SEZS_RELEASE_BUILD=0.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

COMPONENT="sezs-docs"
DIR=""
VERSION="${SEZS_RELEASE_VERSION:-}"
BROKER="${SEZS_BROKER_URL:-http://127.0.0.1:9444}"
CHANNEL="beta"
SIG=""
PROMOTE=1
BUILD="${SEZS_RELEASE_BUILD:-1}"
DRYRUN=""
MANIFEST_IN=""

while [ $# -gt 0 ]; do
  case "$1" in
    --component) COMPONENT="$2"; shift 2 ;;
    --dir) DIR="$2"; shift 2 ;;
    --version) VERSION="$2"; shift 2 ;;
    --broker) BROKER="$2"; shift 2 ;;
    --channel) CHANNEL="$2"; shift 2 ;;
    --sig) SIG="$2"; shift 2 ;;
    --no-promote) PROMOTE=0; shift ;;
    --no-build) BUILD=0; shift ;;
    --manifest) MANIFEST_IN="$2"; shift 2 ;;
    --dryrun) DRYRUN="--dryrun"; shift ;;
    -h|--help) sed -n '2,22p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

log() { printf '[release-site] %s\n' "$*"; }
CLI=(node "$ROOT/tools/release/src/cli.mjs")

case "$COMPONENT" in
  sezs-docs) DEFAULT_DIR="$ROOT/websites/sezs-docs/dist/public" ;;
  sezs-app) DEFAULT_DIR="$ROOT/apps/sezs/out" ;;
  *) echo "--component must be sezs-docs or sezs-app" >&2; exit 2 ;;
esac
DIR="${DIR:-$DEFAULT_DIR}"
VERSION="${VERSION:-0.1.0+b$(date +%s)}"

if [ "$BUILD" = "1" ]; then
  if [ ! -d "$DIR" ] || [ -z "$(ls -A "$DIR" 2>/dev/null)" ]; then
    log "building $COMPONENT"
    if [ "$COMPONENT" = "sezs-docs" ]; then
      just docs >/dev/null
    else
      pnpm build >/dev/null
    fi
  fi
fi
[ -d "$DIR" ] || { echo "missing build at $DIR" >&2; exit 1; }

MANIFEST="${MANIFEST_IN:-${SEZS_RELEASE_MANIFEST:-$(mktemp -t sezs-${COMPONENT}.release.XXXXXX.json)}}"
if [ -n "$MANIFEST_IN" ]; then
  log "reusing manifest: $MANIFEST"
else
  log "manifest: $MANIFEST (version $VERSION)"
  "${CLI[@]}" build "$DIR" --component "$COMPONENT" --version "$VERSION" \
    --channel "$CHANNEL" --scope "upload,promote:$CHANNEL" --out "$MANIFEST" >/dev/null
fi

if [ -z "$SIG" ]; then
  REQUEST="$("${CLI[@]}" sign-request "$MANIFEST" --format zigner-module-v1 --ui "$BROKER")"
  URL="$(printf '%s' "$REQUEST" | python3 -c 'import json,sys; print(json.load(sys.stdin).get("ui_url") or "")')"
  log "no --sig yet. Sign this release with the cold wallet:"
  printf '\n  %s\n\n' "${URL:-open $BROKER/ui/sign after re-running sign-request}"
  log "manifest: $MANIFEST"
  log "then re-run: $0 --component $COMPONENT --version $VERSION --sig <sig.json>"
  exit 0
fi

[ -f "$SIG" ] || { echo "no signature at $SIG" >&2; exit 1; }
log "uploading $(python3 -c 'import json,sys;print(len(json.load(open(sys.argv[1]))["objects"]))' "$MANIFEST") objects"
"${CLI[@]}" upload "$MANIFEST" --dir "$DIR" --broker "$BROKER" --sig "$SIG" $DRYRUN

if [ "$PROMOTE" = "1" ] && [ -z "$DRYRUN" ]; then
  "${CLI[@]}" promote "$MANIFEST" --sig "$SIG" --channel "$CHANNEL" --broker "$BROKER"
  log "promoted $COMPONENT/$VERSION to $CHANNEL"
fi

log "done (broker=$BROKER, component=$COMPONENT, version=$VERSION)"

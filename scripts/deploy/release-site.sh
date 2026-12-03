#!/usr/bin/env bash
# Publish the docs or the app through the cold-signer broker.
#
#   scripts/deploy/release-site.sh --component sezs-docs
#   scripts/deploy/release-site.sh --component sezs-docs \
#     --manifest .release/sezs-docs-<version>.release.json --sig /tmp/sig.json
#   scripts/deploy/release-site.sh --component sezs-app --channel beta --no-promote
#
# Without --sig the script prints a loopback URL and waits: the operator scans
# the release with the zigner, then holds the signature QR the device shows to
# the camera. The signature is verified in-process and the release is uploaded
# and promoted; there is no paste, no sig.json, and no path to type.
#
#   ssh -N -L 9444:127.0.0.1:9444 <deploy-host>    # keep the tunnel open
#
# --sig stays for an offline ceremony: sign elsewhere, then hand this script
# the envelope file. No CI job holds an S3 credential; the broker writes only
# after verifying the signature over this exact object tree.
#
# The offline ceremony can be split into three scriptable steps, so a signature
# can be produced on one machine and the upload run later or elsewhere:
#
#   # 1. build the files and write the manifest
#   scripts/deploy/release-site.sh --component sezs-docs --channel beta --prepare
#
#   # 2. scan the signature into an envelope (no upload)
#   scripts/deploy/release-site.sh --component sezs-docs --channel beta \
#     --manifest .release/sezs-docs-<version>.release.json \
#     --sign-out .release/sezs-docs.sig.json --no-build
#
#   # 3. verify and publish (upload + promote)
#   scripts/deploy/release-site.sh --component sezs-docs --channel beta \
#     --manifest .release/sezs-docs-<version>.release.json \
#     --sig .release/sezs-docs.sig.json --no-build
#
# `--keys <file>` names the allowlist when the broker is not reachable while
# signing; the broker still re-verifies against the bucket registry on upload.
#
# Env: SEZS_BROKER_URL (default http://127.0.0.1:9444),
#      SEZS_BROKER_TOKEN / SEZS_BROKER_TOKEN_FILE (default ~/.config/sezs-release/broker.token),
#      SEZS_RELEASE_VERSION, SEZS_RELEASE_BUILD=0,
#      SEZS_SCAN_PORT (fixed loopback port for the signing page, so it can be
#      tunnelled to the operator's machine), SEZS_SCAN_TIMEOUT (seconds),
#      SEZS_MANIFEST_TTL (signing window in seconds for --prepare; default 1800, max 3600),
#      SEZS_CONTENT_TYPES (JSON {path: content-type} overriding the extension table),
#      SEZS_OBJECT_HEADERS (JSON {path: {content-type, cache-control}}: stored headers to keep; signed in the tree).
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
KEYS=""
PREPARE=0
SIGN_OUT=""
VERIFY_ONLY=0

while [ $# -gt 0 ]; do
  case "$1" in
    --component) COMPONENT="$2"; shift 2 ;;
    --dir) DIR="$2"; shift 2 ;;
    --version) VERSION="$2"; shift 2 ;;
    --broker) BROKER="$2"; shift 2 ;;
    --channel) CHANNEL="$2"; shift 2 ;;
    --sig) SIG="$2"; shift 2 ;;
    --sig-out|--sign-out) SIGN_OUT="$2"; shift 2 ;;
    --keys) KEYS="$2"; shift 2 ;;
    --prepare) PREPARE=1; shift ;;
    --verify-only) VERIFY_ONLY=1; shift ;;
    --no-promote) PROMOTE=0; shift ;;
    --no-build) BUILD=0; shift ;;
    --manifest) MANIFEST_IN="$2"; shift 2 ;;
    --dryrun) DRYRUN="--dryrun"; shift ;;
    -h|--help) sed -n '2,40p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

log() { printf '[release-site] %s\n' "$*"; }
CLI=(node "$ROOT/tools/release/src/cli.mjs")

case "$COMPONENT" in
  sezs-docs) DEFAULT_DIR="$ROOT/websites/sezs-docs/dist/public" ;;
  sezs-app) DEFAULT_DIR="$ROOT/apps/sezs/out" ;;
  # The permissionless.money site is built outside this repo: pass --dir or
  # SEZS_PERMISSIONLESS_SITE_DIR (its dist/: pages, lib, public, locales, alpha).
  permissionless-site) DEFAULT_DIR="${SEZS_PERMISSIONLESS_SITE_DIR:-$ROOT/.release/src/permissionless-site}" ;;
  *) echo "--component must be sezs-docs, sezs-app or permissionless-site" >&2; exit 2 ;;
esac
DIR="${DIR:-$DEFAULT_DIR}"
VERSION="${VERSION:-0.1.0+b$(date +%s)}"
MANIFEST="${MANIFEST_IN:-${SEZS_RELEASE_MANIFEST:-}}"

# A saved envelope only means something for the manifest it covers. Refuse to
# build a fresh manifest and fail later with an opaque signature mismatch.
if { [ -n "$SIG" ] || [ -n "$SIGN_OUT" ] || [ "$VERIFY_ONLY" = "1" ]; } && [ -z "$MANIFEST" ]; then
  echo "--sig/--sign-out/--verify-only need --manifest <the file the build wrote>" >&2
  exit 2
fi
# Signing and verification only need the manifest; neither builds nor reads the
# object tree, so they can run on a machine that only received the manifest.
if [ -n "$SIGN_OUT" ] || [ "$VERIFY_ONLY" = "1" ]; then
  BUILD=0
fi

if [ "$BUILD" = "1" ]; then
  if [ ! -d "$DIR" ] || [ -z "$(ls -A "$DIR" 2>/dev/null)" ]; then
    log "building $COMPONENT"
    case "$COMPONENT" in
      sezs-docs) just docs >/dev/null ;;
      sezs-app) pnpm build >/dev/null ;;
      *) echo "no build for $COMPONENT here; pass --dir <its dist>" >&2; exit 1 ;;
    esac
  fi
fi
if [ "$PREPARE" = "1" ] || { [ -z "$SIGN_OUT" ] && [ "$VERIFY_ONLY" = "0" ]; }; then
  [ -d "$DIR" ] || { echo "missing build at $DIR" >&2; exit 1; }
fi

if [ "$PREPARE" = "1" ]; then
  MANIFEST="${MANIFEST:-$ROOT/.release/${COMPONENT}-${VERSION}.release.json}"
  mkdir -p "$(dirname "$MANIFEST")"
  log "manifest: $MANIFEST (version $VERSION)"
  "${CLI[@]}" build "$DIR" --component "$COMPONENT" --version "$VERSION" \
    --channel "$CHANNEL" --scope "upload,promote:$CHANNEL" --out "$MANIFEST" \
    ${SEZS_MANIFEST_TTL:+--ttl "$SEZS_MANIFEST_TTL"} \
    ${SEZS_CONTENT_TYPES:+--types "$SEZS_CONTENT_TYPES"} \
    ${SEZS_OBJECT_HEADERS:+--headers "$SEZS_OBJECT_HEADERS"} >/dev/null
  log "prepared $COMPONENT/$VERSION; nothing uploaded"
  printf 'manifest=%s\n' "$MANIFEST"
  exit 0
fi

if [ -n "$MANIFEST" ]; then
  [ -f "$MANIFEST" ] || { echo "no manifest at $MANIFEST" >&2; exit 1; }
  VERSION="$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["version"])' "$MANIFEST")"
  log "reusing manifest: $MANIFEST (version $VERSION)"
else
  MANIFEST="$(mktemp -t sezs-${COMPONENT}.release.XXXXXX.json)"
  log "manifest: $MANIFEST (version $VERSION)"
  "${CLI[@]}" build "$DIR" --component "$COMPONENT" --version "$VERSION" \
    --channel "$CHANNEL" --scope "upload,promote:$CHANNEL" --out "$MANIFEST" >/dev/null
fi

# The same envelope has to cover the upload and, when requested, the promotion.
# Name that scope before the signature is produced, not after the broker has
# already been asked to create the release.
if [ "$PROMOTE" = "1" ]; then
  ACTION="promote:$CHANNEL"
  REQUIRED=$([ "$CHANNEL" = "stable" ] && echo 2 || echo 1)
else
  ACTION="upload"
  REQUIRED=1
fi

if [ -n "$SIGN_OUT" ]; then
  [ -z "$DRYRUN" ] || { echo "--sign-out cannot be combined with --dryrun" >&2; exit 2; }
  [ -n "$MANIFEST" ] || { echo "--sign-out needs a manifest" >&2; exit 2; }
  log "open the page below and hold the zigner's signature QR to the camera"
  SIGN_ARGS=(sign-request "$MANIFEST" --format zigner-module-v1 --wait --out "$SIGN_OUT"
    --broker "$BROKER" --action "$ACTION" --channel "$CHANNEL" --required "$REQUIRED")
  [ -n "${SEZS_SCAN_PORT:-}" ] && SIGN_ARGS+=(--scan-port "$SEZS_SCAN_PORT")
  [ -n "${SEZS_SCAN_TIMEOUT:-}" ] && SIGN_ARGS+=(--scan-timeout "$SEZS_SCAN_TIMEOUT")
  [ -n "$KEYS" ] && SIGN_ARGS+=(--keys "$KEYS")
  "${CLI[@]}" "${SIGN_ARGS[@]}"
  log "signature saved: $SIGN_OUT (nothing uploaded)"
  exit 0
fi

if [ -n "$SIG" ]; then
  [ -f "$SIG" ] || { echo "no signature at $SIG" >&2; exit 1; }
  # Verify before the broker creates a release or spends the nonce. The broker
  # verifies again; this only turns a bad/expired/under-scoped envelope into an
  # immediate, readable failure.
  VERIFY_ARGS=(verify "$MANIFEST" --sig "$SIG" --broker "$BROKER"
    --action "$ACTION" --required "$REQUIRED")
  [ "$PROMOTE" = "1" ] && VERIFY_ARGS+=(--channel "$CHANNEL")
  [ -n "$KEYS" ] && VERIFY_ARGS+=(--keys "$KEYS")
  if ! VERIFIED="$("${CLI[@]}" "${VERIFY_ARGS[@]}")"; then
    printf '%s\n' "$VERIFIED"
    echo "the signature does not authorize this release; refusing to upload" >&2
    exit 1
  fi
  log "signature verified against the broker's key registry"
  if [ "$VERIFY_ONLY" = "1" ]; then
    printf '%s\n' "$VERIFIED"
    log "verify-only: nothing uploaded"
    exit 0
  fi
  log "uploading $(python3 -c 'import json,sys;print(len(json.load(open(sys.argv[1]))["objects"]))' "$MANIFEST") objects"
  UPLOAD_ARGS=(upload "$MANIFEST" --dir "$DIR" --broker "$BROKER" --sig "$SIG")
  [ -n "$KEYS" ] && UPLOAD_ARGS+=(--keys "$KEYS")
  "${CLI[@]}" "${UPLOAD_ARGS[@]}" $DRYRUN
  if [ "$PROMOTE" = "1" ] && [ -z "$DRYRUN" ]; then
    PROMOTE_ARGS=(promote "$MANIFEST" --sig "$SIG" --channel "$CHANNEL" --broker "$BROKER")
    [ -n "$KEYS" ] && PROMOTE_ARGS+=(--keys "$KEYS")
    "${CLI[@]}" "${PROMOTE_ARGS[@]}"
    log "promoted $COMPONENT/$VERSION to $CHANNEL"
  fi
else
  [ "$VERIFY_ONLY" = "0" ] || { echo "--verify-only needs --sig" >&2; exit 2; }
  # One command, one scan: the page's camera reads the device's signature QR,
  # the same envelope authorises the upload and the promotion, and the release
  # lands without a file crossing the operator's clipboard.
  log "hold the zigner's signature QR to the camera on the page this prints"
  UPLOAD_ARGS=(upload "$MANIFEST" --dir "$DIR" --broker "$BROKER" --wait)
  [ -n "${SEZS_SCAN_PORT:-}" ] && UPLOAD_ARGS+=(--scan-port "$SEZS_SCAN_PORT")
  [ -n "${SEZS_SCAN_TIMEOUT:-}" ] && UPLOAD_ARGS+=(--scan-timeout "$SEZS_SCAN_TIMEOUT")
  if [ "$PROMOTE" = "1" ]; then
    UPLOAD_ARGS+=(--promote "$CHANNEL")
  fi
  if [ -n "$KEYS" ]; then
    UPLOAD_ARGS+=(--keys "$KEYS")
  fi
  if [ -n "${SEZS_BROKER_TOKEN:-}" ]; then
    UPLOAD_ARGS+=(--broker-token "$SEZS_BROKER_TOKEN")
  fi
  # The handshake names the signer from the broker's own /v1/keys, which the
  # broker reads from the bucket registry. There is no second allowlist here.
  "${CLI[@]}" "${UPLOAD_ARGS[@]}" $DRYRUN
  if [ "$PROMOTE" = "1" ] && [ -z "$DRYRUN" ]; then
    log "promoted $COMPONENT/$VERSION to $CHANNEL"
  fi
fi

log "done (broker=$BROKER, component=$COMPONENT, version=$VERSION)"

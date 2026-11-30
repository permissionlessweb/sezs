#!/usr/bin/env bash
# Publish the static surfaces to S3, without touching anything that is live
# until the upload is complete.
#
#   scripts/deploy/static-site.sh --dryrun
#   SEZS_S3_BUCKET=my-bucket scripts/deploy/static-site.sh --yes
#   SEZS_CLOUDFRONT_DISTRIBUTION=E123 scripts/deploy/static-site.sh --yes
#
# Layout in the bucket
#   docs/             websites/sezs-docs/dist/public   (vocs build output)
#   alpha/sezs/       apps/sezs/out                    (next static export,
#                      built with NEXT_PUBLIC_BASE_PATH=/alpha/sezs)
#
# Cache policy
#   hashed assets (_next/static, assets/*.js|css|woff2) -> immutable, 1 year
#   html, json, txt                                     -> no-cache, must revalidate
#   everything else                                     -> 1 hour
#
# `--delete` removes objects that disappeared from the build. It only runs
# inside the two prefixes above, so a shared bucket keeps unrelated keys.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

BUCKET="${SEZS_S3_BUCKET:-}"
REGION="${SEZS_AWS_REGION:-${AWS_REGION:-us-east-1}}"
PREFIX="${SEZS_S3_PREFIX:-}"
DIST_ID="${SEZS_CLOUDFRONT_DISTRIBUTION:-}"
YES=0
DRYRUN=""

while [ $# -gt 0 ]; do
  case "$1" in
    --yes) YES=1 ;;
    --dryrun) DRYRUN="--dryrun" ;;
    -h|--help) sed -n '2,20p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
  shift
done

log() { printf '[deploy-static] %s\n' "$*"; }

if ! command -v aws >/dev/null 2>&1; then
  if [ -n "$DRYRUN" ]; then
    printf '%s\n' "[deploy-static] aws CLI is absent; planned upload:" \
      "  docs/ <- websites/sezs-docs/dist/public" \
      "  app/  <- apps/sezs/out" \
      "  immutable: _next/static/*, assets/*, *.woff2" \
      "  revalidate: *.html, *.json, *.txt, *.xml" \
      "  default: public,max-age=3600 (--delete inside each prefix)"
    exit 0
  fi
  echo "aws CLI is not installed" >&2
  exit 1
fi

if [ "$YES" != "1" ] && [ -z "$DRYRUN" ]; then
  cat >&2 <<'EOF'
refusing to upload without --yes (or use --dryrun to inspect).
  SEZS_S3_BUCKET=<bucket> scripts/deploy/static-site.sh --yes
EOF
  exit 2
fi

if [ -n "$BUCKET" ]; then
  log "bucket: s3://$BUCKET/${PREFIX:+$PREFIX/} (region $REGION)"
else
  log "no SEZS_S3_BUCKET set; running as --dryrun"
  DRYRUN="--dryrun"
fi

DEST_BASE="s3://${BUCKET}${PREFIX:+/$PREFIX}"

sync_dir() { # local subprefix
  local src="$1" key="$2"
  if [ ! -d "$src" ]; then
    log "skip $key: $src is missing (build it first)"
    return 0
  fi
  local dest="$DEST_BASE/$key"
  log "sync $src -> $dest"

  # Immutable, content-addressed assets.
  aws s3 sync "$src" "$dest" $DRYRUN \
    --region "$REGION" \
    --exclude "*" \
    --include "_next/static/*" --include "assets/*" --include "*.woff2" \
    --cache-control "public,max-age=31536000,immutable" \
    --delete

  # Documents: always revalidate so a deploy is visible immediately.
  aws s3 sync "$src" "$dest" $DRYRUN \
    --region "$REGION" \
    --exclude "*" \
    --include "*.html" --include "*.json" --include "*.txt" --include "*.xml" \
    --cache-control "no-cache,must-revalidate"

  # Everything else (images, svg, wasm) changes less often but is not hashed.
  aws s3 sync "$src" "$dest" $DRYRUN \
    --region "$REGION" \
    --exclude "_next/static/*" --exclude "assets/*" --exclude "*.woff2" \
    --exclude "*.html" --exclude "*.json" --exclude "*.txt" --exclude "*.xml" \
    --exclude "guides/media/*" \
    --cache-control "public,max-age=3600" \
    --delete

  # Guide media is append-only across builds: a docs-only deploy must not
  # delete a video that the media job did not re-render. New files still land.
  if [ -d "$src/guides/media" ]; then
    log "sync $src/guides/media -> $dest/guides/media (no delete)"
    aws s3 sync "$src/guides/media" "$dest/guides/media" $DRYRUN \
      --region "$REGION" \
      --cache-control "public,max-age=3600"
  fi
}

sync_dir "websites/sezs-docs/dist/public" "docs"
# The app export is built with NEXT_PUBLIC_BASE_PATH=/alpha/sezs, so it must
# live under that prefix or every asset URL 404s.
sync_dir "apps/sezs/out" "${SEZS_APP_PREFIX:-alpha/sezs}"

if [ -n "$DIST_ID" ] && [ -z "$DRYRUN" ]; then
  log "invalidating CloudFront $DIST_ID"
  aws cloudfront create-invalidation --distribution-id "$DIST_ID" \
    --paths "/*" --region "$REGION" >/dev/null
fi

log "done (${DRYRUN:-live})"

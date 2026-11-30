#!/usr/bin/env bash
# Verify the static deploy plan without AWS.
#
#   scripts/deploy/test-static-site.sh
#
# Runs static-site.sh against a stub `aws` that records its arguments, then
# asserts the three-pass cache policy and that --delete never escapes the two
# prefixes. This is the fast guard for the failure mode that matters: a single
# sync with one Cache-Control, or a --delete that wipes a shared bucket.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP="$(mktemp -d "${TMPDIR:-/tmp}/sezs-deploy-test-XXXX")"
trap 'rm -rf "$TMP"' EXIT

mkdir -p "$TMP/bin" "$TMP/out/docs" "$TMP/out/app"
cat >"$TMP/bin/aws" <<'STUB'
#!/usr/bin/env bash
printf '%s\n' "$*" >>"$AWS_LOG"
STUB
chmod +x "$TMP/bin/aws"

# Build stand-in outputs so the script's existence checks pass.
mkdir -p "$ROOT/websites/sezs-docs/dist/public" "$ROOT/apps/sezs/out"
[ -n "$(ls -A "$ROOT/websites/sezs-docs/dist/public" 2>/dev/null)" ] || \
  printf '<!doctype html>\n' >"$ROOT/websites/sezs-docs/dist/public/index.html"
# A staged guide video exercises the append-only media sync.
mkdir -p "$ROOT/websites/sezs-docs/dist/public/guides/media/install"
printf 'video\n' >"$ROOT/websites/sezs-docs/dist/public/guides/media/install/install.mp4"
[ -n "$(ls -A "$ROOT/apps/sezs/out" 2>/dev/null)" ] || \
  printf '<!doctype html>\n' >"$ROOT/apps/sezs/out/index.html"

AWS_LOG="$TMP/calls.log" PATH="$TMP/bin:$PATH" \
  SEZS_S3_BUCKET=test-bucket SEZS_AWS_REGION=us-east-1 \
  bash "$ROOT/scripts/deploy/static-site.sh" --yes >/dev/null

calls="$TMP/calls.log"
fail() { echo "FAIL: $*" >&2; echo "--- calls ---" >&2; cat "$calls" >&2; exit 1; }

# 1. Three passes per prefix, plus the append-only docs media pass = seven.
[ "$(grep -c '^s3 sync' "$calls")" -eq 7 ] || fail "expected 7 s3 sync passes, got $(grep -c '^s3 sync' "$calls")"

# 2. Hashed assets are immutable for a year.
grep -q 'max-age=31536000,immutable' "$calls" || fail "no immutable cache policy"
grep -q -- '--include _next/static/\*' "$calls" || fail "no hashed-asset include"

# 3. Documents always revalidate.
grep -q 'no-cache,must-revalidate' "$calls" || fail "documents are not revalidated"
grep -q -- '--include \*.html' "$calls" || fail "no html include"

# 4. Every --delete stays inside docs/ or alpha/sezs/.
while IFS= read -r line; do
  case "$line" in
    *--delete*)
      case "$line" in
        *"s3://test-bucket/docs"*|*"s3://test-bucket/alpha/sezs"*) ;;
        *) fail "--delete targeted outside the deploy prefixes: $line" ;;
      esac
      ;;
  esac
done <"$calls"

# 5. The app export goes under its build base path, not a bare app/.
grep -q 's3://test-bucket/alpha/sezs' "$calls" || fail "app export not synced under /alpha/sezs"
grep -q 's3://test-bucket/app ' "$calls" && fail "app export still synced to a bare app/ prefix"

# 6. Guide media is append-only and excluded from the deleting pass.
grep -q 'docs/guides/media' "$calls" || fail "guide media not synced"
grep -q -- '--exclude guides/media/\*' "$calls" || fail "media not excluded from --delete pass"
while IFS= read -r line; do
  case "$line" in
    *"s3://test-bucket/docs/guides/media"*)
      case "$line" in
        *--delete*) fail "guide media sync used --delete: $line" ;;
      esac
      ;;
  esac
done <"$calls"

# 7. Refuses without --yes and without --dryrun.
if SEZS_S3_BUCKET=test-bucket PATH="$TMP/bin:$PATH" bash "$ROOT/scripts/deploy/static-site.sh" >/dev/null 2>&1; then
  fail "script uploaded without --yes"
fi

echo "static deploy plan ok (7 passes, scoped --delete, append-only media, base-path aware)"

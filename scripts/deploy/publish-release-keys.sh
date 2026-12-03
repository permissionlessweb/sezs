#!/usr/bin/env bash
# Publish the authoritative release-key registry into the bucket.
#
#   scripts/deploy/publish-release-keys.sh deploy/release/authorized-keys.json
#   SEZS_MC_ALIAS=root scripts/deploy/publish-release-keys.sh
#
# Run this with an admin/owner store credential, *not* the broker credential.
# The broker's policy allows it to read `.sezs/*` and forbids it from writing
# there, so the process that publishes a release can never enlarge the set of
# keys allowed to publish.
#
# The file is validated first: every ed25519 key must be exactly 64 hex
# characters, and any unusable key aborts the update instead of being dropped.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

KEYS="${1:-$ROOT/deploy/release/authorized-keys.json}"
BUCKET="${SEZS_RELEASE_BUCKET:-sezs-static}"
OBJECT="${SEZS_RELEASE_KEYS_PATH:-.sezs/authorized-keys.json}"
ALIAS="${SEZS_MC_ALIAS:-root}"
CLI=(node "$ROOT/tools/release/src/cli.mjs")

log() { printf '[publish-release-keys] %s\n' "$*"; }

[ -f "$KEYS" ] || { echo "no key registry at $KEYS" >&2; exit 1; }

TMP="$(mktemp -t sezs-release-keys.XXXXXX.json)"
trap 'rm -f "$TMP"' EXIT

# Validates and writes the canonical document (schema + updated_at) to TMP.
"${CLI[@]}" keys check "$KEYS" --out "$TMP" >/dev/null

log "registry: $KEYS"
log "target:   $ALIAS/$BUCKET/$OBJECT"
mc cp "$TMP" "$ALIAS/$BUCKET/$OBJECT"
mc stat "$ALIAS/$BUCKET/$OBJECT" >/dev/null

REMOTE="$("${CLI[@]}" keys show --broker "${SEZS_BROKER_URL:-http://127.0.0.1:9444}" 2>/dev/null || true)"
if [ -n "$REMOTE" ]; then
  log "broker now serves:"
  printf '%s\n' "$REMOTE" | python3 -c 'import json,sys; d=json.load(sys.stdin); [print("  %-16s %s" % (k["name"], k["pubkey"])) for k in d.get("keys", [])]'
fi

log "done; the broker reads this object on the next verification"

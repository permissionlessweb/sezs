#!/usr/bin/env bash
# Roll a channel pointer back one step through the release broker.
#
#   scripts/deploy/rollback-release.sh --component sezs-docs --channel beta
#   scripts/deploy/rollback-release.sh --component sezs-docs --channel beta --dry-run
#   scripts/deploy/rollback-release.sh --component sezs-app --channel stable --allow-stable
#
# What it does: asks the broker (POST /v1/channels/<component>/<channel>/rollback)
# to point the channel back at the prefix it served before the last promotion.
# Nothing is uploaded or deleted: release objects are immutable, so a rollback
# is only a pointer rewrite (`nginx -t` gated on the broker host).
#
# Limits, by design of the broker:
#   * one step only: the broker keeps a single "previous" prefix per channel
#     (after a site's first signed release, one step back is its legacy path);
#     running this twice swaps back to the release you rolled away from;
#   * no signature is needed (it can only select a prefix a signed promotion
#     already put there), so keep the broker on loopback / behind
#     SEZS_BROKER_TOKEN;
#   * re-promoting an arbitrary older version needs a fresh signed envelope
#     (the old nonce is spent), i.e. the normal release-site.sh --sig path.
#
# stable is refused unless --allow-stable is given.
#
# Env: SEZS_BROKER_URL (default http://127.0.0.1:9444); token from SEZS_BROKER_TOKEN,
#      SEZS_BROKER_TOKEN_FILE, or ~/.config/sezs-release/broker.token.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
CLI=(node "$ROOT/tools/release/src/cli.mjs")

COMPONENT=""
CHANNEL=""
BROKER="${SEZS_BROKER_URL:-http://127.0.0.1:9444}"
ALLOW_STABLE=0
DRY=0

while [ $# -gt 0 ]; do
  case "$1" in
    --component) COMPONENT="$2"; shift 2 ;;
    --channel) CHANNEL="$2"; shift 2 ;;
    --broker) BROKER="$2"; shift 2 ;;
    --allow-stable) ALLOW_STABLE=1; shift ;;
    --dry-run) DRY=1; shift ;;
    -h|--help) sed -n '2,25p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

log() { printf '[rollback-release] %s\n' "$*"; }

case "$COMPONENT" in
  sezs-docs|sezs-app|permissionless-site) ;;
  *) echo "--component must be sezs-docs, sezs-app or permissionless-site" >&2; exit 2 ;;
esac
case "$CHANNEL" in
  canary|beta) ;;
  stable)
    [ "$ALLOW_STABLE" = "1" ] || { echo "refusing to roll back stable without --allow-stable" >&2; exit 2; } ;;
  *) echo "--channel must be canary, beta or stable" >&2; exit 2 ;;
esac

# The CLI sends the broker token itself (SEZS_BROKER_TOKEN, SEZS_BROKER_TOKEN_FILE,
# or ~/.config/sezs-release/broker.token); nothing here handles it.
current() {
  "${CLI[@]}" status --broker "$BROKER" |
    python3 -c 'import json,sys; c=json.load(sys.stdin).get("channels",{}).get(sys.argv[1],{}); print(c.get("prefix",""))' "$COMPONENT/$CHANNEL"
}

BEFORE="$(current)" || { echo "cannot read $BROKER/v1/channels" >&2; exit 1; }
[ -n "$BEFORE" ] || { echo "$COMPONENT/$CHANNEL has no promoted release on $BROKER; nothing to roll back" >&2; exit 1; }
log "broker:  $BROKER"
log "current: $COMPONENT/$CHANNEL -> $BEFORE"

if [ "$DRY" = "1" ]; then
  log "dry run: not calling rollback"
  exit 0
fi

if ! OUT="$("${CLI[@]}" rollback --broker "$BROKER" --component "$COMPONENT" --channel "$CHANNEL" 2>&1)"; then
  printf '%s\n' "$OUT" >&2
  echo "rollback refused (no previous release for this channel, or nginx -t failed)" >&2
  exit 1
fi

AFTER="$(current)"
if [ "$AFTER" = "$BEFORE" ]; then
  echo "rollback reported ok but the channel still points at $BEFORE" >&2
  exit 1
fi
if [ -z "$AFTER" ]; then
  log "rolled back: $COMPONENT/$CHANNEL -> legacy path (it had one signed release; was $BEFORE)"
else
  log "rolled back: $COMPONENT/$CHANNEL -> $AFTER (was $BEFORE)"
fi

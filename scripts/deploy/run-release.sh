#!/usr/bin/env bash
# One signed static-site release, end to end, with automatic rollback:
# prepare -> signing page (phone scan) -> upload + promote through the broker
# -> verify what nginx serves -> roll the channel back if anything is wrong.
#
#   scripts/deploy/run-release.sh --component sezs-docs
#   scripts/deploy/run-release.sh --component permissionless-site --dir ~/pm-dist \
#     --snapshot-urls urls.txt
#
# The signing page listens on 127.0.0.1:$SEZS_SCAN_PORT (default 19555) on this
# machine; tunnel it to the operator's machine and open runs/<v>/url.txt there.
# The broker is reached through an ssh tunnel to the deploy host.
#
# Verification (all must pass, else rollback-release.sh runs at once):
#   * the broker reports the channel at the new prefix;
#   * the deploy host's live.map names it (release-map.path applied it);
#   * every object of the manifest is served by the origin with 200 and the
#     manifest's sha256 (check-served.py, run on the deploy host);
#   * with --snapshot-urls: every listed URL returns the same status, type,
#     location, cache-control and body as just before the promotion
#     (site-snapshot.py; bodies that vary per request are compared without hash).
#
# Env: SEZS_DEPLOY_HOST (ssh alias, default groot2), SEZS_BROKER_PORT (local
# tunnel port, default 19444), SEZS_SCAN_PORT (19555), SEZS_MANIFEST_TTL
# (signing window, default 3300 s, max 3600), SEZS_RUNS_DIR (~/sezs-release-runs).
set -uo pipefail
export PATH=/opt/homebrew/bin:/usr/local/bin:$PATH
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

COMPONENT=""; CHANNEL=beta; DIR=""; SNAP_URLS=""; SCOPE=""; ALLOW_REMOVED=""; VERSION="${SEZS_RELEASE_VERSION:-0.1.0+b$(date +%s)}"
while [ $# -gt 0 ]; do
  case "$1" in
    --component) COMPONENT="$2"; shift 2 ;;
    --channel) CHANNEL="$2"; shift 2 ;;
    --dir) DIR="$2"; shift 2 ;;
    --version) VERSION="$2"; shift 2 ;;
    --snapshot-urls) SNAP_URLS="$2"; shift 2 ;;
    # Content changes under this URL prefix are expected (compare-release rules).
    --changed-scope) SCOPE="$2"; shift 2 ;;
    --allow-removed) ALLOW_REMOVED="$2"; shift 2 ;;
    -h|--help) sed -n '2,30p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done
case "$COMPONENT" in
  sezs-docs) BASE=/alpha/sezs/docs/; CHECK=(--dir-index) ;;
  sezs-app) BASE=/alpha/sezs/; CHECK=(--dir-index) ;;
  # /dist/ serves the whole tree; svg/ there redirects to the svg collections.
  permissionless-site) BASE=/dist/; CHECK=(--skip-prefix svg/) ;;
  *) echo "--component must be sezs-docs, sezs-app or permissionless-site" >&2; exit 2 ;;
esac
[ "$CHANNEL" = stable ] && { echo "stable needs two signers; run release-site.sh by hand" >&2; exit 2; }

HOST="${SEZS_DEPLOY_HOST:-groot2}"
BPORT="${SEZS_BROKER_PORT:-19444}"
export SEZS_BROKER_URL="http://127.0.0.1:$BPORT"
export SEZS_SCAN_PORT="${SEZS_SCAN_PORT:-19555}"
export SEZS_MANIFEST_TTL="${SEZS_MANIFEST_TTL:-3300}"
export SEZS_SCAN_TIMEOUT="${SEZS_SCAN_TIMEOUT:-$((SEZS_MANIFEST_TTL - 60))}"
RUN="${SEZS_RUNS_DIR:-$HOME/sezs-release-runs}/$COMPONENT-$VERSION"
mkdir -p "$RUN"; ln -sfn "$RUN" "$(dirname "$RUN")/latest"
LOG=$RUN/run.log; RES=$RUN/result.log
say() { printf '%s %s\n' "$(date '+%F %T %Z')" "$*" | tee -a "$RES"; }
REMOTE=".sezs-release-check/$COMPONENT-$VERSION"
rsh() { ssh -o BatchMode=yes -o ConnectTimeout=10 "$HOST" "$@"; }   # no -n: stdin carries scripts

ssh -N -o BatchMode=yes -o ExitOnForwardFailure=yes -o ServerAliveInterval=30 -L "$BPORT:127.0.0.1:9444" "$HOST" &
TUN=$!; trap 'kill $TUN 2>/dev/null' EXIT
for _ in $(seq 1 20); do curl -sf -m 2 "$SEZS_BROKER_URL/healthz" >/dev/null && break; sleep 0.5; done
curl -sf -m 2 "$SEZS_BROKER_URL/healthz" >/dev/null || { say "FAIL broker tunnel"; exit 1; }

cd "$ROOT"
say "$COMPONENT/$CHANNEL version $VERSION (repo $(git rev-parse --short HEAD) on $(git branch --show-current))"
DIRARG=(); [ -n "$DIR" ] && DIRARG=(--dir "$DIR")
SEZS_RELEASE_VERSION="$VERSION" scripts/deploy/release-site.sh --component "$COMPONENT" --channel "$CHANNEL" \
  ${DIRARG[@]+"${DIRARG[@]}"} --prepare >>"$LOG" 2>&1 || { say "FAIL prepare (see run.log)"; exit 1; }
M="$ROOT/.release/$COMPONENT-$VERSION.release.json"; cp "$M" "$RUN/manifest.json"
PREFIX=$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["target"]["prefix"])' "$M")
say "manifest objects=$(python3 -c 'import json,sys;print(len(json.load(open(sys.argv[1]))["objects"]))' "$M") digest-input=$M expires=$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["expires_at"])' "$M")"

rsh "mkdir -p $REMOTE" && scp -q "$M" "$HOST:$REMOTE/manifest.json" \
  && scp -q scripts/deploy/check-served.py scripts/deploy/site-snapshot.py "$HOST:$REMOTE/" || { say "FAIL copying checks to $HOST"; exit 1; }
if [ -n "$SNAP_URLS" ]; then
  scp -q "$SNAP_URLS" "$HOST:$REMOTE/urls.txt" || { say "FAIL copying snapshot urls"; exit 1; }
  if [ -n "$ALLOW_REMOVED" ]; then cp "$ALLOW_REMOVED" "$RUN/allow-removed.txt"; else : > "$RUN/allow-removed.txt"; fi
  scp -q "$RUN/allow-removed.txt" "$HOST:$REMOTE/allow-removed.txt" || { say "FAIL copying allow-removed"; exit 1; }
fi
if [ -n "$SCOPE" ]; then
  CMP="compare-release before2.jsonl %s --volatile volatile.jsonl --scope $SCOPE --allow-removed allow-removed.txt"
else
  CMP="compare before2.jsonl %s --volatile volatile.jsonl"
fi

( while ! grep -q "http://127.0.0.1:$SEZS_SCAN_PORT/s/" "$LOG" 2>/dev/null; do sleep 0.5; done
  grep -o "http://127.0.0.1:$SEZS_SCAN_PORT/s/[A-Za-z0-9_-]*" "$LOG" | head -1 > "$RUN/url.txt" ) &
say "signing page on 127.0.0.1:$SEZS_SCAN_PORT (url.txt); waiting up to $SEZS_SCAN_TIMEOUT s for the phone"
if [ -n "$SNAP_URLS" ]; then
  # Baseline while the scan is pending: twice, to learn which bodies vary per request.
  rsh "cd $REMOTE && python3 site-snapshot.py snap --urls urls.txt > before1.jsonl && python3 site-snapshot.py snap --urls urls.txt > before2.jsonl && python3 site-snapshot.py volatile before1.jsonl before2.jsonl > volatile.jsonl && wc -l < volatile.jsonl" \
    > "$RUN/baseline.txt" 2>&1 && say "baseline snapshot: $(wc -l < "$SNAP_URLS" | tr -d ' ') urls, $(tail -1 "$RUN/baseline.txt") vary per request" \
    || { say "FAIL baseline snapshot"; exit 1; }
fi
if SEZS_RELEASE_VERSION="$VERSION" scripts/deploy/release-site.sh --component "$COMPONENT" --channel "$CHANNEL" \
    ${DIRARG[@]+"${DIRARG[@]}"} --manifest "$M" --no-build >>"$LOG" 2>&1; then
  say "signed, uploaded and promoted to $CHANNEL"
else
  say "FAIL release-site (see run.log: expired page, refused signature, or upload error); nothing promoted"; exit 1
fi

FAIL=0
node tools/release/src/cli.mjs status --broker "$SEZS_BROKER_URL" > "$RUN/channels.json" 2>&1
GOT=$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["channels"].get(sys.argv[2],{}).get("prefix",""))' "$RUN/channels.json" "$COMPONENT/$CHANNEL")
[ "$GOT" = "$PREFIX" ] && say "OK broker $COMPONENT/$CHANNEL -> $PREFIX" || { say "FAIL broker channel is '$GOT'"; FAIL=1; }
for _ in $(seq 1 15); do
  rsh "cat /srv/releases/live.map" > "$RUN/live.map.txt" 2>&1
  grep -q "^$COMPONENT/$CHANNEL \"[^\"]*/$PREFIX\";" "$RUN/live.map.txt" && break; sleep 2
done
grep -q "^$COMPONENT/$CHANNEL \"[^\"]*/$PREFIX\";" "$RUN/live.map.txt" && say "OK live.map names $PREFIX" || { say "FAIL live.map (live.map.txt)"; FAIL=1; }
sleep 2
if rsh "cd $REMOTE && python3 check-served.py --manifest manifest.json --base $BASE ${CHECK[*]}" > "$RUN/served.txt" 2>&1; then
  say "OK $(grep '^origin:' "$RUN/served.txt")"
else
  say "FAIL served objects: $(grep -c '^BAD' "$RUN/served.txt") bad (served.txt)"; FAIL=1
fi
grep '^edge' "$RUN/served.txt" | while read -r l; do say "  $l"; done
if [ -n "$SNAP_URLS" ]; then
  if rsh "cd $REMOTE && python3 site-snapshot.py snap --urls urls.txt > after.jsonl && python3 site-snapshot.py $(printf "$CMP" after.jsonl)" > "$RUN/compare.txt" 2>&1; then
    say "OK snapshot: $(tail -1 "$RUN/compare.txt")"
  else
    say "FAIL snapshot: $(tail -1 "$RUN/compare.txt") (compare.txt)"; FAIL=1
  fi
fi

if [ "$FAIL" = 0 ]; then
  say "done: $COMPONENT/$CHANNEL serves $VERSION. Roll back: scripts/deploy/rollback-release.sh --component $COMPONENT --channel $CHANNEL"
  exit 0
fi
say "verification failed: rolling $COMPONENT/$CHANNEL back"
if scripts/deploy/rollback-release.sh --component "$COMPONENT" --channel "$CHANNEL" --broker "$SEZS_BROKER_URL" >>"$RES" 2>&1; then
  sleep 4
  if [ -n "$SNAP_URLS" ]; then
    rsh "cd $REMOTE && python3 site-snapshot.py snap --urls urls.txt > rolledback.jsonl && python3 site-snapshot.py compare before2.jsonl rolledback.jsonl --volatile volatile.jsonl" > "$RUN/rollback-compare.txt" 2>&1 \
      && say "rolled back; site identical to the baseline again" || say "ROLLED BACK BUT SITE STILL DIFFERS (rollback-compare.txt): act now"
  else
    say "rolled back"
  fi
else
  say "ROLLBACK FAILED: act now (see result.log)"
fi
exit 1

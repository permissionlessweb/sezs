#!/usr/bin/env bash
# Swap the backend runtime to a freshly built binary atomically, with a health
# check and rollback. Nothing is overwritten in place, so a half-copied binary
# can never serve traffic.
#
#   scripts/deploy/backend.sh --dryrun
#   SEZS_DEPLOY_HOST=box.example SEZS_DEPLOY_USER=sezs \
#     scripts/deploy/backend.sh --yes
#
# Remote layout (created on first deploy)
#   /srv/sezs/releases/<sha>/{sezs-server,sezs-outpost,sezs-frost-payroll,REVISION}
#   /srv/sezs/current -> releases/<sha>            (atomic symlink swap)
#
# Sequence
#   1. upload into a new releases/<sha>.tmp, then mv to releases/<sha>
#   2. verify the remote binary runs (`--version`/`--help`) before switching
#   3. `ln -s releases/<sha> current.new && mv -T current.new current`
#   4. restart the unit, then poll the local health endpoint through SSH
#   5. on failure, point current back at the previous release and restart
#
# Required env
#   SEZS_DEPLOY_HOST, SEZS_DEPLOY_USER
# Optional
#   SEZS_DEPLOY_ROOT      default /srv/sezs
#   SEZS_SERVICE          default sezs-server
#   SEZS_OUTPOST_SERVICE  default sezs-outpost (empty to skip)
#   SEZS_HEALTH_URL       default http://127.0.0.1:3058/sezs/session/health
#   SEZS_REVISION         default `git rev-parse --short HEAD`
#   SEZS_RESTART_CMD      override the restart command (default systemctl)
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

HOST="${SEZS_DEPLOY_HOST:-}"
USER_NAME="${SEZS_DEPLOY_USER:-sezs}"
DEPLOY_ROOT="${SEZS_DEPLOY_ROOT:-/srv/sezs}"
SERVICE="${SEZS_SERVICE:-sezs-server}"
OUTPOST_SERVICE="${SEZS_OUTPOST_SERVICE:-sezs-outpost}"
HEALTH_URL="${SEZS_HEALTH_URL:-http://127.0.0.1:3058/sezs/session/health}"
REVISION="${SEZS_REVISION:-$(git rev-parse --short HEAD 2>/dev/null || date +%s)}"
YES=0
DRYRUN=""

while [ $# -gt 0 ]; do
  case "$1" in
    --yes) YES=1 ;;
    --dryrun) DRYRUN=1 ;;
    -h|--help) sed -n '2,32p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
  shift
done

log() { printf '[deploy-backend] %s\n' "$*"; }
remote() { ssh -o BatchMode=yes -o ConnectTimeout=10 "$USER_NAME@$HOST" "$@"; }

if [ -z "$HOST" ]; then
  log "no SEZS_DEPLOY_HOST; running as --dryrun"
  DRYRUN=1
fi

for bin in sezs-server sezs-outpost sezs-frost-payroll; do
  if [ ! -x "crates/target/release/$bin" ]; then
    echo "missing crates/target/release/$bin — run: just ci-local rust" >&2
    exit 1
  fi
done

if [ "$YES" != "1" ] && [ -z "$DRYRUN" ]; then
  echo "refusing to deploy without --yes (or use --dryrun)" >&2
  exit 2
fi

REL="$DEPLOY_ROOT/releases/$REVISION"
log "release $REVISION -> $HOST:$REL"

if [ -n "$DRYRUN" ]; then
  cat <<EOF
would run:
  ssh $USER_NAME@$HOST "mkdir -p $DEPLOY_ROOT/releases/$REVISION.tmp"
  rsync -a --delete crates/target/release/{sezs-server,sezs-outpost,sezs-frost-payroll} \\
        $USER_NAME@$HOST:$REL.tmp/
  ssh $USER_NAME@$HOST "echo $REVISION > $REL.tmp/REVISION && mv $REL.tmp $REL"
  ssh $USER_NAME@$HOST "$REL.tmp.../sezs-server --help >/dev/null"   # smoke
  ssh $USER_NAME@$HOST "ln -sfn releases/$REVISION $DEPLOY_ROOT/current.new && mv -T $DEPLOY_ROOT/current.new $DEPLOY_ROOT/current"
  ssh $USER_NAME@$HOST "sudo systemctl restart $SERVICE ${OUTPOST_SERVICE:+$OUTPOST_SERVICE}"
  ssh $USER_NAME@$HOST "curl -fsS $HEALTH_URL"                       # gate
  # rollback on failure: current -> releases/<previous>, restart, report
EOF
  exit 0
fi

command -v rsync >/dev/null || { echo "rsync is required" >&2; exit 1; }

PREV=$(remote "readlink -f '$DEPLOY_ROOT/current' 2>/dev/null || true" || true)
log "previous release: ${PREV:-none}"

remote "mkdir -p '$REL.tmp'"
rsync -az --info=progress2 \
  crates/target/release/sezs-server \
  crates/target/release/sezs-outpost \
  crates/target/release/sezs-frost-payroll \
  "$USER_NAME@$HOST:$REL.tmp/"
remote "printf '%s\n' '$REVISION' > '$REL.tmp/REVISION' && chmod +x '$REL.tmp'/sezs-* && mv '$REL.tmp' '$REL'"

log "smoke-test the uploaded binary"
if ! remote "'$REL/sezs-server' --help >/dev/null 2>&1 || '$REL/sezs-server' --version >/dev/null 2>&1"; then
  echo "uploaded binary does not execute on the host; aborting before the swap" >&2
  exit 1
fi

log "atomic swap"
remote "ln -sfn 'releases/$REVISION' '$DEPLOY_ROOT/current.new' && mv -T '$DEPLOY_ROOT/current.new' '$DEPLOY_ROOT/current'"

restart() {
  if [ -n "${SEZS_RESTART_CMD:-}" ]; then
    remote "$SEZS_RESTART_CMD"
  else
    remote "sudo systemctl restart '$SERVICE'"
    [ -n "$OUTPOST_SERVICE" ] && remote "sudo systemctl restart '$OUTPOST_SERVICE'" || true
  fi
}

healthy() {
  local i
  for i in $(seq 1 30); do
    if remote "curl -fsS --max-time 2 '$HEALTH_URL'" >/dev/null 2>&1; then
      return 0
    fi
    sleep 1
  done
  return 1
}

log "restart + health gate"
restart
if healthy; then
  log "release $REVISION is live"
  remote "ls -1dt '$DEPLOY_ROOT'/releases/* | tail -n +6 | xargs -r rm -rf" || true
  exit 0
fi

echo "health check failed after the swap; rolling back" >&2
if [ -n "$PREV" ] && [ -d "$PREV" ] || remote "[ -d '$PREV' ]"; then
  remote "ln -sfn '${PREV#$DEPLOY_ROOT/}' '$DEPLOY_ROOT/current.new' && mv -T '$DEPLOY_ROOT/current.new' '$DEPLOY_ROOT/current'"
  restart || true
  echo "rolled back to $PREV" >&2
else
  echo "no previous release to roll back to" >&2
fi
exit 1

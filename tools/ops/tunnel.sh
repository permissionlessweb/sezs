#!/usr/bin/env bash
# Open a loopback tunnel to deploy-host so a release can be driven from a laptop.
#
#   tools/ops/tunnel.sh up                 # direct if on the LAN, else via WAN
#   eval "$(tools/ops/tunnel.sh env)"      # export SEZS_BROKER_URL / SEZS_S3_ENDPOINT
#   tools/ops/tunnel.sh exec -- sudo nginx -t
#   tools/ops/tunnel.sh status
#   tools/ops/tunnel.sh down
#
# Host selection, in order:
#   1. --direct / SEZS_TUNNEL_MODE=direct      -> ssh <direct>
#   2. the LAN alias answers                    -> ssh <direct>
#   3. each WAN host in SEZS_TUNNEL_HOSTS:
#        jump mode (default) -> ssh -J <wan> <direct>
#        direct mode         -> ssh <wan>
#
# Defaults: direct `deploy-host`, WAN chain `jump-a jump-b`. The LAN check
# comes first so nothing changes when you are on site; the WAN chain is the
# fallback and tries each host in order (redundancy).
#
# Forwards (local -> remote on deploy-host):
#   19444 -> 9444   release broker
#   19000 -> 9000   MinIO / S3 API
#   13058 -> 3058   sezs-server health
#   19900 -> 9999   broker web page (optional, if enabled)
#
# Nothing is written outside ${TMPDIR}/sezs-tunnel-<user>/.
set -euo pipefail

STATE="${TMPDIR:-/tmp}/sezs-tunnel-${USER:-sezs}"
PIDFILE="$STATE/pid"
PLANFILE="$STATE/plan"
LOG="$STATE/tunnel.log"

DIRECT="${SEZS_TUNNEL_DIRECT:-deploy-host}"
WAN_HOSTS="${SEZS_TUNNEL_HOSTS:-jump-a jump-b}"
MODE="${SEZS_TUNNEL_MODE:-auto}"          # auto | direct
WAN_MODE="${SEZS_TUNNEL_WAN_MODE:-jump}"  # jump | direct
PORTS="${SEZS_TUNNEL_PORTS:-19444:9444 19000:9000 13058:3058 19900:9999}"
DRY=0
SSH_BIN="${SSH_BIN:-ssh}"

CMD="${1:-status}"; shift || true
while [ $# -gt 0 ]; do
  case "$1" in
    --direct) MODE=direct; shift ;;
    --host) DIRECT="${2:?}"; shift 2 ;;
    --via) WAN_HOSTS="${2:?}"; shift 2 ;;
    --wan-mode) WAN_MODE="${2:?}"; shift 2 ;;
    --ports) PORTS="${2:?}"; shift 2 ;;
    --dry-run) DRY=1; shift ;;
    -h|--help) sed -n '2,30p' "$0"; exit 0 ;;
    --) shift; break ;;
    *) break ;;
  esac
done

log() { printf '[tunnel] %s\n' "$*"; }
mkdir -p "$STATE"

reachable() { # ssh args...
  $SSH_BIN -o BatchMode=yes -o ConnectTimeout=5 -o StrictHostKeyChecking=accept-new "$@" true >/dev/null 2>&1
}

# Build the ssh "destination" arguments for the chosen route.
choose_route() {
  local jump=""
  if [ "$MODE" = "direct" ]; then
    printf '%s\n' "$DIRECT"; return 0
  fi
  if reachable "$DIRECT"; then
    printf '%s\n' "$DIRECT"; return 0
  fi
  local wan
  for wan in $WAN_HOSTS; do
    reachable "$wan" || continue
    if [ "$WAN_MODE" = "direct" ]; then
      printf '%s\n' "$wan"; return 0
    fi
    if reachable -J "$wan" "$DIRECT"; then
      printf '%s\n' "-J $wan $DIRECT"; return 0
    fi
  done
  return 1
}

build_forward_args() {
  local pair out=()
  for pair in $PORTS; do
    out+=(-L "127.0.0.1:${pair%%:*}:127.0.0.1:${pair#*:}")
  done
  printf '%s\n' "${out[@]}"
}

port_of() { printf '%s' "${1%%:*}"; }

port_up() {
  local port="$1"
  if command -v nc >/dev/null 2>&1; then
    nc -z -w 1 127.0.0.1 "$port" >/dev/null 2>&1
  else
    (exec 3<>"/dev/tcp/127.0.0.1/$port") >/dev/null 2>&1
  fi
}

running() {
  [ -f "$PIDFILE" ] && kill -0 "$(cat "$PIDFILE" 2>/dev/null || echo 0)" 2>/dev/null
}

print_env() {
  local pair port
  echo "export SEZS_BROKER_URL=http://127.0.0.1:$(port_of 19444:9444)"
  echo "export SEZS_S3_ENDPOINT=http://127.0.0.1:$(port_of 19000:9000)"
  echo "export SEZS_HEALTH_URL=http://127.0.0.1:$(port_of 13058:3058)/sezs/session/health"
}

case "$CMD" in
  up)
    if running; then
      log "already up (pid $(cat "$PIDFILE"))"; print_env; exit 0
    fi
    route="$(choose_route)" || {
      cat >&2 <<EOF
[tunnel] no route to $DIRECT.
  tried LAN: $DIRECT
  tried WAN: $WAN_HOSTS (mode=$WAN_MODE)
  Set them explicitly, for example:
    SEZS_TUNNEL_HOSTS="jump-a jump-b" tools/ops/tunnel.sh up
    SEZS_TUNNEL_WAN_MODE=direct tools/ops/tunnel.sh up
  Or add the aliases to ~/.ssh/config.
EOF
      exit 1
    }
    fwd=()
    while IFS= read -r line; do fwd+=("$line"); done < <(build_forward_args)
    # shellcheck disable=SC2206
    dest=( $route )
    ssh_cmd=("$SSH_BIN" -N -o ExitOnForwardFailure=yes -o ServerAliveInterval=30
             -o ServerAliveCountMax=3 "${fwd[@]}" "${dest[@]}")
    printf '%s\n' "${ssh_cmd[*]}" >"$PLANFILE"
    if [ "$DRY" = "1" ]; then
      echo "${ssh_cmd[*]}"; exit 0
    fi
    log "route: ${route}"
    nohup "${ssh_cmd[@]}" >"$LOG" 2>&1 &
    echo $! >"$PIDFILE"
    for _ in $(seq 1 20); do
      ok=1
      for pair in $PORTS; do port_up "$(port_of "$pair")" || ok=0; done
      [ "$ok" = "1" ] && break
      sleep 0.5
    done
    if ! running; then
      log "tunnel died; log follows"; tail -5 "$LOG" >&2 || true; exit 1
    fi
    log "up (pid $(cat "$PIDFILE"))"
    print_env
    ;;
  down)
    if running; then
      kill "$(cat "$PIDFILE")" 2>/dev/null || true
      for _ in $(seq 1 10); do running || break; sleep 0.2; done
      log "down"
    else
      log "not running"
    fi
    rm -f "$PIDFILE" "$PLANFILE"
    ;;
  status)
    if running; then
      log "up (pid $(cat "$PIDFILE"))"
      [ -f "$PLANFILE" ] && printf '  %s\n' "$(cat "$PLANFILE")"
      for pair in $PORTS; do
        if port_up "$(port_of "$pair")"; then printf '  ok   %s\n' "$pair"; else printf '  down %s\n' "$pair"; fi
      done
    else
      log "not running"
      exit 1
    fi
    ;;
  env)
    print_env
    ;;
  print-cmd)
    route="$(choose_route)" || { log "no route"; exit 1; }
    fwd=()
    while IFS= read -r line; do fwd+=("$line"); done < <(build_forward_args)
    # shellcheck disable=SC2206
    dest=( $route )
    echo "$SSH_BIN -N -o ExitOnForwardFailure=yes -o ServerAliveInterval=30 ${fwd[*]} ${dest[*]}"
    ;;
  exec)
    route="$(choose_route)" || { log "no route"; exit 1; }
    # shellcheck disable=SC2206
    dest=( $route )
    exec "$SSH_BIN" -o BatchMode=yes -o ConnectTimeout=10 "${dest[@]}" -- "$@"
    ;;
  *)
    sed -n '2,30p' "$0"; exit 2 ;;
esac

#!/usr/bin/env bash
# Open a loopback tunnel to the deploy host so a release can be driven remotely.
#
#   tools/ops/tunnel.sh up                 # direct if on the LAN, else via WAN
#   eval "$(tools/ops/tunnel.sh env)"      # export SEZS_BROKER_URL / SEZS_S3_ENDPOINT
#   tools/ops/tunnel.sh exec -- sudo nginx -t
#   tools/ops/tunnel.sh status
#   tools/ops/tunnel.sh down
#
# The host comes from SEZS_TUNNEL_HOST, or from ~/.config/sezs/deploy.env
# (not in the repo). Any routing belongs in your ssh config: if the alias
# needs a jump host, put `ProxyJump` there, or set SEZS_TUNNEL_JUMP.
#
# Forwards (local -> remote on the deploy host):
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

# Local, untracked defaults (host alias, jump host, ports). An explicit
# environment variable always wins over the file.
_cfg="${XDG_CONFIG_HOME:-$HOME/.config}/sezs/deploy.env"
if [ -f "$_cfg" ]; then
  while IFS='=' read -r _k _v; do
    case "$_k" in ''|'#'*) continue ;; esac
    [ -n "$(eval "printf '%s' \"\${$_k:-}\"")" ] || export "$_k=$_v"
  done <"$_cfg"
fi
unset _cfg _k _v
DIRECT="${SEZS_TUNNEL_HOST:-}"
JUMP="${SEZS_TUNNEL_JUMP:-}"
MODE="${SEZS_TUNNEL_MODE:-auto}"          # auto | direct
PORTS="${SEZS_TUNNEL_PORTS:-19444:9444 19000:9000 13058:3058 19900:9999}"
DRY=0
# macOS rejects LAN connections from the Homebrew ssh build (local-network
# policy) while the system one works; prefer it when present.
if [ -z "${SSH_BIN:-}" ] && [ -x /usr/bin/ssh ]; then SSH_BIN=/usr/bin/ssh; fi
SSH_BIN="${SSH_BIN:-ssh}"

CMD="${1:-status}"; shift || true
while [ $# -gt 0 ]; do
  case "$1" in
    --direct) MODE=direct; shift ;;
    --host) DIRECT="${2:?}"; shift 2 ;;
    --jump) JUMP="${2:?}"; shift 2 ;;
    --ports) PORTS="${2:?}"; shift 2 ;;
    --dry-run) DRY=1; shift ;;
    -h|--help) sed -n '2,30p' "$0"; exit 0 ;;
    --) shift; break ;;
    *) break ;;
  esac
done

# Diagnostics go to stderr so stdout stays machine-readable (env, print-cmd).
log() { printf '[tunnel] %s\n' "$*" >&2; }
mkdir -p "$STATE"

reachable() { # ssh args...
  $SSH_BIN -o BatchMode=yes -o ConnectTimeout=5 -o StrictHostKeyChecking=accept-new "$@" true >/dev/null 2>&1
}

# Build the ssh "destination" arguments for the chosen route.
choose_route() {
  if [ -z "$DIRECT" ]; then
    printf '[tunnel] no host configured. Set SEZS_TUNNEL_HOST (or ~/.config/sezs/deploy.env).\n' >&2
    return 1
  fi
  if [ -n "$JUMP" ]; then
    reachable -J "$JUMP" "$DIRECT" || return 1
    printf '%s\n' "-J $JUMP $DIRECT"
    return 0
  fi
  reachable "$DIRECT" || return 1
  printf '%s\n' "$DIRECT"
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
  host: $DIRECT${JUMP:+ (jump $JUMP)}
  Check the alias in ~/.ssh/config, or set SEZS_TUNNEL_HOST.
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

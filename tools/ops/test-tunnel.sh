#!/usr/bin/env bash
# Route-selection tests for tools/ops/tunnel.sh, with a stub ssh.
#
#   tools/ops/test-tunnel.sh
#
# Covers: LAN wins, WAN jump fallback, second WAN host, direct WAN mode, and
# the no-route error. No network and no real ssh are involved.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TUNNEL="$ROOT/tools/ops/tunnel.sh"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/sezs-tunnel-test-XXXX")"
trap 'rm -rf "$WORK"' EXIT

cat >"$WORK/ssh" <<'STUB'
#!/usr/bin/env bash
# Arguments look like: -o ... [-J wan] deploy-host true
printf '%s\n' "$*" >> "$STUB_LOG"
args="$*"
case "$args" in
  *" -J "*) jump=1 ;;
  *) jump=0 ;;
esac
lan=0
case "$args" in *" deploy-host true") lan=1 ;; esac
if [ "$jump" = "0" ] && [ "$lan" = "1" ] && [ "${BLOCK_LAN:-0}" = "1" ]; then exit 255; fi
if [ "$jump" = "1" ]; then
  [ "${BLOCK_JUMP_ALL:-0}" = "1" ] && exit 255
  [ -n "${BLOCK_JUMP:-}" ] && case "$args" in *"-J $BLOCK_JUMP "*) exit 255 ;; esac
fi
exit 0
STUB
chmod +x "$WORK/ssh"

fail=0
check() { # name expected actual
  if [ "$2" = "$3" ]; then
    printf '  ok   %s\n' "$1"
  else
    printf '  FAIL %s\n    want: %s\n    got:  %s\n' "$1" "$2" "$3" >&2
    fail=1
  fi
}

mkdir -p "$WORK/tmp"

route() { # env pairs...
  : >"$WORK/log"
  env TMPDIR="$WORK/tmp" SSH_BIN="$WORK/ssh" STUB_LOG="$WORK/log" "$@" \
    bash "$TUNNEL" print-cmd 2>/dev/null
}

out=$(route BLOCK_LAN=0)
case "$out" in *" deploy-host") check "LAN wins, no jump" 1 1 ;; *) check "LAN wins, no jump" 1 0 ;; esac
grep -q -- "-J" "$WORK/log" && check "LAN route has no -J" 0 1 || check "LAN route has no -J" 0 0

out=$(route BLOCK_LAN=1)
case "$out" in *"-J jump-a deploy-host"*) check "jump via jump-a" 1 1 ;; *) check "jump via jump-a" 1 0 ;; esac

out=$(route BLOCK_LAN=1 BLOCK_JUMP=jump-a)
case "$out" in *"-J jump-b deploy-host"*) check "second WAN host is used" 1 1 ;; *) check "second WAN host is used" 1 0 ;; esac

out=$(route BLOCK_LAN=1 SEZS_TUNNEL_WAN_MODE=direct)
case "$out" in *"jump-a") check "direct WAN mode" 1 1 ;; *) check "direct WAN mode" 1 0 ;; esac

if route BLOCK_LAN=1 BLOCK_JUMP_ALL=1 >/dev/null 2>&1; then
  check "no route exits non-zero" 1 0
else
  check "no route exits non-zero" 1 1
fi

out=$(TMPDIR="$WORK/tmp" bash "$TUNNEL" env)
case "$out" in *"SEZS_BROKER_URL=http://127.0.0.1:19444"*) check "env broker" 1 1 ;; *) check "env broker" 1 0 ;; esac
case "$out" in *"SEZS_S3_ENDPOINT=http://127.0.0.1:19000"*) check "env s3" 1 1 ;; *) check "env s3" 1 0 ;; esac

mkdir -p "$WORK/tmp"
if TMPDIR="$WORK/tmp" bash "$TUNNEL" status >/dev/null 2>&1; then
  check "status when down exits non-zero" 1 0
else
  check "status when down exits non-zero" 1 1
fi
TMPDIR="$WORK/tmp" bash "$TUNNEL" down >/dev/null
check "down is a no-op when not running" 0 0

if [ "$fail" -ne 0 ]; then
  echo "tunnel route tests failed" >&2
  exit 1
fi
echo "tunnel route tests ok"

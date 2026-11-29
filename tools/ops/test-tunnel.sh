#!/usr/bin/env bash
# Route-selection tests for tools/ops/tunnel.sh, with a stub ssh.
#
#   tools/ops/test-tunnel.sh
#
# Covers: missing host, direct route, jump route, unreachable, env output, and
# idle status/down. No network and no real ssh are involved.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TUNNEL="$ROOT/tools/ops/tunnel.sh"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/sezs-tunnel-test-XXXX")"
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$WORK/tmp" "$WORK/config/sezs"

cat >"$WORK/ssh" <<'STUB'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "$STUB_LOG"
args="$*"
case "$args" in
  *" -J "*) kind=jump ;;
  *) kind=direct ;;
esac
if [ "$kind" = "direct" ] && [ "${BLOCK_HOST:-0}" = "1" ]; then exit 255; fi
if [ "$kind" = "jump" ] && [ "${BLOCK_JUMP:-0}" = "1" ]; then exit 255; fi
exit 0
STUB
chmod +x "$WORK/ssh"

fail=0
check() { # name expected actual
  if [ "$2" = "$3" ]; then printf '  ok   %s\n' "$1"; else
    printf '  FAIL %s\n    want: %s\n    got:  %s\n' "$1" "$2" "$3" >&2; fail=1; fi
}

route() { # env pairs
  : >"$WORK/log"
  env TMPDIR="$WORK/tmp" XDG_CONFIG_HOME="$WORK/config" SSH_BIN="$WORK/ssh" STUB_LOG="$WORK/log" "$@" \
    bash "$TUNNEL" print-cmd 2>/dev/null
}

out=$(route SEZS_TUNNEL_HOST=) || true
[ -z "$out" ] && check "missing host produces no route" 1 1 || check "missing host produces no route" 1 0

out=$(route SEZS_TUNNEL_HOST=deploy-host)
case "$out" in *" deploy-host") check "direct route" 1 1 ;; *) check "direct route" 1 0 ;; esac
grep -q -- "-J" "$WORK/log" && check "direct route has no -J" 0 1 || check "direct route has no -J" 0 0

out=$(route SEZS_TUNNEL_HOST=deploy-host SEZS_TUNNEL_JUMP=jump-host BLOCK_HOST=1)
case "$out" in *"-J jump-host deploy-host"*) check "jump route" 1 1 ;; *) check "jump route" 1 0 ;; esac

if route SEZS_TUNNEL_HOST=deploy-host SEZS_TUNNEL_JUMP=jump-host BLOCK_JUMP=1 >/dev/null 2>&1; then
  check "unreachable exits non-zero" 1 0
else
  check "unreachable exits non-zero" 1 1
fi

# Host from the untracked config file.
printf 'SEZS_TUNNEL_HOST=from-config\n' >"$WORK/config/sezs/deploy.env"
out=$(env TMPDIR="$WORK/tmp" XDG_CONFIG_HOME="$WORK/config" SSH_BIN="$WORK/ssh" STUB_LOG="$WORK/log" \
      bash "$TUNNEL" print-cmd)
case "$out" in *" from-config") check "host from ~/.config file" 1 1 ;; *) check "host from ~/.config file" 1 0 ;; esac

out=$(env TMPDIR="$WORK/tmp" XDG_CONFIG_HOME="$WORK/config" bash "$TUNNEL" env)
case "$out" in *"SEZS_BROKER_URL=http://127.0.0.1:19444"*) check "env broker" 1 1 ;; *) check "env broker" 1 0 ;; esac
case "$out" in *"SEZS_S3_ENDPOINT=http://127.0.0.1:19000"*) check "env s3" 1 1 ;; *) check "env s3" 1 0 ;; esac

if TMPDIR="$WORK/tmp" XDG_CONFIG_HOME="$WORK/config" bash "$TUNNEL" status >/dev/null 2>&1; then
  check "status when down exits non-zero" 1 0
else
  check "status when down exits non-zero" 1 1
fi
TMPDIR="$WORK/tmp" XDG_CONFIG_HOME="$WORK/config" bash "$TUNNEL" down >/dev/null
check "down is a no-op when not running" 0 0

if [ "$fail" -ne 0 ]; then echo "tunnel route tests failed" >&2; exit 1; fi
echo "tunnel route tests ok"

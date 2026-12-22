#!/usr/bin/env bash
# Start the local profile. groot2 and hosted refuse. Does not deploy,
# push, or read a secret value. A missing linux ELF stops before the
# server image build; mail can still come up.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
profile=${1:?usage: stack-up local}
if [ "$profile" != local ]; then
  echo "stack-up: $profile apply is false" >&2
  exit 1
fi
if [ -d /tmp/sezs-e2e.lock ]; then
  echo "stack-up: /tmp/sezs-e2e.lock is held" >&2
  exit 1
fi
python3 "$root/deploy/stackgen.py" --check

base="${TMPDIR:-/tmp}/sezs-stack-local"
mkdir -p "$base/secrets" "$base/mail/guest" "$base/wallet" "$base/state"
chmod 700 "$base" "$base/secrets" "$base/wallet" "$base/state" "$base/mail"
mint() { # path
  [ -f "$1" ] || python3 -c 'import os,secrets,sys; fd=os.open(sys.argv[1], os.O_WRONLY|os.O_CREAT|os.O_TRUNC, 0o600); os.write(fd, secrets.token_hex(32).encode()); os.close(fd)' "$1"
  chmod 600 "$1"
}
mint "$base/secrets/session"
mint "$base/secrets/watcher-token"

export SEZS_STACK_UID="$(id -u)" SEZS_STACK_GID="$(id -g)"
export SEZS_STACK_SECRET_DIR="$base/secrets"
export SEZS_STACK_MAIL_DIR="$base/mail/guest"
export SEZS_STACK_WALLET_DIR="$base/wallet"
export SEZS_STACK_STATE_DIR="$base/state"
export SEZS_HOST_LWD_PORT="${SEZS_HOST_LWD_PORT:-}"

compose=(docker compose -f "$root/deploy/compose/docker-compose.yml")
"${compose[@]}" up -d --wait --build mail-guest mail-usher

elf=1
for bin in sezs-server sezs-zec-watcher; do
  f="$root/build/out/linux/$bin"
  if [ ! -f "$f" ] || ! file -b "$f" | grep -q 'ELF' || ! file -b "$f" | grep -Eq 'aarch64|ARM'; then
    echo "stack-up: $f is not a linux arm64 ELF" >&2
    elf=0
  fi
done
if [ "$elf" != 1 ]; then
  echo "stack-up: mail is up. server and watcher images were not built. just pipeline on this host emits Mach-O, and Docker is linux." >&2
  exit 2
fi
if [ ! -s "$base/secrets/ufvk" ]; then
  echo "stack-up: $base/secrets/ufvk is missing. The viewing key is not minted here." >&2
  "${compose[@]}" up -d --wait --build server
  exit 0
fi
chmod 600 "$base/secrets/ufvk"
"${compose[@]}" up -d --wait --build server watcher

#!/usr/bin/env bash
# Point the e2e env at the generated local stack.
# mail: compose usher on 127.0.0.1:2525. server: linux images only.
# Does not print secret values and does not mint a viewing key.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
cmd=${1:?mail|server|down}
file="$repo/deploy/compose/docker-compose.yml"

exports() { # e2e root
  local e2e="$1"
  mkdir -p "$e2e/secrets" "$e2e/mail/guest" "$e2e/stack-wallet" "$e2e/state"
  chmod 700 "$e2e/secrets" "$e2e/stack-wallet" "$e2e/state" "$e2e/mail"
  if [ -f "$e2e/keys/watcher.token" ]; then
    cp "$e2e/keys/watcher.token" "$e2e/secrets/watcher-token"
    chmod 600 "$e2e/secrets/watcher-token"
  fi
  if [ ! -f "$e2e/secrets/session" ]; then
    python3 -c 'import os,secrets,sys; fd=os.open(sys.argv[1], os.O_WRONLY|os.O_CREAT|os.O_TRUNC, 0o600); os.write(fd, secrets.token_hex(32).encode()); os.close(fd)' "$e2e/secrets/session"
  fi
  chmod 600 "$e2e/secrets/session"
  export SEZS_STACK_UID="$(id -u)" SEZS_STACK_GID="$(id -g)"
  export SEZS_STACK_SECRET_DIR="$e2e/secrets"
  export SEZS_STACK_MAIL_DIR="$e2e/mail/guest"
  export SEZS_STACK_WALLET_DIR="$e2e/stack-wallet"
  export SEZS_STACK_STATE_DIR="$e2e/state"
}

case "$cmd" in
  mail)
    e2e=${2:?root}
    exports "$e2e"
    docker compose -f "$file" up -d --wait --build mail-guest mail-usher
    printf '%s\n' sezs-local >"$e2e/stack.marker"
    python3 - "$e2e/mail.json" "$e2e/mail/guest" <<'PY'
import json, sys
out, maildir = sys.argv[1], sys.argv[2]
json.dump({
    "smtpUrl": "smtp://127.0.0.1:2525",
    "from": "sezs@usher.e2e.local",
    "usherMta": {"container": "sezs-local-mail-usher-1", "hostname": "mail.usher.e2e.local", "port": 2525},
    "guestMx": {"container": "sezs-local-mail-guest-1", "hostname": "mail-guest"},
    "guestDomain": "guest.e2e.local",
    "guestMaildir": maildir,
    "network": "sezs-local",
    "image": "sezs-mail:local",
}, open(out, "w"), indent=2)
PY
    ;;
  server)
    e2e=${2:?root}
    event=${3:?event}
    contract=${4:?contract}
    lcd=${5:?lcd}
    web=${SEZS_STACK_WEB:?}
    for bin in sezs-server sezs-zec-watcher; do
      f="$repo/build/out/linux/$bin"
      file -b "$f" | grep -q 'ELF' && file -b "$f" | grep -Eq 'aarch64|ARM' \
        || { echo "env-stack: $f is not a linux arm64 ELF" >&2; exit 1; }
    done
    exports "$e2e"
    python3 - "$e2e" "$event" "$contract" "$lcd" "$web" <<'PY'
import json, os, shutil, sys, urllib.request
from urllib.parse import urlparse
e2e, event, contract, lcd, web = sys.argv[1:6]
z = json.load(open(os.path.join(e2e, "zec.json")))
src = z["eventUfvkFile"]
dst = os.path.join(e2e, "secrets", "ufvk")
shutil.copyfile(src, dst)
os.chmod(dst, 0o600)
lwd = urlparse(z["lightwalletd"])
if lwd.hostname not in ("127.0.0.1", "localhost") or not lwd.port:
    raise SystemExit("env-stack: lightwalletd is not a loopback port")
rpc = urlparse(z["rpc"])
if rpc.username or rpc.password or rpc.hostname not in ("127.0.0.1", "localhost"):
    raise SystemExit("env-stack: zcash rpc is not a bare loopback url")
body = b'{"jsonrpc":"1.0","id":1,"method":"getblockcount","params":[]}'
req = urllib.request.Request(z["rpc"], data=body, headers={"content-type": "application/json"})
tip = json.load(urllib.request.urlopen(req, timeout=30))["result"]
def host(url):
    return url.replace("127.0.0.1", "host.docker.internal").replace("localhost", "host.docker.internal")
srv = "http://127.0.0.1:3058"
text = f"""services:
  server:
    environment:
      SEZS_EVENT_CONTRACT: "{contract}"
      SEZS_EVENT_ID: "{event}"
      SEZS_LCD: "{host(lcd)}"
      SEZS_EMAIL_ENABLE: "1"
      SEZS_EMAIL_PROVIDER: smtp
      SEZS_EMAIL_SMTP_URL: smtp://mail-usher:25
      SEZS_EMAIL_FROM: sezs@usher.e2e.local
      SEZS_TICKET_RAILS: zec
      SEZS_TICKET_ZEC_DEST: "{z['eventUa']}"
      SEZS_ZEC_PRICE_SOURCE: fixed:40
      SEZS_ALLOWED_ORIGINS: "{web},{srv}"
      SEZS_EMAIL_ALLOWED_ORIGINS: "{web},{srv}"
      SEZS_COOKIE_SECURE: "0"
      SEZS_SPLASH_APP: "{web}"
      SEZS_HOST_LWD_PORT: "{lwd.port}"
  watcher:
    environment:
      SEZS_WATCHER_BIRTHDAY: "{tip}"
      SEZS_WATCHER_POLL_SECS: "2"
"""
path = os.path.join(e2e, "stack.override.yml")
fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
os.write(fd, text.encode())
os.close(fd)
open(os.path.join(e2e, "stack.lwd-port"), "w").write(str(lwd.port) + "\n")
PY
    export SEZS_HOST_LWD_PORT="$(cat "$e2e/stack.lwd-port")"
    docker compose -f "$file" -f "$e2e/stack.override.yml" up -d --wait --build server watcher
    ;;
  down)
    e2e=${2:?root}
    [ -f "$e2e/stack.marker" ] || exit 0
    exports "$e2e" 2>/dev/null || true
    docker compose -f "$file" -f "$e2e/stack.override.yml" down --remove-orphans >/dev/null 2>&1 \
      || docker compose -f "$file" down --remove-orphans >/dev/null 2>&1 \
      || true
    ;;
  *) echo "usage: env-stack.sh mail|server|down <root> ..." >&2; exit 2 ;;
esac

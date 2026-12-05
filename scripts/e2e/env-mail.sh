#!/usr/bin/env bash
# Mail for the e2e env: two real Postfix MTAs talking SMTP to each other.
#
#   env-mail.sh up <root> <id>   -> writes <root>/mail.json
#
#   sezs-server --SMTP--> usher MTA (mail.usher.e2e.local, host 127.0.0.1:<port>)
#               --SMTP--> guest MX  (mx.guest.e2e.local) -> Maildir per guest
#
# Guests use their own subdomain: <name>@<name>.guest.e2e.local. The guest
# Maildirs are bind-mounted at <root>/mail/guest so tests read the mailbox the
# way a mail client would. Containers and the network carry "sezs-e2e-<id>" so
# env.sh down removes them.
set -euo pipefail
export PATH="/usr/local/bin:/opt/homebrew/bin:$PATH"
cmd="${1:?up}"; root="${2:?root}"; id="${3:?id}"
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo=$(cd "$here/../.." && pwd)
# Tag by content so an edited Dockerfile/entrypoint is always rebuilt.
IMAGE="${SEZS_E2E_MAIL_IMAGE:-sezs-e2e-postfix:$(cat "$repo/e2e/mail/"* | shasum -a 256 | cut -c1-12)}"
GUEST_DOMAIN="${SEZS_E2E_GUEST_DOMAIN:-guest.e2e.local}"
net="sezs-e2e-$id-mail"
mx="sezs-e2e-$id-mx-guest"
mta="sezs-e2e-$id-mta-usher"

free_port() { python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1])'; }

smtp_ready() { # host port
  python3 - "$1" "$2" <<'PY'
import socket, sys
try:
    s = socket.create_connection((sys.argv[1], int(sys.argv[2])), timeout=2)
    ok = s.recv(256).startswith(b"220")
    s.sendall(b"QUIT\r\n"); s.close()
    sys.exit(0 if ok else 1)
except Exception:
    sys.exit(1)
PY
}

case "$cmd" in
  up)
    if ! docker image inspect "$IMAGE" >/dev/null 2>&1; then
      docker build -q -t "$IMAGE" "$repo/e2e/mail" >/dev/null
    fi
    mkdir -p "$root/mail/guest"
    chmod 700 "$root/mail"
    docker network create "$net" >/dev/null
    docker run -d --name "$mx" --network "$net" --network-alias "mx.$GUEST_DOMAIN" \
      -e MAIL_ROLE=guest -e MAIL_HOSTNAME="mx.$GUEST_DOMAIN" -e GUEST_DOMAIN="$GUEST_DOMAIN" \
      -v "$root/mail/guest:/var/mail/vhosts" "$IMAGE" >/dev/null
    port=$(free_port)
    docker run -d --name "$mta" --network "$net" --network-alias "mail.usher.e2e.local" \
      -e MAIL_ROLE=usher -e MAIL_HOSTNAME="mail.usher.e2e.local" -e MAIL_ORIGIN="usher.e2e.local" \
      -e GUEST_DOMAIN="$GUEST_DOMAIN" -e GUEST_MX="mx.$GUEST_DOMAIN" \
      -p "127.0.0.1:$port:25" "$IMAGE" >/dev/null
    i=0
    until smtp_ready 127.0.0.1 "$port"; do
      i=$((i + 1)); [ "$i" -lt 60 ] || { docker logs "$mta" >&2 || true; echo "usher MTA did not answer" >&2; exit 1; }
      sleep 0.5
    done
    python3 - "$root/mail.json" "$port" "$root/mail/guest" "$GUEST_DOMAIN" "$mta" "$mx" "$net" "$IMAGE" <<'PY'
import json, sys
out, port, maildir, dom, mta, mx, net, image = sys.argv[1:9]
json.dump({"smtpUrl": f"smtp://127.0.0.1:{port}", "from": "sezs@usher.e2e.local",
           "usherMta": {"container": mta, "hostname": "mail.usher.e2e.local", "port": int(port)},
           "guestMx": {"container": mx, "hostname": f"mx.{dom}"},
           "guestDomain": dom, "guestMaildir": maildir, "network": net, "image": image},
          open(out, "w"), indent=2)
PY
    ;;
  logs)
    docker logs "$mta" >"$root/logs/mta-usher.log" 2>&1 || true
    docker logs "$mx" >"$root/logs/mx-guest.log" 2>&1 || true
    ;;
  *) echo "usage: env-mail.sh up|logs <root> <id>" >&2; exit 2 ;;
esac

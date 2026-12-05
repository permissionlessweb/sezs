#!/bin/sh
# Postfix pipe(8) delivery agent for the guest MX: stores the message in the
# recipient's Maildir at /var/mail/vhosts/<domain>/<local>/ (tmp -> new, the
# Maildir protocol). Recipient is validated; anything odd is a permanent fail.
set -eu
rcpt=$(printf '%s' "${1:-}" | tr 'A-Z' 'a-z')
case "$rcpt" in
  *[!a-z0-9.@-]*|*..*|@*|*@|"") echo "bad recipient" >&2; exit 67 ;;
esac
local_part=${rcpt%@*}; domain=${rcpt#*@}
base="/var/mail/vhosts/$domain/$local_part"
mkdir -p "$base/tmp" "$base/new" "$base/cur"
name="$(date +%s).$$.$(hostname)"
cat > "$base/tmp/$name"
mv "$base/tmp/$name" "$base/new/$name"

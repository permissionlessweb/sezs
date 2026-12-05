#!/bin/sh
# Configure Postfix for MAIL_ROLE (usher|guest) and run it in the foreground.
set -eu
: "${MAIL_ROLE:?MAIL_ROLE=usher|guest}"
: "${MAIL_HOSTNAME:?}"
GUEST_DOMAIN="${GUEST_DOMAIN:-guest.e2e.local}"
pc() { postconf -e "$@"; }

pc "compatibility_level = 3.6" \
   "myhostname = $MAIL_HOSTNAME" \
   "inet_interfaces = all" \
   "inet_protocols = ipv4" \
   "maillog_file = /dev/stdout" \
   "alias_maps =" "alias_database =" \
   "smtputf8_enable = no" \
   "smtp_host_lookup = native" \
   "smtpd_banner = \$myhostname ESMTP" \
   "mynetworks = 127.0.0.0/8 10.0.0.0/8 172.16.0.0/12 192.168.0.0/16"
# postlogd so maillog_file works without syslog
grep -q '^postlog' /etc/postfix/master.cf || \
  printf 'postlog   unix-dgram n  -       n       -       1       postlogd\n' >> /etc/postfix/master.cf

case "$MAIL_ROLE" in
  usher)
    : "${GUEST_MX:?}"
    # Accept submissions from the env (published on host loopback only) and
    # relay them to the guest MX over SMTP. Every other destination is refused.
    printf '.%s smtp:[%s]:25\n%s smtp:[%s]:25\n' "$GUEST_DOMAIN" "$GUEST_MX" "$GUEST_DOMAIN" "$GUEST_MX" > /etc/postfix/transport
    postmap lmdb:/etc/postfix/transport
    pc "myorigin = ${MAIL_ORIGIN:-usher.e2e.local}" \
       "mydestination =" \
       "relay_domains = $GUEST_DOMAIN" \
       "parent_domain_matches_subdomains = relay_domains,transport_maps" \
       "transport_maps = lmdb:/etc/postfix/transport" \
       "default_transport = error:this e2e MTA only delivers to $GUEST_DOMAIN" \
       "smtpd_relay_restrictions = permit_mynetworks, reject" \
       "smtpd_recipient_restrictions = permit_mynetworks, reject"
    ;;
  guest)
    # Any <name>.guest.e2e.local (and the bare domain) is accepted; the pipe(8)
    # agent stores each message in <domain>/<local>/ Maildir under
    # /var/mail/vhosts (bind-mounted for the test runner).
    esc=$(printf '%s' "$GUEST_DOMAIN" | sed 's/\./\\./g')
    printf '/^([a-z0-9-]+\\.)*%s$/ OK\n' "$esc" > /etc/postfix/vdomains
    printf '/^[a-z0-9.-]+@([a-z0-9-]+\\.)*%s$/ OK\n' "$esc" > /etc/postfix/vrcpt
    mkdir -p /var/mail/vhosts
    chown maildlv /var/mail/vhosts 2>/dev/null || true
    grep -q '^maildir ' /etc/postfix/master.cf || \
      printf 'maildir   unix  -       n       n       -       -       pipe\n  flags=DRhu user=maildlv argv=/usr/local/bin/deliver-maildir ${recipient}\n' >> /etc/postfix/master.cf
    pc "mydestination =" \
       "virtual_mailbox_domains = regexp:/etc/postfix/vdomains" \
       "virtual_mailbox_maps = regexp:/etc/postfix/vrcpt" \
       "virtual_transport = maildir" \
       "maildir_destination_recipient_limit = 1" \
       "smtpd_relay_restrictions = reject_unauth_destination" \
       "smtpd_recipient_restrictions = reject_unauth_destination"
    ;;
  *) echo "unknown MAIL_ROLE $MAIL_ROLE" >&2; exit 2 ;;
esac
postfix check
exec postfix start-fg

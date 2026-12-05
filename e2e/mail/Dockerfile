# Postfix MTA for the ephemeral e2e env (scripts/e2e/env-mail.sh).
# One image, two roles (MAIL_ROLE):
#   usher  the event's outbound MTA: sezs-server submits sign-in mail here, and it
#          relays over SMTP to the guest domain's MX. Nothing else is deliverable.
#   guest  the guest domain's MX: accepts mail for <name>.guest.e2e.local and
#          stores it in per-guest Maildirs (pipe(8) agent deliver-maildir.sh,
#          bind-mounted for the test runner).
FROM alpine:3.20
RUN apk add --no-cache postfix \
 && addgroup -g 5000 maildlv && adduser -D -H -u 5000 -G maildlv -s /sbin/nologin maildlv
COPY entrypoint.sh /entrypoint.sh
COPY deliver-maildir.sh /usr/local/bin/deliver-maildir
RUN chmod 0755 /entrypoint.sh /usr/local/bin/deliver-maildir
EXPOSE 25
ENTRYPOINT ["/entrypoint.sh"]

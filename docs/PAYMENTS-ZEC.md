# ZEC ticket payments (production)

Production SEZS tickets are paid in ZEC on Zcash mainnet, and nothing else.
Three pieces cooperate:

| Piece | Where | Job |
|---|---|---|
| `sezs-server` (`SEZS_ENV=production`) | 127.0.0.1:3058, behind nginx | issues invoices with a ZEC amount, records payments the watcher reports, builds the accepted-tickets tree |
| `sezs-zec-watcher` | same host, own user | holds the event wallet's **full viewing key only**, syncs mainnet through lightwalletd, reports memo-matched payments to the server over loopback |
| nginx | public edge | allow-list in front of the API; `POST /sezs/v2/paid` is refused at the edge (403) |

Nobody outside the box can mark a ticket paid: the edge refuses the route, the
server answers 404 to it unless the request carries the watcher's bearer
token, arrived on loopback and has no proxy headers (B1).

## Money flow

1. The buyer picks a tier. `POST /sezs/v2/invoice` returns a ZIP-321 URI
   `zcash:<event address>?amount=<ZEC>&memo=<sezs1:commitment>`.
   The ZEC amount is `$20` (online) or `$40` (`"channel": "door"`) at the
   current ZEC/USD price, rounded **up** to the zatoshi, valid for 30 minutes.
2. The buyer pays from any shielded wallet. The memo binds the payment to
   the ticket commitment.
3. The watcher sees the note with the viewing key, waits for 3 confirmations,
   and reports `{commitment, txid, amountZat, height}` to `POST /sezs/v2/paid`.
4. The server adds the amount to the invoice (idempotent per txid; several
   transactions may top up one invoice). At or above the quote minus the
   underpay tolerance the ticket is paid and enters the tree. Below it the
   invoice is `underpaid` and waits for a top-up.
5. Door buyers who show an installed ZEC wallet get `$10` back from the usher
   (the rebate amount is published in `GET /sezs/v2/door/config` under
   `payments.pricing`; the usher sends it by hand).

An expired quote with nothing received is re-quoted at the current price when
the buyer comes back. A payment that arrives after expiry is still counted
against the quote it was issued with.

## Server settings

| Variable | Default | Meaning |
|---|---|---|
| `SEZS_ENV` | lab | `production` turns on everything below and refuses to boot if any of it is missing |
| `SEZS_TICKET_RAILS` | `zec` | must be `zec` in production |
| `SEZS_TICKET_ZEC_DEST` | (none) | event wallet's mainnet address, `u1…` or `zs1…`. Lab, regtest and testnet addresses are refused at boot (B4) |
| `SEZS_TICKET_ZEC_CENTS` | `2000` | online price, US cents |
| `SEZS_DOOR_PRICE_CENTS` | `4000` | door price, US cents |
| `SEZS_DOOR_ZEC_WALLET_REBATE_CENTS` | `1000` | rebate for door payers who show a ZEC wallet |
| `SEZS_ZEC_UNDERPAY_BPS` | `100` | accept payments up to 1% under the quote (fees, rounding) |
| `SEZS_ZEC_QUOTE_TTL_SECS` | `1800` | quote lifetime |
| `SEZS_ZEC_PRICE_SOURCE` | `kraken,coinbase` | comma list of `kraken`, `coinbase`, `coingecko`, or `fixed:<usd>`; first fresh answer wins, refreshed every 60 s, $1–$100k sanity band |
| `SEZS_ZEC_PRICE_MAX_AGE_SECS` | `600` | no invoice is issued with an older price (`no_price`) |
| `SEZS_WATCHER_TOKEN_FILE` | (none) | file holding the watcher's bearer token; without it `POST /v2/paid` is 404 for everyone |
| `SEZS_EVENT_IDS` | (none) | comma list (e.g. `chicago,baltimore`): one tree and state dir per event under `<state>/events/<id>/`. Unset keeps the single legacy event (B5) |

In production `/pay/*` lab endpoints are 404 and `POST /v2/paid` without
`amountZat` is refused.

### Several cities (B5)

One server serves every event: one watcher, one viewing key, one nginx
route. Each event has its own state dir and tree; invoices must name
`eventId` when more than one event is configured (`event_required`,
`wrong_event`); the watcher reports by commitment, which is unique across
events. A second instance per city also works (own port, state dir and
nginx location) but needs its own watcher; not recommended.

## Watcher settings and files

| Variable | Default |
|---|---|
| `SEZS_ZEC_UFVK_FILE` | `/etc/sezs/zec-ufvk` |
| `SEZS_ZEC_WALLET_DIR` | `/var/lib/sezs-zec-watcher` |
| `SEZS_WATCHER_TOKEN_FILE` | `/etc/sezs/watcher-token` |
| `SEZS_SERVER_URL` | `http://127.0.0.1:3058` (loopback only) |
| `SEZS_ZEC_LIGHTWALLETD` | required, e.g. `https://<mainnet lightwalletd>:443` |
| `SEZS_ZEC_NETWORK` | `main` |
| `SEZS_ZEC_MIN_CONF` | `3` |
| `SEZS_WATCHER_POLL_SECS` | `30` |

Files (the watcher refuses to start if the modes are looser):

```
/etc/sezs/                       root:root                   0755
/etc/sezs/zec-ufvk               sezs-watcher:sezs-watcher   0400 (0600 accepted)   one line: uview1…
/etc/sezs/watcher-token          sezs-watcher:sezs-watcher   0600   ≥32 random chars
/etc/sezs/watcher-token.server   <server user>:<server user> 0600   same contents, for sezs-server
/var/lib/sezs-zec-watcher/       sezs-watcher:sezs-watcher   0700   wallet.sqlite, reported.json
```

Both processes refuse a token or key file that group or others can read
(`mode & 0o077 != 0`), so each gets its own 0600 copy of the token
(`SEZS_WATCHER_TOKEN_FILE=/etc/sezs/watcher-token.server` for the server).
If both run as one user, a single 0600 file is enough.

The viewing key file holds a **unified full viewing key** (`uview1…`) and
nothing else. The watcher refuses spending keys and seed phrases, never logs
or echoes the key (errors say only which file and what kind of key it
expected), and keeps it in zeroized memory. A full viewing key reveals every
incoming and outgoing payment of the wallet but cannot spend.

Create the token without printing it:

```
sudo install -d -m 0755 /etc/sezs
sudo sh -c 'umask 077; head -c 32 /dev/urandom | base64 | tr -d "=+/\n" > /etc/sezs/watcher-token'
sudo install -m 0600 -o <server user> -g <server user> /etc/sezs/watcher-token /etc/sezs/watcher-token.server
sudo chown sezs-watcher:sezs-watcher /etc/sezs/watcher-token
```

## Bring-up

```
sezs-zec-watcher init --birthday <height>   # once: height just before the first ticket payment
sezs-zec-watcher once                       # one sync + report round, then exit
sezs-zec-watcher status                     # scanned height, reported count
sezs-zec-watcher run                        # service mode
```

The first `init` needs a birthday close to the wallet's first use, or the
first sync scans from that height (minutes per 100k blocks).

## Web app

`apps/sezs` checks invoices against the build's network. A build with
`NEXT_PUBLIC_SEZS_ZEC_NETWORK=main` accepts only shielded mainnet `u1`/`zs1`
URIs and offers ZEC only; any other build stays lab-only. Ship the mainnet
build together with the production server, not before.

**Memo caveat.** The app puts the memo in the URI as text
(`memo=sezs1:<hex>`) because Zafu does not accept binary memos. ZIP-321
specifies base64url there. Before the event, pay one ticket from each wallet
you expect buyers to use and check the watcher reports it. If a wallet sends
the memo base64-decoded or drops it, the payment shows up in
`sezs-zec-watcher` logs as nothing (no memo match) and must be resolved by
hand.

## Not yet

FROST multisig custody of the event wallet, PIR for payment status,
in-browser inclusion and exclusion proofs: see the backlog.

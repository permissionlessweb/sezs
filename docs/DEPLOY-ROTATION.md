# Rotating the alpha deploy onto the cold-signer flow

This is the one-time move from "objects overwritten in the shared `static`
bucket" to "immutable version directories, a signed manifest, and a channel
pointer". It covers the web app, the docs site, and the runtime binaries.

Nothing here needs a store credential on the machine that builds. The broker
owns writes; the zigner owns authorization.

## 0a. Reach the deploy host (tunnel)

the deploy host binds its services to loopback, so drive a release through a tunnel
rather than exposing them. The CLI prefers the LAN, then falls back to the WAN
chain (`jump-a`, then `jump-b` for redundancy):

```bash
tools/ops/install.sh                  # links sezs-tunnel / sezs-release-static
sezs-tunnel up                        # LAN if reachable, else ssh -J <wan> the deploy host
eval "$(sezs-tunnel env)"             # SEZS_BROKER_URL, SEZS_S3_ENDPOINT, SEZS_HEALTH_URL
sezs-tunnel status                    # pid, route, per-port reachability
sezs-tunnel exec -- sudo nginx -t     # run a command on the deploy host through the route
sezs-tunnel down
```

Forwards: `19444→9444` broker, `19000→9000` MinIO, `13058→3058` health,
`19900→9999` broker page. Override with `SEZS_TUNNEL_PORTS`.

If your WAN aliases differ:

```bash
SEZS_TUNNEL_HOSTS="jump-a jump-b" sezs-tunnel up
SEZS_TUNNEL_WAN_MODE=direct sezs-tunnel up   # when the WAN alias IS the box
```

`~/.ssh/config` should hold them, e.g.

```sshconfig
Host jump-a
  HostName <wan-host-or-ip>
  User <user>
  IdentityFile ~/.ssh/id_ed25519_the deploy host_20261024

Host jump-b
  HostName <second-wan-host>
  User <user>
  IdentityFile ~/.ssh/id_ed25519_the deploy host_20261024
```

`tools/ops/test-tunnel.sh` covers the selection order with a stub `ssh`, so the
fallback logic is exercised in CI without network.

## 0. Preconditions

- [ ] `sezs-tunnel up` works and `sezs-tunnel status` shows all forwards.
- [ ] `sezs-static` bucket exists (see `deploy/release/README-bucket.md`).
- [ ] Broker runs on the host with the store credential and reads the key
      registry from `sezs-static/.sezs/authorized-keys.json`
      (`SEZS_RELEASE_KEYS_OBJECT`), published from
      `deploy/release/authorized-keys.json` (the two device keys).
- [ ] Broker env sets the templates:
      `SEZS_POINTER_DIR=/etc/nginx/sezs`,
      `SEZS_NGINX_LIVE_TEMPLATE=<repo>/deploy/release/nginx/alpha-sezs.template.conf`,
      `SEZS_NGINX_CANARY_TEMPLATE=<repo>/deploy/release/nginx/alpha-sezs-next.template.conf`,
      `SEZS_NGINX_TEST=1`, `SEZS_NGINX_RELOAD=1`.
- [ ] Each device shows its release key under **Settings → Release key**; the
      hex matches `deploy/release/authorized-keys.json`.
- [ ] `nginx -t` passes *before* you start (so a later failure is ours).

## 1. Wire the include (one time)

Replace the hand-maintained `/alpha/sezs/` and `/alpha/sezs/docs/` blocks in
`/etc/nginx/sites-available/permissionless.money.conf` with:

```nginx
# Managed by sezs-release-broker: rendered from the templates, one version each.
include /etc/nginx/sezs/alpha-sezs.conf;
include /etc/nginx/sezs/alpha-sezs-next.conf;   # canary at /alpha/sezs-next/
```

Keep the `/alpha/sezs/api/` proxy blocks exactly as they are: they point at
`127.0.0.1:3058`, which is unchanged.

Then, before the broker has published anything, seed the pointer once so nginx
still has valid files:

```bash
sudo install -d -m 0755 /etc/nginx/sezs
sudo cp deploy/release/nginx/alpha-sezs.template.conf \
        /etc/nginx/sezs/alpha-sezs.conf        # placeholder prefixes are invalid
```

Do **not** reload in that state. Instead publish the first release (§3) and let
the broker render the real files; the first `promote` runs `nginx -t` and
reloads.

If nginx refuses to start because the include is missing, create both files with
a single `return 503;` body first, `nginx -t`, reload, and continue.

## 2. Snapshot what is live

Build the tree that is currently deployed, so the first release is a
content-identical move:

```bash
git -C <sezs checkout> log -1 --format=%H       # commit that is live
pnpm install --frozen-lockfile
( cd websites/sezs-docs && pnpm install --frozen-lockfile && pnpm build )
NEXT_PUBLIC_BASE_PATH=/alpha/sezs pnpm build
NEXT_PUBLIC_BASE_PATH=/alpha/sezs ./tools/release/local/exercise.sh  # sanity only
```

Then compare against production before publishing:

```bash
curl -s https://permissionless.money/alpha/sezs/            | shasum -a 256
shasum -a 256 apps/sezs/out/index.html
curl -s https://permissionless.money/alpha/sezs/docs/       | shasum -a 256
shasum -a 256 websites/sezs-docs/dist/public/index.html
```

A mismatch is expected if the live build came from a different commit — use the
deployed commit, not `main`, for this first rotation.

## 3. Publish version one

```bash
scripts/deploy/release-static.sh prepare --version 0.1.0+b1
# sign each component: the command prints a loopback page; scan with the device
scripts/deploy/release-static.sh sign --version 0.1.0+b1
scripts/deploy/release-static.sh publish --version 0.1.0+b1 --channel beta
```

`sign` writes `.release/sezs-app.sig.json` and `.release/sezs-docs.sig.json`;
`publish` refuses to upload if either envelope does not verify against the
broker's `/v1/keys`. Reuse a saved envelope with `--sig-app` / `--sig-docs`.

What just happened: the broker authorized the manifest (one device signature),
accepted the bytes, re-hashed them **from the store**, and only then wrote the
`beta` prefix into `/etc/nginx/sezs/alpha-sezs.conf`, ran `nginx -t`, and
reloaded.

## 4. Prove parity, then promote stable

Canary is a second rendering of the same version at `/alpha/sezs-next/`:

```bash
for p in "" "tickets/" "docs/" "docs/specs/" ; do
  a=$(curl -s "https://permissionless.money/alpha/sezs-next/$p" | shasum -a 256)
  b=$(curl -s "https://permissionless.money/alpha/sezs/$p"        | shasum -a 256)
  [ "$a" = "$b" ] && echo "ok  /$p" || echo "DIFF /$p"
done
```

Then stable, which needs **both** devices:

```bash
node tools/release/src/cli.mjs dev-sign .release/sezs-app.json --key <slot1> --format zigner-module-v1 --out .release/app.1.json
node tools/release/src/cli.mjs dev-sign .release/sezs-app.json --key <slot2> --format zigner-module-v1 --out .release/app.2.json
# (on the real ceremony: scan the same payload on each device instead)
node tools/release/src/cli.mjs promote .release/sezs-app.json \
  --sig .release/app.both.json --channel stable --broker http://127.0.0.1:9444
```

`--sig` accepts `{"signatures": [a, b]}`; one key signing twice is refused.

## 5. Services (runtime binaries)

The runtime release is the same ceremony with `kind: runtime`:

```bash
cargo build --locked --release -p sezs-server -p sezs-outpost -p sezs-frost-payroll \
  --manifest-path crates/Cargo.toml
mkdir -p .release/bin && cp crates/target/release/{sezs-server,sezs-outpost,sezs-frost-payroll} .release/bin/
node tools/release/src/cli.mjs build .release/bin \
  --component sezs-server --version 0.1.0+b1 --kind runtime \
  --scope upload,promote:stable --out .release/runtime.json
# sign (both devices), upload, promote stable — same commands as §3/§4
```

On the host, pull and swap:

```bash
mc mirror --overwrite s3terp/releases/sezs/0.1.0+b1 /srv/sezs/releases/0.1.0+b1
node /opt/sezs-release/src/agent.mjs apply --root /srv/sezs --version 0.1.0+b1 \
  --service sezs-server,sezs-outpost \
  --health http://127.0.0.1:3058/sezs/session/health
```

The agent verifies the binary exists, swaps `current` atomically, restarts, and
polls health for 30 s. On failure it points `current` back and restarts. No SSH
key is involved: the host pulled the release with a read-only credential.

Units: `deploy/release/systemd/sezs-server.service` and
`sezs-outpost.service` run from `/srv/sezs/current/…`. Install those in the same
window as the first runtime swap.

## 6. Verification checklist

| Check | Command |
| --- | --- |
| Channels | `curl -s localhost:9444/v1/channels \| jq` |
| Release verified | `curl -s localhost:9444/v1/releases/<id> \| jq .verified` |
| Bytes match the manifest | `mc cat s3terp/sezs-static/.../index.html \| shasum -a 256` |
| nginx accepted the include | `sudo nginx -t` |
| Pages render | `curl -sI https://permissionless.money/alpha/sezs/` |
| App calls the API | open DevTools, buy a ticket, watch `/alpha/sezs/api/…` |
| Runtime is the new build | `readlink /srv/sezs/current`, `systemctl status sezs-server` |

## 7. Rollback

| Layer | Action | Time |
| --- | --- | --- |
| Web | `node tools/release/src/cli.mjs rollback --component sezs-app --channel stable` (broker re-renders + reloads) | < 2 s |
| Docs | same with `--component sezs-docs` | < 2 s |
| Runtime | `node /opt/sezs-release/src/agent.mjs apply --root /srv/sezs --version <previous>` | ~30 s |
| Bucket | nothing: version directories are immutable | — |

If nginx itself broke, restore the previous `/etc/nginx/sezs/*.conf` from the
broker's backup (`*.prev` is kept by `nginx -t` failure handling) and reload.

## 8. Friction log (fill during the first rotation)

| Step | What surprised us | Fix |
| --- | --- | --- |
| §1 include wiring | | |
| §3 first signature scan | | |
| §3 broker env | | |
| §4 canary parity | | |
| §5 runtime swap | | |
| rollback drill | | |

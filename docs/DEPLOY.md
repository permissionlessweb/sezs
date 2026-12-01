# Deploy

Two independent surfaces, two independent scripts, one workflow.

| What | Script | Trigger | Blast radius |
| --- | --- | --- | --- |
| Static site (`docs/`, `app/`) | `scripts/deploy/static-site.sh` | push to `main`, or dispatch | an upload; hashed assets are immutable and documents revalidate |
| Backend runtime | `scripts/deploy/backend.sh` | dispatch only, `production` environment | a service restart, guarded by an atomic symlink and a health gate |

Nothing here runs on a fork: jobs are skipped unless the repository variables
exist.

## Static site

```bash
SEZS_S3_BUCKET=sezs-static pnpm build && ./scripts/deploy/static-site.sh --dryrun
SEZS_S3_BUCKET=sezs-static ./scripts/deploy/static-site.sh --yes
```

Bucket layout:

```
docs/                  <- websites/sezs-docs/dist/public   (vocs build)
docs/guides/media/     <- rendered walkthrough videos, stills, and trails
alpha/sezs/            <- apps/sezs/out                    (next export, base path /alpha/sezs)
```

Walkthrough pages are generated at docs-build time from `docs/guides/narration`,
`docs/guides/shots`, `docs/guides/renders`, and `trails/`. The deploy workflow
renders one video per guide in a matrix (`guide-media`), hands them to the
static job as artifacts, and the docs build stages them under
`public/guides/media/`. Guide media is synced append-only: a docs-only deploy
never deletes a video that was not re-rendered. Pages without a render show the
transcript and trail with an explicit note instead of a dead player.

The app export is built with `NEXT_PUBLIC_BASE_PATH=/alpha/sezs`, so it must
live under that prefix or every asset URL 404s. `SEZS_APP_PREFIX` overrides it.

Cache policy is split by object class:

| Objects | Cache-Control |
| --- | --- |
| `_next/static/*`, `assets/*`, `*.woff2` | `public,max-age=31536000,immutable` |
| `*.html`, `*.json`, `*.txt`, `*.xml` | `no-cache,must-revalidate` |
| everything else | `public,max-age=3600` |

`--delete` is scoped to `docs/` and `alpha/sezs/`, so a bucket shared with
other keys is safe. Guide media (`docs/guides/media/`) is excluded from the
deleting pass and synced separately without `--delete`.
`scripts/deploy/test-static-site.sh` proves that with a stub `aws`: seven sync
passes, the three cache classes, no `--delete` outside the prefixes, and no
`--delete` on guide media. Set `SEZS_CLOUDFRONT_DISTRIBUTION` to invalidate after the sync.

Why three passes instead of one: a single `aws s3 sync` can only set one
`Cache-Control` per run, and mixing hashed and unhashed objects is how stale
HTML ends up pointing at deleted chunks.

## Authorized static deploy (cold signer)

The direct `static-site.sh` path needs an S3 credential in the runner. It is
disabled in CI unless `vars.SEZS_ALLOW_DIRECT_UPLOAD=1` is set explicitly. The
sanctioned path is the release broker: CI or an operator builds a manifest over
the exact files, the zigner cold wallet signs the manifest after a QR scan, and
the broker verifies the signature and writes the objects. No CI job holds a
bucket credential.

```bash
# The broker binds loopback on the deploy host. Reach it with a tunnel:
ssh -N -L 9444:127.0.0.1:9444 <deploy-host>

# Build docs + manifest and print a signing URL.
just deploy-docs

# Open the URL, scan with the zigner, paste the envelope, save sig.json:
just deploy-docs --sig /tmp/sig.json
```

The signing page is served by the broker at `/ui/sign`; its review payload is
in the URL fragment, so no server state or account is involved. The broker
rejects a byte changed after signing, replays, and a beta-only signature
promoting stable.

**Access choice.** Use the SSH tunnel as the default: the broker stays bound to
loopback, there is no DNS or public certificate, no Cloudflare token to leak,
and it works on an air-gapped LAN. A Cloudflare tunnel is a reasonable fallback
for an operator who is not on the LAN, but it must sit behind Cloudflare Access
plus `SEZS_BROKER_TOKEN`; it is not the default because it widens the surface
for a page whose whole purpose is to hand a release digest to a cold device.

`scripts/deploy/test-release-site.sh` exercises the whole path against the fs
store and the dev key: manifest, signing URL/UI, signed upload, promotion,
pointer write, and tamper refusal.

### Provisioned origin (2026-12-01)

- `sezs-static` exists on the silo MinIO origin (`127.0.0.1:9000` on the deploy
  host). Anonymous read is allowed; listing is not.
- A dedicated `sezs-release` principal has `PutObject`/`GetObject`/
  `DeleteObject` on `sezs-static/*` and `releases/sezs/*`, plus `ListBucket`.
  Its key exists only in `~/.config/sezs-release/broker.env` (mode `600`) on
  the deploy host; it is not in this repo, CI, or the cold device.
- The broker runs as the `sezs-release-broker` container on the deploy host
  (`--network host`, loopback `:9444`), with state in `~/sezs-release/state`
  and the nginx include in `~/sezs-release/pointer`.
- Verified end to end: a dev-signed docs release was uploaded to
  `sezs-static/sites/.../docs/r/0.0.0+b999`, promoted, fetched anonymously
  through `https://s3.terp.network`, and removed. The production docs manifest
  (445 objects) is built and waiting for a cold-wallet signature.

The public-edge keys (`s3terp`, `phaseg-via-s3`) are read-only by policy; a PUT
probe returns `AccessDenied`. `just bucket-probe` reports this without printing
the credential. Use it before blaming the broker.

**Second zigner key.** `deploy/release/authorized-keys.json` currently has a
65-hex-character `zigner-slot-2` ed25519 key; a valid key is exactly 64. The
broker logs a warning and slot 1 still authorizes upload/beta, but stable
promotion needs two distinct valid keys. Replace slot 2 with the canonical
64-character key before promoting stable.

## Backend swap

```bash
./scripts/deploy/backend.sh --dryrun                # print the plan
SEZS_DEPLOY_HOST=box.example ./scripts/deploy/backend.sh --yes
```

Remote layout:

```
/srv/sezs/releases/<sha>/{sezs-server,sezs-outpost,sezs-frost-payroll,REVISION}
/srv/sezs/current -> releases/<sha>
```

The order matters:

1. Upload into `releases/<sha>.tmp`, then `mv` to `releases/<sha>` — an
   interrupted upload never looks like a release.
2. Execute the uploaded `sezs-server --help` **before** switching. A binary
   built for the wrong libc/arch fails here, not on the health check.
3. `ln -sfn releases/<sha> current.new && mv -T current.new current` — the
   rename is atomic, so `current` always points at a complete release.
4. Restart units, then poll `SEZS_HEALTH_URL` for 30 s.
5. On failure, point `current` back at the previous release, restart, report.

Rollback keeps the previous release directory, so recovery does not need a
rebuild. Old releases are pruned to five after a successful swap.

Environment:

| Variable | Default |
| --- | --- |
| `SEZS_DEPLOY_HOST` | required (dryrun without it) |
| `SEZS_DEPLOY_USER` | `sezs` |
| `SEZS_DEPLOY_ROOT` | `/srv/sezs` |
| `SEZS_SERVICE` / `SEZS_OUTPOST_SERVICE` | `sezs-server` / `sezs-outpost` |
| `SEZS_HEALTH_URL` | `http://127.0.0.1:3058/sezs/session/health` |
| `SEZS_RESTART_CMD` | `sudo systemctl restart <units>` |

## Workflow configuration

Repository variables:

- `SEZS_S3_BUCKET`, `SEZS_AWS_REGION`, optional `SEZS_CLOUDFRONT_DISTRIBUTION`
- `SEZS_DEPLOY_HOST`, `SEZS_DEPLOY_USER`

Secrets:

- `AWS_ROLE_ARN` — assumed over OIDC, no long-lived keys
- `SEZS_SSH_KEY`, `SEZS_SSH_KNOWN_HOSTS` — the host key is pinned, not trusted
  on first use

The `production` environment should require a reviewer for the backend job.
Static deploys still run on push; they cannot restart a service.

## Gaps

1. The backend expects a systemd unit reading `/srv/sezs/current`. If the host
   uses something else, set `SEZS_RESTART_CMD` and keep the symlink contract.
2. There is no canary or traffic split: the swap is atomic per host. A second
   host would need a load-balancer drain around step 4.
3. `sezs-outpost` is restarted unconditionally. Split the units if the BLE
   helper must stay up during a payroll deploy.

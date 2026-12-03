# `sezs-static` bucket

Separation of concerns: SEZS web assets live in their own bucket, not in the
shared `static` bucket the marketing site uses.

## Create (once, on a host with MinIO admin credentials)

```bash
mc mb --ignore-existing s3terp/sezs-static
mc anonymous set-json deploy/release/bucket-policy.json s3terp/sezs-static
mc anonymous get s3terp/sezs-static            # expect: download
```

Policy on `s3:GetObject` only: no listing, no writes. Writes come from the
release broker's own credential (`sezs-static/*` + `releases/sezs/*`), which
lives only on the broker host.

## Layout

```
sezs-static/
  .sezs/authorized-keys.json                                 authoritative signers
  sites/permissionless.money/alpha/sezs/r/<version>/…        app export
  sites/permissionless.money/alpha/sezs/docs/r/<version>/…   docs site
  releases/sezs/…                                            release records
```

Object paths are immutable; the nginx include points at a version. The key
registry is the one mutable object, and only an admin credential may write it.

## Broker policy

`sezs-release` (the broker's principal, not the public edge) is scoped by
`deploy/release/broker-policy.json`:

- read `sezs-static/.sezs/*` — the authoritative key registry;
- read/write `sites/*` and `releases/sezs/*` — the published objects;
- **Deny** `PutObject`/`DeleteObject` on `.sezs/*` — the broker cannot authorize
  itself.

Apply it with the admin alias when provisioning or rotating the principal:

```bash
mc admin policy create local sezs-release-broker deploy/release/broker-policy.json
mc admin policy attach local sezs-release-broker --user sezs-release
```

Then publish the registry with `scripts/deploy/publish-release-keys.sh` using
an admin alias, and confirm the broker reads it:

```bash
curl -s http://127.0.0.1:9444/v1/keys | jq
```

## Verify after a release

```bash
mc stat s3terp/sezs-static/sites/permissionless.money/alpha/sezs/r/0.1.0+b1/index.html
mc cat  s3terp/sezs-static/sites/permissionless.money/alpha/sezs/r/0.1.0+b1/index.html | shasum -a 256
```

The second value must equal the object's `sha256` in the signed manifest.


## Provisioned state (2026-12-01)

The bucket exists on the silo origin and is public-read only:

```bash
mc anonymous get root/sezs-static    # download
```

Writes come from a dedicated `sezs-release` principal scoped to
`sezs-static/*` and `releases/sezs/*`. The secret lives only in the broker's
env file on the deploy host (mode 600). The public-edge aliases in
`~/.mc/config.json` are read-only and return `AccessDenied` on PUT; do not use
them for publishing.

## Provisioned state (2026-12-03)

- `sezs-static/.sezs/authorized-keys.json` is published (zigner slots 1 and 2,
  public keys only; sha256 of the object `72c86282…3f3f`). Anonymous GET works
  (bucket policy is `s3:GetObject` only); anonymous list and PUT return 403.
- The `sezs-release` user now has `sezs-release-broker` (this file) attached;
  the old `sezs-release-policy` is detached but kept for rollback. The broker
  service account inherits it (implied policy).
- Narrower than the first draft: writes only under
  `sites/permissionless.money/alpha/sezs/*` (the only prefixes
  `tools/release/src/policy.mjs` publishes to), no `DeleteObject` (release
  objects are immutable), no `releases/sezs/*`, and no access to the `releases`
  bucket. Probed with a temporary service account under the same user:
  allowed = put/get/list under the sezs site prefix and get of the registry;
  denied = any write to `.sezs/*`, other `sites/*`, bucket root, other buckets,
  delete, and bucket-wide list.
- Runtime components (`sezs-server`, `sezs-outpost`, `sezs-frost-payroll`)
  target the `releases` bucket in `policy.mjs`; grant that explicitly when the
  first runtime release goes through the broker.
- Policy backups: `~/silo-policy-backups/20261203-sezs-release/` on groot2.

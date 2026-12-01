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
  sites/permissionless.money/alpha/sezs/r/<version>/…        app export
  sites/permissionless.money/alpha/sezs/docs/r/<version>/…   docs site
```

Object paths are immutable; the nginx include points at a version.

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

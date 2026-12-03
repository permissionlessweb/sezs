# Release authorization (cold signer)

CI never holds a credential that can write to the store. A release is a
manifest of exact object digests; the zigner cold wallet signs the manifest
digest after scanning a QR; a small broker verifies it, accepts the bytes, and
re-checks them against the store before anything is promoted.

Design and phased rollout: [`docs/DEPLOY-RELEASES.md`](../../docs/DEPLOY-RELEASES.md).

## Layout

```
tools/release/
  src/manifest.mjs   tree digest + the exact text a device signs
  src/verify.mjs     ed25519 (ZID) and secp256k1 (ADR-036) verification
  src/policy.mjs     component → bucket/prefix, scope rules
  src/broker.mjs     HTTP API; owns all store writes
  src/store.mjs      memory / filesystem stores (tests, local)
  src/s3.mjs         SigV4 client (path-style; MinIO and S3)
  src/pointer.mjs    channel include file + nginx -t gate
  src/server.mjs     env-driven broker entrypoint
  src/cli.mjs        build, sign-request, dev-sign, upload, promote, status, rollback
  src/devsign.mjs    software stand-in for the cold wallet (local only)
  test/              14 tests: happy, tamper, replay, scope, expiry, interrupted, nginx
  local/             S3 stub + exercises (no Docker required)
```

## Flow

```bash
# 1. build the manifest over the exact bytes
node tools/release/src/cli.mjs build apps/sezs/out \
  --component sezs-app --version 0.1.0+b412 --out release.json

# 2. the zigner signs; the page's camera reads the signature QR
#    (one command: scan page -> upload -> promote, no sig.json)
node tools/release/src/cli.mjs upload release.json --dir apps/sezs/out \
  --broker http://127.0.0.1:9444 --wait --promote beta
#    equivalent through the deploy script:
#    scripts/deploy/release-site.sh --component sezs-app

#    The page URL is printed before the wait. The signer set comes from the
#    broker's /v1/keys, which reads the authoritative registry in the bucket
#    (sezs-static/.sezs/authorized-keys.json). `--keys` is an explicit offline
#    override; the broker still re-verifies against the registry.

# 3. offline ceremonies still work: sign elsewhere, hand over the envelope
#    scan the request into a file instead of uploading straight away
node tools/release/src/cli.mjs sign-request release.json --format zigner-module-v1 \
  --broker http://127.0.0.1:9444 --wait --out sig.json
node tools/release/src/cli.mjs upload  release.json --dir apps/sezs/out --broker http://127.0.0.1:9444 --sig sig.json
node tools/release/src/cli.mjs promote release.json --sig sig.json --channel beta --broker http://127.0.0.1:9444

#    or split the deploy script into the same three steps:
#    release-site.sh --component sezs-app --prepare
#    release-site.sh --component sezs-app --manifest <manifest> --sign-out sig.json --no-build
#    release-site.sh --component sezs-app --manifest <manifest> --sig sig.json --no-build

# 4. inspect or validate the allowlist
node tools/release/src/cli.mjs keys show --broker http://127.0.0.1:9444
node tools/release/src/cli.mjs keys check deploy/release/authorized-keys.json

# status / rollback
node tools/release/src/cli.mjs status --broker http://127.0.0.1:9444
node tools/release/src/cli.mjs rollback --component sezs-app --channel beta --broker http://127.0.0.1:9444
```

## Signature formats

Two formats, selected per signature:

| Format | Bytes signed | Who produces it |
| --- | --- | --- |
| `sezs-release-text-v1` | the UTF-8 text below | CI/software key, any wallet that signs text |
| `zigner-module-v1` | `"zigner-module-v1"` + ZIGM prefix | the **existing zigner release screen** (Settings → Release key) |

The zigner format reuses the module-release wire format exactly as
`module_host::manifest::build_signing_prefix` builds it, with our fields mapped
in: `module_hash` = tree digest, `module_version` = build counter,
`payload_len` = total bytes, `description` = `sezs <component> <version> <commit>`.
The device parses the prefix, shows those fields, and prepends the domain
itself — the host never supplies a pre-domained blob, so a release key cannot
become a signing oracle.

```bash
node tools/release/src/cli.mjs sign-request release.json --format zigner-module-v1
# -> scan_this_base64 (one plain QR) + device_will_show {moduleHashHex, moduleVersion, description}
```

The normal path is the camera page, which prints a `/s/<token>` URL and reads
the signature QR the device shows:

```bash
node tools/release/src/cli.mjs sign-request release.json --format zigner-module-v1 \
  --broker http://127.0.0.1:9444 --wait --out sig.json
```

`--wait` verifies the scan in-process and writes the envelope. For a browser
without a camera, the page has a paste box; the envelope shape the page writes
is:

```json
{ "schema": "sezs.release-sig/v1", "format": "zigner-module-v1",
  "alg": "ed25519", "pubkey": "<device release pubkey hex>",
  "sig": "<64-byte sig base64>", "signed_sha256": "<sha256 of the signed message>" }
```

`--keys <authorized-keys.json>` selects the allowlist explicitly when the broker
is not reachable at signing time. The broker still re-verifies against its own
registry before any write.

Slots follow the zigner model: **slot 0 = CI/software key, slots 1-2 = the two
zigner devices**. Stable promotion requires **two distinct** authorized keys;
upload and beta promotion need one. Duplicate signatures from the same key are
rejected.

## What is signed (text format)

The device signs UTF-8 text, not JSON:

```
SEZS-RELEASE-V1
kind: static
component: sezs-app
version: 0.1.0+b412
bucket: sezs-static
prefix: sites/permissionless.money/alpha/sezs/r/0.1.0+b412
channel: beta
tree: <sha256 over sorted "path\0sha256\0bytes">
nonce: <32 hex>
expiry: <unix seconds>
```

`tree` commits to every object digest, so a manifest cannot be edited after
signing. The broker also recomputes the tree from the object list and, on
`complete`, re-hashes the bytes it actually stored.

One signature authorizes `upload` **and** `promote:beta` (the scope list in the
manifest). Promoting `stable` needs its own signature set with
`promote:stable`, and two distinct keys.
Nonces are single-use **per action**, so the same envelope can upload and
promote beta once each, and neither can be replayed.

## Broker configuration

| Variable | Meaning |
| --- | --- |
| `SEZS_RELEASE_KEYS_OBJECT` | authoritative registry, `bucket/key` (e.g. `sezs-static/.sezs/authorized-keys.json`); read per verification |
| `SEZS_RELEASE_KEYS` | local fallback keys JSON, used only when the object above is unset (`[{name, alg, pubkey, scopes?}]`) |
| `SEZS_RELEASE_KEYS_TTL_MS` | optional cache TTL for the registry (default `0`, re-read every time) |
| `SEZS_RELEASE_STORE` | `s3` or `fs` |
| `SEZS_S3_ENDPOINT`, `SEZS_S3_ACCESS_KEY`, `SEZS_S3_SECRET_KEY`, `SEZS_S3_REGION` | store credentials (server-side only) |
| `SEZS_RELEASE_FS_ROOT` | root for the `fs` store |
| `SEZS_BROKER_PORT`, `SEZS_BROKER_HOST` | listen address (default `127.0.0.1:9444`) |
| `SEZS_BROKER_STATE` | JSON state file (nonces, releases, channels) |
| `SEZS_POINTER_DIR`, `SEZS_POINTER_FILE` | where the nginx map data file is written (default file `live.map`; see `docs/STATIC-SITES.md`) |
| `SEZS_NGINX_TEST`, `SEZS_NGINX_RELOAD` | run `nginx -t` / reload from the broker; leave `0` in a container and let `release-map.path` apply it |
| `SEZS_BROKER_TOKEN` | shared token required on every `/v1` request (`/healthz` and `/ui/*` stay open). Clients read `--broker-token`, `SEZS_BROKER_TOKEN`, `SEZS_BROKER_TOKEN_FILE`, or `~/.config/sezs-release/broker.token` |
| `SEZS_S3_CREDENTIAL_CMD` | optional command that prints `{accessKey,secretKey,sessionToken?}` JSON; called per request, so an STS key can be short-lived and never stored |

Public keys are hex: 32 bytes for ed25519 (ZID), 65 bytes uncompressed
(`04||X||Y`) for secp256k1.

## Local exercise

```bash
just release-test              # unit tests
just release-exercise          # S3 stub + broker + CLI, no Docker
just release-exercise-minio    # same against MinIO when the image is available
```

The exercise asserts: objects land under the versioned prefix with matching
digests, promotion writes the channel include, a second release plus rollback
restores the first, replay is refused, an upload-only signature cannot promote
stable, and a bad upload token never reaches the store.

## Status

Phase 0 of the rollout. Working today: manifest, verifier (both algs), broker,
SigV4 store client, pointer with `nginx -t` gate, CLI, tests, exercise.
`--wait` serves the signing page on loopback and the page reads the device's
signature QR with its camera, so a release needs no paste, no `sig.json`, and
no path between commands; the same envelope authorises the upload and the
promotion. `--sig` remains for offline ceremonies and CI, and
`sign-request --wait --out sig.json` produces that envelope without uploading.
`--prepare` writes the manifest, `--sign-out` writes the envelope, and
`--verify-only` checks it; `release-site.sh` chains those three for one
component. The broker serves the review page at `/ui/sign` from the same
`/s/<token>` payload model, with the paste box as the fallback for a browser
that has no camera.
Still not done: publishing the bucket key registry and restarting the broker on
it, and wiring the upload into a CI workflow (see docs/DEPLOY.md, "CI gaps").

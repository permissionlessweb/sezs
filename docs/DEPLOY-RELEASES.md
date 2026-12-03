# Release authorization plan (cold signer, dedicated bucket)

Status: **plan for review**. No behaviour change has been made to the live site.
Local-only branch; nothing pushed.

## 1. What exists today

Evidence is from this tree; the deploy host itself was not inspected. Items inferred from
checked-in deployment files are marked.

| Surface | Served by | Evidence |
| --- | --- | --- |
| `https://permissionless.money/alpha/sezs/` | nginx on groot2 → silo, via `$release_root` (see `docs/STATIC-SITES.md`) | `deploy/release/nginx/permissionless.money.static.conf` |
| `https://permissionless.money/alpha/sezs/docs/` | same | ib. |
| `https://permissionless.money/alpha/sezs/api/*` | nginx → `127.0.0.1:3058` (sezs-server) | ib. (`location ^~ /alpha/sezs/api/`) |
| Object store | MinIO at `127.0.0.1:9000`, buckets `snapshots static upgrades releases` | `terp-core/crates/minio-ipfs/rootfs/usr/local/bin/bootstrap.sh:24` |
| Static objects today | `static/permissionless.money/dist/alpha/sezs/...` | 7 `proxy_pass http://127.0.0.1:9000/...` lines in the inc |
| Public read | `mc anonymous set download static` | `init-minio-events.sh:114` |
| Push primitive | **push-daemon** on `:9443` inside the MinIO pod: ed25519 (ssh-key) signed per-object manifest, pubkey allowlist, `bucket:key` scopes, 300 s replay window | `minio-ipfs/README.md:260-320` |
| Chain-grant precedent | **cw-orch-kms**: hot daemon = grantee, cold Zigner = granter; loopback approval page signs one scoped grant; QR batching; nonce replay guard | `cw-orch-kms/src/{approval,session,terminal,zigner_replay}.rs` |
| Runtime unit (in tree) | the only unit checked in runs **Node** `/opt/sezs-session/server/http-server.mjs` on `:3058` | `sezs-app/deploy/systemd/sezs-session.service` |
| Our deploy scripts | AWS S3 + OIDC (`static-site.sh`), SSH + systemd swap (`backend.sh`) | `scripts/deploy/*`, `.github/workflows/deploy.yml` |

## 2. Goals

1. **No standing write credential in CI.** Uploads are authorized by a signature
   from a key that never touches a runner: the zigner cold wallet.
2. **Atomic publish and instant rollback** for static and backend, independent
   of upload duration.
3. **Separation of concerns:** a dedicated bucket for SEZS web assets, distinct
   from the shared `static` bucket used by other sites.
4. **Provenance:** every deployed byte is covered by a signed digest, and the
   deployed version can be proven from the store.
5. **Release gates** that differ for patch/minor/major, so routine work is fast
   and risky work needs a second decision.
6. **Exercise it before it is load-bearing**, locally and on a canary path.

Non-goals for v1: IPFS pinning of the site, multi-region, blue/green on two
hosts, and replacing MinIO. Also not in v1: automatic DB migrations.

## 3. Gaps

| # | Gap | Evidence | Impact |
| --- | --- | --- | --- |
| G1 | No release-authorization service exists. push-daemon signs **one object per scan**; cw-orch-kms signs a **chain grant**. Neither authorizes a multi-file release scoped to bucket+prefix+version. | `bootstrap-remote.sh:209`, `cw-orch-kms/src/approval.rs` | Cannot express "CI may publish version X to prefix Y" |
| G2 | No dedicated bucket. SEZS lives inside the shared `static` bucket. | `bootstrap.sh:24` | One bad `--delete` can affect another site; no per-site quota/policy |
| G3 | Deploys overwrite live objects in place. No version directory, no pointer. | inc lines 103-190 are fixed paths | No atomic publish; rollback = re-upload; users can see mixed versions mid-upload |
| G4 | `static-site.sh` is written for AWS (`aws s3 sync --delete`, OIDC). | `scripts/deploy/static-site.sh` | Wrong target, and `--delete` against a live prefix is the opposite of atomic |
| G5 | CI holds standing credentials: `AWS_ROLE_ARN` and `SEZS_SSH_KEY`. | `.github/workflows/deploy.yml` | Violates the stated posture; a leaked secret can publish or restart prod |
| G6 | The only systemd unit in the tree runs the **Node** server, not the Rust `sezs-server` our swap script ships. Confirm against the deploy host before Phase 4. | `sezs-session.service` `ExecStart=/opt/sezs-session/bin/node ...` | The swap would deploy a binary nothing runs |
| G7 | No verification after upload, no signed record of what was deployed. | — | A truncated upload or a mutation in the store is undetectable |
| G8 | nginx hardcodes the object path; 7 static `proxy_pass` lines must change for any layout change. | inc | Layout migration is error-prone; no channel (canary/beta/stable) |
| G9 | ~~Client API base escapes the alpha prefix.~~ **Fixed:** every call goes through `apiUrl()` (`src/api/base.ts`), which adds `<base>/api`; a guard test fails on any bare `fetch('/sezs/...')`. | The app builds with `basePath=/alpha/sezs` and fetches absolute `/sezs/v2/...`; nginx maps only `/alpha/sezs/api/…` → `127.0.0.1:3058/`. A build that does not set `NEXT_PUBLIC_SEZS_FROST_INBOX=/alpha/sezs/api` therefore calls `permissionless.money/sezs/...`. | `next.config.js:3-12`, `src/auth/session.ts:134-149`, `src/pay/invoice.ts:35`, inc lines 80-101 | Checkout/payroll 404 in production unless the env is set; a deploy could ship this silently |
| G10 | `websites/sezs-docs` is a separate pnpm project (own lockfile), and docs deploy is coupled to the app job. | `websites/sezs-docs/package.json` | A docs typo blocks an app release and vice versa |
| G11 | No local environment that reproduces the store + nginx + broker, so the release path cannot be rehearsed. | — | First real test would be in production |
| G12 | No spec or policy for who may publish, what a version means, or what rolls back. | — | Gate decisions become ad hoc |

## 4. Proposed design

### 4.1 Components

```
 CI (hot, no write key)                    the deploy host (trusted host)
 ─────────────────────                     ─────────────────────────────────
 build + hash files                        release-broker  (loopback :9444)
   │ release.json                                 │ verify signature
   │ sha256(tree) ──► QR ──► Zigner (cold)        │ verify digests from store
   │                        signs digest          │ write channel pointer
   └── upload with upload_token ─────────────────►│ nginx -t && reload
                                                 │
                                      MinIO :9000 (buckets: sezs-static,
                                      releases/sezs)   ▲
                                                 │
                                 release-agent (root, narrow sudoers)
                                   symlink swap + systemd restart + health
```

Three new pieces, one per job:

1. **`release.json`** — the unit of authorization (below).
2. **`release-broker`** — verifies a zigner signature and a manifest, then either
   mints a prefix-scoped upload token or accepts a tarball; owns all store writes.
3. **`release-agent`** — the only thing that touches `/srv/sezs` and systemd;
   replaces the SSH path so CI needs no key.

### 4.2 Manifest v1

```json
{
  "schema": "sezs.release/v1",
  "kind": "static" | "runtime",
  "site": "permissionless.money",
  "component": "sezs-app" | "sezs-docs" | "sezs-server" | "sezs-outpost",
  "version": "0.1.0+build.412",           // semver, immutable once published
  "source": { "repo": "permissionlessweb/sezs", "commit": "…", "ref": "main" },
  "target": { "bucket": "sezs-static",
              "prefix": "sites/permissionless.money/alpha/sezs/r/0.1.0+b412" },
  "channel": "beta" | "stable" | null,
  "objects": [ { "path": "index.html", "sha256": "…", "bytes": 1234,
                 "content_type": "text/html" } ],
  "tree_sha256": "sha256 over sorted 'path\\0sha256\\0bytes'",
  "nonce": "128-bit hex",
  "issued_at": "RFC3339",
  "expires_at": "RFC3339"                 // 30 min
}
```

The device signs a **domain-separated digest**, not the JSON (so the QR stays
small and the signing surface stays dumb):

```
SEZS-RELEASE-V1
tree:    <tree_sha256>
bucket:  sezs-static
prefix:  sites/permissionless.money/alpha/sezs/r/0.1.0+b412
channel: beta
nonce:   <nonce>
expiry:  <unix>
```

Envelope returned to CI: `{alg, pubkey, sig, digest}` with `alg` one of
`ed25519` (ssh-style, matches push-daemon) or `secp256k1-adr36` (matches the
cw-orch-kms approval page). The broker reads the allowed public key(s) from
`sezs-static/.sezs/authorized-keys.json` in the bucket, scoped per `kind` and
per channel.

### 4.3 Broker API (loopback + Tailscale only, never public)

| Endpoint | Auth | Effect |
| --- | --- | --- |
| `POST /v1/releases` | signed manifest | create release row; returns `upload_token` (15 min, prefix-scoped) |
| `PUT /v1/releases/<id>/blob` | upload_token | stream one object (tarball also accepted) |
| `POST /v1/releases/<id>/complete` | upload_token | recompute digests **from the store**, compare to manifest, mark `verified` |
| `POST /v1/releases/<id>/promote` | **second** signed manifest (`scope: promote`) | write channel pointer, `nginx -t`, reload |
| `GET /v1/releases/<id>` | read token | status + provenance |
| `POST /v1/keys` | local root only | rotate the authorized cold key |

Invariants: a nonce is single-use; `expires_at` enforced; `prefix` must be under
the component's allowed prefix; `promote` never changes object bytes; every
rejection is logged with the digest that was presented.

### 4.4 Channel pointers and immutable paths

Objects live at `…/r/<version>/…` and never change, so the whole tree can be
served `Cache-Control: public,max-age=31536000,immutable`. nginx resolves the
channel through one generated file that the broker rewrites and reloads:

```nginx
# /srv/releases/live.map (broker-owned map entries, read by conf.d/releases.conf)
sezs-app/beta  "sezs-static/sites/permissionless.money/alpha/sezs/r/0.1.0+b412";
sezs-docs/beta "sezs-static/sites/permissionless.money/alpha/sezs/docs/r/0.1.0+b412";
```

Each site's location sets `$release` and rewrites into the shared internal
`/_release/{page,file}/` origin with `$release_root` (see `docs/STATIC-SITES.md`).
Promotion is a one-line rewrite plus `nginx -t && reload` by the host
(`release-map.path`); a rejected map is restored. Rollback is the previous line. This also drops the three-pass cache hack in `static-site.sh`.

Alternative considered: a `/alpha/sezs/` → `/alpha/sezs/r/<v>/` redirect. It
breaks the app's configured `basePath`, so it is rejected.

### 4.5 Buckets

| Bucket | Contents | Policy |
| --- | --- | --- |
| **`sezs-static`** (new) | `sites/permissionless.money/alpha/sezs/{r,docs}/<version>/…` | anonymous `s3:GetObject` only, no listing |
| `releases` (existing) | key `sezs/<version>/{sezs-server,sezs-outpost,sezs-frost-payroll,manifest.json,sha256sum.txt}` | follows `minio-ipfs/docs/S3-LAYOUT.md` (repo-name first segment) |

`sezs-static` also holds the main site: `sites/permissionless.money/site/r/<version>/`
(component `permissionless-site`). In `policy.mjs` the runtime components use
root `sezs/` in bucket `releases` (an earlier `releases/sezs/` root produced
`releases/releases/sezs/…`).

Keeping binaries under `releases/sezs/` matches the canonical layout instead of
inventing a second store. Web assets get the dedicated bucket the request asks
for; the shared `static` bucket is untouched.

### 4.6 Credential matrix

| Actor | Before | After |
| --- | --- | --- |
| GitHub Actions | AWS role (S3 write) + SSH key (root-ish) | **none** of these; the planned path is a `--sign-out` envelope plus broker access over the existing SSH tunnel. Neither the runner nor the device holds a store key. **Not wired into a workflow yet** (see `docs/CI.md`, "Cold-signed static release"). |
| Zigner | chain grants only | also signs release digests; key never leaves the device |
| the deploy host broker | — | MinIO root or a `sezs-static/*` + `releases/sezs/*` writer key, root-owned file |
| the deploy host agent | — | sudoers entry limited to `systemctl restart sezs-*` and `ln`/`mv` under `/srv/sezs` |

## 5. Rollout plan

Each phase is independently reversible; nothing touches `alpha/sezs/` until
Phase 3.

| Phase | Work | Exit criteria |
| --- | --- | --- |
| **0. Local exercise** | `docker compose` MinIO (exists) + broker + `sezs-zigner --dev` (software key) + nginx container; `scripts/deploy/release.sh --local` | deploy, promote, rollback, tamper, replay, and scope tests pass (see §6) |
| **1. Fix the client base path (G9)** | one `apiBase()` in the app; build with `base_path` in the smoke gate | `tsc`, unit tests, and a served-page check that every fetch resolves under `/alpha/sezs/api` |
| **2. the deploy host canary** | broker on `:9444`, `sezs-static` bucket, nginx `/alpha/sezs-next/` location + channel file, docs built separately (G10) | canary serves the same pages as prod; digest verification passes; `nginx -t` clean |
| **3. Cutover** | switch `/alpha/sezs/` and `/docs/` to the channel variables; keep old objects for one cycle | zero 5xx during cutover; rollback drill < 10 s |
| **4. Backend** | `release-agent` + a unit that actually runs the Rust `sezs-server` (G6); first deploy is a no-op version | health gate passes; rollback restores the previous unit |
| **5. Retire** | delete `AWS_ROLE_ARN` / `SEZS_SSH_KEY` usage, drop the AWS path or keep as a mirror | CI has no write credential to prod |

## 6. Exercise and test plan

Local (Phase 0), all automated:

1. **Happy path:** deploy `0.1.0+b1` → verify → promote `beta` → fetch every
   object and compare digests → promote `stable` → assert nginx variable changed.
2. **Rollback:** promote `b1`, then `b2`, then roll back to `b1`; assert all
   object digests and the pointer.
3. **Tamper:** flip one byte in the uploaded tarball after signing; `complete`
   must fail and nothing is promoted.
4. **Replay:** reuse a nonce; broker rejects.
5. **Scope:** sign a manifest for prefix `docs/` then try to upload under `r/`;
   rejected.
6. **Expiry:** sign with `expires_at` in the past; rejected.
7. **Interrupted upload:** kill the upload midway; the channel never moves.
8. **nginx safety:** write an invalid channel file; `nginx -t` fails and the
   reload is skipped, leaving the previous channel serving.

the deploy host (Phase 2-4):

9. Canary path serves byte-identical pages to prod for the same release.
10. Promotion on the deploy host under load (a simple `hey`/`ab` loop against the canary)
    shows no 5xx and no mixed-version asset pairs.
11. Backend no-op deploy with a forced health failure to prove the rollback.

## 7. Release gates

| Change | Beta | Stable | Signature | Extra |
| --- | --- | --- | --- | --- |
| docs-only, patch | automatic on merge | automatic after 1 h + smoke | one | docs build in its own job |
| app patch/minor | automatic on merge | manual dispatch | one | smoke: `/`, `/docs`, `/api/health`, asset digests |
| **major** | automatic on merge | manual, `production` environment reviewer | **two** (release + promote, same key) | 24 h beta dwell, rollback plan in the PR |
| backend patch | n/a | manual | one | no-op rehearsal first, then swap |
| backend major | n/a | manual + reviewer | two | maintenance window, DB compatibility check |
| hotfix | skip dwell | manual, `hotfix` flag | one | post-hoc review within 24 h |

Abort criteria for any channel: digest mismatch, `nginx -t` failure, health
non-200 for 30 s, or a smoke assertion failure → no promotion, and if already
promoted, automatic rollback to the previous version.

## 7a. Decisions (settled)

| Question | Answer |
| --- | --- |
| Store endpoint | the public `s3.terp.network` API (the broker still runs next to the store, not in CI) |
| Signing algorithm | both: ed25519 (ZID, derived from the seed) and secp256k1 (ADR-036). The verifier supports either per key |
| Broker placement | split: broker near the store, a pointer agent on the deploy host for the nginx include |
| Buckets | `sezs-static` for web; `releases/sezs/<version>/` for runtime binaries |
| Version | semver plus build counter (`0.1.0+b412`) |
| One signature authorizes | `upload` **and** `promote:beta`; `stable` needs its own signature |
| Stable policy | manual for app changes, automatic for docs-only after the smoke gate |
| Cutover | parallel `/alpha/sezs-next/` canary first, then switch |

Nonce semantics that follow from this: a nonce is single-use **per action**, so
the same envelope can upload and move beta once each, and neither can be
replayed.

## 7b. Phase 0 status

Implemented and exercised (local, no cloud, no Docker required for the default
path):

| Piece | State |
| --- | --- |
| Manifest, tree digest, exact signing text | done |
| Verifier: ed25519 + secp256k1, allowlist, scope, expiry, replay, tree consistency | done |
| Broker: authorize → upload → verify-from-store → promote → rollback | done |
| SigV4 S3 client (path-style) | done, exercised against an in-repo S3 stub |
| Channel pointer with `nginx -t` gate and one-deep rollback | done |
| CLI (`build`, `sign-request`, `dev-sign`, `upload`, `promote`, `status`, `rollback`) | done |
| Developer zigner (software stand-in) | done |
| Zigner release format (`zigner-module-v1`, ZIGM prefix) | done, byte-compatible with `module_host::manifest::build_signing_prefix` |
| 2-of-3 threshold on stable | done (duplicate signers rejected) |
| Bucket key registry (`/v1/keys` reads `.sezs/authorized-keys.json`) | code and publish script done; object not published, broker still on the mounted file |
| Scriptable ceremony | done: `release-site.sh --prepare`, `--sign-out`, `--sig`, `--verify-only`; `release-static.sh prepare` / `sign` / `publish` |
| CI upload | not wired; the workflow gap list is in `docs/CI.md` |
| Tests | 30 passing (adds the handshake, registry, and scripted ceremony) |
| End-to-end exercise | `just release-exercise` (layout, digests, promote, rollback, replay, scope, token) |

Decision 1 is settled from the zigner source on disk: the existing release
screen signs `"zigner-module-v1" || ZIGM prefix`, with slot 0 = CI/software key
and slots 1-2 = the two devices. Our encoder emits that exact prefix and the
verifier reconstructs the same message, so no new screen is needed. The device
release pubkeys are in `deploy/release/authorized-keys.json`; they still have to
be published as `sezs-static/.sezs/authorized-keys.json` and the broker restarted
on `SEZS_RELEASE_KEYS_OBJECT`. A MinIO image for the SigV4-against-real-server
check is still blocked by the registry deny; the stub covers the client path and
the deploy host covers the server path.

## 7c. Status 2026-12-03 21:10 (Africa/Dakar)

- Broker `6df0d1c` (`sezs-release-broker`, previous container kept stopped as
  `sezs-release-broker-fc2448e`). Components: `sezs-app`, `sezs-docs`,
  `permissionless-site` (static); `sezs-server`, `sezs-outpost`,
  `sezs-frost-payroll` (runtime, `releases/sezs/<v>/`).
- Broker policy `sezs-release-broker` (`deploy/release/broker-policy.json`):
  Get/Put on `sezs-static/sites/permissionless.money/{alpha/sezs,site}/*` and
  `releases/sezs/*`; List only under those prefixes; Get on the key registry;
  no delete anywhere; Put/Delete/Tagging/Retention/LegalHold denied on
  `sezs-static/.sezs/*`. Probed with a throwaway service account (allowed inside,
  denied everywhere else, delete denied), which was then removed.
- `sezs-docs/beta` serves signed `0.1.0+b1796330957`. The main site reads from
  `$release_root` (`permissionless-site/beta`); a 1,102-URL snapshot was
  identical before and after the change. Its first signed release is a mirror of
  the live dist (see `docs/STATIC-SITES.md`).
- Releases run through `scripts/deploy/run-release.sh` (verify + auto-rollback).
  Versions: `<semver>+b<counter>`.

Open: the `/dist/` catch-all on the main site, the main site's build source,
the shared runtime prefix for the three binaries, and MinIO 404 XML naming
bucket paths (details in `docs/STATIC-SITES.md`, "Open issues").

## 8. Open decisions (blocking)

1. **Zigner signing surface.** Settled: the release screen signs
   `"zigner-module-v1" || ZIGM prefix`; the decoder passes raw payload bytes and
   encodes once, so the signature QR renders. No paste or digest-in-memo page.
2. **Where the broker runs.** Settled for now: same host as the pointer, bound
   to loopback, reached over the SSH tunnel. The store write happens in the
   broker, the nginx include is local to the deploy host.
3. **Bucket name**: `sezs-static` (proposed) vs `sezs` holding both web and
   binaries.
4. **Stable auto-promotion**: is a 1 h dwell enough for app patches, or should
   stable always be manual?
5. **Docs independence**: should `websites/sezs-docs` deploy as its own
   component/version, so an app release cannot ship a broken docs bundle?
6. **Cutover**: do we keep serving from `static/…` as a fallback for one cycle,
   or switch outright with a saved `nginx.conf` rollback?
7. **Hotfix authority**: can one zigner signature skip the dwell, or does that
   also need the second reviewer?

## 9. Risks

| Risk | Mitigation |
| --- | --- |
| Broker becomes a single point of failure | it is on the publish path only; serving stays nginx → MinIO |
| Signed manifest is correct but the build is wrong | smoke gate runs against the canary before promotion; digests pin bytes, not behaviour |
| nginx reload fails mid-promotion | `nginx -t` before reload; channel file rewritten atomically; previous file kept |
| Cold key loss | two authorized keys (release + promote) enrolled at bootstrap, documented recovery |
| Broker compromise | it can only write `sezs-static`/`releases/sezs` and rewrite one include; no shell, no systemd beyond the agent's narrow rule |
| CI cannot reach the deploy host | broker also accepts a tarball over an authenticated tunnel; the token model is transport-independent |

## 10. What this retires

- `AWS_ROLE_ARN` for deploys, and `aws s3 sync --delete` against a live prefix.
- `SEZS_SSH_KEY` for the backend swap (the agent replaces it).
- The three-pass cache policy in `static-site.sh` (immutable versioned paths).
- The seven hardcoded object paths in the hand-written include.
- The Node `http-server.mjs` unit, once Phase 4 lands.

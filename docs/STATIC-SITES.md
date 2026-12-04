# Static sites: one pattern for every public static asset

Every forward-facing static site (the SEZS app, the SEZS docs, and the
permissionless.money front end as it moves over) is served the same way:

```
signed release ──► broker uploads  sezs-static/<root>/<version>/…   (immutable)
                   broker promotes  live.map:  <component>/<channel> "<bucket>/<prefix>";
                   host applies     nginx -t && reload              (release-map.path)
request ─────────► location sets $release ─► map gives $release_root ─► silo object
```

## The three pieces

**1. Maps (`/etc/nginx/conf.d/releases.conf`, repo `deploy/release/nginx/releases.conf`)**

```nginx
map $release $release_root {
    default  $release_legacy;
    include  /srv/releases/live.map;     # broker-owned, map entries only
}
map $release $release_legacy {           # until a site's first signed release
    sezs-app/beta   static/permissionless.money/dist/alpha/sezs;
    sezs-docs/beta  static/permissionless.money/dist/alpha/sezs/docs;
    permissionless-site/beta  static/permissionless.money/dist;
}
```

`/srv/releases/live.map` is written by the broker (mounted at `/pointer`), one
line per promoted channel, e.g.
`sezs-docs/beta "sezs-static/sites/permissionless.money/alpha/sezs/docs/r/0.1.0+b412";`.
Values are validated against the component's root in `tools/release/src/policy.mjs`,
so the file can only ever hold map entries.

**2. One location per site (`deploy/release/nginx/permissionless.money.static.conf`)**

```nginx
location ^~ /alpha/sezs/docs/ {
    set $release sezs-docs/beta;
    rewrite ^/alpha/sezs/docs/(.*/)?$   /_release/page/$release_root/$1index.html last;
    rewrite ^/alpha/sezs/docs/([^.]+)$  /_release/page/$release_root/$1/index.html last;
    rewrite ^/alpha/sezs/docs/(.*)$     /_release/file/$release_root/$1 last;
}
```

Pages (a directory or a clean URL) become `index.html` served as
`text/html; charset=utf-8`; everything else is a file with the silo's type.
A site that prefers redirects for clean URLs (the app) uses
`rewrite ^/<path>/([^.]+)$ /<path>/$1/? permanent;` as its second line.

**3. The internal origin** (`location ^~ /_release/` with `/_release/page/` and
`/_release/file/`), shared by every site: `internal`, read-only proxy to the
silo with `Authorization` stripped. External requests to `/_release/…` get the
site's 404.

Its `Cache-Control` comes from `$release_cache_control` (maps in
`releases.conf`): an object stored with its own (signed) Cache-Control keeps
it; otherwise pages and RSC payloads get `no-cache`, top-level `assets/*` and
`_next/static/**` (content-hashed) get a year `immutable`, and anything else
five minutes. Pages and payloads must not outlive their build: Waku reloads the
whole document when the two come from different releases.

The host reloads through `release-map.path` → `release-map.service` →
`/usr/local/sbin/release-map-reload` (`nginx -t`, reload, keep a last-good copy;
a rejected map is put back).

## Allow-listed sites: the permissionless.money main site

The main site keeps its explicit locations (exact pages, `/locales/`, `/lib/`,
`/public/`, `/pages/`, `/dist/`, the `alpha/*` allow-lists, `location /` →
`pages/`): replacing them with one catch-all would serve more than today. So
instead of one location, the whole `server` names the release once and every
allow-listed location reads from `$release_root`:

```nginx
server {
    server_name permissionless.money www.permissionless.money;
    set $release permissionless-site/beta;          # sezs locations set their own

    location = /mint {
        proxy_pass http://127.0.0.1:9000/$release_root/pages/mint.html;
    }
    location /lib/ {                                 # prefix: rewrite, then pass
        rewrite ^/lib/(.*)$ /$release_root/lib/$1 break;
        proxy_pass http://127.0.0.1:9000;
    }
    ...
}
```

(`proxy_pass` with a variable passes the URI as written, so prefix locations
rewrite first.) The release is the site's `dist/` tree (`pages/`, `lib/`,
`public/`, `locales/`, `alpha/…`, `svg/`); nothing outside an allow-listed
location is reachable, whatever the release contains. The svg collections and
the 404 pages stay on their literal paths. Component `permissionless-site`,
root `sezs-static/sites/permissionless.money/site/r/<version>/`, channel `beta`.
Full conf: `deploy/release/nginx/permissionless.money.conf`.

The first release (`0.1.0+b1796331964`) is a byte-for-byte copy of the live
`static/permissionless.money/dist` (819 objects), with the served content types
kept through `SEZS_CONTENT_TYPES` (`cli build --types`), so promoting it changes
nothing a visitor can see.

## Releasing: run-release.sh (watcher with auto-rollback)

```sh
# beta, one phone signature; the page is tunnelled to the operator's machine
scripts/deploy/run-release.sh --component sezs-docs
SEZS_CONTENT_TYPES=types.json scripts/deploy/run-release.sh \
  --component permissionless-site --dir <dist> --snapshot-urls urls.txt
ssh -N -L 19555:127.0.0.1:19555 <release host>   # then open runs/latest/url.txt
```

It opens the broker tunnel (`19444` → deploy host `9444`), prepares the manifest
(`SEZS_MANIFEST_TTL`, default 3300 s, max 3600), serves the signing page on
`127.0.0.1:19555`, and after the scan uploads + promotes, then verifies:

- the broker channel and the deploy host's `live.map` name the new prefix;
- `check-served.py`: every manifest object through the origin nginx at its
  served URL, 200 and the manifest sha256 (edge sampled, report only);
- with `--snapshot-urls`: `site-snapshot.py` compares every listed URL (status,
  content-type, Location, Cache-Control, body sha256) with a baseline taken
  while the page waited; bodies that vary per request (MinIO error XML) are
  compared without the hash.

Any failure runs `rollback-release.sh` at once and re-compares. After a site's
first signed release, rolling back removes its `live.map` entry, so nginx serves
the legacy path again. Logs: `~/sezs-release-runs/<component>-<version>/result.log`.
Stable (two signers) is not automated; use `release-site.sh` by hand.

`site-snapshot.py urls --keys keys.txt` builds the URL list for the main site
from its object keys (every allow-listed URL, exact pages, deliberate 404s and
traversal probes).

## Version naming

`<semver>+b<counter>`, default `0.1.0+b<unix seconds>`. The `+b<counter>` suffix
is required (the ZIGM signing format refuses anything else); the counter only
has to increase. The version is the last path segment of the prefix and must
match `[A-Za-z0-9.+_-]+`.

## Add a new static site

1. **Component**: add it to `COMPONENTS` in `tools/release/src/policy.mjs`
   (`kind: 'static'`, `bucket: 'sezs-static'`, `root: 'sites/<host>/<path>/r/'`).
   The pointer accepts it automatically.
2. **Bucket policy**: if the root is outside `sites/permissionless.money/alpha/sezs/`,
   add its prefix to `deploy/release/broker-policy.json` (Put/Get + the List
   condition) and re-apply with the admin alias. Never widen the anonymous policy.
3. **nginx**: add one `location ^~ /<path>/ { set $release <component>/beta; … }`
   block (copy the docs or app shape) next to the others, plus
   `location = /<path> { absolute_redirect off; return 301 /<path>/; }`.
   If the site is live today from another path, add one line to
   `$release_legacy` so nothing changes until the first signed release.
4. `sudo nginx -t && sudo systemctl reload nginx`, then compare status + sha256
   of the index and a few assets before and after.
5. Release it: `scripts/deploy/release-site.sh --component <component> --channel beta --prepare`,
   sign offline, publish. Once `live.map` has its entry, delete the legacy line.

## Open issues

- **`/dist/` catch-all**: the main site's `location /dist/` serves the whole
  dist tree, including `alpha/*` pages that the specific allow-lists hide.
  Kept as is so the migration changed nothing; narrowing it is a site decision.
- **Site source**: the main site's build repo is not wired in; the first
  release mirrors the bucket. The next one needs a real build passed to `--dir`.
- **Shared runtime prefix**: `sezs-server`, `sezs-outpost` and
  `sezs-frost-payroll` all publish to `releases/sezs/<version>/`; the broker's
  `complete` refuses objects it did not expect, so they need one component (or
  per-binary prefixes) before the first runtime release.
- **MinIO 404 path leaks**: misses that reach the silo return its XML error,
  which names the bucket and key (e.g. `sites/…/r/<version>/…`). An
  `proxy_intercept_errors` + site 404 on those locations would hide it.

## Operating it

- Promote / roll back only through the broker (`release-site.sh`, `rollback-release.sh`);
  never edit `live.map` by hand.
- See what is live: `cat /srv/releases/live.map` (paths only) or
  `node tools/release/src/cli.mjs status --broker http://127.0.0.1:9444` (token from
  `~/.config/sezs-release/broker.token`).
- Apply log: `journalctl -t release-map`.

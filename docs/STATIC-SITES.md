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

The host reloads through `release-map.path` → `release-map.service` →
`/usr/local/sbin/release-map-reload` (`nginx -t`, reload, keep a last-good copy;
a rejected map is put back).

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

## Operating it

- Promote / roll back only through the broker (`release-site.sh`, `rollback-release.sh`);
  never edit `live.map` by hand.
- See what is live: `cat /srv/releases/live.map` (paths only) or
  `node tools/release/src/cli.mjs status --broker http://127.0.0.1:9444` (token from
  `~/.config/sezs-release/broker.token`).
- Apply log: `journalctl -t release-map`.

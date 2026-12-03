#!/usr/bin/env python3
"""Check that a site serves exactly the objects of a release manifest.

  check-served.py --manifest M.release.json --base /alpha/sezs/docs/ [--skip-prefix svg/] \
      [--host permissionless.money] [--origin http://127.0.0.1] [--edge https://permissionless.money] > report.txt

Every object in the manifest is fetched through the origin nginx at the URL the
site serves it on (index.html pages at their directory URL) and must come back
200 with the manifest's sha256. The edge is sampled (index and two more) and
only reported, since Cloudflare may cache for up to 300 s. Exit 1 on any
mismatch. Runs on the deploy host (stdin-fed over ssh is fine).
"""
import argparse, hashlib, http.client, json, sys, urllib.request

ap = argparse.ArgumentParser()
ap.add_argument('--manifest', required=True)
ap.add_argument('--base', required=True)
ap.add_argument('--skip-prefix', action='append', default=[])
ap.add_argument('--dir-index', action='store_true', help='serve <dir>/index.html at <dir>/')
ap.add_argument('--host', default='permissionless.money')
ap.add_argument('--origin', default='127.0.0.1')
ap.add_argument('--edge', default='https://permissionless.money')
a = ap.parse_args()

m = json.load(open(a.manifest))
objs = [o for o in m['objects'] if not o['path'].startswith(tuple(a.skip_prefix))]


def url_for(p):
    if a.dir_index and (p == 'index.html' or p.endswith('/index.html')):
        return a.base + p[: -len('index.html')]
    return a.base + p


def get(u):
    c = http.client.HTTPConnection(a.origin, timeout=20)
    try:
        c.request('GET', u, headers={'Host': a.host, 'Accept-Encoding': 'identity'})
        r = c.getresponse()
        return r.status, r.read()
    finally:
        c.close()


bad = 0
for o in objs:
    u = url_for(o['path'])
    try:
        st, body = get(u)
        sha = hashlib.sha256(body).hexdigest()
    except Exception as e:
        st, sha = type(e).__name__, ''
    if st != 200 or sha != o['sha256']:
        bad += 1
        print(f'BAD origin {u} status={st} sha={sha[:16]} want={o["sha256"][:16]}')
print(f'origin: {len(objs) - bad}/{len(objs)} objects served 200 and identical to the manifest ({m["component"]} {m["version"]})')

idx = [o for o in objs if o['path'] == 'index.html' or o['path'] == 'pages/index.html'][:1]
for o in idx + objs[:2]:
    u = url_for(o['path'])
    try:
        with urllib.request.urlopen(urllib.request.Request(a.edge + u, headers={'User-Agent': 'sezs-release-check'}), timeout=20) as r:
            sha = hashlib.sha256(r.read()).hexdigest()
            print(f'edge {u} {r.status} {"same as manifest" if sha == o["sha256"] else "differs (Cloudflare may cache up to 300s)"}')
    except Exception as e:
        print(f'edge {u} {getattr(e, "code", type(e).__name__)} (report only)')
sys.exit(1 if bad else 0)

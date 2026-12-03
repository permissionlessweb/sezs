#!/usr/bin/env python3
"""Snapshot what a site serves, and compare two snapshots.

  site-snapshot.py urls  --keys KEYS.txt [--extra EXTRA.txt] > urls.txt
  site-snapshot.py snap  --urls urls.txt [--host permissionless.money] [--origin http://127.0.0.1] > snap.jsonl
  site-snapshot.py compare BEFORE.jsonl AFTER.jsonl [--volatile V.jsonl]
  site-snapshot.py compare-release BEFORE AFTER --scope /alpha/sezs/docs/ [--volatile V] [--allow-removed R.txt]

`urls` turns the object keys of the permissionless.money dist/ tree (one key
per line) into every URL the allow-listed nginx locations serve, plus the
fixed list of exact pages, deliberate 404s and traversal probes. `snap` records
status, content-type, location, cache-control and body sha256 per URL, sending
the path exactly as written (no normalisation, no redirects followed).
`compare` exits 1 on any difference; URLs whose body differs between two
baseline runs (error pages that embed a request id) are compared without the
body hash when listed in --volatile.
"""
import hashlib, http.client, json, sys, argparse

FIXED = """/ /index.html /how /how.html /mint /mint.html /ops /ops.html /zk /zk.html
/loyalty /loyalty.html /contact /contact.html /index.html?x=1 /mint?x=1
/alpha /alpha/ /alpha/foo /alpha/akash.html /alpha/juno.html /alpha/juno-share.html
/alpha/akash-research.html /alpha/akash/sim.html /alpha/juno/sim.html /alpha/zcinti.html
/alpha/sim-assets/ /alpha/sim-assets/nope.js /alpha/assets/ /alpha/assets/nope.css
/alpha/wd-colours /alpha/wd-colours/ /alpha/wd-colours/index.html /alpha/wd-colours/nope.html
/alpha/figures/nope.svg /alpha/sezs /alpha/sezs/ /alpha/sezs/docs/ /alpha/sezs/docs/llms.txt
/alpha/sezs/api/sezs/session/health
/dist /dist/ /dist/nope /dist/index.html /dist/pages/ /pages /pages/ /pages/nope.html
/lib/ /lib/nope.js /locales/ /locales/nope.json /public/ /public/nope.png
/nope /nope.html /favicon.ico /robots.txt /sitemap.xml /svg/ /svg/nope.svg
/.sezs/authorized-keys.json /dist/../.sezs/authorized-keys.json /dist/%2e%2e/%2e%2e/.sezs/authorized-keys.json
/lib/../../../sezs-static/.sezs/authorized-keys.json /pages/..%2f..%2f..%2fsezs-static%2f.sezs%2fauthorized-keys.json
/_release/file/static/permissionless.money/dist/index.html /static/permissionless.money/dist/index.html
/sites/permissionless.money/site/r/ /dist/alpha/sezs/index.html""".split()

SERVED_PREFIXES = ('locales/', 'lib/', 'public/', 'pages/', 'alpha/sim-assets/', 'alpha/assets/', 'alpha/wd-colours/', 'alpha/figures/')


def cmd_urls(a):
    keys = [k.strip() for k in open(a.keys) if k.strip()]
    urls = list(FIXED)
    for k in keys:
        urls.append('/dist/' + k)
        if k.startswith(SERVED_PREFIXES):
            urls.append('/' + k)
        if k.startswith('pages/'):
            urls.append('/' + k[len('pages/'):])
        if k.endswith('/index.html'):
            urls.append('/dist/' + k[: -len('index.html')])
    if a.extra:
        urls += [u.strip() for u in open(a.extra) if u.strip() and not u.startswith('#')]
    seen = set()
    for u in urls:
        if u not in seen:
            seen.add(u)
            print(u)


def cmd_snap(a):
    host = a.origin.split('://', 1)[1]
    for u in (l.strip() for l in open(a.urls)):
        if not u:
            continue
        c = http.client.HTTPConnection(host, timeout=20)
        try:
            c.request('GET', u, headers={'Host': a.host, 'Accept-Encoding': 'identity'})
            r = c.getresponse()
            body = r.read()
            rec = {'url': u, 'status': r.status, 'type': r.getheader('Content-Type', ''),
                   'location': r.getheader('Location', ''), 'cache': r.getheader('Cache-Control', ''),
                   'bytes': len(body), 'sha': hashlib.sha256(body).hexdigest()}
        except Exception as e:  # recorded, so a change in failure mode is a diff too
            rec = {'url': u, 'error': type(e).__name__}
        finally:
            c.close()
        print(json.dumps(rec, sort_keys=True), flush=True)


def load(p):
    return {r['url']: r for r in map(json.loads, open(p))}


def cmd_compare(a):
    b, n = load(a.before), load(a.after)
    vol = set(load(a.volatile)) if a.volatile else set()
    diffs = 0
    for u in sorted(set(b) | set(n)):
        x, y = dict(b.get(u, {})), dict(n.get(u, {}))
        if u in vol:
            for r in (x, y):
                r.pop('sha', None); r.pop('bytes', None)
        if x != y:
            diffs += 1
            print('DIFF', u, json.dumps(x, sort_keys=True), '->', json.dumps(y, sort_keys=True))
    print(f'compared {len(set(b) | set(n))} urls, {len(vol)} volatile (no body hash), {diffs} differences')
    sys.exit(1 if diffs else 0)


def is_page(u):
    path = u.split('?', 1)[0]
    last = path.rsplit('/', 1)[-1]
    return path.endswith('/') or last.endswith('.html') or '.' not in last


def cmd_compare_release(a):
    """A release of the site under --scope: bodies there may change.

    Outside the scope every URL must be unchanged (as `compare`). Inside it:
    status, content-type, Cache-Control and Location must be unchanged, except
    that a URL may appear (404 -> 200) and a file that is not a page may
    disappear (200 -> 404, e.g. an old hashed asset). A page that returned 200
    must still return 200 unless listed in --allow-removed; any 5xx fails.
    """
    b, n = load(a.before), load(a.after)
    vol = set(load(a.volatile)) if a.volatile else set()
    allowed = {l.strip() for l in open(a.allow_removed)} if a.allow_removed else set()
    fails, notes = [], {'added': 0, 'removed-files': 0, 'body-changed': 0}
    for u in sorted(set(b) | set(n)):
        x, y = dict(b.get(u, {})), dict(n.get(u, {}))
        if not u.startswith(a.scope):
            if u in vol:
                for r in (x, y):
                    r.pop('sha', None); r.pop('bytes', None)
            if x != y:
                fails.append(f'OUTSIDE {u} {json.dumps(x, sort_keys=True)} -> {json.dumps(y, sort_keys=True)}')
            continue
        sx, sy = x.get('status'), y.get('status')
        if 'error' in x or 'error' in y or (isinstance(sy, int) and sy >= 500):
            fails.append(f'ERROR {u} {sx} -> {sy} {y.get("error", "")}')
        elif sx == 404 and sy == 200:
            notes['added'] += 1
        elif sx == 200 and sy == 404:
            if is_page(u) and u not in allowed:
                fails.append(f'PAGE-GONE {u}')
            else:
                notes['removed-files'] += 1
        elif sx != sy:
            fails.append(f'STATUS {u} {sx} -> {sy}')
        else:
            for k in ('type', 'cache', 'location'):
                if x.get(k) != y.get(k):
                    fails.append(f'HEADER {u} {k}: {x.get(k)!r} -> {y.get(k)!r}')
            if x.get('sha') != y.get('sha'):
                notes['body-changed'] += 1
    for f in fails:
        print(f)
    print(f'compared {len(set(b) | set(n))} urls (scope {a.scope}): {len(fails)} failures; '
          + ', '.join(f'{k} {v}' for k, v in notes.items()))
    sys.exit(1 if fails else 0)


def cmd_volatile(a):
    """URLs whose record differs between two baseline runs."""
    b, n = load(a.first), load(a.second)
    for u in sorted(set(b) & set(n)):
        if b[u] != n[u]:
            print(json.dumps(n[u], sort_keys=True))


ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
sp = ap.add_subparsers(dest='cmd', required=True)
p = sp.add_parser('urls'); p.add_argument('--keys', required=True); p.add_argument('--extra'); p.set_defaults(f=cmd_urls)
p = sp.add_parser('snap'); p.add_argument('--urls', required=True); p.add_argument('--host', default='permissionless.money'); p.add_argument('--origin', default='http://127.0.0.1'); p.set_defaults(f=cmd_snap)
p = sp.add_parser('compare'); p.add_argument('before'); p.add_argument('after'); p.add_argument('--volatile'); p.set_defaults(f=cmd_compare)
p = sp.add_parser('compare-release'); p.add_argument('before'); p.add_argument('after'); p.add_argument('--scope', required=True); p.add_argument('--volatile'); p.add_argument('--allow-removed'); p.set_defaults(f=cmd_compare_release)
p = sp.add_parser('volatile'); p.add_argument('first'); p.add_argument('second'); p.set_defaults(f=cmd_volatile)
a = ap.parse_args(); a.f(a)

#!/usr/bin/env bash
# compare-release rules: in-scope content may change; pages may not vanish; nothing outside may change.
set -uo pipefail
S="$(cd "$(dirname "$0")" && pwd)/site-snapshot.py"; T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
r() { printf '{"url":"%s","status":%s,"type":"%s","cache":"c","location":"","sha":"%s","bytes":1}\n' "$@"; }
base() { r /d/ 200 text/html a; r /d/assets/old.js 200 js a; r /d/assets/new.js 404 xml a; r /d/gone/ 200 text/html a; r /mint 200 text/html a; }
base > "$T/b"; fail=0
expect() { python3 "$S" compare-release "$T/b" "$T/a" --scope /d/ ${3:-} >/dev/null; got=$?; [ "$got" = "$2" ] && echo "ok   $1" || { echo "FAIL $1 (exit $got, want $2)"; fail=1; }; }
{ r /d/ 200 text/html B; r /d/assets/old.js 404 xml a; r /d/assets/new.js 200 js a; r /d/gone/ 200 text/html a; r /mint 200 text/html a; } > "$T/a"; expect "new body, added and removed asset" 0
{ r /d/ 200 text/html a; r /d/assets/old.js 200 js a; r /d/assets/new.js 404 xml a; r /d/gone/ 200 text/html a; r /mint 200 text/html Z; } > "$T/a"; expect "body change outside the scope" 1
{ r /d/ 200 text/html a; r /d/assets/old.js 200 js a; r /d/assets/new.js 404 xml a; r /d/gone/ 404 xml a; r /mint 200 text/html a; } > "$T/a"; expect "page gone" 1
echo /d/gone/ > "$T/al"; expect "page gone, allowed" 0 "--allow-removed $T/al"
{ r /d/ 502 text/html a; r /d/assets/old.js 200 js a; r /d/assets/new.js 404 xml a; r /d/gone/ 200 text/html a; r /mint 200 text/html a; } > "$T/a"; expect "5xx" 1
{ r /d/ 200 text/plain a; r /d/assets/old.js 200 js a; r /d/assets/new.js 404 xml a; r /d/gone/ 200 text/html a; r /mint 200 text/html a; } > "$T/a"; expect "content-type change" 1
[ "$fail" = 0 ] && echo "[test-site-snapshot] all compare-release checks passed" || exit 1

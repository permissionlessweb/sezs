#!/usr/bin/env bash
# Vocs full-static → out/ for loopback static serving.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SRC="$ROOT/dist/public"
DEST="$ROOT/out"
if [[ ! -f "$SRC/index.html" ]]; then
  echo "prepare-static: missing $SRC/index.html — run vocs build" >&2
  exit 1
fi
rm -rf "$DEST"
mkdir -p "$DEST"
cp -a "$SRC"/. "$DEST"/
# Vocs bakes absolute build paths (cacheDir, rootDir, search-index ids) into
# text assets. Strip the checkout root so no local path is published.
REPO_ROOT="$(cd "$ROOT/../.." && pwd)"
find "$DEST" -type f \( -name '*.js' -o -name '*.json' -o -name '*.html' -o -name '*.css' -o -name '*.txt' -o -name '*.map' \) -print0 |
  xargs -0 perl -pi -e "s#\Q$REPO_ROOT\E/##g; s#\Q$REPO_ROOT\E##g"
if grep -rIl -F -e "$REPO_ROOT" -e "$HOME/" "$DEST" >/dev/null; then
  echo "prepare-static: a local path is still in out/" >&2
  grep -rIl -F -e "$REPO_ROOT" -e "$HOME/" "$DEST" >&2
  exit 1
fi
if [[ -f "$DEST/serve-node.js" || -d "$DEST/server" ]]; then
  echo "prepare-static: server files leaked into out/" >&2
  exit 1
fi
echo "prepare-static: $(find "$DEST" -name '*.html' | wc -l | tr -d ' ') html files"

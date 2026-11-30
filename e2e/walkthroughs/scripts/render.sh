#!/usr/bin/env bash
# Render a walkthrough mp4. Loopback / local only.
set -euo pipefail
export PATH="$HOME/.local/bin:$HOME/.nvm/versions/node/v24.18.0/bin:/opt/homebrew/bin:$PATH"

GUIDE="${1:-${GUIDE:-install}}"
ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
WT="$(cd "$(dirname "$0")/.." && pwd)"
OUT_DIR="$ROOT/docs/guides/renders"
OUT="$OUT_DIR/${GUIDE}.mp4"

cd "$WT"
if [[ ! -d node_modules/remotion ]]; then
  echo "Installing @sezs/walkthroughs dependencies (local package, not the monorepo workspace)..."
  pnpm install --ignore-workspace
  pnpm rebuild esbuild --config.ignore-scripts=false || true
fi

# Build every timeline so src/timelines.generated.ts stays complete;
# render only the requested composition.
pnpm exec tsx scripts/build-timeline.ts --guide=all
mkdir -p "$OUT_DIR" out
# Pin the composition id to the guide id registered in src/Root.tsx
pnpm exec remotion render "src/index.ts" "$GUIDE" "$OUT" \
  --timeout=120000

echo "Rendered $OUT"
ffprobe -v error -show_entries format=duration -of default=nw=1:nk=1 "$OUT" | awk '{printf "duration %.2fs\n",$1}'

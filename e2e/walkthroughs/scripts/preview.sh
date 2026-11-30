#!/usr/bin/env bash
# Remotion Studio on loopback only. Do not bind 3051 or 3057.
set -euo pipefail
export PATH="$HOME/.local/bin:$HOME/.nvm/versions/node/v24.18.0/bin:/opt/homebrew/bin:$PATH"

WT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$WT"
if [[ ! -d node_modules/remotion ]]; then
  pnpm install --ignore-workspace
  pnpm rebuild esbuild --config.ignore-scripts=false || true
fi
pnpm exec tsx scripts/build-timeline.ts --guide=all
exec pnpm exec remotion studio src/index.ts --host 127.0.0.1 --port 3058

#!/usr/bin/env bash
# Record walkthrough scenarios from a running e2e env with Playwright.
#   env-record.sh <manifest.json> [scenario ...]   (default: email-signin)
# Output: <root>/recordings/<scenario>/<viewport>.webm + .png + steps.json
set -euo pipefail
m="${1:?manifest}"; shift || true
repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH"
rec="$repo/e2e/recorder"
if [ ! -d "$rec/node_modules/playwright-core" ]; then
  (cd "$rec" && pnpm install --ignore-workspace --offline >/dev/null 2>&1) || \
  (cd "$rec" && pnpm install --ignore-workspace >/dev/null) || { echo "recorder install failed" >&2; exit 1; }
fi
SEZS_E2E_MANIFEST="$m" node "$rec/record.mjs" "$@"

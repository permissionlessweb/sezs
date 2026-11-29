#!/usr/bin/env bash
# Install the ops CLIs into ~/.local/bin (or $XDG_BIN_HOME).
#
#   tools/ops/install.sh
#
# Links, never copies, so the repo stays the source of truth:
#   sezs-tunnel          loopback tunnel to the deploy host (optional jump host)
#   sezs-release-static  publish app + docs through the broker
#   sezs-release         manifest/sign/upload/promote/rollback CLI
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
BIN="${XDG_BIN_HOME:-$HOME/.local/bin}"
mkdir -p "$BIN"

ln -sfn "$ROOT/tools/ops/tunnel.sh" "$BIN/sezs-tunnel"
ln -sfn "$ROOT/scripts/deploy/release-static.sh" "$BIN/sezs-release-static"
ln -sfn "$ROOT/tools/release/src/cli.mjs" "$BIN/sezs-release"
chmod +x "$ROOT/tools/ops/tunnel.sh" "$ROOT/scripts/deploy/release-static.sh" "$ROOT/tools/release/src/cli.mjs"

printf 'installed into %s:\n' "$BIN"
ls -l "$BIN"/sezs-tunnel "$BIN"/sezs-release-static "$BIN"/sezs-release | sed 's/^/  /'
echo
echo "shell check: command -v sezs-tunnel && sezs-tunnel status"

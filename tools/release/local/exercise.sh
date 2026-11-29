#!/usr/bin/env bash
# Release exercise without Docker: S3 stub + broker + CLI.
#   tools/release/local/exercise.sh
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
exec node "$ROOT/tools/release/local/exercise.mjs"

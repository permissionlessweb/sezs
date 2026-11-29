#!/usr/bin/env bash
# Serve the recording studio on loopback only.
#
#   scripts/studio-serve.sh            # http://127.0.0.1:8787
#   PORT=9000 scripts/studio-serve.sh
#
# The studio is a generated single-file page (scripts/studio-generate.py) that
# plays the rendered TTS, shows the teleprompter, and records takes with the
# browser MediaRecorder. It refuses to bind anywhere but 127.0.0.1: the
# manifest lists local event and wallet details, and takes stay on the machine.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
STUDIO="$ROOT/docs/guides/studio"
PORT="${PORT:-8787}"

if [ ! -f "$STUDIO/index.html" ]; then
  echo "studio is not generated yet; run: just studio" >&2
  exit 1
fi

echo "studio: http://127.0.0.1:$PORT"
exec python3 -m http.server "$PORT" --bind 127.0.0.1 --directory "$STUDIO"

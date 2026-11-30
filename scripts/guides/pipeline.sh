#!/usr/bin/env bash
# The guide recording pipeline, end to end, from the repo.
#
#   scripts/guides/pipeline.sh                 # validate + lint + transcripts + studio manifest
#   scripts/guides/pipeline.sh --audio         # also render TTS for every guide
#   scripts/guides/pipeline.sh --audio --strict-voice onramp-zec-peer
#   scripts/guides/pipeline.sh --check         # CI mode: no writes, fail on drift
#
# Stages
#   1. narration-validate  schema (1.1.0) and flow-node/gap rules
#   2. narration-lint      STE voice, banned words, length, openings
#   3. transcript.py       teleprompter markdown per guide
#   4. render-guide-tts.py per-step audio via Say It (or `say` fallback)
#   5. studio-generate.py  recording studio manifest + lint
#
# Model note: Say It downloads model weights in the app UI once. Until a model
# is installed the renderer falls back to macOS `say`; --strict-voice turns
# that into a failure so a robot take cannot be mistaken for a finished one.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

audio=0
strict_voice=0
check=0
guides=()

for arg in "$@"; do
  case "$arg" in
    --audio) audio=1 ;;
    --strict-voice) strict_voice=1; audio=1 ;;
    --check) check=1 ;;
    -h|--help) sed -n '2,22p' "$0"; exit 0 ;;
    *) guides+=("$arg") ;;
  esac
done

log() { printf '\n\033[1m== %s\033[0m\n' "$*"; }

log "schema + flow graph"
python3 scripts/narration-validate.py

log "voice lint"
python3 scripts/narration-lint.py docs/guides/narration

log "ui accuracy (routes + labels against app source)"
python3 scripts/guides/ui-audit.py --strict

log "trail coverage (narration <-> trail <-> selectors)"
python3 scripts/guides/trail-audit.py --strict

log "transcripts"
python3 scripts/guides/transcript.py "${guides[@]}"

if [ "$audio" = "1" ]; then
  log "tts"
  args=(--engine "${SEZS_TTS_ENGINE:-auto}")
  [ "$strict_voice" = "1" ] && args+=(--strict)
  python3 scripts/render-guide-tts.py "${args[@]}" "${guides[@]}"
fi

if [ "$check" = "1" ]; then
  log "drift check"
  # Only deterministic outputs: audio and the studio page are local artifacts.
  drift="docs/guides/narration/*.yaml docs/guides/narration/transcripts"
  if ! git diff --quiet -- $drift; then
    echo "narration artifacts changed; commit them or run without --check" >&2
    git --no-pager diff --stat -- $drift >&2
    exit 1
  fi
  echo "narration yaml + transcripts are committed"
fi

if [ -d docs/studio ] || [ -f scripts/studio-generate.py ]; then
  log "studio manifest"
  python3 scripts/studio-generate.py
  python3 scripts/studio-lint.py
fi

log "done"

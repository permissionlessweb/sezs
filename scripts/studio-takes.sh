#!/usr/bin/env bash
# Convert downloaded human takes (webm/m4a/mp4/aiff) into wav files at the
# expected docs/guides/narration/audio/<guide>/human/<step-id>.wav path.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
INBOX="${STUDIO_INBOX:-$ROOT/docs/guides/studio/inbox}"
AUDIO="$ROOT/docs/guides/narration/audio"
# Also scan a user Downloads folder if present (local only).
DOWNLOADS="${STUDIO_DOWNLOADS:-$HOME/Downloads}"

have() { command -v "$1" >/dev/null 2>&1; }

convert_one() {
  local src="$1" dest="$2"
  mkdir -p "$(dirname "$dest")"
  if have afconvert; then
    # afconvert wants a known source; webm often needs ffmpeg first.
    case "${src##*.}" in
      wav)
        cp "$src" "$dest"
        ;;
      aiff|aif|caf)
        afconvert -f WAVE -d LEI16 "$src" "$dest"
        ;;
      *)
        if have ffmpeg; then
          ffmpeg -y -hide_banner -loglevel error -i "$src" -ac 1 -ar 44100 "$dest"
        else
          echo "Need ffmpeg to convert $src" >&2
          return 1
        fi
        ;;
    esac
  elif have ffmpeg; then
    ffmpeg -y -hide_banner -loglevel error -i "$src" -ac 1 -ar 44100 "$dest"
  else
    echo "Need afconvert or ffmpeg on PATH" >&2
    return 1
  fi
}

# guide ids from narration yaml names
guides=()
for y in "$ROOT"/docs/guides/narration/*.yaml; do
  b="$(basename "$y" .yaml)"
  [[ "$b" == "ste-lexicon" ]] && continue
  guides+=("$b")
done

converted=0
skipped=0
# From inbox: files named <step-id>.webm (or m4a) — we also accept <guide>--<step>.ext
scan_dir() {
  local dir="$1" default_guide="${2:-}"
  [[ -d "$dir" ]] || return 0
  shopt -s nullglob
  local f base ext guide step dest
  for f in "$dir"/*.{webm,m4a,mp4,aiff,aif,wav,ogg}; do
    [[ -f "$f" ]] || continue
    base="$(basename "$f")"
    ext="${base##*.}"
    base="${base%.*}"
    guide="$default_guide"
    step="$base"
    if [[ "$base" == *--* ]]; then
      guide="${base%%--*}"
      step="${base#*--}"
    elif [[ -z "$guide" ]]; then
      # try to match step id prefix against known guides
      for g in "${guides[@]}"; do
        if [[ "$base" == "${g%%-*}-"* ]] || grep -q -E "^[[:space:]]*-[[:space:]]*id:[[:space:]]*${base}[[:space:]]*$" "$ROOT/docs/guides/narration/${g}.yaml" 2>/dev/null; then
          # last resort: if the step id exists uniquely in one yaml
          :
        fi
      done
      # Resolve unique owner of this step id
      local hits=()
      for g in "${guides[@]}"; do
        if python3 - "$ROOT/docs/guides/narration/${g}.yaml" "$base" << 'PY'
import sys, yaml
from pathlib import Path
doc = yaml.safe_load(Path(sys.argv[1]).read_text())
sid = sys.argv[2]
for s in (doc or {}).get("steps") or []:
    if s.get("id") == sid:
        sys.exit(0)
sys.exit(1)
PY
        then
          hits+=("$g")
        fi
      done
      if [[ ${#hits[@]} -eq 1 ]]; then
        guide="${hits[0]}"
      else
        echo "skip (ambiguous or unknown step id): $f" >&2
        skipped=$((skipped + 1))
        continue
      fi
    fi
    dest="$AUDIO/$guide/human/${step}.wav"
    if [[ -f "$dest" && "$dest" -nt "$f" ]]; then
      echo "up to date  $dest"
      continue
    fi
    echo "convert  $f  ->  $dest"
    if convert_one "$f" "$dest"; then
      converted=$((converted + 1))
    else
      skipped=$((skipped + 1))
    fi
  done
  shopt -u nullglob
}

scan_dir "$INBOX"
# also convert any raw takes already sitting next to expected human audio
for g in "${guides[@]}"; do
  scan_dir "$AUDIO/$g/human" "$g"
done
# optional Downloads pickup of *exactly* step-id names, not a broad crawl
if [[ -d "$DOWNLOADS" ]]; then
  scan_dir "$DOWNLOADS"
fi

echo "Converted $converted take(s). Skipped $skipped."
echo "Re-run: make studio"

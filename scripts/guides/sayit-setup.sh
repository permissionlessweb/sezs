#!/usr/bin/env bash
# Install or upgrade the Say It TTS runtime used by the guide recorder.
#
#   scripts/guides/sayit-setup.sh                 # latest released build
#   scripts/guides/sayit-setup.sh --check         # report only, no install
#   scripts/guides/sayit-setup.sh --from-source v0.4.0
#
# Why: guide audio went through macOS `say` (system voice) and sounded like a
# phone menu. Say It runs open MLX models locally, so narration keeps working
# offline. 0.4.0 is merged upstream but not tagged yet, so the default path
# installs the newest release and --from-source builds a tag/branch when Xcode
# is present.
#
# One step cannot be automated: model weights are downloaded by the app UI.
# After installing, open Say It -> Settings -> Models -> Download Phonon 31M
# English (or Kokoro). ~110 MB, one time, offline afterwards.
set -euo pipefail

REPO="callebtc/sayit"
APP="/Applications/Say It.app"
MODE="install"
SOURCE_REF=""

while [ $# -gt 0 ]; do
  case "$1" in
    --check) MODE="check" ;;
    --from-source) MODE="source"; SOURCE_REF="${2:?--from-source needs a tag or branch}"; shift ;;
    -h|--help) sed -n '2,18p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
  shift
done

say() { printf '[sayit] %s\n' "$*"; }

current_version() {
  [ -d "$APP" ] || { echo ""; return; }
  defaults read "$APP/Contents/Info" CFBundleShortVersionString 2>/dev/null || echo ""
}

latest_release() {
  curl -fsSL --max-time 30 "https://api.github.com/repos/$REPO/releases/latest" \
    | python3 -c 'import json,sys; d=json.load(sys.stdin); print(d["tag_name"], d["assets"][0]["browser_download_url"])'
}

service_running() {
  command -v sayit >/dev/null 2>&1 && sayit service status 2>/dev/null | grep -q Running
}

report() {
  local have
  have=$(current_version)
  say "installed: ${have:-none}"
  say "cli: $(command -v sayit || echo missing)"
  if service_running; then
    say "service: running"
  else
    say "service: not running (open -a 'Say It')"
  fi
  if command -v sayit >/dev/null 2>&1; then
    say "models:"
    sayit models 2>/dev/null | sed 's/^/  /' | head -6
  fi
}

install_release() {
  local tag url dmg
  read -r tag url <<<"$(latest_release)"
  say "latest release: $tag"
  if [ "$(current_version)" = "${tag#v}" ]; then
    say "already on $tag"
  else
    dmg="${TMPDIR:-/tmp}/SayIt-$tag.dmg"
    say "downloading $url"
    curl -fsSL --max-time 600 -o "$dmg" "$url"
    osascript -e 'quit app "Say It"' 2>/dev/null || true
    sleep 2
    local mnt
    mnt=$(hdiutil attach -nobrowse -quiet "$dmg" | awk 'END{print $NF}')
    [ -d "$mnt/Say It.app" ] || { echo "unexpected dmg layout: $mnt" >&2; exit 1; }
    rm -rf "$APP"
    cp -R "$mnt/Say It.app" /Applications/
    hdiutil detach -quiet "$mnt" || true
    say "installed ${tag#v} -> $APP"
  fi
  open -a "Say It" || true
  sleep 8
  ln -sf "$APP/Contents/Helpers/sayit" "$HOME/bin/sayit" 2>/dev/null || true
}

build_from_source() {
  local ref="$1" work
  if ! xcodebuild -version >/dev/null 2>&1; then
    cat >&2 <<'EOF'
[sayit] building from source needs full Xcode (xcodebuild), not just the
        Command Line Tools. Install Xcode, select it with
          sudo xcode-select -s /Applications/Xcode.app
        then re-run: scripts/guides/sayit-setup.sh --from-source <ref>
        The released build installed by the default path already supports
        --output/--no-play, which is all the recorder needs.
EOF
    exit 1
  fi
  work="${TMPDIR:-/tmp}/sayit-src"
  rm -rf "$work"
  git clone --depth 1 --branch "$ref" "https://github.com/$REPO" "$work"
  if ! command -v xcodegen >/dev/null 2>&1; then
    say "installing xcodegen (brew)"
    brew install xcodegen
  fi
  ( cd "$work" && ./Scripts/build-app.sh )
  local built
  built=$(find "$work/Build" -maxdepth 3 -name "Say It.app" -type d | head -1)
  [ -n "$built" ] || { echo "build produced no Say It.app" >&2; exit 1; }
  osascript -e 'quit app "Say It"' 2>/dev/null || true
  sleep 2
  rm -rf "$APP"
  cp -R "$built" /Applications/
  say "built $ref -> $APP"
  open -a "Say It" || true
}

case "$MODE" in
  check) report ;;
  install) install_release; report ;;
  source) build_from_source "$SOURCE_REF"; report ;;
esac

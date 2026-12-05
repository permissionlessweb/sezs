#!/usr/bin/env bash
# Wallet check-in on AVD sezs-e2e-zigner. Real zpq verify of the bytes the
# device wrote. SimulatedTransport is not a pass. The script never taps a
# terms screen.
set -euo pipefail

repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
zigner="${SEZS_ZIGNER_WORKTREE:-$HOME/abstract/_worktrees/zigner-bonsai-pq}"
out="$repo/e2e-artifacts/bonsai-usher-checkin"
report="$out/report.json"
lock="/tmp/sezs-e2e.lock"
avd="sezs-e2e-zigner"
port=5682
pkg="net.rotko.zigner.debug"
serial="emulator-$port"
bonsai_e2e="${SEZS_BONSAI_E2E:-$HOME/abstract/_worktrees/sezs-e2e-bonsai/e2e/bonsai/target/release/bonsai-e2e}"
sdk="$out/android-sdk"
lib_sdk="$HOME/Library/Android/sdk"
brew_sdk="/opt/homebrew/share/android-commandlinetools"
emu_log="$out/emulator.log"
held=0
started_emu=0

log() { printf '[bonsai-usher-checkin] %s\n' "$*" >&2; }

cleanup() {
  if [ "$started_emu" = 1 ] && [ -f "$out/emulator.pid" ]; then
    kill "$(cat "$out/emulator.pid")" 2>/dev/null || true
  fi
  if [ "$held" = 1 ]; then
    rm -f "$lock/owner"
    rmdir "$lock" 2>/dev/null || true
    held=0
  fi
}
trap cleanup EXIT

take_lock() {
  local i=0
  while ! mkdir "$lock" 2>/dev/null; do
    i=$((i + 1))
    if [ "$i" -gt 60 ]; then
      log "lock $lock still held after 10 minutes"
      exit 1
    fi
    sleep 10
  done
  held=1
  printf '%s %s\n' "$$" "bonsai-usher-checkin" >"$lock/owner"
}

setup_sdk() {
  mkdir -p "$sdk"
  ln -sfn "$brew_sdk/platforms" "$sdk/platforms"
  ln -sfn "$brew_sdk/build-tools" "$sdk/build-tools"
  ln -sfn "$brew_sdk/ndk" "$sdk/ndk"
  ln -sfn "$brew_sdk/licenses" "$sdk/licenses"
  ln -sfn "$lib_sdk/platform-tools" "$sdk/platform-tools"
  ln -sfn "$lib_sdk/emulator" "$sdk/emulator"
  ln -sfn "$lib_sdk/system-images" "$sdk/system-images"
}

adb() { "$sdk/platform-tools/adb" "$@"; }

foreground() {
  adb -s "$serial" shell dumpsys window 2>/dev/null | awk '/mCurrentFocus|mFocusedApp/ {print; exit}'
}

tos_visible() {
  local focus
  focus=$(foreground || true)
  printf '%s\n' "$focus" | grep -Eiq 'terms|TermsOfService|ToSActivity|setupwizard'
}

boot_emulator() {
  export ANDROID_SDK_ROOT="$sdk"
  export ANDROID_HOME="$sdk"
  export ANDROID_AVD_HOME="${ANDROID_AVD_HOME:-$HOME/.cache/sezs-m3/avd}"
  if adb devices | awk '{print $1}' | grep -qx "$serial"; then
    log "emulator already on $serial"
  else
    log "starting $avd on port $port"
    # -no-snapshot-save loads the old snapshot and drops this session's
    # userdata on exit. Pull evidence before the emulator stops.
    nohup "$sdk/emulator/emulator" -avd "$avd" -port "$port" -no-window -no-audio -no-boot-anim -no-snapshot-save \
      >"$emu_log" 2>&1 &
    echo $! >"$out/emulator.pid"
    started_emu=1
  fi
  local i=0
  until adb -s "$serial" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r' | grep -q '^1$'; do
    i=$((i + 1))
    if [ "$i" -gt 90 ]; then
      log "emulator did not finish booting"
      exit 1
    fi
    sleep 2
  done
  if tos_visible; then
    log "terms screen is in front. not accepting it."
    printf '%s\n' "$(foreground)" >"$out/foreground.txt"
    exit 2
  fi
}

mkdir -p "$out"
setup_sdk
take_lock
boot_emulator

export ANDROID_SDK_ROOT="$sdk"
export ANDROID_HOME="$sdk"
export PATH="$sdk/platform-tools:$PATH"

log "building and running the instrumented check-in"
set +e
(
  cd "$zigner"
  ./gradlew :android:connectedDebugAndroidTest -PbonsaiPq -x checkPalette \
    -Pandroid.testInstrumentationRunnerArguments.class=net.rotko.zigner.BonsaiCheckinInstrumentedTest \
    -Pandroid.testInstrumentationRunnerArguments.bonsaiRequire=true
) >"$out/gradle.log" 2>&1
gradle_rc=$?
set -e
log "gradle exit $gradle_rc"

if [ "$gradle_rc" != 0 ]; then
  python3 - "$report" "$gradle_rc" <<'PY'
import json, sys
path, rc = sys.argv[1], int(sys.argv[2])
json.dump({
  "scenario": "bonsai-usher-checkin",
  "ok": False,
  "emulator_sign": {"ok": False, "reason": f"gradle exit {rc}"},
  "host_verify": {"ok": False, "reason": "no device bytes"},
  "transport": {"ok": False, "blocked": True, "reason": "not attempted"},
  "contract": {"ok": False, "blocked": True, "reason": "not attempted"},
}, open(path, "w"), indent=2)
print()
PY
  exit "$gradle_rc"
fi

# connectedDebugAndroidTest uninstalls the debug app when it returns.
# Reinstall both apks and sign again, then pull, before the emulator exits.
app_apk="$zigner/android/build/outputs/apk/debug/android-debug.apk"
test_apk="$zigner/android/build/outputs/apk/androidTest/debug/android-debug-androidTest.apk"
log "reinstalling $pkg and running the instrumented check-in"
adb -s "$serial" install -r "$app_apk"
adb -s "$serial" install -r "$test_apk"
adb -s "$serial" shell am instrument -w \
  -e class net.rotko.zigner.BonsaiCheckinInstrumentedTest \
  -e bonsaiRequire true \
  "$pkg.test/androidx.test.runner.AndroidJUnitRunner" >"$out/instrument.txt"
if ! grep -q 'OK (1 test)' "$out/instrument.txt"; then
  log "instrumented check-in did not pass"
  exit 1
fi
pull="$out/pull"
rm -rf "$pull"
mkdir -p "$pull"
adb -s "$serial" exec-out run-as "$pkg" cat files/bonsai-e2e/public_key.bin >"$pull/public_key.bin"
adb -s "$serial" exec-out run-as "$pkg" cat files/bonsai-e2e/message.bin >"$pull/message.bin"
adb -s "$serial" exec-out run-as "$pkg" cat files/bonsai-e2e/signature.bin >"$pull/signature.bin"
pk_len=$(wc -c <"$pull/public_key.bin" | tr -d ' ')
msg_len=$(wc -c <"$pull/message.bin" | tr -d ' ')
sig_len=$(wc -c <"$pull/signature.bin" | tr -d ' ')
if [ "$pk_len" != 40 ] || [ "$msg_len" != 152 ] || [ "$sig_len" != 7812 ]; then
  log "pulled sizes pk=$pk_len msg=$msg_len sig=$sig_len"
  exit 1
fi
if ! grep -q '^SEZS-USHER-CHECKIN-V1$' "$pull/message.bin"; then
  log "pulled message is not a check-in"
  exit 1
fi
mv "$pull/public_key.bin" "$out/public_key.bin"
mv "$pull/message.bin" "$out/message.bin"
mv "$pull/signature.bin" "$out/signature.bin"
rmdir "$pull"
pk_hex=$(python3 -c 'print(open("'"$out"'/public_key.bin","rb").read().hex())')

set +e
"$bonsai_e2e" verify --public-key "$pk_hex" --message-file "$out/message.bin" --signature-file "$out/signature.bin" \
  >"$out/verify.out" 2>"$out/verify.err"
verify_rc=$?
python3 - <<PY
from pathlib import Path
p = Path("$out/signature.bin")
b = bytearray(p.read_bytes())
b[-1] ^= 0x01
Path("$out/signature-flipped.bin").write_bytes(b)
PY
"$bonsai_e2e" verify --public-key "$pk_hex" --message-file "$out/message.bin" --signature-file "$out/signature-flipped.bin" \
  >"$out/verify-flipped.out" 2>"$out/verify-flipped.err"
flipped_rc=$?
set -e

host_ok=0
if [ "$verify_rc" = 0 ] && [ "$flipped_rc" != 0 ]; then
  host_ok=1
fi

python3 - "$report" "$verify_rc" "$flipped_rc" "$host_ok" "$pk_hex" "$pk_len" "$msg_len" "$sig_len" <<'PY'
import json, os, sys
report, verify_rc, flipped_rc, host_ok, pk_hex, pk_len, msg_len, sig_len = sys.argv[1:]
image = os.popen("docker image inspect terp-core:v6.5.0-bonsai.1-arm64 >/dev/null 2>&1; echo $?").read().strip() == "0"
wasm = os.path.isfile(os.path.expanduser("~/abstract/_worktrees/sezs-e2e-bonsai/contracts/artifacts/bonsai_usher.wasm"))
binary = os.path.isfile(os.path.expanduser("~/abstract/_worktrees/sezs-e2e-bonsai/e2e/bonsai/target/release/bonsai-e2e"))
event_wasm = os.path.isfile(os.path.expanduser("~/abstract/_worktrees/sezs-e2e-bonsai-wallets/contracts/artifacts/cw_event_manifold.wasm"))
doc = {
  "scenario": "bonsai-usher-checkin",
  "ok": False,
  "status": "partial" if host_ok == "1" else "failed",
  "palette_check": "skipped, pre-existing raw Color in UnifiedTransactionScreen.kt",
  "emulator_sign": {
    "ok": True,
    "avd": "sezs-e2e-zigner",
    "package": "net.rotko.zigner.debug",
    "public_key_bytes": int(pk_len),
    "message_bytes": int(msg_len),
    "signature_bytes": int(sig_len),
    "public_key_hex": pk_hex,
  },
  "host_verify": {
    "ok": host_ok == "1",
    "tool": "bonsai-e2e verify",
    "verify_exit": int(verify_rc),
    "flipped_exit": int(flipped_rc),
  },
  "transport": {
    "ok": False,
    "blocked": True,
    "reason": "host Bluetooth is off and sezs-outpost only implements SimulatedTransport. That transport is not a result. No GATT central is in the outpost crate.",
  },
  "contract": {
    "ok": False,
    "blocked": True,
    "image": "terp-core:v6.5.0-bonsai.1-arm64",
    "image_present": image,
    "wasm_present": wasm,
    "scenario_binary_present": binary,
    "event_wasm_present": event_wasm,
    "reason": "terp-core:v6.5.0-bonsai.1-arm64, bonsai_usher.wasm, and bonsai-e2e are present. The chain env still requires cw_event_manifold.wasm, which is not in the artifact paths, so the contract scenario was not started.",
  },
}
json.dump(doc, open(report, "w"), indent=2)
print()
PY

log "report $report"
# Device bytes plus host verify are not the whole scenario. Transport and
# the contract leg are recorded blocked above. A blocked leg is not a pass.
if [ "$host_ok" != 1 ]; then
  log "host verify failed"
  exit 1
fi
log "device sign and host verify passed; transport and contract stay blocked"
exit 3

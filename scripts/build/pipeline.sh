#!/usr/bin/env bash
# Build the artifact set scripts/e2e/env.sh consumes.
# Writes build/out/pipeline.env. Does not start e2e and does not copy
# terp-core, zigner, or zafu into this tree.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
cd "$root"
# shellcheck disable=SC1091
source "$root/build/pins"

out="$root/build/out"
lock=/tmp/sezs-build.lock
if ! mkdir "$lock" 2>/dev/null; then
  echo "pipeline: /tmp/sezs-build.lock is held" >&2
  exit 1
fi
echo $$ >"$lock/pid"
cleanup() {
  rm -f "$lock/pid"
  rmdir "$lock" || true
}
trap cleanup EXIT

image="$TERP_IMAGE_REPO:$TERP_IMAGE_VERSION"
got=$(docker image inspect --format '{{.Id}}' "$image")
if [ "$got" != "$TERP_IMAGE_DIGEST" ]; then
  echo "pipeline: $image id is $got, pin is $TERP_IMAGE_DIGEST" >&2
  exit 1
fi

export PATH="/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"

cargo build --locked --manifest-path "$root/crates/Cargo.toml" --release \
  -p sezs-server -p sezs-orch
cargo build --locked --manifest-path "$root/crates/sezs-zec-watcher/Cargo.toml" \
  --release --features regtest \
  --bin sezs-zec-watcher --bin sezs-zec-regtest-wallet

[ "$(uname -m)" = "arm64" ] || {
  echo "pipeline: OPTIMIZER_ID is the arm64 image" >&2
  exit 1
}
got=$(docker image inspect --format '{{.Id}}' "$OPTIMIZER_IMAGE")
if [ "$got" != "$OPTIMIZER_ID" ]; then
  echo "pipeline: $OPTIMIZER_IMAGE id is $got, pin is $OPTIMIZER_ID" >&2
  exit 1
fi
TERP_OPTIMIZER_ID="$OPTIMIZER_ID" just optimize
SEZS_REBUILD_CIRCUITS=1 just circuits

mkdir -p "$out/bin" "$out/wasm"
cp "$root/crates/target/release/sezs-server" "$out/bin/sezs-server"
cp "$root/crates/target/release/sezs-orch-deploy" "$out/bin/sezs-orch-deploy"
cp "$root/crates/sezs-zec-watcher/target/release/sezs-zec-watcher" "$out/bin/sezs-zec-watcher"
cp "$root/crates/sezs-zec-watcher/target/release/sezs-zec-regtest-wallet" "$out/bin/sezs-zec-regtest-wallet"
cp "$root/contracts/artifacts/cw_event_manifold.wasm" "$out/wasm/cw_event_manifold.wasm"

cat >"$out/pipeline.env" <<EOF
export SEZS_SERVER_BIN=$out/bin/sezs-server
export SEZS_ORCH_DEPLOY_BIN=$out/bin/sezs-orch-deploy
export SEZS_CONTRACT_ARTIFACTS=$out/wasm
export SEZS_ZEC_BIN_DIR=$out/bin
EOF

echo "pipeline: wrote $out/pipeline.env"
echo "pipeline: image $image $TERP_IMAGE_DIGEST"

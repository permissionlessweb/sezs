#!/usr/bin/env bash
# Zcash for the e2e env: a real regtest chain, real wallets, the real watcher.
#
#   env-zec.sh chain   <root>                        -> <root>/zec.json
#   env-zec.sh watcher <root> <server_url> <token_file>
#
# chain: zakurad (regtest, loopback, NU5+NU6 at height 1) + lightwalletd;
#   a buyer wallet (sezs-zec-regtest-wallet) is funded by mining coinbase to its
#   transparent receiver and shielding it into Orchard after coinbase maturity;
#   an event wallet's UFVK is the watcher's only key; a block producer mines a
#   block every SEZS_E2E_ZEC_BLOCK_SECS (default 2) like a live chain.
# watcher: sezs-zec-watcher (built with --features regtest) scans with the
#   event UFVK, and reports memo-matched payments with SEZS_ZEC_MIN_CONF
#   confirmations to sezs-server's loopback watcher channel.
set -euo pipefail
cmd="${1:?chain|watcher}"; root="${2:?root}"
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo=$(cd "$here/../.." && pwd)
BINS="${SEZS_ZEC_BIN_DIR:-$repo/crates/sezs-zec-watcher/target/release}"
WALLET="$BINS/sezs-zec-regtest-wallet"
WATCHER="$BINS/sezs-zec-watcher"
ZAKURAD="${ZAKURAD_BIN:-$HOME/.ict-rs/bins/zakurad}"
LWD="${LIGHTWALLETD_BIN:-$HOME/.ict-rs/bins/lightwalletd}"
Z="$root/zec"
log() { printf '[e2e-zec] %s\n' "$*" >&2; }
free_port() { python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1])'; }
record_pid() { echo "$1 $2 ${3:-}" >>"$root/run/pids"; }
jfield() { python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))[sys.argv[2]])' "$1" "$2"; }

case "$cmd" in
  chain)
    for b in "$WALLET" "$WATCHER" "$ZAKURAD" "$LWD"; do
      [ -x "$b" ] || { log "missing $b (cd crates/sezs-zec-watcher && cargo build --release --features regtest)"; exit 1; }
    done
    mkdir -p "$Z/state" "$Z/lwd"; chmod 700 "$Z"
    "$WALLET" keygen --dir "$Z/buyer" >"$Z/buyer.json"
    "$WALLET" keygen --dir "$Z/event" >"$Z/event.json"
    TADDR=$(jfield "$Z/buyer.json" taddr)
    RPC=$(free_port); P2P=$(free_port); LWDP=$(free_port); LWDH=$(free_port)
    cat >"$Z/zakurad.toml" <<T
# e2e env regtest node: loopback only, ephemeral state.
[network]
network = "Regtest"
listen_addr = "127.0.0.1:$P2P"
cache_dir = false
initial_testnet_peers = []

[network.testnet_parameters.activation_heights]
NU5 = 1
NU6 = 1

[state]
ephemeral = true
cache_dir = "$Z/state"

[rpc]
listen_addr = "127.0.0.1:$RPC"
enable_cookie_auth = false

[mining]
internal_miner = false
miner_address = "$TADDR"
T
    nohup "$ZAKURAD" --config "$Z/zakurad.toml" start >"$root/logs/zakurad.log" 2>&1 &
    record_pid zakurad $! "$RPC"
    rpc() { curl -s -m 300 -H 'content-type: application/json' -d "{\"jsonrpc\":\"1.0\",\"id\":1,\"method\":\"$1\",\"params\":$2}" "http://127.0.0.1:$RPC"; }
    i=0; until rpc getblockcount '[]' | grep -q '"result"'; do i=$((i+1)); [ "$i" -lt 120 ] || { log "zakurad did not answer"; exit 1; }; sleep 0.5; done
    # Coinbase to the buyer, then enough blocks for maturity (100) on the first ones.
    rpc generate '[110]' >/dev/null
    nohup "$LWD" --no-tls-very-insecure --grpc-bind-addr "127.0.0.1:$LWDP" --http-bind-addr "127.0.0.1:$LWDH" \
      --rpchost 127.0.0.1 --rpcport "$RPC" --rpcuser e2e --rpcpassword e2e --no-backend-check \
      --data-dir "$Z/lwd" --log-file "$root/logs/lightwalletd.log" >/dev/null 2>&1 &
    record_pid lightwalletd $! "$LWDP"
    export SEZS_ZEC_LIGHTWALLETD="http://127.0.0.1:$LWDP"
    i=0; until "$WALLET" init --dir "$Z/buyer" --birthday 2 >"$Z/buyer-init.json" 2>"$root/logs/zec-wallet.log"; do
      i=$((i+1)); [ "$i" -lt 40 ] || { log "buyer wallet init failed (logs/zec-wallet.log)"; exit 1; }; sleep 0.5; done
    "$WALLET" sync --dir "$Z/buyer" >/dev/null
    "$WALLET" shield-coinbase --dir "$Z/buyer" >"$Z/shield.json" 2>>"$root/logs/zec-wallet.log" \
      || { log "shielding coinbase failed (logs/zec-wallet.log)"; exit 1; }
    rpc generate '[2]' >/dev/null
    "$WALLET" sync --dir "$Z/buyer" >/dev/null
    "$WALLET" balance --dir "$Z/buyer" >"$Z/buyer-balance.json"
    # Live block production.
    nohup python3 - "$RPC" "${SEZS_E2E_ZEC_BLOCK_SECS:-2}" >"$root/logs/zec-miner.log" 2>&1 <<'PY' &
import json, sys, time, urllib.request
rpc, secs = sys.argv[1], float(sys.argv[2])
while True:
    try:
        req = urllib.request.Request(f"http://127.0.0.1:{rpc}", headers={"content-type": "application/json"},
            data=json.dumps({"jsonrpc": "1.0", "id": 1, "method": "generate", "params": [1]}).encode())
        urllib.request.urlopen(req, timeout=60).read()
    except Exception as e:
        print("generate failed:", e, flush=True)
    time.sleep(secs)
PY
    record_pid zec-miner $! ""
    python3 - "$root/zec.json" "$RPC" "$LWDP" "$Z" <<'PY'
import json, sys
out, rpc, lwd, z = sys.argv[1:5]
rd = lambda p: json.load(open(f"{z}/{p}"))
json.dump({
    "network": "regtest", "node": "zakurad (Zakura, Zebra-based) regtest", "rpc": f"http://127.0.0.1:{rpc}",
    "lightwalletd": f"http://127.0.0.1:{lwd}",
    "eventUa": rd("event.json")["ua"], "eventUfvkFile": rd("event.json")["ufvkFile"],
    "buyer": {"dir": f"{z}/buyer", "ua": rd("buyer.json")["ua"], "taddr": rd("buyer.json")["taddr"],
              "balance": rd("buyer-balance.json")},
    "fundingTxids": {"shieldCoinbase": rd("shield.json")["txids"]},
}, open(out, "w"), indent=2)
PY
    log "regtest zcash up: lightwalletd 127.0.0.1:$LWDP, buyer orchard $(jfield "$Z/buyer-balance.json" orchardSpendable) zat, shield tx $(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["txids"][0])' "$Z/shield.json")"
    ;;
  watcher)
    server="${3:?server url}"; token="${4:?token file}"
    W="$Z/watcher"; mkdir -p "$W"; chmod 700 "$W"
    cp "$(jfield "$root/zec.json" eventUfvkFile)" "$W/ufvk"; chmod 600 "$W/ufvk"
    export SEZS_ZEC_NETWORK=regtest SEZS_ZEC_UFVK_FILE="$W/ufvk" SEZS_ZEC_WALLET_DIR="$W" \
      SEZS_ZEC_LIGHTWALLETD="$(jfield "$root/zec.json" lightwalletd)" SEZS_SERVER_URL="$server" \
      SEZS_WATCHER_TOKEN_FILE="$token" SEZS_ZEC_MIN_CONF="${SEZS_E2E_ZEC_MIN_CONF:-2}" \
      SEZS_WATCHER_POLL_SECS="${SEZS_E2E_WATCHER_POLL_SECS:-2}"
    tip=$(curl -s -H 'content-type: application/json' -d '{"jsonrpc":"1.0","id":1,"method":"getblockcount","params":[]}' "$(jfield "$root/zec.json" rpc)" | python3 -c 'import json,sys;print(json.load(sys.stdin)["result"])')
    "$WATCHER" init --birthday "$tip" >"$root/logs/zec-watcher.log" 2>&1
    nohup "$WATCHER" run >>"$root/logs/zec-watcher.log" 2>&1 &
    record_pid zec-watcher $! ""
    log "sezs-zec-watcher (regtest build) scanning from $tip with the event UFVK, min_conf $SEZS_ZEC_MIN_CONF"
    ;;
  *) echo "usage: env-zec.sh chain|watcher <root> ..." >&2; exit 2 ;;
esac

#!/usr/bin/env bash
# SEZS ephemeral e2e environment: one entry point for tests and recordings.
#
#   scripts/e2e/env.sh up        # chain (ict-rs) + contracts (sezs-orch) + backend + web + docs + seeds
#   scripts/e2e/env.sh status    # print the manifest path and health
#   scripts/e2e/env.sh test      # run the suites against the running env
#   scripts/e2e/env.sh record    # Playwright recordings (desktop + mobile) of walkthrough scenarios
#   scripts/e2e/env.sh down      # stop everything this env started and delete its state
#   scripts/e2e/env.sh all       # up, test, record, down (down runs even on failure)
#
# Everything binds 127.0.0.1 on ephemeral ports; nothing reuses the lab map
# (3051/3058/26657...) and nothing talks to a public chain. Nothing is mocked:
#   payments  a Zcash regtest chain (zakurad + lightwalletd); the buyer pays from
#             a real shielded wallet with real proofs; the real sezs-zec-watcher
#             (regtest build, env-local UFVK) detects it and reports to the server
#             (scripts/e2e/env-zec.sh)
#   email     sezs-server's SMTP adapter -> usher Postfix MTA -> guest MX over
#             SMTP; guests read codes from their own Maildir (scripts/e2e/env-mail.sh)
# Key material (terpd test keys, regtest seeds/UFVK, the watcher token) stays in
# the env's 0700 directory and is never printed.
#
# Manifest: $SEZS_E2E_HOME/current names the env root; <root>/manifest.json.
set -euo pipefail

cmd="${1:-status}"
repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
app="$repo/apps/sezs"
home_dir="${SEZS_E2E_HOME:-$HOME/.cache/sezs-e2e}"
pointer="$home_dir/current"
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"

log() { printf '[e2e-env] %s\n' "$*" >&2; }
UP_ACTIVE=0
on_up_fail() {
  UP_ACTIVE=0
  log "up failed; tearing down (logs kept in $home_dir/last-failed-logs)"
  rm -rf "$home_dir/last-failed-logs"
  [ -n "${ROOT:-}" ] && cp -R "$ROOT/logs" "$home_dir/last-failed-logs" 2>/dev/null
  do_down || true
}
die() {
  log "ERROR: $*"
  if [ "$UP_ACTIVE" = 1 ]; then on_up_fail; fi
  exit 1
}
now() { python3 -c 'import time; print(f"{time.time():.3f}")'; }
since() { python3 -c "import time; print(round(time.time()-$1,1))"; }

free_port() {
  python3 - <<'PY'
import socket
s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()
PY
}

http_ok() { curl -sf --max-time 5 -o /dev/null "$1"; }

wait_http() { # url seconds label
  local i=0
  while [ "$i" -lt "$2" ]; do
    http_ok "$1" && return 0
    sleep 1; i=$((i + 1))
  done
  die "$3 did not answer at $1 within $2s"
}

jget() { # file key.path
  python3 - "$1" "$2" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
for k in sys.argv[2].split("."):
    d = d.get(k) if isinstance(d, dict) else None
    if d is None: break
print("" if d is None else (json.dumps(d) if isinstance(d, (dict, list)) else d))
PY
}

current_root() {
  [ -f "$pointer" ] || return 1
  local r; r=$(cat "$pointer")
  [ -n "$r" ] && [ -d "$r" ] || return 1
  printf '%s\n' "$r"
}

record_pid() { echo "$1 $2 ${3:-}" >>"$ROOT/run/pids"; }

terpd_bin() {
  local c
  for c in "${SEZS_V2_TERPD:-}" "${TERPD:-}" "$(command -v terpd 2>/dev/null || true)"; do
    [ -n "$c" ] && [ -x "$c" ] && { printf '%s\n' "$c"; return 0; }
  done
  return 1
}

# ---------------------------------------------------------------------------
load_pipeline() {
  local envf="$repo/build/out/pipeline.env"
  local pins="$repo/build/pins"
  [ -f "$pins" ] || die "no $pins"
  [ -f "$envf" ] || die "no $envf. Run just pipeline. e2e does not invent artifact paths."
  # shellcheck disable=SC1090
  source "$pins"
  [[ "${TERP_IMAGE_DIGEST:?}" =~ ^sha256:[0-9a-f]{64}$ ]] || die "pin digest is not sha256 and 64 hex"
  local got tag_id
  got=$(docker image inspect --format '{{.Id}}' "$TERP_IMAGE_DIGEST")
  [ "$got" = "$TERP_IMAGE_DIGEST" ] || die "pinned image id is not local: $got"
  tag_id=$(docker image inspect --format '{{.Id}}' "$TERP_IMAGE_REPO:$TERP_IMAGE_VERSION")
  [ "$tag_id" = "$TERP_IMAGE_DIGEST" ] || die "tag $TERP_IMAGE_REPO:$TERP_IMAGE_VERSION moved off $TERP_IMAGE_DIGEST"
  # ict-rs formats repository:version. sha256:<hex> is the local image id.
  local hex="${TERP_IMAGE_DIGEST#sha256:}"
  # shellcheck disable=SC1090
  source "$envf"
  export TERP_IMAGE_REPO=sha256
  export TERP_IMAGE_VERSION="$hex"
  [ -x "${SEZS_SERVER_BIN:?}" ] || die "pipeline sezs-server missing: $SEZS_SERVER_BIN"
  [ -x "${SEZS_ORCH_DEPLOY_BIN:?}" ] || die "pipeline sezs-orch-deploy missing: $SEZS_ORCH_DEPLOY_BIN"
  [ -f "${SEZS_CONTRACT_ARTIFACTS:?}/cw_event_manifold.wasm" ] || die "pipeline wasm missing"
  [ -x "${SEZS_ZEC_BIN_DIR:?}/sezs-zec-watcher" ] || die "pipeline watcher missing"
  [ -x "${SEZS_ZEC_BIN_DIR}/sezs-zec-regtest-wallet" ] || die "pipeline regtest wallet missing"
  [ -x "${SEZS_CIRCUIT_E2E_BIN:?}" ] || die "pipeline circuit-e2e missing: $SEZS_CIRCUIT_E2E_BIN"
  [ -f "${SEZS_CONTRACT_ARTIFACTS}/pq_host_meter.wasm" ] || die "pipeline meter wasm missing"
  [ -f "$repo/circuits/sezs-ticket-v2/artifacts/sezs_consume_v2.params" ] || die "pipeline circuit params missing"
  [ -f "$repo/circuits/sezs-ticket-v2/artifacts/sezs_consume_v2.vkbody" ] || die "pipeline verifying key missing"
}

# ---------------------------------------------------------------------------
do_up() {
  local r
  if r=$(current_root 2>/dev/null); then
    die "an env is already up at $r (run: scripts/e2e/env.sh down)"
  fi
  load_pipeline
  local t_start; t_start=$(now)
  local id; id="$(date +%Y%m%d%H%M%S)-$(python3 -c 'import secrets; print(secrets.token_hex(3))')"
  ROOT="${TMPDIR:-/tmp}"; ROOT="${ROOT%/}/sezs-e2e-$id"
  mkdir -p "$ROOT"/keys "$ROOT"/logs "$ROOT"/run "$ROOT"/state "$ROOT"/mail "$ROOT"/recordings "$ROOT"/artifacts
  chmod 700 "$ROOT" "$ROOT/keys" "$ROOT/state"
  mkdir -p "$home_dir"
  printf '%s\n' "$ROOT" >"$pointer"
  : >"$ROOT/run/pids"
  log "env $id at $ROOT"
  # Anything that fails from here on must not leave a half env behind.
  UP_ACTIVE=1
  trap 'if [ "$UP_ACTIVE" = 1 ]; then on_up_fail; fi' ERR INT TERM

  local TERPD; TERPD=$(terpd_bin) || die "terpd not found (set SEZS_V2_TERPD)"
  local KEYS="$ROOT/keys"

  # 1. Role keys (test keyring inside the env; mnemonics never printed).
  local names="curator coord service usher artist guest"
  local addrs="" n
  for n in $names; do
    "$TERPD" keys add "$n" --keyring-backend test --home "$KEYS" --output json >"$KEYS/.$n.json" 2>&1 \
      || die "terpd keys add $n failed"
    python3 - "$KEYS/.$n.json" "$KEYS/$n.addr" "$KEYS/$n.mnemonic" <<'PY'
import json, os, re, sys
raw = open(sys.argv[1]).read()
m = re.search(r"\{.*\}", raw, re.S)
d = json.loads(m.group(0))
open(sys.argv[2], "w").write(d["address"] + "\n")
fd = os.open(sys.argv[3], os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
os.write(fd, (d["mnemonic"] + "\n").encode()); os.close(fd)
os.remove(sys.argv[1])
PY
    addrs="$addrs${addrs:+,}$(cat "$KEYS/$n.addr")"
  done
  python3 -c 'import secrets,os,sys; fd=os.open(sys.argv[1], os.O_WRONLY|os.O_CREAT|os.O_TRUNC, 0o600); os.write(fd, secrets.token_hex(32).encode()); os.close(fd)' "$KEYS/watcher.token"
  log "role keys: $names (addresses in keys/*.addr)"

  # 1b. Zcash regtest (background: funding needs coinbase maturity + a proof)
  #     and the two Postfix MTAs.
  bash "$repo/scripts/e2e/env-zec.sh" chain "$ROOT" >"$ROOT/logs/zec-setup.log" 2>&1 &
  local zec_setup=$!
  if [ "${SEZS_E2E_STACK:-}" = 1 ]; then
    bash "$repo/scripts/e2e/env-stack.sh" mail "$ROOT" >"$ROOT/logs/mail-setup.log" 2>&1 \
      || die "stack mail failed (logs/mail-setup.log)"
  else
    bash "$repo/scripts/e2e/env-mail.sh" up "$ROOT" "$id" >"$ROOT/logs/mail-setup.log" 2>&1 \
      || die "mail MTAs failed (logs/mail-setup.log)"
  fi
  log "mail: usher MTA $(jget "$ROOT/mail.json" smtpUrl) -> guest MX $(jget "$ROOT/mail.json" guestMx.hostname) (*.$(jget "$ROOT/mail.json" guestDomain))"

  # 2. Chain via ict-rs (Docker), funded at genesis; bridge-checked through ict-rs-cw-orch.
  local ICT_BIN
  ICT_BIN=$(bash "$repo/scripts/e2e/ict-chain-build.sh" 2>"$ROOT/logs/ict-chain-build.log") \
    || die "ict-chain build failed (logs/ict-chain-build.log)"
  [ -x "$ICT_BIN" ] || die "no sezs-ict-chain binary at $ICT_BIN"
  local t_chain; t_chain=$(now)
  TERP_IMAGE_REPO="$TERP_IMAGE_REPO" TERP_IMAGE_VERSION="$TERP_IMAGE_VERSION" \
  SEZS_E2E_ID="$id" SEZS_E2E_GENESIS_ADDRS="$addrs" SEZS_E2E_BRIDGE_MNEMONIC_FILE="$KEYS/curator.mnemonic" \
    nohup "$ICT_BIN" --out "$ROOT/chain.json" --stop-file "$ROOT/run/chain.stop" >"$ROOT/logs/chain.log" 2>&1 &
  record_pid chain $! ""
  local cpid=$! i=0
  while [ "$i" -lt 300 ]; do
    [ -f "$ROOT/chain.json" ] && break
    kill -0 "$cpid" 2>/dev/null || die "chain exited early (logs/chain.log)"
    sleep 1; i=$((i + 1))
  done
  [ "$(jget "$ROOT/chain.json" ok)" = "True" ] || die "chain not ready: $(jget "$ROOT/chain.json" error) (logs/chain.log)"
  local RPC GRPC LCD CHAIN_ID
  RPC=$(jget "$ROOT/chain.json" rpc); GRPC=$(jget "$ROOT/chain.json" grpc)
  LCD=$(jget "$ROOT/chain.json" lcd); CHAIN_ID=$(jget "$ROOT/chain.json" chainId)
  log "chain $CHAIN_ID up in $(since "$t_chain")s rpc=$RPC grpc=$GRPC lcd=$LCD bridge_daemon_ok=$(jget "$ROOT/chain.json" bridge.daemon_ok)"

  # 3. Contracts via the sezs-orch cw-orch deploy suite.
  local EVENT_ID="${SEZS_E2E_EVENT_ID:-e2e-night}"
  python3 - "$ROOT/event-spec.json" "$EVENT_ID" "$ROOT/artifacts/$EVENT_ID-nip52.json" <<'PY'
import json, sys, time
out, eid, meta = sys.argv[1], sys.argv[2], sys.argv[3]
start = int(time.time()) + 14 * 86400
# Same 32-byte ASCII door key as sezs-orch door_auth_hex(). Printed consent
# binds these bytes; an empty key makes ConsumeTicket unverifiable.
door = ("sezs-lab-door-auth-v2".ljust(32, "x")).encode().hex()
spec = {"events": [{
    "id": eid, "name": "SEZS e2e night", "status": "announced",
    "start": start, "end": start + 7 * 3600, "timezone": "Africa/Dakar",
    "venue_label": "Loopback Hall", "domain": "http://127.0.0.1",
    "door_auth_pubkey": door,
    "summary": "Ephemeral e2e event.", "content": "Seeded by scripts/e2e/env.sh",
    "location": "127.0.0.1", "metadata_path": meta,
    "lineup": [{"id": "slot-01", "index": 0, "role": "artist", "handle": "E2E Artist",
                "start": start, "duration_min": 60, "lane": "main"}],
    "tiers": [{"id": "ga", "label": "General admission", "guest_weight": 1,
               "list_cents": 2000, "supply": 100, "rails": ["zec", "penumbra"]}],
    "faq": [], "sponsors": [], "raffles": [],
}]}
json.dump(spec, open(out, "w"), indent=2)
PY
  local DEPLOY_BIN="${SEZS_ORCH_DEPLOY_BIN:?}"
  local ART="${SEZS_CONTRACT_ARTIFACTS:?}"
  shasum -a 256 "$ART/cw_event_manifold.wasm" | awk '{print $1}' >"$ROOT/artifacts/cw_event_manifold.sha256"
  echo "$ART" >"$ROOT/artifacts/source"
  local SKIP_CIRCUIT=1; [ "${SEZS_E2E_CIRCUIT:-0}" = 1 ] && SKIP_CIRCUIT=0
  local t_dep; t_dep=$(now)
  (
    export NETWORK=local SEZS_NETWORK=local SEZS_CHAIN_ID="$CHAIN_ID" \
      SEZS_GRPC="$GRPC" SEZS_RPC="$RPC" SEZS_LCD="$LCD" \
      SEZS_SESSION_ROOT="$ROOT" STATE_FILE="$ROOT/cw-orch-state.json" \
      SEZS_DEPLOYMENT_ID="e2e-$id" SEZS_EVENT_SPEC="$ROOT/event-spec.json" \
      SEZS_MANIFEST_OUT="$ROOT/events-manifest.json" \
      SEZS_CURATOR="$(cat "$KEYS/curator.addr")" SEZS_COORD="$(cat "$KEYS/coord.addr")" \
      SEZS_SERVICE="$(cat "$KEYS/service.addr")" SEZS_USHER="$(cat "$KEYS/usher.addr")" \
      SEZS_CONTRACT_ARTIFACTS="$ART" \
      SEZS_MINIMAL_STACK="${SEZS_MINIMAL_STACK:-1}" SEZS_SKIP_CIRCUIT_UPLOAD="$SKIP_CIRCUIT" \
      RUST_LOG="${RUST_LOG:-warn}"
    SEZS_DEPLOY_SECP256K1="$("$TERPD" keys export curator --unarmored-hex --unsafe --yes --keyring-backend test --home "$KEYS" 2>/dev/null)"
    export SEZS_DEPLOY_SECP256K1
    exec "$DEPLOY_BIN"
  ) >"$ROOT/logs/deploy.out" 2>"$ROOT/logs/deploy.log" || die "sezs-orch-deploy failed (logs/deploy.log)"
  local CONTRACT; CONTRACT=$(jget "$ROOT/terp-boot.json" contract)
  [ -n "$CONTRACT" ] || die "deploy wrote no event contract (logs/deploy.log)"
  log "sezs-orch deployed $EVENT_ID -> $CONTRACT in $(since "$t_dep")s"

  wait "$zec_setup" || die "zcash regtest setup failed (logs/zec-setup.log)"
  local ZEC_DEST; ZEC_DEST=$(jget "$ROOT/zec.json" eventUa)
  log "$(tail -1 "$ROOT/logs/zec-setup.log")"

  # 4. Backend (one bind): SMTP email, ZEC rail to the env's event UA.
  local SRV_PORT WEB_PORT DOCS_PORT
  WEB_PORT=$(free_port); DOCS_PORT=$(free_port)
  local SRV WEB="http://127.0.0.1:$WEB_PORT" DOCS="http://127.0.0.1:$DOCS_PORT"
  if [ "${SEZS_E2E_STACK:-}" = 1 ]; then
    SRV="http://127.0.0.1:3058"
    SEZS_STACK_WEB="$WEB" bash "$repo/scripts/e2e/env-stack.sh" server "$ROOT" "$EVENT_ID" "$CONTRACT" "$LCD" \
      >"$ROOT/logs/stack-server.log" 2>&1 || die "stack server failed (logs/stack-server.log)"
    wait_http "$SRV/sezs/session/health" 90 sezs-server
  else
    SRV_PORT=$(free_port)
    SRV="http://127.0.0.1:$SRV_PORT"
    local SERVER_BIN="${SEZS_SERVER_BIN:?}"
    SEZS_BIND="$SRV_PORT" SEZS_SESSION_HOST=127.0.0.1 SEZS_STATE_DIR="$ROOT/state" \
    SEZS_EVENT_CONTRACT="$CONTRACT" SEZS_EVENT_ID="$EVENT_ID" SEZS_LCD="$LCD" \
    SEZS_ALLOWED_ORIGINS="$WEB,$SRV" SEZS_EMAIL_ALLOWED_ORIGINS="$WEB,$SRV" \
    SEZS_EMAIL_ENABLE=1 SEZS_EMAIL_PROVIDER=smtp SEZS_EMAIL_SMTP_URL="$(jget "$ROOT/mail.json" smtpUrl)" \
    SEZS_EMAIL_FROM="$(jget "$ROOT/mail.json" from)" \
    SEZS_TICKET_RAILS=zec SEZS_TICKET_ZEC_DEST="$ZEC_DEST" SEZS_ZEC_PRICE_SOURCE="${SEZS_E2E_ZEC_PRICE:-fixed:40}" \
    SEZS_WATCHER_TOKEN_FILE="$KEYS/watcher.token" SEZS_SPLASH_APP="$WEB" \
    SEZS_COOKIE_SECURE=0 \
      nohup "$SERVER_BIN" >"$ROOT/logs/sezs-server.log" 2>&1 &
    record_pid sezs-server $! "$SRV_PORT"
    wait_http "$SRV/sezs/session/health" 30 sezs-server
    bash "$repo/scripts/e2e/env-zec.sh" watcher "$ROOT" "$SRV" "$KEYS/watcher.token" 2>>"$ROOT/logs/zec-setup.log" \
      || die "sezs-zec-watcher failed to start (logs/zec-watcher.log)"
  fi

  # 5. Webapp (Next dev, same-origin /sezs proxy) and docs (static). The
  #    browser ticket library (Rust -> wasm) is built from source when missing.
  if [ ! -f "$app/public/zk/sezs-ticket-v2/sezs_ticket_v2_wasm.js" ]; then
    log "building the ticket wasm from circuits/sezs-ticket-v2 (first run only)"
    SEZS_TICKET_V2_SRC="$repo/circuits/sezs-ticket-v2" bash "$app/scripts/build-ticket-v2-wasm.sh" \
      >"$ROOT/logs/ticket-wasm.log" 2>&1 || die "ticket wasm build failed (logs/ticket-wasm.log)"
  fi
  (
    cd "$app"
    NEXT_PUBLIC_SEZS_SPLASH=1 SEZS_BACKEND_URL="$SRV" SEZS_LCD="$LCD" \
    NEXT_PUBLIC_SEZS_LCD="$LCD" NEXT_PUBLIC_SEZS_RPC="$RPC" NEXT_PUBLIC_SEZS_REST="$LCD" \
    NEXT_PUBLIC_SEZS_CHAIN_ID="$CHAIN_ID" NEXT_PUBLIC_SEZS_EVENTS="$CONTRACT" \
    NEXT_PUBLIC_SEZS_EVENT_CONTRACT="$CONTRACT" NEXT_PUBLIC_SEZS_DOCS="$DOCS" \
    NEXT_TELEMETRY_DISABLED=1 \
      exec node_modules/.bin/next dev -p "$WEB_PORT" -H 127.0.0.1
  ) >"$ROOT/logs/web.log" 2>&1 &
  record_pid web $! "$WEB_PORT"
  local DOCS_OUT="${SEZS_E2E_DOCS_OUT:-$repo/websites/sezs-docs/out}"
  if [ -d "$DOCS_OUT" ]; then
    nohup python3 -m http.server "$DOCS_PORT" --bind 127.0.0.1 --directory "$DOCS_OUT" >"$ROOT/logs/docs.log" 2>&1 &
    record_pid docs $! "$DOCS_PORT"
  else
    log "no built docs at $DOCS_OUT (set SEZS_E2E_DOCS_OUT or build websites/sezs-docs); docs skipped"
    DOCS=""
  fi
  local RUNTIME_URL=""
  if [ "${SEZS_E2E_BITCHAT_SIM:-1}" != "0" ]; then
    local RUNTIME_BIN="${SEZS_EVENT_RUNTIME_BIN:-}"
    if [ -z "$RUNTIME_BIN" ]; then
      for cand in "$repo/crates/target/release/sezs-event-runtime" "$repo/crates/target/debug/sezs-event-runtime"; do
        [ -x "$cand" ] && RUNTIME_BIN="$cand" && break
      done
    fi
    if [ -n "$RUNTIME_BIN" ] && [ -x "$RUNTIME_BIN" ]; then
      local RUNTIME_PORT; RUNTIME_PORT=$(free_port)
      RUNTIME_URL="http://127.0.0.1:$RUNTIME_PORT"
      SEZS_EVENT_RUNTIME_HOST=127.0.0.1 SEZS_EVENT_RUNTIME_PORT="$RUNTIME_PORT" \
      SEZS_EVENT_RUNTIME_STATE="$ROOT/state/event-runtime" \
        nohup "$RUNTIME_BIN" >"$ROOT/logs/event-runtime.log" 2>&1 &
      record_pid event-runtime $! "$RUNTIME_PORT"
      wait_http "$RUNTIME_URL/v1/bitchat/sim/status" 20 sezs-event-runtime
      log "bitchat_ble_sim: $RUNTIME_URL (virtual Noise XX BLE peer bus ready)"
    else
      log "sezs-event-runtime binary not built; bitchat_ble_sim skipped (set SEZS_EVENT_RUNTIME_BIN or build -p sezs-event-runtime)"
    fi
  fi
  wait_http "$WEB/" 300 webapp
  [ -z "$DOCS" ] || wait_http "$DOCS/" 20 docs

  # 6. Manifest, then seeds.
  python3 - "$ROOT" "$id" "$SRV" "$WEB" "$DOCS" "$EVENT_ID" "$CONTRACT" "$t_start" "$DOCS_OUT" "$RUNTIME_URL" <<'PY'
import json, os, sys, time
root, eid, srv, web, docs, event_id, contract, t0, docs_out, runtime_url = sys.argv[1:11]
rd = lambda p: open(os.path.join(root, p)).read().strip()
chain = json.load(open(os.path.join(root, "chain.json")))
boot = json.load(open(os.path.join(root, "terp-boot.json")))
deploy = json.load(open(os.path.join(root, "events-manifest.json")))
accounts = {n: {"address": rd(f"keys/{n}.addr"), "keyName": n}
            for n in ["curator", "coord", "service", "usher", "artist", "guest"]}
m = {
    "schema": "sezs-e2e-env/1",
    "id": eid, "root": root, "createdAt": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
    "mode": {"payments": "zcash regtest (zakurad + lightwalletd); shielded Orchard transfers with real proofs; real sezs-zec-watcher (regtest build) with an env-local UFVK",
             "email": "sezs-server SMTP adapter -> usher Postfix MTA -> guest MX (SMTP, per-guest subdomain) -> Maildir",
             "chain": "ict-rs docker terpd, single validator",
             "contracts": "sezs-orch-deploy (cw-orch Daemon)"},
    "urls": {"backend": srv, "web": web, "docs": docs or None, "eventRuntime": runtime_url or None,
             "rpc": chain["rpc"], "grpc": chain["grpc"], "lcd": chain["lcd"]},
    "capabilities": {"bitchat_ble_sim": bool(runtime_url)},
    "chain": {k: chain.get(k) for k in ("chainId", "image", "runtime", "containers", "denom", "bridge", "startupSecs")},
    "contracts": {"event": contract, "coordinators": boot.get("coordinators"), "ushers": boot.get("ushers"),
                  "zkid": boot.get("zkid"), "codes": deploy.get("codes"),
                  "eventWasmSha256": rd("artifacts/cw_event_manifold.sha256"),
                  "artifactsDir": rd("artifacts/source")},
    "event": {"id": event_id, "tier": "ga", "listCents": 2000},
    "docsSource": docs_out if docs else None,
    "accounts": accounts,
    "keyring": {"backend": "test", "home": os.path.join(root, "keys"),
                "note": "env-local throwaway keys; never printed"},
    "zec": {k: v for k, v in json.load(open(os.path.join(root, "zec.json"))).items() if k != "eventUfvkFile"},
    "mail": json.load(open(os.path.join(root, "mail.json"))),
    "viewports": {"desktop": {"width": 1440, "height": 900},
                  "mobile": {"width": 390, "height": 844, "deviceScaleFactor": 3, "isMobile": True, "hasTouch": True}},
    "scenarios": {},
    "timings": {"upSecsBeforeSeed": round(time.time() - float(t0), 1), "chainStartupSecs": chain.get("startupSecs")},
}
p = os.path.join(root, "manifest.json")
json.dump(m, open(p, "w"), indent=2)
os.chmod(p, 0o600)
PY
  local t_seed; t_seed=$(now)
  SEZS_E2E_MANIFEST="$ROOT/manifest.json" SEZS_V2_TERPD="$TERPD" \
    node "$repo/e2e/env/seed.mjs" >"$ROOT/logs/seed.log" 2>&1 || die "seeding failed (logs/seed.log)"
  python3 - "$ROOT/manifest.json" "$t_start" "$t_seed" <<'PY'
import json, sys, time
p, t0, ts = sys.argv[1], float(sys.argv[2]), float(sys.argv[3])
m = json.load(open(p))
m["timings"]["seedSecs"] = round(time.time() - ts, 1)
m["timings"]["upSecsTotal"] = round(time.time() - t0, 1)
json.dump(m, open(p, "w"), indent=2)
PY
  UP_ACTIVE=0
  trap - ERR INT TERM
  log "seeded: $(python3 -c "import json,sys;m=json.load(open(sys.argv[1]));print(', '.join(k+'='+v['status'] for k,v in m['scenarios'].items()))" "$ROOT/manifest.json")"
  log "up in $(since "$t_start")s  manifest=$ROOT/manifest.json"
  printf '%s\n' "$ROOT/manifest.json"
}

# ---------------------------------------------------------------------------
kill_port() { # port
  local p="$1" pids
  [ -n "$p" ] || return 0
  pids=$(lsof -nP -iTCP@127.0.0.1:"$p" -sTCP:LISTEN -t 2>/dev/null || true)
  [ -z "$pids" ] || kill $pids 2>/dev/null || true
}

kill_tree() { # pid: children first (next dev forks workers)
  local p="$1" c
  for c in $(pgrep -P "$p" 2>/dev/null || true); do kill_tree "$c"; done
  kill "$p" 2>/dev/null || true
}

do_down() {
  local r
  if ! r=$(current_root 2>/dev/null); then
    r="${ROOT:-}"
    [ -n "$r" ] && [ -d "$r" ] || { log "no env is up"; rm -f "$pointer"; return 0; }
  fi
  case "$r" in *sezs-e2e-*) ;; *) die "refusing to remove unexpected root $r" ;; esac
  local id="${r##*sezs-e2e-}"
  log "down: $r"
  [ -f "$r/stack.marker" ] && bash "$repo/scripts/e2e/env-stack.sh" down "$r" || true
  [ -f "$r/mail.json" ] && bash "$repo/scripts/e2e/env-mail.sh" logs "$r" "$id" 2>/dev/null || true
  touch "$r/run/chain.stop" 2>/dev/null || true
  if [ -f "$r/run/pids" ]; then
    local name pid port
    while read -r name pid port; do
      [ -z "${name:-}" ] && continue
      [ "$name" = chain ] && continue
      kill_tree "$pid"
      kill_port "${port:-}"
    done <"$r/run/pids"
    local cpid; cpid=$(awk '$1=="chain"{print $2}' "$r/run/pids")
    if [ -n "$cpid" ] && kill -0 "$cpid" 2>/dev/null; then
      kill -TERM "$cpid" 2>/dev/null || true
      local i=0
      while kill -0 "$cpid" 2>/dev/null && [ "$i" -lt 120 ]; do sleep 1; i=$((i + 1)); done
      kill -0 "$cpid" 2>/dev/null && { log "chain did not exit; killing"; kill -9 "$cpid" 2>/dev/null || true; }
    fi
    sleep 0.5
    while read -r name pid port; do
      [ -z "${name:-}" ] && continue
      if kill -0 "$pid" 2>/dev/null; then kill -9 "$pid" 2>/dev/null || true; fi
      kill_port "${port:-}"
    done <"$r/run/pids"
  fi
  # Safety net: nothing named for this env may survive in Docker.
  if command -v docker >/dev/null 2>&1; then
    local left nets vols
    left=$(docker ps -aq --filter "name=sezs-e2e-$id" 2>/dev/null || true)
    [ -z "$left" ] || { log "removing leftover containers"; docker rm -f $left >/dev/null 2>&1 || true; }
    nets=$(docker network ls -q --filter "name=sezs-e2e-$id" 2>/dev/null || true)
    [ -z "$nets" ] || docker network rm $nets >/dev/null 2>&1 || true
    vols=$(docker volume ls -q --filter "name=sezs-e2e-$id" 2>/dev/null || true)
    [ -z "$vols" ] || docker volume rm $vols >/dev/null 2>&1 || true
  fi
  if [ -n "${SEZS_E2E_KEEP_ARTIFACTS:-}" ]; then
    mkdir -p "$SEZS_E2E_KEEP_ARTIFACTS"
    local d
    for d in recordings test-report.json circuit-report.json manifest.public.json logs; do
      [ -e "$r/$d" ] && cp -R "$r/$d" "$SEZS_E2E_KEEP_ARTIFACTS/" 2>/dev/null || true
    done
  fi
  rm -rf "$r"
  rm -f "$pointer"
  verify_clean "$id" "$r"
}

verify_clean() { # id root
  local id="$1" r="$2" bad=0
  if command -v docker >/dev/null 2>&1; then
    [ -z "$(docker ps -aq --filter "name=sezs-e2e-$id" 2>/dev/null)" ] || { log "containers remain"; bad=1; }
    [ -z "$(docker network ls -q --filter "name=sezs-e2e-$id" 2>/dev/null)" ] || { log "networks remain"; bad=1; }
    [ -z "$(docker volume ls -q --filter "name=sezs-e2e-$id" 2>/dev/null)" ] || { log "volumes remain"; bad=1; }
  fi
  [ ! -e "$r" ] || { log "env dir remains"; bad=1; }
  if pgrep -f "sezs-e2e-$id" >/dev/null 2>&1; then log "processes remain"; bad=1; fi
  if [ "$bad" = 0 ]; then log "down: clean (no containers, networks, volumes, processes or state left)"; return 0; fi
  return 1
}

do_status() {
  local r; r=$(current_root) || { log "no env is up"; return 1; }
  local m="$r/manifest.json"
  [ -f "$m" ] || { log "env at $r is still coming up"; return 1; }
  printf '%s\n' "$m"
  local srv web; srv=$(jget "$m" urls.backend); web=$(jget "$m" urls.web)
  if http_ok "$srv/sezs/session/health"; then log "backend ok $srv"; else log "backend DOWN $srv"; fi
  if http_ok "$web/"; then log "web ok $web"; else log "web DOWN $web"; fi
  if http_ok "$(jget "$m" urls.rpc)/status"; then log "chain ok"; else log "chain DOWN"; fi
}

do_test() {
  local r; r=$(current_root) || die "no env is up (scripts/e2e/env.sh up)"
  load_pipeline
  local TERPD; TERPD=$(terpd_bin) || die "terpd not found (set SEZS_V2_TERPD)"
  SEZS_V2_TERPD="$TERPD" bash "$repo/scripts/e2e/env-test.sh" "$r/manifest.json"
}

do_record() {
  local r; r=$(current_root) || die "no env is up (scripts/e2e/env.sh up)"
  bash "$repo/scripts/e2e/env-record.sh" "$r/manifest.json" "$@"
}

case "$cmd" in
  up) do_up ;;
  down) do_down ;;
  status) do_status ;;
  test) do_test ;;
  record) shift; do_record "$@" ;;
  all)
    rc=0
    do_up >/dev/null || rc=$?
    if [ "$rc" = 0 ]; then
      do_test || rc=$?
      do_record || rc=$?
      # Recordings and reports outlive the env; everything else is deleted.
      SEZS_E2E_KEEP_ARTIFACTS="${SEZS_E2E_KEEP_ARTIFACTS:-$home_dir/runs/$(basename "$(current_root)")}"
      export SEZS_E2E_KEEP_ARTIFACTS
      log "artifacts -> $SEZS_E2E_KEEP_ARTIFACTS"
    fi
    do_down || rc=$?
    exit "$rc"
    ;;
  *) echo "usage: $0 up|status|test|record|down|all" >&2; exit 2 ;;
esac

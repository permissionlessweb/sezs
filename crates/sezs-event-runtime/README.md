# sezs-event-runtime

Local skeleton for SZ-22. Simulation numbers for the BLE mesh live in
`docs/relay-sim-results.md` and are not evidence from this process.

## What it is

The runtime has its own ed25519 node id and listens on `127.0.0.1:3062`.
The native app uses that socket when the room has no wide-area network.
`GET /v1/instructions` prints the same steps this file does.

Wide-area reachability is the open F1 default: an iroh endpoint whose
public key is this node id. This binary does not open that socket.

The door radio is `sezs-outpost`. This process does not scan Bluetooth.
FROST payouts stay in the hash-market runtime (`sezs-frost-payroll`).
This process does not sign them.

## Run

```
just sezs-event-runtime
```

Or, from the repo root:

```
cargo run --manifest-path crates/Cargo.toml -p sezs-event-runtime
```

The process prints `node <64 hex>` and the instructions. That line is
the public key. Set `SEZS_EVENT_RUNTIME_IDENTITY` to a file path to keep
the same id across restarts. The file is a 32-byte seed, mode `0600`.
Leave the variable unset in a shared shell.

`SEZS_EVENT_RUNTIME_PORT` defaults to 3062. The bind stays `127.0.0.1`.

## Native app

1. `GET http://127.0.0.1:3062/health` returns `nodeId`, `chain: blocked`, and `radio: not-this-process`.
2. `GET /v1/identity` returns the same node id. `wideArea` is `not-started`.
3. `POST /v1/events` with `{"id":"e2e-night"}` records the id. `prepay` is `blocked`. The ZEC watcher is not called, and a paid event is not invented.
4. `POST /v1/checkin` with the unframed `SEZS-USHER-CHECKIN-V1` text, `publicKeyHex` (40 bytes), and `signatureHex` (7812 bytes). The runtime builds `[len] || SEZS-USHER-CHECKIN-V1 || text`. A Zcash spend context is refused. `chain` is `blocked`. `bonsai_verify` does not run.

## Door radio

```
just sezs-outpost
```

That builds the GATT central (`--features gatt`) and probes adapters.
It does not scan. `GET http://127.0.0.1:3061/health` shows `transport`
and `radioBlocked`.

`SEZS_OUTPOST_TRANSPORT=test` is the in-memory double for unit tests.
`SEZS_OUTPOST_SCAN=1` discovers the zcinti service
`e7c8a1b0-4f3e-4c2a-9b6d-6b6d73000001`. `SEZS_OUTPOST_CONNECT` is the
only peripheral id the desk will accept. The radio session connects
after `POST /v1/connect` with that same id. Leave both variables
unset, and do not post a connect, unless an operator is present.
Do not point a scan at a Zigner from an automated run.

On this machine the controller can be present and still be off. The
outpost then reports `radio_blocked` and serves no invented device.

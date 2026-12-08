# SZ-10 schema review (2026-12-08)

Wirth reviewer `01a25474-4dda-7d12-b177-696b0076765f`. DJB reviewer `01a25474-4ddb-7561-a673-3cd0cf3b7c3a`. Both read-only. The goal keeps three profiles. The implementation below is what changed.

## Deleted

- An images map, a `from` axis, and copied digests. `terp` means `build/pins`. `regtest` means a name in `deploy/BINARIES.toml`. Neither hash is written into `stack.json`.
- Ports, health, volumes, depends, and argv as data. They are fixed by the arm and printed by `deploy/stackcheck.py`. A second copy can drift, and an argv field is where an RPC password would land.
- `bind: cluster` and `bind: ingress`. Those are a non-loopback bind. The server stays on `127.0.0.1`. There is no nginx arm: no registry digest is pinned, and groot2 nginx is not ours.
- `source` as a free choice. The only ephemeral secret is `watcher-token`. `session` and `ufvk` are `file`. An ephemeral viewing key or session secret is rejected.
- `sezs-event-runtime`. It is a local skeleton (chain and radio blocked), recorded in `INVENTORY.md`, not a stack service.
- Docs and the Next dev server. Same class of e2e fixture. Production static sites stay on the existing release path.

## Kept

- One union: `server`, `watcher`, `outpost`, `mail` (`usher` | `guest`), `terp`, `regtest` (`zakurad` | `lightwalletd`). Unknown keys fail.
- `outpost` is in the manifest. `scripts/deploy/backend.sh` already ships that binary. It is not started: it is not a `just pipeline` bin, and the radio on this machine is off.
- Profiles `local`, `groot2`, `hosted`. Only `local` has `apply: true`, and only for mail, server, and watcher. `groot2` and `hosted` refuse. `terp`, `zakurad`, and `lightwalletd` are named and not started. Compose must not start a second chain, and it must not grow an RPC password flag.
- Hosted names `server` and `watcher` so the set is visible. `apply: false` means the emitter writes nothing, including no secret bytes. A local image id is not a pullable Akash image.

## Generator rules already fixed, not fields

- File secrets mount at `/run/secrets/<id>`, mode `0400`, never an env value, never a host path, never `/etc/sezs`.
- The watcher shares the server network namespace. It has no port. `SEZS_SERVER_URL` stays `http://127.0.0.1:<port>`.
- Health is `GET /sezs/session/health`, `GET /health`, `tcp/25`, or the fixed argv `sezs-zec-watcher status`. No headers, no shell.
- Mail image context is `e2e/mail` only. Guest MX is not a host port. No SMTP password key.
- `stack-up` will refuse `groot2` and `hosted`.

## Generator review (2026-12-08)

Wirth reviewer `01a255e3-ed36-7893-8e47-d5770990a7d6`. DJB reviewer `01a255e3-ed39-7c42-8171-4ce90914e9bc`. Both read-only.

### Changed

- The hosted SDL has no `expose`. `scan` rejects `global: true`. `provider-services sdl-to-manifest` then exits 1 with `zero global services`. That is the lint result. A global accept is not written back in to make the linter quiet.
- The publish forwarder runs only when `SEZS_BRIDGE_FORWARD=1` and the address is a private range. Compose sets that on the server. k8s and the SDL do not. The lightwalletd forwarder binds `127.0.0.1:9067` only.
- The checker mount list for the server is `session` and `watcher-token`. The server process reads the token file. The earlier list said `session` only.
- The k8s mail probe is `tcpSocket` port 25.

### Kept

- Three printers. Wirth asked for one arm table and about 600 fewer lines of templates. The printers stay, because compose (shared netns), k8s (sidecar, init copy, tcp probe), and SDL (no expose, no regtest URL) are different formats of one checked selection. `render` still checks the profile lists before it prints.
- The k8s init container. Wirth would delete it. DJB accepted it: a secret volume at mode 0400 is root-owned, and the watcher rejects a group-readable mode, so a root init copies the files to mode 0400 and uid 65534. The server mount is not the viewing key.
- Generated Dockerfiles. They are the COPY contract for `build/out/linux`. They are not a second cargo pipeline.
- `postfix status` as the compose mail check. Compose has no tcp probe. That check went healthy on the local up. Alpine already contains `wget` via busybox, so the server probe was not switched. The server image was not built.

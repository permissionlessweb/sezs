# Which stack to run

`deploy/stack.json` is the selection. `deploy/stackgen.py` renders it.
`just stack-diff` regenerates and fails on drift. `just pipeline` runs that
check before it takes the build lock.

| Profile | Command | What starts |
| --- | --- | --- |
| local | `just stack-up local` | mail usher, mail guest, and, when linux ELFs plus a viewing-key file are present, server and watcher |
| groot2 | none | `just stack-up groot2` exits. Nothing is applied. |
| hosted | none | `deploy/akash/hosted.sdl.yaml` is a lint artifact. It is not submitted. |

`just stack-up local` publishes mail on `127.0.0.1:2525` and the server on
`127.0.0.1:3058`. The server process binds `127.0.0.1`. A forwarder in that
netns is what the host publish connects to. The watcher shares the server
netns. Its lightwalletd URL stays `http://127.0.0.1:9067`, forwarded to the
host process. No viewing key is minted. `SEZS_ALLOW_NON_LOOPBACK` is not set.

The k8s tree is `kubectl kustomize deploy/k8s`. It is not applied.
The SDL is `provider-services sdl-to-manifest deploy/akash/hosted.sdl.yaml`.
That command dumps a manifest. It is not a transaction. The file has no
expose. The linter then reports `zero global services` and exits non-zero.
A global expose would be a public accept, so the file keeps none.
`just stack-up hosted` refuses, and nothing submits the file.

## What a zot push still needs

The hosted image names are `sezs-server:local` and `sezs-zec-watcher:local`.
Those tags are not pullable. A push needs all of the following, and this
tree does none of them:

1. The operator names the registry. Credentials stay with the operator.
2. `build/out/linux/sezs-server` and `build/out/linux/sezs-zec-watcher` are
   linux arm64 ELFs from the release pipeline. `just pipeline` on this Mac
   emits Mach-O and does not write that directory.
3. The mail image is built only from `e2e/mail`.
4. The registry manifest digest is written into `build/pins` before the SDL
   may name a pullable image. A local image id is not that digest.
5. `terp-core` stays the pqhosts.1 local id. It is not pushed from here.
6. `sezs-outpost` is not a pipeline bin, so it has no image to push.

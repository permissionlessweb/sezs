# Release keys

The authoritative allowlist is a bucket object, not this repository:

```
sezs-static/.sezs/authorized-keys.json
```

The broker reads it on every verification and fails closed when it cannot read
it. Its own credential may read that object but is denied writes to `.sezs/*`
(`broker-policy.json`), so publishing code can never enlarge the set of keys
allowed to publish. `deploy/release/authorized-keys.json` is the source we
review and publish from; it is not what the broker trusts at runtime.

It ships with **only the two zigner devices**; there is deliberately no software
key with write authority.

| Slot | Key | Format | Can |
| --- | --- | --- | --- |
| 1 | `zigner-slot-1` | `zigner-module-v1` | upload, promote beta/stable/canary |
| 2 | `zigner-slot-2` | `zigner-module-v1` | upload, promote beta/stable/canary |

Thresholds (broker): upload and `beta` need **one** distinct key; `stable`
needs **two**.

## Enrolling or rotating a device

1. On the device: **Settings → Release key**, pick the slot, and copy the
   `index:hex` value it shows.
2. Replace the `pubkey` for that slot in `deploy/release/authorized-keys.json`
   (hex only, 32 bytes / 64 chars).
3. Publish it to the bucket with an admin credential — **not** the broker's:

   ```bash
   scripts/deploy/publish-release-keys.sh deploy/release/authorized-keys.json
   ```

   The script validates every key (a 65-character ed25519 key aborts the update;
   it is not silently dropped), writes the canonical document, and reads it
   back through the broker.
4. No broker restart is needed: the next verification re-reads the object.
   Check what it sees with `curl -s http://127.0.0.1:9444/v1/keys | jq`.
5. Keep the old key in the list for one release cycle when rotating, so a
   release signed before the change still verifies.

The broker credential is scoped by `broker-policy.json`: read `.sezs/*`, write
`sites/*` and `releases/sezs/*`, and explicitly **Deny** writes to `.sezs/*`.
Apply that policy when provisioning the `sezs-release` principal.

## Why there is no CI key

A private key in GitHub Actions is exactly what this design removes. If a
future workflow needs unattended publishing (for example docs-only), add a key
whose private half lives in a KMS or in the GitHub OIDC exchange, and give it
`scopes: ["upload", "promote:beta"]` only — never `promote:stable`.

## Verifying a key is the one you think it is

The device shows the release pubkey as QR on the same screen. Compare the full
hex, not a fingerprint: the broker authorizes the whole key.


## Signing UI access

The signing page now runs next to the command that is publishing: `upload --wait`
(and `scripts/deploy/release-site.sh` without `--sig`) serves it on loopback and
prints the URL. Open that URL on the same machine, or through a tunnel:

```bash
ssh -N -L 9444:127.0.0.1:9444 <deploy-host>
# then open the URL printed by `just deploy-docs`
```

The page's camera reads the signature QR the device shows after it signs. There
is nothing to paste and no `sig.json` to carry; one scan authorises the upload
and the beta promotion. Two things are required for the camera: the page must be
opened at `http://127.0.0.1:...` (a browser only grants `getUserMedia` to a
secure context, and loopback counts), and the process must still be running.

The broker also serves the same page at `/ui/sign` for review, with the paste
box as the fallback. A page served by the broker has no scan endpoint, so it
cannot finish a release on its own: use it to read the payload, or run the
publish command to get a page that can.

A Cloudflare tunnel is optional for remote operators, but it must be behind
Cloudflare Access and `SEZS_BROKER_TOKEN`. The default is the loopback server
because the page exists only to hand a release digest to a cold device.

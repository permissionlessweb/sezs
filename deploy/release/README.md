# Release keys

`authorized-keys.json` is the broker's allowlist. It ships with **only the two
zigner devices**; there is deliberately no software key with write authority.

| Slot | Key | Format | Can |
| --- | --- | --- | --- |
| 1 | `zigner-slot-1` | `zigner-module-v1` | upload, promote beta/stable/canary |
| 2 | `zigner-slot-2` | `zigner-module-v1` | upload, promote beta/stable/canary |

Thresholds (broker): upload and `beta` need **one** distinct key; `stable`
needs **two**.

## Enrolling or rotating a device

1. On the device: **Settings → Release key**, pick the slot, and copy the
   `index:hex` value it shows.
2. Replace the `pubkey` for that slot (hex only, 32 bytes / 64 chars).
3. Restart the broker (`systemctl restart sezs-release-broker`) and check:

   ```bash
   curl -s http://127.0.0.1:9444/v1/keys | jq
   ```

4. Keep the old key in the list for one release cycle when rotating, so a
   release signed before the change still verifies.

## Why there is no CI key

A private key in GitHub Actions is exactly what this design removes. If a
future workflow needs unattended publishing (for example docs-only), add a key
whose private half lives in a KMS or in the GitHub OIDC exchange, and give it
`scopes: ["upload", "promote:beta"]` only — never `promote:stable`.

## Verifying a key is the one you think it is

The device shows the release pubkey as QR on the same screen. Compare the full
hex, not a fingerprint: the broker authorizes the whole key.


## Signing UI access

Keep the broker on `127.0.0.1` and reach `/ui/sign` through an SSH tunnel:

```bash
ssh -N -L 9444:127.0.0.1:9444 <deploy-host>
# then open the URL printed by `just deploy-docs`
```

A Cloudflare tunnel is optional for remote operators, but it must be behind
Cloudflare Access and `SEZS_BROKER_TOKEN`. The default is the tunnel because the
page exists only to hand a release digest to a cold device.

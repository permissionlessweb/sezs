# Flow coverage: what we can show, what we can prove

Every core user flow, against the artifacts a guide needs and the tests that
prove the behaviour. Status is honest: `ok` means it exists and was exercised
on this machine; `partial` means it exists but not for this flow; `gap` means
missing.

Legend: **T** transcript (YAML + rendered md) · **A** narration audio
(Say It/Kokoro) · **S** stills (`docs/guides/shots`) · **V** video
(`docs/guides/video`, gitignored) · **E2E** automated flow test.

| Flow | Guide | T | A | S | V | E2E | Gaps |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Install + sign in (wallet, passkey/ZID) | `install` | ok | ok | gap | gap | unit + `user-journeys` (server) | no browser-driven sign-in; no stills |
| Guest buys a ticket (invoice → pay → leaf → QR) | `registration-and-purchase` | ok | ok | ok | partial | `user-journeys`, `ticketing_parity` | stills for 2 guides only; no scripted click-through; video is per-route, not per-action |
| Ticket transfer (sealed copy) | `ticket-transfer` | ok | ok | gap | gap | unit (`xeddsa`, `zafu-cipher`) | no e2e transfer; no stills |
| Door check-in (usher consume, P1) | `usher-check-in` | ok | ok | ok | partial | `user-journeys` (usher leg), `p1_*` | usher leg skips without a chain + contract; video covers 3 steps |
| Usher sealed chat | `usher-zirc-chat` | ok | ok | gap | gap | unit only | room lifecycle not tested; narration follows the panel states, not a scripted flow |
| Payout wallet registration (artist/vendor) | `payout-wallet` | ok | ok | gap | gap | `session_role_authz` (payroll) | no browser capture |
| Admin FROST multisig payouts | `admin-multisig-payments` | ok | ok | gap | gap | `session_role_authz`, `src/frost/admin-set.test.mjs` | FROST batch states not walked on camera; no stills |
| Onramp: Coinbase | `onramp-zec-coinbase` | ok | ok | n/a | n/a | — | third-party UI: stills need a human capture; region availability checked by the presenter |
| Onramp: Gemini | `onramp-zec-gemini` | ok | ok | n/a | n/a | — | same |
| Onramp: peer.xyz | `onramp-zec-peer` | ok | ok | n/a | n/a | — | same; ZEC offers vary by day |
| Email sign-in | `email-sign-in` | ok | gap | gap | gap | `email_parity`, `user-journeys` (email leg) | trail opens the form and requests a code; verifying needs the dev outbox code |
| Cancel / refund and P3 | `cancel-and-refund` | ok | gap | ok | gap | `p3_*`, `user-journeys` | 80% back / 20% fee; capability-gated; rail payout execution is still out-of-band, TTS/video pending |
| Private auction | — | gap | gap | gap | gap | — | SEZS-0007 unimplemented; nothing to show |

## Artifact pipeline

| Stage | Tool | Notes |
| --- | --- | --- |
| Transcript | `docs/guides/narration/*.yaml` → `scripts/guides/transcript.py` | committed |
| Voice | `scripts/render-guide-tts.py` (Say It + Kokoro) | 11 guides / 72 steps rendered |
| UI accuracy | `scripts/guides/ui-audit.py --strict` | routes exist, labels exist in app source |
| Stills | `scripts/guides/capture-shots.py` → `cdp-shot.mjs` | CDP, waits for hydration; `sezs-web` slots only |
| Raw clips | `scripts/guides/record-video.py` → `cdp-record.mjs` | per-step route clips, ffmpeg concat; gitignored |
| Trails | `just guide-trail` → `scripts/guides/trail-capture.py` → `trail-run.mjs` | deterministic actions, `data-sezs` selectors, capabilities, trace under `e2e-artifacts/trails/` |
| Video | `just guide-render` → `e2e/walkthroughs` (Remotion) | designed 1080p30 two-column render; gitignored |
| Human takes | `just studio-serve` | browser `MediaRecorder`; manual |

## Trails

`trails/guides/<id>/trail.yaml` replays the clicks a person makes, keyed by the
same step ids as the narration. `scripts/guides/trail-audit.py --strict` runs
in CI and fails when a narration step loses its trail, a selector disappears
from the app source, or a capability name is misspelled.

| Guide | Steps | Runs without extra capability | Explicit skips |
| --- | --- | --- | --- |
| `registration-and-purchase` | 9 | tickets → tier → quantity → checkout → invoice → pay → poll → ticket QR | artist register needs a coordinator key; invoice needs `SEZS_SPLASH=1` |
| `usher-check-in` | 7 | buys a real ticket, reveals its QR, and runs the whole door with `--staff` | none in the lab path; production needs Zafu for the consume signature |
| `cancel-and-refund` | 4 | buys a ticket, opens refund terms, confirms, reads 80/20 result | invoice needs `SEZS_SPLASH=1` |
| `email-sign-in` | 4 | /keys → Email → email field → request a code | verify needs the dev outbox code (`email-code`) |
| `install` | 2 | /keys sign-in surface | Zafu adapter needs `zafu` |
| `ticket-transfer` | 3 | ticket detail and transfer form | seal step is not reachable on `/ticket` |
| `payout-wallet` | 3 | /admin, /register form | `usher`; submit needs `payout-addresses` |
| `admin-multisig-payments` | 4 | /admin tabs and batch form | `usher`; propose needs `chain,contract` |
| `usher-zirc-chat` | 5 | /admin panel | every step needs `usher` |
| `onramp-zec`, `-coinbase`, `-gemini`, `-peer` | 1 each | return to /tickets and open the rail picker | exchange screens are third-party; human capture |

A skipped step writes its reason into the trace and leaves the guide slot
unchanged, so a render cannot show a screen the product would not show. The
payment action records whether it used the backend sink (`dev-paid-sink`) or a
real chain payer (`payer-cmd`); it never claims the second when it ran the
first.

## Gaps, in priority order

1. **Trails cover two guides.** The engine exists and both core flows have a
   trail; the other nine guides still need one. The largest missing pieces are
   a usher sign-in path the browser can reuse (the door trail is gated on it)
   and a chain payer command for `pay` (the sink path is wired).
2. **Coverage of stills/video.** Two guides have stills; all 11 render as
   designed video, but the right column is "Capture pending" wherever a slot
   is not `captured`. `capture-shots.py --all` fills the app-facing ones;
   onramp stills need a human because they are third-party screens.
3. **Raw clips are silent.** The designed Remotion render already carries the
   narration audio per step; the `guide-video` fallback does not. Muxing TTS
   into the raw clips is still missing, but it is no longer the primary path.
4. **Missing UI, not just guides.** Email sign-in now has a guide; cancel/refund
   has a backend route and tests but no ticket control, so there is nothing
   honest to film. The private auction has no implementation.
5. **Usher leg needs a chain.** The only end-to-end admit test skips on a
   machine without terpd + an instantiated contract (`just e2e-chain` with
   `SEZS_E2E_USHER=1` covers it).
6. **The harness used to be missing.** The `e2e/walkthroughs` Remotion package
   lived only in a private staging tree; it now lives in this repo, with
   compositions generated from `public/timelines/` instead of two hardcoded
   imports.

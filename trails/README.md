# Trails

A trail is the deterministic half of a guide: the ordered actions a person
takes on a surface, written once and replayed against the real app. The
narration says what to do; the trail does it; the capture records what
happened. Step ids are shared, so a still, a clip, a spoken line, and a trail
step always refer to the same moment.

```
trails/guides/<guide-id>/trail.yaml    actions, keyed by narration step id
docs/guides/narration/<guide-id>.yaml  spoken line, route, slots, audio
docs/guides/shots/<guide-id>/          stills produced by a trail run
```

This follows the unified `trail.yaml` shape from
[`docs/specs/GUIDES-AND-DEMO-ENGINE.md`](../docs/specs/GUIDES-AND-DEMO-ENGINE.md)
(the Trailblaze/Block pattern), but the runner here is a small CDP client so it
needs no JVM, no Playwright package, and no LLM. A trail is a recipe, not a
recording: the same file replays on CI and on a workstation.

## Run

```bash
just guide-trail --guide registration-and-purchase
just guide-trail --guide usher-check-in --viewport both --staff
just guide-trail --list                 # capabilities on this machine
```

`--staff` signs the loopback ADR-36 challenge with the session keyring
(`scripts/guides/staff-session.mjs`), seeds the browser with that session, and
lets the door run without a wallet extension. The UI path is gated by
`NEXT_PUBLIC_SEZS_DEV_DOOR=1` and is lab-only; production still requires Zafu
for the consume signature.

The app must be up on `:3051` and the backend on `:3058`. For the on-chain and
usher steps, bring up the loopback session first (Terp, optional Zakura/Zcash
regtest, Penumbra):

```bash
just e2e-chain          # spawn/reuse the loopback session
just guide-session up   # same session script, explicit
```

Nothing here joins a public network. The session script refuses non-loopback
binds and public endpoints by name.

## Schema

```yaml
guide: registration-and-purchase
title: Buy a ticket
base_url: http://127.0.0.1:3051
steps:
  - id: purchase-03            # must match the narration step id
    requires: [splash]         # capabilities; absent -> explicit skip
    expect: Choose a payment method
    actions:
      - goto: /tickets
      - click: "[data-sezs='tickets-rail-zec']"
      - fill: {selector: "#ticket-qty", value: "1"}
```

Actions: `goto`, `click`, `fill`, `press`, `waitFor`, `waitText`, `waitMs`,
`scroll`, `upload`, `pay`, `eval`, `shot`. `{{env.NAME}}` in any value is
filled from the environment; a missing variable is a loud failure, not a
silent empty string.

## Capabilities and honest skips

The capture probes what this machine can actually do and passes the set to the
runner. A step that needs something absent is recorded as **skipped**, with the
reason, and no still is marked captured for it.

`--viewport both` (the default) runs the trail once and captures both metrics
from the same state, so a desktop+phone combo cannot pair two different
tickets. Selecting one viewport prints a warning when the guide also has slots
for the other.

| Capability | Probe | Needed for |
| --- | --- | --- |
| `server` | `/sezs/session/health` answers | invoices, paid state |
| `splash` | `SEZS_SPLASH=1` (app built with `NEXT_PUBLIC_SEZS_SPLASH=1`) | live checkout |
| `chain` | Terp RPC on `127.0.0.1:26657` | consume, payroll |
| `contract` | session `terp-boot.json` names an event contract | role-gated door |
| `usher` | `SEZS_TRAIL_COOKIE` set | door panel |
| `ticket-uri` | `SEZS_TRAIL_TICKET_URI` set | optional scan override; the door trail extracts the QR from the ticket it just bought |
| `register-key` | `SEZS_TRAIL_REGISTER_KEY` set | artist registration |
| `payout-addresses` | `SEZS_TRAIL_PAYOUT_ZEC`/`_UM` set | artist registration |
| `zafu` | `SEZS_TRAIL_ZAFU=1` | approve the consume in a wallet |

## Payment

The JS commitment and the circuit leaf use the same P128Pow5T3 tables
(`apps/sezs/src/ticket/poseidon-p128.mjs`); the parity test fails if they drift.

`pay` reads the on-screen invoice (`data-pay-commitment`, `data-pay-panel`) and
posts it to the backend's `/sezs/v2/paid` sink, which is the same contract the
`user-journeys` e2e suite exercises. That run is recorded in the trace as
`dev-paid-sink`. To pay with a real local chain wallet instead, set
`SEZS_TRAIL_PAY_CMD`: the command receives `SEZS_PAY_COMMITMENT`,
`SEZS_PAY_RAIL`, `SEZS_PAY_URI`, `SEZS_PAY_MEMO`, `SEZS_PAY_DEST`, and
`SEZS_PAY_TXID`, and the trace records `payer-command`. A render never claims a
chain payment it did not make.

## Wallet extension preflight

The headless shell cannot load extensions. `scripts/guides/extension-preflight.mjs`
uses the full Playwright Chromium with a persistent profile and verifies the
Zafu extension target:

```bash
just extension-preflight                     # discovers a built Zafu unpacked dir
just extension-preflight --headed --onboarding   # finish wallet onboarding once
```

It writes `~/.sezs/chromium/zafu.json`. Reuse that profile for a trail:

```bash
SEZS_TRAIL_CHROME="$(jq -r .executable ~/.sezs/chromium/zafu.json)" \
SEZS_TRAIL_PROFILE="$(jq -r .profile ~/.sezs/chromium/zafu.json)" \
SEZS_TRAIL_EXTENSION="$(jq -r .extension ~/.sezs/chromium/zafu.json)" \
  just guide-trail --guide registration-and-purchase --viewport both
```

Onboarding is one human step per profile; the script never creates or prints a
seed. Later runs reuse the profile, so the extension and its wallet are always
available to the capture.

## Selectors

Trails bind to `data-sezs` attributes, not copy or DOM order. Ids name a role,
not a position, and never include event data. Add one in the same change as the
first trail that uses it. Current set:

| Surface | Ids |
| --- | --- |
| Tickets | `tickets-rail-<rail>`, `tickets-rail-door`, `tickets-qty`, `tickets-qty-up/down`, `checkout-open`, `checkout-close` |
| Checkout | `checkout-start`, `checkout-poll`, `checkout-again`, `pay-details-toggle`, `data-pay-panel`, `data-pay-commitment`, `data-pay-field` |
| Ticket page | `ticket-card`, `ticket-close`, `ticket-reveal`, `ticket-hide`, `ticket-transfer-zid`, `ticket-transfer-submit` |
| Door | `check-in-open-camera`, `check-in-photo`, `check-in-authorize`, `check-in-next`, `data-door-note` |
| Register | `register-key`, `register-name`, `register-zec`, `register-um`, `register-submit` |

## What a run writes

- `e2e-artifacts/trails/<guide>-<viewport>.json` — per-step ok/skip/fail, timing,
  the payment path used, and the still path.
- `docs/guides/shots/<guide>/<step>-<device>.png` — only for steps that ran, and
  only for matching `still-screenshot` slots; the YAML slot becomes `captured`.
- `docs/guides/video/<guide>-<viewport>-trail.mp4` with `--video` — the raw
  fallback. The designed film is the Remotion render (`just guide-render`),
  which consumes the same stills.

## Session and deploy (ict-rs + cw-orch)

The loopback stack is the ict-rs session runtime, exposed here as
`scripts/env/sezs_session_env.sh` (the shell twin of the ict-rs
`sezs_session_env` example). It starts a loopback Terp node, the optional
Zakura/Zcash regtest node plus lightwalletd, optional Penumbra/Hermes, and the
session backends. It refuses non-loopback binds and public endpoints by name.

Event deployment goes through the cw-orch suite in `crates/sezs-orch`, not
hand-rolled messages. `sezs-orch-deploy` is the single interface across Mock,
a local Daemon, and mainnet; it resolves artifacts, instantiates the stack, and
writes `terp-boot.json`. The session env calls the suite first and keeps
`upgrade-v2.mjs` only as a fallback for machines without a suite build.

Artifacts come from the **terp-optimizer image**, never raw `cargo`:

```bash
just optimize    # contracts/artifacts/*.wasm (Docker, pinned image)
just circuits    # circuits/sezs-ticket-v2/artifacts (params + vkbody)
just guide-session up
```

`just optimize` mounts the repo at `/code` and builds `./contracts`; the
contract crate must carry `[package.metadata.optimizer]` for bob to select it.

The suite also needs the cw420 group contract. It is not vendored here; point
it at a built cw-ave tree, and keep the local stack minimal for guides:

```bash
export SEZS_CW_AVE_ARTIFACTS=/path/to/cw-ave/artifacts
export SEZS_MINIMAL_STACK=1
just guide-session up
```


## Visual QA: one Trailblaze recipe, three outputs

`trails/guides/<guide>/recipe.trail.yaml` is a unified Trailblaze trail
(`config:` + `trail:`, web recordings under `recording.web`, Playwright
`web_*` tools with `css=` refs on `data-sezs` selectors). SEZs annotations
live only under `config.metadata.sezs`, which Trailblaze never reads at
runtime; a step's own keys are reserved schema, so nothing is added there.
`metadata.sezs.steps[i]` annotates `trail[i]` (positional, length-checked):

```yaml
config:
  id: sezs/guides/email-sign-in
  target: sezs
  metadata:
    sezs:
      guide: email-sign-in          # narration + guide trail of the same id
      viewports: desktop,mobile     # critique viewports
      steps:
        - id: email-02              # narration step id
          critique: keys            # checkpoint name -> screenshot is critiqued
        - id: email-03
          requires: email           # capability, same honest skip as guide trails
```

Two SEZs-only tools, `sezs_pay` and `sezs_scrollTo`, cover what the guide
runner does beyond Trailblaze's web tools. `scripts/guides/trailblaze-qa.test.ts`
checks that each lowered recipe performs the same actions as the committed
`trail.yaml` of the same guide, so the two cannot drift apart silently.

```bash
just guide-visual-qa --guide registration-and-purchase --video
just guide-visual-qa --guide email-sign-in --critique off
just guide-visual-qa --guide registration-and-purchase --dry-run
just guide-visual-qa-test
```

`scripts/guides/trailblaze-qa.ts` (Node 24, no dependencies):

1. **Hands.** Lowers the recipe to the guide-trail shape and replays it with
   `scripts/guides/trail-run.mjs` over CDP, with the same capability skips.
2. **Eyes.** Sends each checkpoint still (desktop 1440 and mobile 390) to an
   OpenAI-compatible vision endpoint: `VLM_BASE_URL` (default
   `http://127.0.0.1:8790/v1`, loopback llama-swap), `VLM_MODEL` (default
   `qwen2-vl`). Non-loopback endpoints are refused unless
   `VLM_ALLOW_NON_LOOPBACK=1`. The answer must be the rubric JSON
   (`clipping`, `overlap`, `contrast`, `overflow`, `parity`); it parses
   into `CritiqueVerdict = pass | warn | block | unavailable`. A blocker
   finding blocks even if the model says pass. Unreachable or malformed is
   `unavailable`, which fails the gate.
3. **Docs.** Stills fill the narration's `still-screenshot` slots and mark
   them `captured` (text-level, no reformatting), `--video` writes
   `docs/guides/video/<guide>-trail.mp4`, and a timestamped transcript in the
   `transcript.py` layout lands at
   `e2e-artifacts/trails/<guide>-transcript.md`.

Outputs: `e2e-artifacts/trails/<guide>-<viewport>.json` (runner trace),
`<guide>-critique.json`, `<guide>-qa.json` (gate summary),
`<guide>-transcript.md`. Exit 0 only when every step passed or was an honest
skip and no checkpoint is `block` or `unavailable`.

To replay with the Trailblaze CLI instead of the CDP runner, the recipe is a
normal trail: `trailblaze run trails/guides/<guide>/recipe.trail.yaml -d web`.
It stops at `sezs_pay` / `sezs_scrollTo` unless those are registered as
trailmap tools.

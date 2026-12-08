# Guide pipeline (operator notes)

Not published. The docs site renders `websites/sezs-docs/src/pages`, the numbered
specs in `docs/specs/`, and the guide steps described here; nothing under
`docs/tooling/` is copied to the site.

## What it does

`just guides` turns the narration guides into captured, published steps:

1. `docs/guides/narration/<guide>.yaml` holds the step text (STE voice, see
   `docs/guides/narration/FORMAT.md`).
2. `docs/guides/capture.yaml` says which steps get a still and how to reach the
   screen: route, text to wait for, clicks, scrolls. Steps that need a wallet,
   a camera, a passkey prompt, or a signed-in role are `manual:` with a reason.
3. `websites/sezs-docs/scripts/guides/run.py` validates the plan against the
   narration, then runs `capture.mjs`.
4. `capture.mjs` serves the production static export on `127.0.0.1:3079`
   under `/alpha/sezs`, starts headless Chromium with its debugging port on
   `127.0.0.1:9252`, clears all storage before every step (signed out, no
   ticket, no key), performs the actions, refuses to save a still whose page
   text matches a `forbid:` pattern, and writes WebP stills.
5. Stills land in `docs/guides/shots/<guide>/<step>.webp` (committed, like the
   derived flow SVGs) with `manifest.json` (what was captured, manual, or
   failed, and the app build id) and `guides.json` (narration fallback for a
   clean clone without PyYAML).
6. The docs sync (`predev` / `prebuild`, `scripts/sync-from-source.py` →
   `scripts/guides_sync.py`) copies the stills to `public/guides/shots/`
   (gitignored) and writes `src/generated/guides.ts`. Pages render them with
   `<GuideSteps guide="…" />` and `<Shot id="…" />`.

## Running it

```sh
just build                    # production app export in apps/sezs/out
just guides                   # capture + sync
just docs                     # build the site with the new stills
```

Environment:

- `SEZS_GUIDES_APP_OUT` — serve a different production export (for example
  the one that is deployed).
- `SEZS_GUIDES_API` — optional `127.0.0.1` upstream for the app's `/api`
  routes (sezs-server). Without it those routes answer 503 and the app shows
  its signed-out state.
- `SEZS_GUIDES_ONLY=guide-a,guide-b` — recapture only these guides.
- `SEZS_GUIDES_STRICT=1` — exit non-zero when a capturable step fails.
- `SEZS_GUIDES_DEBUG=1` — add the page text to a failed step's note.
- `SEZS_GUIDES_FORBID` — extra comma-separated publish-guard patterns, such
  as local host names, kept out of the repository.

Event data comes from the session contract the export is configured for,
read from its LCD by the browser, so stills show the real session record. If
the record has no ticket tiers, the purchase steps fail with that reason and
keep no still.

## Rules

- Production flows only. No lab payment modes, no test-only hooks, no
  seeded fixtures.
- Never capture a key, share, registration key, ticket secret, or recovery
  phrase. Signed-in captures are out of scope until a production-safe way
  to hold a role in a headless browser exists.
- Bind to `127.0.0.1` only.

## Not done yet

- Manual steps (usher with camera, Zafu signatures, paid tickets, admin
  roles) have text but no still.
- Narration audio and film rendering (`docs/tooling/guides-and-demo-engine.md`)
  are separate and not wired into the docs build.

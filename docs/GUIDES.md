# Guides and the recording pipeline

One guide is one YAML file in `docs/guides/narration/`. Everything else is
generated from it, so a wording change propagates without hand-editing audio
paths or the studio page.

```
docs/guides/narration/<guide>.yaml        spoken lines + shots + timing
        │
        ├─ narration-validate.py          schema 1.1.0, flow nodes, gap rules
        ├─ narration-lint.py              voice, banned words, length, openings
        ├─ guides/transcript.py     ->    narration/transcripts/<guide>.md
        ├─ render-guide-tts.py      ->    narration/audio/<guide>/tts/<step>.aiff
        └─ studio-generate.py       ->    guides/studio/index.html + manifest.json
```

```bash
just guide-check                       # schema + voice lint
just guide-transcripts                 # teleprompter markdown
just guide-tts onramp-zec-coinbase     # per-step audio
just guide-pipeline                    # all of the above + studio manifest
just guide-pipeline --audio            # + TTS
just studio-serve                      # http://127.0.0.1:8787
```

Before anything else the pipeline runs `scripts/guides/ui-audit.py --strict`:
every `expected_ui.route` must exist as a page, and every `visible_labels`
entry must appear in the app source. That catches a transcript that tells the
viewer to look for a control the UI no longer has — the audit found 17 such
claims and they are fixed.

CI runs `scripts/guides/pipeline.sh --check`, which fails if a regenerated
transcript or studio page differs from what is committed.

## Voice

The first pipeline used macOS `say` with a system voice. That is the "phone
menu" sound: it is kept only as a fallback.

The primary engine is [Say It](https://github.com/callebtc/sayit), which runs
open MLX models locally (Phonon 31M, Kokoro 82M, Qwen3 TTS, Chatterbox).
Synthesis stays on the machine and works offline after one download.

```bash
just guide-voice-setup          # install/upgrade the app + CLI link
just guide-voice-setup --check  # report version, service, models
```

Kokoro is installed on this machine and the renderer picks it automatically
(`sayit models --json` does not report install state, so the renderer reads the
app-group container: `Models/<id>/<revision>/installation.json`). Preference
order: Phonon 31M English, Kokoro, Qwen3 TTS, Chatterbox, then any installed
model.

To add Phonon (recommended for English, 37 preset voices), download it once in
the app UI: **Settings → Models → Download Phonon 31M English** (~110 MB). The
CLI has no install command; the app owns downloads.

Environment knobs:

| Variable | Default | Meaning |
| --- | --- | --- |
| `SEZS_TTS_ENGINE` | `auto` | `sayit`, `say`, or auto-detect |
| `SEZS_TTS_MODEL` | `phonon-31m-en` | Say It model id |
| `SEZS_TTS_VOICE` | model default | voice id or saved profile |
| `SEZS_TTS_PACE` | model default | native pace, e.g. `1.05` |
| `SEZS_TTS_RATE` | system default | `say` fallback words per minute |

`--strict` makes a missing model or service a failure instead of a silent
fallback, so a robot take cannot be mistaken for a finished one.

Say It's CLI is sandboxed: `--output` must be a relative path, and the file
lands in its container (`~/Library/Containers/sh.sayit.mac.cli/Data`). The
renderer writes there and converts to the AIFF the studio manifest expects.

## Stills, clips, and the video layer

There are three layers, and they feed each other:

| Layer | Tool | Output |
| --- | --- | --- |
| Stills | `just guide-shots` → `scripts/guides/capture-shots.py` → `cdp-shot.mjs` | `docs/guides/shots/<guide>/*.png` (committed) |
| Raw page clips | `just guide-video` → `record-video.py` → `cdp-record.mjs` | `docs/guides/video/<guide>.mp4` (gitignored) |
| Designed video | `just guide-render GUIDE=<id>` → `e2e/walkthroughs` (Remotion) | `docs/guides/renders/<id>.mp4` (gitignored) |

The stills and clips come from the app in a real browser. The Playwright
Chromium is already installed and both tools drive it over CDP, because
Chromium's one-shot `--screenshot` fires before Next removes its
`body{display:none}` FOUC style. Start the app and the backend first:

```bash
pnpm dev                     # Next on 127.0.0.1:3051
just sezs-server             # backend on 127.0.0.1:3058
just guide-shots --guide usher-check-in     # stills for sezs-web slots
just guide-shots --all                      # every app-facing step
just guide-video --guide usher-check-in     # raw per-step MP4 (ffmpeg)
just guide-render GUIDE=usher-check-in      # designed 1080p30 walkthrough
```

`capture-shots.py` only touches `still-screenshot` slots with
`source_app: sezs-web`; third-party screens and title cards need a human.
`record-video.py` is the dependency-light fallback: it films each routed step
and concatenates the clips. `e2e/walkthroughs` is the real presentation layer:
it reads the same narration YAML, shows a still only when the slot is
`captured`, and otherwise renders a labeled "Capture pending" card rather than
fake UI. It also adds the title card, the flow graph with the current node lit,
callouts, and the end card. Its compositions are generated from
`public/timelines/`, so a new guide needs no code change.

Every guide also has a docs page at
`/alpha/sezs/docs/guides/walkthroughs/<guide-id>/`, generated at docs-build
time from the narration, the staged stills, and the trail. `just docs` builds
the site locally; `just docs-check` fails when a guide has no page or a media
reference is dead.

Remotion is under the [Remotion License](https://github.com/remotion-dev/remotion/blob/main/LICENSE.md),
not MIT; it is free for individuals and teams up to three people and is used
here as an individual, open-source complement to the app (documentation only).

`guide-shots` is the route-level fallback: it opens each step's page and films
it. `guide-trail` is the interaction layer: a recipe in
[`trails/guides/`](../trails/README.md) replays the actual clicks (pick a rail,
set quantity, open checkout, request the invoice, poll, reveal the ticket QR)
through `data-sezs` selectors, then writes the still for every slot that ran.
Steps needing a capability this machine lacks (a chain session, an usher
cookie, a coordinator key) are recorded as explicit skips with the reason, and
their slots are left untouched, so nothing is staged.

```bash
just guide-trail --list                                  # capabilities here
just guide-trail --guide registration-and-purchase       # real clicks
just guide-trail --guide usher-check-in --viewport both --staff
just guide-trail --guide cancel-and-refund --viewport both
just extension-preflight --headed --onboarding   # once per Chromium profile
just e2e-chain                                           # loopback Terp session
```

Trail coverage and selectors are checked in CI (`trail-audit.py --strict`), so
a narration step cannot silently lose its actions. Remaining gaps are in
[`FLOW-COVERAGE.md`](FLOW-COVERAGE.md).

## Studio

`just studio` generates a single self-contained page: guide list, teleprompter
with adjustable size, TTS playback, flow graphs with the current step's node
highlighted, and a `MediaRecorder` capture button per step. Takes download as
`<step>.webm` and a captured mark is kept in `localStorage`. Nothing leaves the
machine; the server binds `127.0.0.1` only.

Keyboard: `j`/`k` step, `r` record, `c` mark captured, `[`/`]` text size.

## Onramp guides

The first three onramp guides are written and validated; they need recorded
media before they leave `draft`:

| Guide | Path | Notes |
| --- | --- | --- |
| Coinbase | `onramp-zec-coinbase` | lab account, ZEC must be listed in the region |
| Gemini | `onramp-zec-gemini` | same caveat; withdrawal limits are account specific |
| peer.xyz | `onramp-zec-peer` | peer trade; stop if a seller moves payment off-platform |

They share `docs/flows/surfaces/onramp-zec.mmd`, because the app has no onramp
surface: buying happens in the wallet or on the exchange, and the guide returns
to Tickets at the end.

## Known gaps

1. **Voice is Kokoro, not Phonon.** Kokoro renders (`engine: sayit`,
   `voice: kokoro-bf16` in every guide) and is already far from the old `say`
   take, but Phonon is the recommended English model. It needs the one-time
   app download above; the renderer switches over on its own.
2. **v0.4.0 is untagged.** Upstream merged `release/0.4.0` but the newest
   release asset is v0.3.1, which is what `guide-voice-setup` installs. Building
   the 0.4.0 tree needs full Xcode (this machine has Command Line Tools only).
3. **B-roll is pending.** Every shot slot is `placeholder`; `producer_note`
   fields say what must not appear on camera.
4. **Exchange UI drift.** Coinbase/Gemini labels and regional availability
   change. The spoken lines avoid exact control names for that reason; the
   `gap` fields record what to re-check before recording.

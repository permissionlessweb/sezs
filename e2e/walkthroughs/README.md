# SEZS walkthrough videos

Remotion harness that turns the narration YAML in `docs/guides/narration/` into
1920×1080 walkthroughs in the Ficus-style two-column layout, using the SEZS
palette. It is the designed video layer; `scripts/guides/` supplies the real
stills and raw page clips that feed it.

This package is **not** in the root pnpm workspace, so the monorepo lockfile
stays lean. Install it on its own:

```bash
cd e2e/walkthroughs
pnpm install --ignore-workspace
pnpm rebuild esbuild --config.ignore-scripts=false
```

`scripts/render.sh` and `scripts/preview.sh` do this automatically on first use.

## License

Remotion is licensed under the [Remotion License](https://github.com/remotion-dev/remotion/blob/main/LICENSE.md),
not MIT. It is free for individuals and teams of up to three people. A company
license is required for larger teams. This repo uses it as an individual,
open-source complement to the app (it renders documentation, it is not part of
the app). Do not treat these files as MIT-licensed.

## Targets

From the repo root, loopback only:

```bash
just guide-timeline                 # rebuild every public/timelines/*.json
just guide-render GUIDE=install     # render docs/guides/renders/install.mp4
just guide-render GUIDE=usher-check-in
just guide-preview                  # Remotion Studio on 127.0.0.1:3058
```

`guide-preview` does not use ports 3051 (the app) or 3057 (the recording
studio). Renders land in `docs/guides/renders/<guide>.mp4` (gitignored; they
are large).

## How a timeline is built

`scripts/build-timeline.ts` reads `docs/guides/narration/<guide>.yaml`
(schema 1.1.0) for every guide by default:

- Spoken line: `narration_ste`. `producer_note` is never spoken or shown as narration.
- Duration: actual audio length when a human or TTS file exists, otherwise
  `estimated_speech_seconds`. Shots are at least 7s (5s for intro/outro).
- TTS drafts are `.aiff` and are converted to wav under `public/audio-cache/`
  (gitignored). Human takes win over TTS when the file is present.
- A video slot is used only when `status: captured` and the still exists.
  Placeholder slots render as a labeled **Capture pending** card, never as fake UI.
- `flow_node` highlights the matching node in the surface graph named by the
  guide's `flow_graph` (rendered to `docs/flows/surfaces/<guide>.svg`).

Timelines are written to `public/timelines/` and registered automatically in
`src/timelines.generated.ts`, so adding a guide needs no edit to `Root.tsx`:
rebuild the timelines and the composition exists.

## Assets

`public/shots` and `public/flows` are symlinks into `docs/guides/shots` and
`docs/flows/surfaces`; stills are captured with `just guide-shots`. A relative
symlink survives the repo layout, but on a platform that cannot follow it,
copy the directories instead.

## Click tracks

`pnpm capture-stub -- --guide=install` writes a dry-run JSON schema to
`captures/<guide>.clicks.json` with empty events. It does not open a browser.

Recording (`--record`) is still a stub: the Cursor and Callout components are
in place, but real click/cursor tracks are not yet emitted. `scripts/guides/`
records route-level clips over CDP today; scripting the interactions that would
produce these tracks is tracked in `docs/guides/FLOW-COVERAGE.md`.

## Style

Static two-column 1920×1080 stage, dark radial field (`#07070a`, accent
`#ffb347`). Windows spring in (stiffness 100, damping 20). macOS window radius
12, bezel-less phone radius 32. Combo shots shrink the desktop and slide the
phone in from the right. Pill callouts hold about 1.8s. Outro is an end card
with feature pills and a CTA.

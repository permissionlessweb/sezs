#!/usr/bin/env python3
"""Record a guide walkthrough as an MP4 from the running app.

    scripts/guides/record-video.py --guide usher-check-in
    scripts/guides/record-video.py --guide usher-check-in --seconds 2 --limit 3
    scripts/guides/record-video.py --all

For every step with an app route, `cdp-record.mjs` films the page (optionally
scrolling) and the clips are concatenated into
`docs/guides/video/<guide>.mp4`. The app (:3051) and backend (:3058) must be
running.

This records what the app renders, step by step. It does not click through the
flow yet: scripted interactions (pick a tier, pay, scan) are the next layer,
tracked in docs/guides/FLOW-COVERAGE.md.
"""
from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[2]
NARRATION = ROOT / "docs/guides/narration"
RECORD = ROOT / "scripts/guides/cdp-record.mjs"
OUT_DIR = ROOT / "docs/guides/video"

VIEWPORTS = {"web-desktop-1440": (1440, 900), "web-mobile-390": (390, 844)}


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--guide", action="append", default=[])
    ap.add_argument("--all", action="store_true")
    ap.add_argument("--app", default=os.environ.get("SEZS_APP", "http://127.0.0.1:3051"))
    ap.add_argument("--seconds", type=float, default=2.5)
    ap.add_argument("--height", type=int, default=900)
    ap.add_argument("--scroll", action="store_true", default=True)
    ap.add_argument("--no-scroll", dest="scroll", action="store_false")
    ap.add_argument("--limit", type=int, default=0)
    args = ap.parse_args()

    app = args.app.rstrip("/")
    if args.all:
        guides = sorted(p.stem for p in NARRATION.glob("*.yaml") if p.name != "ste-lexicon.yaml")
    else:
        guides = args.guide
    if not guides:
        print("record-video: pass --guide <id> or --all", file=sys.stderr)
        return 2

    ffmpeg = shutil.which("ffmpeg")
    if not ffmpeg:
        print("record-video: ffmpeg is required (brew install ffmpeg)", file=sys.stderr)
        return 2

    OUT_DIR.mkdir(parents=True, exist_ok=True)
    failures = 0
    for gid in guides:
        path = NARRATION / f"{gid}.yaml"
        if not path.exists():
            print(f"skip {gid}: no such guide", file=sys.stderr)
            continue
        guide = yaml.safe_load(path.read_text())
        steps = [s for s in guide.get("steps") or [] if (s.get("expected_ui") or {}).get("route")]
        if args.limit:
            steps = steps[: args.limit]
        if not steps:
            print(f"skip {gid}: no app routes")
            continue

        with tempfile.TemporaryDirectory(prefix="sezs-guide-video-") as tmp:
            clips = []
            for i, step in enumerate(steps):
                route = step["expected_ui"]["route"]
                url = f"{app}{route if route.endswith('/') else route + '/'}"
                clip = Path(tmp) / f"{i:03d}-{step['id']}.mp4"
                cmd = [
                    "node",
                    str(RECORD),
                    url,
                    str(clip),
                    str(args.seconds),
                    "1440",
                    str(args.height),
                ]
                if args.scroll:
                    cmd.append("--scroll")
                proc = subprocess.run(cmd, capture_output=True, text=True)
                if proc.returncode != 0:
                    failures += 1
                    print(f"FAIL {gid}/{step['id']}: {proc.stderr.strip()[:200]}", file=sys.stderr)
                    continue
                clips.append(clip)
                print(f"  {gid}/{step['id']} {route}")

            if not clips:
                continue
            listfile = Path(tmp) / "clips.txt"
            listfile.write_text("".join(f"file '{c}'\n" for c in clips))
            out = OUT_DIR / f"{gid}.mp4"
            proc = subprocess.run(
                [ffmpeg, "-y", "-loglevel", "error", "-f", "concat", "-safe", "0", "-i", str(listfile), "-c", "copy", str(out)],
                capture_output=True,
                text=True,
            )
            if proc.returncode != 0:
                failures += 1
                print(f"FAIL concat {gid}: {proc.stderr.strip()[:200]}", file=sys.stderr)
                continue
            print(f"video {out.relative_to(ROOT)} ({len(clips)} steps, {args.seconds}s each)")

    print(f"record-video: {failures} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())

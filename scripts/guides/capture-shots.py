#!/usr/bin/env python3
"""Capture guide still slots from the running app, with headless Chromium.

    scripts/guides/capture-shots.py --guide usher-check-in
    scripts/guides/capture-shots.py --all --app http://127.0.0.1:3051

The browser is the Playwright Chromium already on the machine (its
`chrome-headless-shell` binary); no package install and no network. The app
(Next dev on :3051 by default) and the backend (:3058) must already be up.

Only `still-screenshot` slots with `source_app: sezs-web` are touched: those are
the pages this repo renders. Third-party screens, title cards, and wallet shots
need a human or another source, and are left as they are.

On success the slot's `status` becomes `captured` in the guide YAML.
"""
from __future__ import annotations

import argparse
import glob
import os
import subprocess
import sys
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[2]
NARRATION = ROOT / "docs/guides/narration"

VIEWPORTS = {
    "web-desktop-1440": (1440, 900),
    "web-mobile-390": (390, 844),
    "web-tablet-834": (834, 1112),
}


CDP_SHOT = ROOT / "scripts/guides/cdp-shot.mjs"


def find_browser() -> str | None:
    patterns = [
        os.path.expanduser("~/Library/Caches/ms-playwright/chromium_headless_shell-*/chrome-headless-shell-mac-*/chrome-headless-shell"),
        os.path.expanduser("~/.cache/ms-playwright/chromium_headless_shell-*/chrome-headless-shell-linux-*/chrome-headless-shell"),
        os.path.expanduser("~/.cache/puppeteer/chrome/*/chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing"),
        os.path.expanduser("~/.cache/puppeteer/chrome/*/chrome-linux*/chrome"),
    ]
    found = []
    for pat in patterns:
        found.extend(glob.glob(pat))
    found = [f for f in found if os.access(f, os.X_OK)]
    # Newest build directory wins; ms-playwright sorts naturally by path.
    return sorted(found, reverse=True)[0] if found else None


def slot_viewport(device: str) -> tuple[int, int]:
    return VIEWPORTS.get(device, VIEWPORTS["web-desktop-1440"])


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--guide", action="append", default=[])
    ap.add_argument("--all", action="store_true")
    ap.add_argument("--app", default=os.environ.get("SEZS_APP", "http://127.0.0.1:3051"))
    ap.add_argument("--browser", default=None, help="unused; cdp-shot finds the browser")
    ap.add_argument("--skip-existing", action="store_true")
    ap.add_argument("--dry-run", action="store_true")
    args = ap.parse_args()

    app = args.app.rstrip("/")

    if args.all:
        guides = sorted(
            p.stem for p in NARRATION.glob("*.yaml") if p.name != "ste-lexicon.yaml"
        )
    else:
        guides = args.guide
    if not guides:
        print("capture-shots: pass --guide <id> (repeatable) or --all", file=sys.stderr)
        return 2

    captured = skipped = failed = 0
    for gid in guides:
        path = NARRATION / f"{gid}.yaml"
        if not path.exists():
            print(f"skip {gid}: no such guide", file=sys.stderr)
            continue
        guide = yaml.safe_load(path.read_text())
        touched = False
        for step in guide.get("steps") or []:
            ui = step.get("expected_ui") or {}
            route = ui.get("route")
            if not route:
                continue
            url = f"{app}{route if route.endswith('/') else route + '/'}"
            for slot in step.get("video_slots") or []:
                if slot.get("type") != "still-screenshot" or slot.get("source_app") != "sezs-web":
                    continue
                if slot.get("status") == "captured" and args.skip_existing:
                    skipped += 1
                    continue
                w, h = slot_viewport(slot.get("source_device", "web-desktop-1440"))
                out = ROOT / slot["path"]
                if args.dry_run:
                    print(f"{gid}/{step['id']} {slot.get('source_device')} {url} -> {slot['path']}")
                    captured += 1
                    continue
                out.parent.mkdir(parents=True, exist_ok=True)
                cmd = ["node", str(CDP_SHOT), url, str(out), str(w), str(h)]
                try:
                    subprocess.run(cmd, check=True, capture_output=True, timeout=120)
                    if not out.exists() or out.stat().st_size < 1024:
                        raise RuntimeError("empty screenshot")
                    slot["status"] = "captured"
                    touched = True
                    captured += 1
                    print(f"captured {slot['path']}")
                except (subprocess.CalledProcessError, subprocess.TimeoutExpired, RuntimeError) as e:
                    failed += 1
                    print(f"FAIL {gid}/{step['id']}: {e}", file=sys.stderr)
        if touched and not args.dry_run:
            path.write_text(yaml.safe_dump(guide, sort_keys=False, allow_unicode=True, width=100))

    print(f"capture-shots: {captured} captured, {skipped} skipped, {failed} failed (app={app})")
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())

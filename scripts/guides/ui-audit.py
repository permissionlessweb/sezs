#!/usr/bin/env python3
"""Audit guide steps against the app the viewer actually sees.

Two checks per step:
  1. `expected_ui.route` exists as a page (`apps/sezs/pages/<route>.tsx`).
  2. every `expected_ui.visible_labels` string appears in the page/component
     source, so a transcript cannot tell the viewer to look for a control that
     is not on screen.

This is a source-level check on purpose: the app is a static export and most
copy is rendered client-side, so an HTTP fetch proves the route exists but not
what it says. A label that only exists in a spec or an old screenshot fails.

  scripts/guides/ui-audit.py            # report
  scripts/guides/ui-audit.py --strict   # exit 1 on any mismatch (CI)
"""
from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[2]
APP = ROOT / "apps/sezs"
NARRATION = ROOT / "docs/guides/narration"
SOURCE_DIRS = [APP / "pages", APP / "src"]
SOURCE_EXT = {".tsx", ".ts", ".mjs", ".jsx"}


def corpus() -> str:
    chunks = []
    for d in SOURCE_DIRS:
        for p in d.rglob("*"):
            if p.suffix in SOURCE_EXT and p.is_file():
                try:
                    chunks.append(p.read_text(encoding="utf-8", errors="ignore"))
                except OSError:
                    pass
    return "\n".join(chunks).lower()


def route_file(route: str) -> Path | None:
    rel = route.strip("/")
    candidates = [
        APP / "pages" / (f"{rel}.tsx" if rel else "index.tsx"),
        APP / "pages" / rel / "index.tsx",
    ]
    for c in candidates:
        if c.is_file():
            return c
    return None


def norm(s: str) -> str:
    return re.sub(r"\s+", " ", s.strip().lower())


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--strict", action="store_true")
    args = ap.parse_args()

    text = corpus()
    issues = []
    checked = 0

    for path in sorted(NARRATION.glob("*.yaml")):
        try:
            guide = yaml.safe_load(path.read_text())
        except yaml.YAMLError:
            continue
        if not isinstance(guide, dict) or "steps" not in guide:
            continue
        for step in guide["steps"]:
            ui = step.get("expected_ui") or {}
            route = ui.get("route")
            where = f"{path.stem}/{step['id']}"
            if route:
                checked += 1
                if route_file(route) is None:
                    issues.append(f"{where}: route {route!r} has no page")
            # External steps (no route) describe another product's UI; only
            # check labels we claim the SEZS app shows.
            if not route:
                continue
            for label in ui.get("visible_labels") or []:
                checked += 1
                if norm(label) not in text:
                    issues.append(f"{where}: label {label!r} is not in the app source")

    print(f"ui-audit: {checked} checks over {len(list(NARRATION.glob('*.yaml')))} files")
    for issue in issues:
        print(f"  - {issue}")
    if not issues:
        print("ui-audit: ok")
        return 0
    if args.strict:
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

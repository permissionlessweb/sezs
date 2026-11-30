#!/usr/bin/env python3
"""Static audit of trails against narration and the app source.

    scripts/guides/trail-audit.py            # report
    scripts/guides/trail-audit.py --strict   # exit 1 on any gap (CI)

Checks, per guide with a trail:

1. Every narration step that names an app route has a trail step.
2. Every trail step id exists in the narration (no orphan actions).
3. Actions are from the known set; a step needs at least one.
4. Every `requires` capability is known, so a typo cannot silently skip a step.
5. Every `data-sezs` / `data-pay-*` token a trail selects appears in
   `apps/sezs` source, so a selector cannot drift into a no-op.

This is the deterministic half of drift detection: it runs without a browser
and fails in the same place a replay would, but earlier.
"""
from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[2]
NARRATION = ROOT / "docs/guides/narration"
TRAILS = ROOT / "trails/guides"
APP = ROOT / "apps/sezs"

KNOWN_ACTIONS = {
    "goto", "click", "fill", "press", "waitFor", "waitText", "waitMs",
    "scroll", "upload", "pay", "eval", "extract", "shot",
}
KNOWN_CAPS = {
    "server", "splash", "chain", "contract", "usher",
    "ticket-uri", "register-key", "payout-addresses", "zafu", "email", "email-code", "staff",
}
SELECTOR_RE = re.compile(r"data-(sezs|pay-[a-z]+)(?:=['\"]?([A-Za-z0-9_-]+))?")


def app_source() -> str:
    parts = []
    for path in list(APP.glob("pages/**/*.tsx")) + list(APP.glob("src/**/*.tsx")):
        parts.append(path.read_text(errors="ignore"))
    return "\n".join(parts)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--strict", action="store_true")
    args = ap.parse_args()

    source = app_source()
    issues: list[str] = []
    guides = 0
    steps = 0
    selectors = 0

    for trail_path in sorted(TRAILS.glob("*/trail.yaml")):
        guides += 1
        guide = trail_path.parent.name
        trail = yaml.safe_load(trail_path.read_text()) or {}
        narration_path = NARRATION / f"{guide}.yaml"
        if not narration_path.exists():
            issues.append(f"{guide}: trail has no narration file")
            continue
        narration = yaml.safe_load(narration_path.read_text()) or {}
        narration_steps = {s["id"]: s for s in narration.get("steps") or []}
        trail_ids = set()
        for step in trail.get("steps") or []:
            sid = step.get("id")
            if not sid:
                issues.append(f"{guide}: a step has no id")
                continue
            trail_ids.add(sid)
            steps += 1
            if sid not in narration_steps:
                issues.append(f"{guide}/{sid}: not a narration step")
            actions = step.get("actions") or []
            if not actions:
                issues.append(f"{guide}/{sid}: has no actions")
            for action in actions:
                unknown = set(action) - KNOWN_ACTIONS
                if unknown:
                    issues.append(f"{guide}/{sid}: unknown action(s) {sorted(unknown)}")
                for value in action.values():
                    text = str(value)
                    for kind, name in SELECTOR_RE.findall(text):
                        selectors += 1
                        token = f"data-{kind}"
                        needle = f"{token}=\"{name}\"" if name else token
                        # The source may quote with ' or " and may use a
                        # template literal for a dynamic id.
                        if name:
                            ok = (
                                f'{token}="{name}"' in source
                                or f"{token}='{name}'" in source
                                or f"{token}={{" in source and token in source
                            )
                        else:
                            ok = token in source
                        if not ok:
                            issues.append(f"{guide}/{sid}: selector {needle} is not in the app source")
            for need in step.get("requires") or []:
                if need not in KNOWN_CAPS:
                    issues.append(f"{guide}/{sid}: unknown capability {need!r}")

        for sid, step in narration_steps.items():
            route = (step.get("expected_ui") or {}).get("route")
            if route and sid not in trail_ids:
                issues.append(f"{guide}: narration step {sid} ({route}) has no trail step")

    print(f"trail-audit: {guides} trails, {steps} steps, {selectors} selector checks")
    for issue in issues:
        print(f"  - {issue}")
    if not issues:
        print("trail-audit: ok")
    return 1 if (issues and args.strict) else 0


if __name__ == "__main__":
    sys.exit(main())

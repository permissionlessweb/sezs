#!/usr/bin/env python3
"""Print the guides that have at least one captured app still, as a JSON list.

The deploy workflow uses this to render only guides a viewer can actually see.
Rendering a guide whose every slot is a placeholder would publish a "capture
pending" card as the walkthrough video, which is noise; the docs page already
says the video is not rendered.

    scripts/guides/renderable.py              # ["registration-and-purchase", ...]
    SEZS_RENDER_ALL=1 scripts/guides/renderable.py   # every narration guide
"""
from __future__ import annotations

import json
import os
import sys
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[2]
NARRATION = ROOT / "docs/guides/narration"


def main() -> int:
    if os.environ.get("SEZS_RENDER_ALL") == "1":
        ids = [p.stem for p in sorted(NARRATION.glob("*.yaml")) if p.stem != "ste-lexicon"]
        print(json.dumps(ids))
        return 0

    renderable = []
    for path in sorted(NARRATION.glob("*.yaml")):
        if path.name == "ste-lexicon.yaml":
            continue
        guide = yaml.safe_load(path.read_text()) or {}
        for step in guide.get("steps") or []:
            for slot in step.get("video_slots") or []:
                if slot.get("type") != "still-screenshot" or slot.get("source_app") != "sezs-web":
                    continue
                if slot.get("status") == "captured" and (ROOT / slot.get("path", "")).is_file():
                    renderable.append(guide["id"])
                    break
            else:
                continue
            break
    print(json.dumps(renderable))
    return 0


if __name__ == "__main__":
    sys.exit(main())

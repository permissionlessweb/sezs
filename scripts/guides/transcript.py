#!/usr/bin/env python3
"""Write a teleprompter transcript for every guide.

The YAML is the source of truth, but a recorder needs one plain file they can
read on a second screen: guide title, then one block per step with the spoken
line, the on-screen action, and any producer note that is not spoken.

    scripts/guides/transcript.py                # all guides
    scripts/guides/transcript.py onramp-zec-peer
"""
from __future__ import annotations

import sys
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[2]
NARRATION = ROOT / "docs/guides/narration"
OUT = NARRATION / "transcripts"


def is_guide(path: Path) -> bool:
    try:
        d = yaml.safe_load(path.read_text())
    except yaml.YAMLError:
        return False
    return isinstance(d, dict) and "steps" in d and "title" in d


def render(gid: str) -> Path:
    data = yaml.safe_load((NARRATION / f"{gid}.yaml").read_text())
    lines = [f"# {data['title']}", ""]
    if data.get("audience"):
        lines += [f"_Audience: {data['audience']}_", ""]
    if data.get("producer_note"):
        lines += [f"> Producer: {data['producer_note']}", ""]
    total = 0.0
    for step in data["steps"]:
        total += float(step.get("estimated_speech_seconds") or 0)
        lines.append(f"## {step['id']}  ({step.get('role', 'step')})")
        lines.append("")
        lines.append(" ".join((step.get("narration_ste") or "").split()))
        lines.append("")
        lines.append(f"*On screen:* {step.get('on_screen_action', '')}")
        ui = step.get("expected_ui") or {}
        if ui.get("route"):
            lines.append(f"*Route:* `{ui['route']}`")
        if step.get("gap"):
            lines.append(f"*Gap:* {step['gap']}")
        if step.get("producer_note"):
            lines.append(f"*Not spoken:* {step['producer_note']}")
        lines.append("")
    lines.append(f"---\nEstimated speech: {total:.1f}s at {data['timing']['words_per_minute']} wpm")
    OUT.mkdir(parents=True, exist_ok=True)
    dest = OUT / f"{gid}.md"
    dest.write_text("\n".join(lines) + "\n")
    return dest


def main() -> int:
    ids = sys.argv[1:] or sorted(p.stem for p in NARRATION.glob("*.yaml") if is_guide(p))
    for gid in ids:
        if not (NARRATION / f"{gid}.yaml").exists():
            print(f"skip {gid}: no such guide", file=sys.stderr)
            continue
        dest = render(gid)
        print(f"wrote {dest.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

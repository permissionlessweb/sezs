#!/usr/bin/env python3
"""Check that every narration guide has a docs walkthrough page.

    scripts/guides/docs-check.py

Runs the docs generator (``websites/sezs-docs/scripts/sync-from-source.py``),
then asserts:

* every non-lexicon narration YAML produced ``guides/walkthroughs/<id>.mdx``;
* every ``/guides/media/...`` reference in the generated pages resolves to a
  staged file;
* the generated index links every guide.

Generated pages and media are gitignored; this is a build-time consistency
check, not a commit check.
"""
from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[2]
SITE = ROOT / "websites" / "sezs-docs"
NARRATION = ROOT / "docs" / "guides" / "narration"
PAGES = SITE / "src" / "pages" / "guides" / "walkthroughs"
PUBLIC = SITE / "public"
MEDIA_PREFIX = "/alpha/sezs/docs/"


def main() -> int:
    sync = SITE / "scripts" / "sync-from-source.py"
    proc = subprocess.run([sys.executable, str(sync)], cwd=SITE, capture_output=True, text=True)
    if proc.returncode != 0:
        print(proc.stdout)
        print(proc.stderr, file=sys.stderr)
        return 1

    guides = [
        p.stem
        for p in sorted(NARRATION.glob("*.yaml"))
        if p.stem != "ste-lexicon" and (yaml.safe_load(p.read_text()) or {}).get("steps")
    ]
    issues = []
    for gid in guides:
        page = PAGES / f"{gid}.mdx"
        if not page.is_file():
            issues.append(f"{gid}: no walkthrough page")
            continue
        text = page.read_text()
        if len(text.split("## Steps", 1)[-1].strip()) < 20:
            issues.append(f"{gid}: page has no steps")
        for ref in re.findall(r"/alpha/sezs/docs/guides/media/[^\"'<> )]+", text):
            rel = ref[len(MEDIA_PREFIX) :]
            if not (PUBLIC / rel).is_file():
                issues.append(f"{gid}: media {ref} is not staged")

    index = (PAGES / "index.mdx").read_text() if (PAGES / "index.mdx").is_file() else ""
    for gid in guides:
        if f"/guides/walkthroughs/{gid}" not in index:
            issues.append(f"{gid}: missing from the walkthroughs index")

    print(f"docs-check: {len(guides)} guides, {len(issues)} issue(s)")
    for issue in issues:
        print(f"  - {issue}")
    return 1 if issues else 0


if __name__ == "__main__":
    sys.exit(main())

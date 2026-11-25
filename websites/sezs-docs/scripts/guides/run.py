#!/usr/bin/env python3
"""`just guides`: capture guide stills from the production app build, then sync.

1. Read docs/guides/capture.yaml and check every step id against the narration.
2. Hand the capturable steps to capture.mjs, which serves the production static
   export on 127.0.0.1 and drives headless Chromium over CDP.
3. Write docs/guides/shots/<guide>/<step>.webp, manifest.json, and guides.json.
4. Run the docs sync so the next `just docs` (or `pnpm dev`) shows the stills.

Environment:
  SEZS_GUIDES_APP_OUT   production export to serve (default apps/sezs/out from `just build`)
  SEZS_GUIDES_API       optional 127.0.0.1 upstream for the app's /api routes
  SEZS_GUIDES_ONLY      comma-separated guide ids to recapture (others are kept)
  SEZS_GUIDES_STRICT=1  exit non-zero when a capturable step fails
  SEZS_GUIDES_DEBUG=1   add the page text to a failed step's note
  SEZS_GUIDES_FORBID    extra comma-separated publish-guard patterns (kept out of the repo)
"""
from __future__ import annotations

import json
import os

import shutil
import subprocess
import sys
import tempfile
from datetime import datetime, timezone
from pathlib import Path

HERE = Path(__file__).resolve().parent
SITE = HERE.parent.parent
REPO = SITE.parent.parent
GUIDES = REPO / "docs" / "guides"
SHOTS = GUIDES / "shots"

try:
    import yaml  # type: ignore
except Exception:
    sys.exit("guides: PyYAML is required to read docs/guides/capture.yaml (pip install pyyaml)")


def narration() -> dict:
    out = {}
    for p in sorted((GUIDES / "narration").glob("*.yaml")):
        if p.name == "ste-lexicon.yaml":
            continue
        d = yaml.safe_load(p.read_text()) or {}
        out[d.get("id") or p.stem] = d
    return out


def build_id(app_out: Path) -> str:
    static = app_out / "_next" / "static"
    if static.is_dir():
        for d in sorted(static.iterdir()):
            if d.is_dir() and d.name not in {"chunks", "css", "media"}:
                return d.name
    return ""


def main() -> None:
    cap = yaml.safe_load((GUIDES / "capture.yaml").read_text()) or {}
    guides = narration()
    only = {s for s in os.environ.get("SEZS_GUIDES_ONLY", "").split(",") if s}

    steps, manual, problems = [], {}, []
    for group in ("guides", "surfaces"):
        for gid, entries in (cap.get(group) or {}).items():
            if group == "guides" and gid not in guides:
                problems.append(f"capture.yaml names unknown guide {gid}")
                continue
            known = {s["id"] for s in guides[gid]["steps"]} if group == "guides" else None
            for sid, spec in (entries or {}).items():
                key = f"{gid}/{sid}"
                if known is not None and sid not in known:
                    problems.append(f"capture.yaml names unknown step {key}")
                    continue
                spec = spec or {}
                if spec.get("manual"):
                    manual[key] = spec["manual"]
                    continue
                if only and gid not in only:
                    continue
                steps.append({"guide": gid, "id": sid, **{k: v for k, v in spec.items() if k != "alt"}})
    if problems:
        sys.exit("guides: " + "; ".join(problems))

    app = cap.get("app") or {}
    app_out = Path(os.environ.get("SEZS_GUIDES_APP_OUT") or (REPO / "apps" / "sezs" / "out")).expanduser().resolve()
    staging = Path(tempfile.mkdtemp(prefix="sezs-guides-"))
    plan = {
        "app_out": str(app_out),
        "base_path": app.get("base_path", "/alpha/sezs"),
        "port": app.get("port", 3079),
        "cdp_port": app.get("cdp_port", 9252),
        "api_upstream": os.environ.get("SEZS_GUIDES_API", ""),
        "forbid": (cap.get("forbid") or []) + [x for x in os.environ.get("SEZS_GUIDES_FORBID", "").split(",") if x],
        "out_dir": str(staging),
        "steps": steps,
    }
    node = shutil.which("node")
    if not node:
        sys.exit("guides: node is not on PATH")
    proc = subprocess.run([node, str(HERE / "capture.mjs")], input=json.dumps(plan), text=True, capture_output=True)
    sys.stderr.write(proc.stderr)
    if proc.returncode != 0:
        shutil.rmtree(staging, ignore_errors=True)
        sys.exit(f"guides: capture failed (exit {proc.returncode})")
    results = json.loads(proc.stdout or "[]")

    old = {}
    mpath = SHOTS / "manifest.json"
    if mpath.is_file():
        old = json.loads(mpath.read_text()).get("shots", {})
    alts = {}
    for group in ("guides", "surfaces"):
        for gid, entries in (cap.get(group) or {}).items():
            for sid, spec in (entries or {}).items():
                if isinstance(spec, dict) and spec.get("alt"):
                    alts[f"{gid}/{sid}"] = spec["alt"]

    shots = {k: v for k, v in old.items() if only and k.split("/")[0] not in only and k not in manual}
    failed = {}
    SHOTS.mkdir(parents=True, exist_ok=True)
    for r in results:
        if not r.get("ok"):
            failed[r["key"]] = r.get("note", "")
            continue
        dest = SHOTS / r["file"]
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.move(str(staging / r["file"]), dest)
        shots[r["key"]] = {
            "file": r["file"],
            "route": r["route"],
            "viewport": r["viewport"],
            "width": r["width"],
            "height": r["height"],
            "alt": alts.get(r["key"], ""),
        }
    shutil.rmtree(staging, ignore_errors=True)

    keep = {v["file"] for v in shots.values()}
    for p in SHOTS.rglob("*.webp"):
        if str(p.relative_to(SHOTS)) not in keep:
            p.unlink()
    for d in sorted(SHOTS.iterdir()):
        if d.is_dir() and not any(d.iterdir()):
            d.rmdir()

    manifest = {
        "note": "Written by `just guides`. Stills come from the production app build named here.",
        "app_build": build_id(app_out),
        "captured_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%MZ"),
        "shots": dict(sorted(shots.items())),
        "manual": dict(sorted(manual.items())),
        "failed": dict(sorted(failed.items())),
    }
    mpath.write_text(json.dumps(manifest, indent=2) + "\n")
    summary = {
        gid: {
            "title": d.get("title") or gid,
            "status": d.get("status") or "draft",
            "steps": [
                {"id": s["id"], "role": s.get("role") or "step", "status": s.get("status") or "complete", "text": (s.get("narration_ste") or "").strip()}
                for s in d.get("steps") or []
            ],
        }
        for gid, d in guides.items()
    }
    (SHOTS / "guides.json").write_text(json.dumps(summary, indent=2, ensure_ascii=False) + "\n")

    print(f"guides: {len(shots)} stills, {len(manual)} manual steps, {len(failed)} failed")
    for k, v in failed.items():
        print(f"  failed {k}: {v}")
    subprocess.run([sys.executable, str(SITE / "scripts" / "sync-from-source.py")], check=True, cwd=SITE)
    if failed and os.environ.get("SEZS_GUIDES_STRICT") == "1":
        sys.exit(1)


if __name__ == "__main__":
    main()

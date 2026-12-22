#!/usr/bin/env python3
"""Replay a guide trail and fill its still slots from real interactions.

    scripts/guides/trail-capture.py --guide registration-and-purchase
    scripts/guides/trail-capture.py --guide usher-check-in --viewport both
    scripts/guides/trail-capture.py --all --video

The trail lives at ``trails/guides/<guide>/trail.yaml`` and its step ids match
``docs/guides/narration/<guide>.yaml``. ``scripts/guides/trail-run.mjs`` drives
the real app over CDP; this script decides what can run, copies each step's
still to every matching ``still-screenshot`` slot, marks those slots
``captured``, and records a trace under ``e2e-artifacts/trails/``.

Capabilities are probed, not assumed:

  server    backend health at /sezs/session/health
  splash    SEZS_SPLASH=1 (app built with NEXT_PUBLIC_SEZS_SPLASH=1)
  chain     Terp RPC on 127.0.0.1:26657
  contract  session.json/terp-boot.json names an event contract
  usher     SEZS_TRAIL_COOKIE set (signed-in usher session)
  ticket-uri, register-key, payout-addresses, zafu
            the matching SEZS_TRAIL_* variable is set

A step whose capability is absent is recorded as skipped, never silently
passed, and no still is marked captured for it.
"""
from __future__ import annotations

import argparse
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import urllib.request
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[2]
NARRATION = ROOT / "docs/guides/narration"
TRAILS = ROOT / "trails/guides"
RUNNER = ROOT / "scripts/guides/trail-run.mjs"
TRACE_DIR = ROOT / "e2e-artifacts/trails"

VIEWPORTS = {
    "desktop": ("web-desktop-1440", 1440, 900),
    "mobile": ("web-mobile-390", 390, 844),
}

KNOWN_ACTIONS = {
    "goto", "click", "fill", "press", "waitFor", "waitText", "waitMs",
    "scroll", "upload", "pay", "eval", "extract", "shot",
}


def http_ok(url: str) -> bool:
    try:
        with urllib.request.urlopen(url, timeout=2) as r:
            return 200 <= r.status < 300
    except Exception:
        return False


def tcp_ok(port: int) -> bool:
    s = socket.socket()
    s.settimeout(0.4)
    try:
        s.connect(("127.0.0.1", port))
        return True
    except Exception:
        return False
    finally:
        s.close()


def session_file() -> Path | None:
    base = Path(os.environ.get("SEZS_SESSION_ROOT", "/tmp/sezs-session/current"))
    candidate = base / "session.json"
    if candidate.exists():
        return candidate
    fallback = Path("/tmp/sezs-session/current/session.json")
    return fallback if fallback.exists() else None


def contract_present() -> bool:
    """A contract is only 'present' if the chain still serves it.

    A reused session root keeps yesterday's terp-boot.json, so trusting the
    file alone would claim a door that no longer exists.
    """
    js = session_file()
    if not js:
        return False
    try:
        root = Path(json.loads(js.read_text()).get("root", ""))
        boot = json.loads((root / "terp-boot.json").read_text())
    except Exception:
        return False
    contract = str(boot.get("contract") or "")
    lcd = str(boot.get("lcd") or "http://127.0.0.1:1317").rstrip("/")
    if not contract:
        return False
    return http_ok(f"{lcd}/cosmwasm/wasm/v1/contract/{contract}")


def capabilities(backend: str) -> set[str]:
    caps = set()
    if http_ok(f"{backend}/sezs/session/health"):
        caps.add("server")
    if os.environ.get("SEZS_SPLASH") == "1" or os.environ.get("NEXT_PUBLIC_SEZS_SPLASH") == "1":
        caps.add("splash")
    if tcp_ok(int(os.environ.get("SEZS_RPC_PORT", "26657"))):
        caps.add("chain")
    if contract_present():
        caps.add("contract")
    if os.environ.get("SEZS_TRAIL_COOKIE"):
        caps.add("usher")
    if os.environ.get("SEZS_TRAIL_EMAIL") and http_ok(f"{backend}/sezs/auth/email/health"):
        caps.add("email")
    if os.environ.get("SEZS_TRAIL_EMAIL_CODE"):
        caps.add("email-code")
    runtime_url = os.environ.get("SEZS_EVENT_RUNTIME", "http://127.0.0.1:3062").rstrip("/")
    if http_ok(f"{runtime_url}/v1/bitchat/sim/status"):
        caps.add("bitchat_ble_sim")
    for name, cap in (
        ("SEZS_TRAIL_TICKET_URI", "ticket-uri"),
        ("SEZS_TRAIL_REGISTER_KEY", "register-key"),
        ("SEZS_TRAIL_PAYOUT_ZEC", "payout-addresses"),
        ("SEZS_TRAIL_ZAFU", "zafu"),
    ):
        if os.environ.get(name):
            caps.add(cap)
    return caps


def load_trail(guide: str) -> dict:
    path = TRAILS / guide / "trail.yaml"
    if not path.exists():
        raise SystemExit(f"trail-capture: no trail at {path.relative_to(ROOT)}")
    trail = yaml.safe_load(path.read_text())
    if not trail or not isinstance(trail.get("steps"), list):
        raise SystemExit(f"trail-capture: {path} has no steps")
    seen = set()
    for step in trail["steps"]:
        sid = step.get("id")
        if not sid:
            raise SystemExit(f"trail-capture: a step in {path} has no id")
        if sid in seen:
            raise SystemExit(f"trail-capture: duplicate step id {sid}")
        seen.add(sid)
        for action in step.get("actions") or []:
            kinds = set(action)
            unknown = kinds - KNOWN_ACTIONS
            if unknown:
                raise SystemExit(f"trail-capture: {sid} uses unknown action(s) {sorted(unknown)}")
    return trail


def run_viewport(guide: str, trail_path: Path, viewport: str, app: str, backend: str,
                 caps: set[str], shots: Path, trace: Path, video: Path | None,
                 extra_env: dict[str, str]) -> int:
    cmd = [
        "node", str(RUNNER),
        f"--trail={trail_path}",
        f"--app={app}",
        f"--backend={backend}",
        f"--viewport={viewport}",
        f"--shots={shots}",
        f"--trace={trace}",
    ]
    if video:
        cmd.append(f"--video={video}")
    env = {
        **os.environ,
        **extra_env,
        "SEZS_TRAIL_CAPS": ",".join(sorted(caps)),
    }
    proc = subprocess.run(cmd, env=env, capture_output=True, text=True)
    if proc.stdout:
        print(proc.stdout.rstrip())
    if proc.stderr:
        print(proc.stderr.rstrip(), file=sys.stderr)
    return proc.returncode


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--guide", action="append", default=[])
    ap.add_argument("--all", action="store_true")
    ap.add_argument("--app", default=os.environ.get("SEZS_APP", "http://127.0.0.1:3051"))
    ap.add_argument("--backend", default=os.environ.get("SEZS_BACKEND", "http://127.0.0.1:3058"))
    ap.add_argument("--viewport", choices=["desktop", "mobile", "both"], default="both")
    ap.add_argument("--video", action="store_true")
    ap.add_argument("--dry-run", action="store_true")
    ap.add_argument("--list", action="store_true", help="print capabilities and exit")
    ap.add_argument("--staff", action="store_true", help="log in with the loopback session keyring")
    ap.add_argument("--staff-key", default="usher", help="keyring name for --staff (default: usher)")
    args = ap.parse_args()

    app = args.app.rstrip("/")
    backend = args.backend.rstrip("/")
    caps = capabilities(backend)
    print(f"trail-capture: capabilities {sorted(caps) or 'none'}")

    if args.list:
        return 0

    guides = args.guide
    if args.all:
        guides = sorted(p.name for p in TRAILS.iterdir() if (p / "trail.yaml").exists())
    if not guides:
        print("trail-capture: pass --guide <id> or --all", file=sys.stderr)
        return 2

    TRACE_DIR.mkdir(parents=True, exist_ok=True)
    failures = 0

    staff_env: dict[str, str] = {}
    if args.staff:
        root = session_file()
        if root:
            staff_env["SEZS_LOCALTERP_HOME"] = str(Path(json.loads(root.read_text()).get("root", "")) / "terp")
        if not os.environ.get("SEZS_V2_TERPD"):
            try:
                out = subprocess.run(
                    ["bash", str(ROOT / "scripts/e2e/lab-env.sh"), "--terp-only"],
                    capture_output=True, text=True, check=True,
                ).stdout
                for line in out.splitlines():
                    if line.startswith("export SEZS_V2_TERPD="):
                        staff_env["SEZS_V2_TERPD"] = line.split("=", 1)[1].strip()
            except Exception:
                pass
        proc = subprocess.run(
            ["node", str(ROOT / "scripts/guides/staff-session.mjs"), app, args.staff_key],
            env={**os.environ, **staff_env}, capture_output=True, text=True,
        )
        line = (proc.stdout.strip().splitlines() or [""])[-1]
        try:
            login = json.loads(line)
        except Exception:
            print(f"trail-capture: staff login failed: {proc.stderr.strip()[:200]}", file=sys.stderr)
        else:
            caps.add("usher")
            caps.add("staff")
            staff_env["SEZS_TRAIL_COOKIE"] = login["header"]
            staff_env["SEZS_TRAIL_SESSION"] = json.dumps(
                {
                    "credId": f"lab-{login['role']}",
                    "authenticators": [{"credId": f"lab-{login['role']}", "label": "lab", "addedAt": 0}],
                    "policy": "anyOf",
                    "role": "guest",
                    "alias": f"lab {login['role']}",
                    "wallet": {"kind": "browser", "address": login["address"], "registered": True},
                    "createdAt": 0,
                }
            )
            print(f"trail-capture: staff session {login['role']} ({login['address'][:12]}…)")

    for guide in guides:
        trail_path = TRAILS / guide / "trail.yaml"
        trail = load_trail(guide)
        narration_path = NARRATION / f"{guide}.yaml"
        if not narration_path.exists():
            print(f"skip {guide}: no narration file", file=sys.stderr)
            continue
        narration = yaml.safe_load(narration_path.read_text())
        steps_by_id = {s["id"]: s for s in narration.get("steps") or []}

        # The trail is the source of interaction truth; a narration step that
        # claims an app route but has no trail step is a coverage gap.
        missing = [
            s["id"] for s in narration.get("steps") or []
            if (s.get("expected_ui") or {}).get("route") and s["id"] not in {t["id"] for t in trail["steps"]}
        ]
        if missing:
            print(f"trail-capture: {guide} has no trail step for {', '.join(missing)}")

        if args.viewport != "both":
            other = "web-mobile-390" if args.viewport == "desktop" else "web-desktop-1440"
            paired = [
                s["id"] for s in narration.get("steps") or []
                if any(v.get("source_device") == other for v in s.get("video_slots") or [])
                and any(v.get("source_device") != other for v in s.get("video_slots") or [])
            ]
            if paired:
                print(
                    f"trail-capture: {guide}: {', '.join(paired)} also has {other} slots; "
                    "run --viewport both so the combo shot does not pair two different states",
                    file=sys.stderr,
                )

        if args.dry_run:
            for step in trail["steps"]:
                req = ",".join(step.get("requires") or []) or "-"
                print(f"  {guide}/{step['id']} requires={req}")
            continue

        tmp = Path(tempfile.mkdtemp(prefix=f"sezs-trail-{guide}-"))
        try:
            # One run, every device: the desktop and phone stills come from the
            # same state, so a combo shot cannot pair two different tickets.
            shots = tmp / "shots"
            trace = TRACE_DIR / f"{guide}-{args.viewport}.json"
            video = None
            if args.video:
                video_dir = ROOT / "docs/guides/video"
                video_dir.mkdir(parents=True, exist_ok=True)
                video = video_dir / f"{guide}-trail.mp4"
            code = run_viewport(
                guide, trail_path, args.viewport, app, backend, caps, shots, trace, video,
                extra_env={
                    "SEZS_TRAIL_REGISTER_NAME": os.environ.get("SEZS_TRAIL_REGISTER_NAME", "Artist vendor"),
                    **staff_env,
                },
            )
            if code != 0:
                failures += 1
            touched = False
            for step in trail["steps"] if shots.exists() else []:
                narration_step = steps_by_id.get(step["id"])
                if not narration_step:
                    continue
                for slot in narration_step.get("video_slots") or []:
                    if slot.get("type") != "still-screenshot" or slot.get("source_app") != "sezs-web":
                        continue
                    device = next(
                        (view for view, (slot_device, _, _) in VIEWPORTS.items()
                         if slot_device == slot.get("source_device")),
                        None,
                    )
                    shot = shots / f"{step['id']}-{device}.png" if device else None
                    if not shot or not shot.exists():
                        continue
                    dest = ROOT / slot["path"]
                    dest.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copyfile(shot, dest)
                    slot["status"] = "captured"
                    touched = True
                    print(f"  still {slot['path']}")
            if touched:
                narration_path.write_text(
                    yaml.safe_dump(narration, sort_keys=False, allow_unicode=True, width=100)
                )
        finally:
            shutil.rmtree(tmp, ignore_errors=True)

    print(f"trail-capture: {failures} failing run(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())

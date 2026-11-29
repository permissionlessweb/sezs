#!/usr/bin/env python3
"""Render spoken guide narration to audio.

Engines (SEZS_TTS_ENGINE=auto|sayit|say):
  sayit  Local neural TTS via the Say It background service (MLX models:
         Phonon 31M, Kokoro 82M, Qwen3 TTS, Chatterbox). Produces a WAV, which
         this script converts to the AIFF the studio manifest expects.
  say    macOS `say` (classic, robotic). Fallback only.

Why the indirection: the previous pipeline used `say` with a system voice and
the result sounds like a phone menu. sayit runs open models locally, so the
recording keeps working offline and never leaves the machine.

Configuration
  SEZS_TTS_ENGINE   auto (default), sayit, or say
  SEZS_TTS_MODEL    sayit model id (default phonon-31m-en)
  SEZS_TTS_VOICE    sayit voice id or voice-profile name (optional)
  SEZS_TTS_PACE     sayit native pace, e.g. 1.05 (optional)
  SEZS_TTS_RATE     macOS `say` words per minute (fallback only)

Output: docs/guides/narration/audio/<guide>/tts/<step>.aiff, matching
audio_render.tts_path in each guide.

Usage:
  scripts/render-guide-tts.py                     # default guide pair
  scripts/render-guide-tts.py onramp-zec-coinbase
  scripts/render-guide-tts.py --engine say usher-check-in
"""
from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[1]
GUIDES = ROOT / "docs/guides/narration"
SAYIT_CONTAINER = Path.home() / "Library/Containers/sh.sayit.mac.cli/Data"

DEFAULT_MODEL = os.environ.get("SEZS_TTS_MODEL", "phonon-31m-en")
ENGINE = os.environ.get("SEZS_TTS_ENGINE", "auto")
SAYIT_VOICE = os.environ.get("SEZS_TTS_VOICE", "")
SAYIT_PACE = os.environ.get("SEZS_TTS_PACE", "")
SAY_RATE = os.environ.get("SEZS_TTS_RATE", "")


def which(name: str) -> str | None:
    return shutil.which(name)


def sayit_ready() -> bool:
    if not which("sayit"):
        return False
    try:
        out = subprocess.run(
            ["sayit", "service", "status"], capture_output=True, text=True, timeout=20
        )
    except (OSError, subprocess.TimeoutExpired):
        return False
    return out.returncode == 0 and "Running" in out.stdout


MODEL_HINT = (
    "Say It has no model installed. Open Say It -> Settings -> Models -> "
    f"Download {DEFAULT_MODEL}, then re-run. This is a one-time ~110 MB "
    "download; synthesis is offline afterwards."
)


def sayit_has_model() -> bool:
    try:
        out = subprocess.run(
            ["sayit", "models", "--json"], capture_output=True, text=True, timeout=20
        )
        models = json.loads(out.stdout or "[]")
    except (OSError, subprocess.TimeoutExpired, json.JSONDecodeError):
        return False
    for m in models:
        if m.get("id") == DEFAULT_MODEL:
            return bool(m.get("isInstalled") or m.get("isDownloaded"))
    return False


def pick_engine(requested: str, strict: bool) -> str:
    if requested == "say":
        return "say"
    ready = sayit_ready()
    if not ready:
        if requested == "sayit" or strict:
            sys.exit("the Say It service is not running (open -a 'Say It')")
        print("sayit unavailable; falling back to macOS say (robotic)", file=sys.stderr)
        return "say"
    if not sayit_has_model():
        if requested == "sayit" or strict:
            sys.exit(MODEL_HINT)
        print(MODEL_HINT + "\nFalling back to macOS say for now.", file=sys.stderr)
        return "say"
    return "sayit"


def say_voice() -> str:
    try:
        out = subprocess.check_output(["say", "-v", "?"], text=True)
    except (OSError, subprocess.CalledProcessError):
        return ""
    for name in ("Samantha", "Ava", "Allison"):
        if any(line.startswith(f"{name} ") for line in out.splitlines()):
            return name
    return ""


def duration(path: Path) -> str:
    try:
        info = subprocess.check_output(["afinfo", str(path)], text=True)
    except (OSError, subprocess.CalledProcessError):
        return ""
    for line in info.splitlines():
        if "estimated duration" in line.lower() or line.lower().strip().startswith("duration"):
            return line.strip()
    return ""


def wav_to_aiff(src: Path, dest: Path) -> None:
    afconvert = which("afconvert")
    if not afconvert:
        sys.exit("afconvert is missing (it ships with macOS)")
    subprocess.check_call(
        [afconvert, str(src), str(dest), "-f", "AIFF", "-d", "BEI16"]
    )


def synth_sayit(text: str, dest: Path, name: str) -> None:
    """sayit is sandboxed: --output must be a relative path.

    The CLI writes into its container's Data directory, which we then copy to
    the repo. Absolute paths outside the container are rejected with
    "The output directory must exist and be writable."
    """
    relative = f"{name}.wav"
    in_container = SAYIT_CONTAINER / relative
    in_container.unlink(missing_ok=True)
    cmd = ["sayit", "speak", text, "--output", relative, "--no-play", "--model", DEFAULT_MODEL]
    if SAYIT_VOICE:
        cmd += ["--voice", SAYIT_VOICE]
    if SAYIT_PACE:
        cmd += ["--pace", SAYIT_PACE]
    subprocess.check_call(cmd, cwd=str(Path.home()))
    if not in_container.exists():
        sys.exit(f"sayit reported success but {in_container} is missing")
    tmp = dest.with_suffix(".wav")
    shutil.move(str(in_container), tmp)
    wav_to_aiff(tmp, dest)
    tmp.unlink(missing_ok=True)


def synth_say(text: str, dest: Path, voice: str) -> None:
    cmd = ["say", "-o", str(dest)]
    if voice:
        cmd += ["-v", voice]
    if SAY_RATE:
        cmd += ["-r", SAY_RATE]
    cmd.append(text)
    subprocess.check_call(cmd)


def render(gid: str, engine: str, voice: str) -> float:
    guide = GUIDES / f"{gid}.yaml"
    if not guide.exists():
        sys.exit(f"no such guide: {guide}")
    dest_dir = GUIDES / "audio" / gid / "tts"
    dest_dir.mkdir(parents=True, exist_ok=True)
    data = yaml.safe_load(guide.read_text())
    step_ids: list[str] = []
    total = 0.0
    for step in data["steps"]:
        sid = step["id"]
        step_ids.append(sid)
        dest = dest_dir / f"{sid}.aiff"
        text = " ".join((step.get("narration_ste") or "").split())
        if not text:
            print(f"skip {sid}: empty narration")
            continue
        if engine == "sayit":
            synth_sayit(text, dest, f"sezs-{gid}-{sid}")
        else:
            synth_say(text, dest, voice)
        dur = duration(dest)
        print(f"wrote {dest.relative_to(ROOT)}  {dur}")
        for tok in dur.replace(",", " ").split():
            try:
                total += float(tok)
                break
            except ValueError:
                continue
    for p in dest_dir.glob("*.aiff"):
        if p.stem not in step_ids:
            p.unlink()
            print("removed stale", p.name)
    print(f"{gid}: {len(step_ids)} steps, ~{total:.1f}s, engine={engine}")
    return total


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("guides", nargs="*", default=None)
    ap.add_argument("--engine", default=ENGINE, choices=["auto", "sayit", "say"])
    ap.add_argument("--json", action="store_true", help="machine-readable summary")
    ap.add_argument("--strict", action="store_true", help="fail instead of falling back to say")
    args = ap.parse_args()

    engine = pick_engine(args.engine, args.strict)
    voice = say_voice()
    guides = args.guides or ["usher-check-in", "registration-and-purchase"]
    if not args.json:
        print(
            f"engine={engine}"
            + (f" model={DEFAULT_MODEL}" if engine == "sayit" else f" voice={voice or 'default'}")
        )
    summary = {}
    for gid in guides:
        summary[gid] = render(gid, engine, voice)
    if args.json:
        print(json.dumps({"engine": engine, "model": DEFAULT_MODEL, "guides": summary}, indent=2))


if __name__ == "__main__":
    main()

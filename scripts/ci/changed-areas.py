#!/usr/bin/env python3
"""Classify a commit's changed files into CI lanes.

    scripts/ci/changed-areas.py --base <sha>        # prints name=true|false
    scripts/ci/changed-areas.py --files a b c       # classify an explicit list
    scripts/ci/changed-areas.py --self-test         # pattern regression check

The workflow gates the expensive Rust lanes on these outputs. A pattern typo
would silently skip Rust forever, so `--self-test` runs in the `changes` job
and in the local gate.

Lanes:

  rust       crates/, root Cargo files, toolchain, and the e2e suites (they
             consume the binary artifact, so a change there must rebuild it)
  contracts  contracts/
  supply     deny.toml, dependency pins, ship-safe checks, lockfiles
"""
from __future__ import annotations

import argparse
import re
import subprocess
import sys

PATTERNS = {
    "rust": r"^(crates/|circuits/|Cargo\.(toml|lock)$|rust-toolchain|\.cargo/|apps/sezs/e2e/|scripts/e2e/)",
    "contracts": r"^contracts/",
    "supply": r"^(deny\.toml$|tools/deps/|deploy/BINARIES\.toml$|scripts/ci/|Cargo\.lock$|crates/Cargo\.lock$|contracts/Cargo\.lock$)",
}

FIXTURES = [
    (["docs/GUIDES.md", "trails/README.md"], set()),
    (["crates/sezs-server/src/app.rs"], {"rust"}),
    (["Cargo.lock"], {"rust", "supply"}),
    (["contracts/cw-event/src/lib.rs"], {"contracts"}),
    (["circuits/sezs-ticket-v2/circuit/src/lib.rs"], {"rust"}),
    (["deny.toml"], {"supply"}),
    (["apps/sezs/e2e/user-journeys.e2e.mjs"], {"rust"}),
    (["apps/sezs/pages/tickets.tsx"], set()),
]


def classify(files: list[str]) -> dict[str, bool]:
    return {name: any(re.search(pattern, f) for f in files) for name, pattern in PATTERNS.items()}


def changed_files(base: str) -> list[str]:
    if base:
        out = subprocess.check_output(["git", "diff", "--name-only", base, "HEAD"], text=True)
    else:
        out = subprocess.check_output(["git", "ls-files"], text=True)
    return [line for line in out.splitlines() if line]


def self_test() -> int:
    failures = 0
    for files, expected in FIXTURES:
        got = {name for name, hit in classify(files).items() if hit}
        if got != expected:
            failures += 1
            print(f"FAIL {files}: expected {sorted(expected)}, got {sorted(got)}")
    if failures:
        return 1
    print(f"changed-areas self-test: {len(FIXTURES)} fixtures ok")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--base", default="")
    ap.add_argument("--files", nargs="*", default=None)
    ap.add_argument("--self-test", action="store_true")
    args = ap.parse_args()

    if args.self_test:
        return self_test()

    files = args.files if args.files is not None else changed_files(args.base)
    for name, hit in classify(files).items():
        print(f"{name}={'true' if hit else 'false'}")
    sample = ", ".join(files[:12]) + (" …" if len(files) > 12 else "")
    print(f"changed files: {sample or '(none)'}", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())

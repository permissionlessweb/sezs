#!/usr/bin/env python3
"""Closed check for deploy/stack.json.

stack.json is the only selection. This file is the union: which kinds
exist, which fields each kind may have, and which profiles may start.
Ports, health, volumes, and mounts are functions of the kind.
"""

import json
import re
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
STACK = ROOT / "deploy" / "stack.json"
PINS = ROOT / "build" / "pins"
BINS_FILE = ROOT / "deploy" / "BINARIES.toml"
MAIL = ROOT / "e2e" / "mail" / "Dockerfile"

PIN = {
    "TERP_IMAGE_REPO": "terp-core",
    "TERP_IMAGE_VERSION": "v6.5.0-pqhosts.1-arm64",
    "TERP_IMAGE_DIGEST": "sha256:6019a1664fba0ad751eef38d2f3c8904c2c955043c8d731e93e1bfb2796efa61",
}
HOST_BINS = {
    "zakurad": ("1.8.9", "9f066937a5a56729c8613b1b6b782988be2929e73ef44cb6a0ac1b9de188bfb0"),
    "lightwalletd": ("0.6.2", "548d790829f2b47d3a0f7e56bba2606f2599794d55034b69bc21cd6702af2bd0"),
}
SECRETS = {"session": "file", "ufvk": "file", "watcher-token": "ephemeral"}
MOUNTS = {"server": ("session", "watcher-token"), "watcher": ("ufvk", "watcher-token")}
START_KINDS = {"server", "watcher", "mail"}
PROFILE_KINDS = {
    "local": Counter({"mail": 2, "server": 1, "watcher": 1}),
    "groot2": Counter({"server": 1, "outpost": 1}),
    "hosted": Counter({"server": 1, "watcher": 1}),
}
FIELDS = {
    "server": set(),
    "watcher": set(),
    "outpost": set(),
    "mail": {"role"},
    "terp": set(),
    "regtest": {"bin"},
}
FORBIDDEN_KEYS = {
    "path", "value", "data", "stringData", "env", "env_file", "args", "command",
    "entrypoint", "build_args", "rpcpassword", "rpcuser", "rpcpass", "cookie",
    "password", "bearer", "secretKeyRef", "hostPath", "privileged", "bind",
    "port", "image", "digest", "argv", "volumes", "volume", "depends", "health",
    "ingress", "from", "artifact", "settings",
}
DENY = (
    "rpcpassword", "rpcuser", "SEZS_ALLOW_NON_LOOPBACK", "SEZS_SESSION_SECRET=",
    "uview1", "BEGIN ", "0.0.0.0", "pqhosts.2", "pqhosts.3",
    "06b6a3a435cf", "a093697605a6", "electriccoinco/", "terp/zakura",
    "nginx:", "hostPath", "network_mode",
)
HEX = re.compile(r"[0-9a-fA-F]{64}")
USERINFO = re.compile(r"://[^/\s]+:[^/\s]+@")


def expected_name(body):
    kind = body.get("kind")
    if kind == "mail":
        return f"mail-{body.get('role')}"
    if kind == "regtest":
        return body.get("bin")
    return kind


def describe(body):
    kind = body["kind"]
    if kind == "server":
        return "bind 127.0.0.1:3058  health GET /sezs/session/health  volume server-state  secrets session file, watcher-token ephemeral"
    if kind == "watcher":
        return "bind none  health exec sezs-zec-watcher status  volume watcher-wallet  netns server  secrets ufvk file, watcher-token ephemeral"
    if kind == "outpost":
        return "bind 127.0.0.1:3061  health GET /health  start no"
    if kind == "mail" and body["role"] == "usher":
        return "publish 127.0.0.1  health tcp/25  context e2e/mail  role usher"
    if kind == "mail":
        return "publish none  health tcp/25  context e2e/mail  role guest"
    if kind == "terp":
        return "start no"
    return "start no"


def check_doc(doc):
    errors = []
    if not isinstance(doc, dict):
        return ["stack is not an object"]
    extra = set(doc) - {"schema", "secrets", "services", "profiles"}
    if extra:
        errors.append(f"unknown top-level {sorted(extra)}")
    if doc.get("schema") != "sezs.stack/1":
        errors.append("schema must be sezs.stack/1")
    walk(doc, errors)
    if doc.get("secrets") != {key: {"source": val} for key, val in SECRETS.items()}:
        errors.append("secrets must be session file, ufvk file, watcher-token ephemeral")
    services = doc.get("services")
    if not isinstance(services, dict):
        errors.append("services must be an object")
        return errors
    kinds = Counter()
    bins = set()
    roles = set()
    for name, body in services.items():
        if not isinstance(body, dict):
            errors.append(f"{name} is not an object")
            continue
        kind = body.get("kind")
        if kind not in FIELDS:
            errors.append(f"{name} kind {kind!r} is not in the union")
            continue
        extra = set(body) - ({"kind"} | FIELDS[kind])
        if extra:
            errors.append(f"{name} unknown {sorted(extra)}")
        if kind == "mail" and body.get("role") not in ("usher", "guest"):
            errors.append(f"{name} role must be usher or guest")
        if kind == "regtest" and body.get("bin") not in HOST_BINS:
            errors.append(f"{name} bin is not a pinned host bin")
        if name != expected_name(body):
            errors.append(f"{name} must be named {expected_name(body)}")
        kinds[kind] += 1
        if kind == "mail":
            roles.add(body.get("role"))
        if kind == "regtest":
            bins.add(body.get("bin"))
    for kind in ("server", "watcher", "outpost", "terp"):
        if kinds[kind] != 1:
            errors.append(f"need one {kind}")
    if kinds["mail"] != 2 or roles != {"usher", "guest"}:
        errors.append("need mail usher and mail guest")
    if bins != set(HOST_BINS):
        errors.append("need zakurad and lightwalletd")
    profiles = doc.get("profiles")
    if not isinstance(profiles, dict) or set(profiles) != set(PROFILE_KINDS):
        errors.append("profiles must be local, groot2, hosted")
        return errors
    for name, want in PROFILE_KINDS.items():
        got = profiles.get(name)
        if not isinstance(got, dict):
            errors.append(f"{name} profile missing")
            continue
        extra = set(got) - {"apply", "services"}
        if extra:
            errors.append(f"{name} unknown {sorted(extra)}")
        apply = name == "local"
        if got.get("apply") is not apply:
            errors.append(f"{name} apply must be {apply}")
        members = got.get("services")
        if not isinstance(members, list):
            errors.append(f"{name} services must be a list")
            continue
        seen = Counter()
        for member in members:
            body = services.get(member)
            if body is None:
                errors.append(f"{name} names unknown {member}")
                continue
            seen[body.get("kind")] += 1
            if apply and body.get("kind") not in START_KINDS:
                errors.append(f"{name} must not start {member}")
        if seen != want:
            errors.append(f"{name} services must be {dict(want)}")
    return errors


def walk(obj, errors):
    if isinstance(obj, dict):
        for key, val in obj.items():
            if key in FORBIDDEN_KEYS:
                errors.append(f"forbidden key {key}")
            walk(val, errors)
    elif isinstance(obj, list):
        for val in obj:
            if not isinstance(val, str):
                errors.append("list values must be strings")
            walk(val, errors)
    elif isinstance(obj, str):
        scan(obj, errors)
    elif not isinstance(obj, bool):
        errors.append(f"bad value type {type(obj).__name__}")


def scan(text, errors):
    low = text.lower()
    for word in DENY:
        if word.lower() in low:
            errors.append(f"forbidden text {word}")
    if HEX.search(text):
        errors.append("hex string of 32 bytes")
    if USERINFO.search(text):
        errors.append("url userinfo")


def parse_kv(text):
    cur = None
    out = {None: {}}
    for raw in text.splitlines():
        line = raw.split("#", 1)[0].strip()
        if not line:
            continue
        if line.startswith("[") and line.endswith("]"):
            cur = line[1:-1]
            out.setdefault(cur, {})
            continue
        if "=" not in line:
            continue
        key, val = line.split("=", 1)
        out.setdefault(cur, {})[key.strip()] = val.strip().strip('"')
    return out


def check_pins(text):
    errors = []
    got = parse_kv(text).get(None, {})
    for key, val in PIN.items():
        if got.get(key) != val:
            errors.append(f"build/pins {key} is not the pqhosts.1 pin")
    low = text.lower()
    for banned in ("pqhosts.2", "pqhosts.3", "06b6a3a435cf", "a093697605a6"):
        if banned in low:
            errors.append(f"build/pins selects {banned}")
    return errors


def check_bins(text):
    errors = []
    got = parse_kv(text)
    for name, (version, sha) in HOST_BINS.items():
        sec = got.get(name) or {}
        if sec.get("version") != version or sec.get("sha256") != sha:
            errors.append(f"BINARIES.toml {name} is not the pinned host bin")
    return errors


def self_test(good):
    errors = []

    def expect(doc, needle):
        got = check_doc(doc)
        if not any(needle in item for item in got):
            errors.append(f"self-test missed {needle!r} in {got}")

    if check_doc(good):
        errors.append(f"self-test good doc failed {check_doc(good)}")
    expect({**good, "password": "x"}, "forbidden key")
    expect({**good, "schema": "rpcpassword"}, "forbidden text")
    bad_ufvk = json.loads(json.dumps(good))
    bad_ufvk["secrets"]["ufvk"] = {"source": "ephemeral"}
    expect(bad_ufvk, "secrets must")
    bad_hex = json.loads(json.dumps(good))
    bad_hex["secrets"]["session"] = {"source": "a" * 64}
    expect(bad_hex, "hex string")
    bad_apply = json.loads(json.dumps(good))
    bad_apply["profiles"]["hosted"]["apply"] = True
    expect(bad_apply, "hosted apply")
    bad_start = json.loads(json.dumps(good))
    bad_start["profiles"]["local"]["services"] = ["terp", "server", "watcher", "mail-usher"]
    expect(bad_start, "must not start terp")
    if not check_pins(
        "TERP_IMAGE_REPO=other\nTERP_IMAGE_VERSION=v6.5.0-pqhosts.2-arm64\n"
        "TERP_IMAGE_DIGEST=sha256:06b6a3a435cfacd40453129d396c36a89de875a8192c1e3de988a22ae1eae3fc\n"
    ):
        errors.append("self-test missed bad pin")
    if not check_bins('[zakurad]\nversion = "0"\nsha256 = "aa"\n'):
        errors.append("self-test missed bad bin")
    return errors


def resolved_lines(doc):
    lines = []
    for name, body in doc["profiles"].items():
        flag = "apply" if body["apply"] else "refuse"
        lines.append(f"profile {name} {flag} {' '.join(body['services'])}")
    for name, body in doc["services"].items():
        lines.append(f"{name}  {describe(body)}")
    digest = PIN["TERP_IMAGE_DIGEST"]
    lines.append(
        f"terp image {PIN['TERP_IMAGE_REPO']}:{PIN['TERP_IMAGE_VERSION']} {digest} local-id start no"
    )
    for name, (version, sha) in HOST_BINS.items():
        lines.append(f"{name} file {version} {sha} start no")
    for kind, mounts in MOUNTS.items():
        lines.append(f"mount {kind} {' '.join(mounts)} at /run/secrets/<id> mode 0400")
    return lines


def main():
    raw = STACK.read_text()
    doc = json.loads(raw)
    errors = []
    errors += self_test(doc)
    errors += check_doc(doc)
    raw_errors = []
    scan(raw, raw_errors)
    errors += raw_errors
    errors += check_pins(PINS.read_text())
    errors += check_bins(BINS_FILE.read_text())
    if not MAIL.is_file():
        errors.append("e2e/mail/Dockerfile missing")
    if errors:
        for item in errors:
            print(f"stack-check: {item}", file=sys.stderr)
        return 1
    print("\n".join(resolved_lines(doc)))
    return 0


if __name__ == "__main__":
    sys.exit(main())

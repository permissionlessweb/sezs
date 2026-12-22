#!/usr/bin/env python3
"""Render the docs site specs from in-repo docs/specs at build time.

Numbered SEZS specifications (ZIP-style preambles) are the source of truth.
This script writes the specs index, one page per specification, and the
sidebar entries. Do not edit the generated copies.

Adjacent in-repo notes that are not numbered specifications (proof
benchmarks) are copied from their paths in this repository so a clean clone
still builds. Older note routes absorbed by numbered specifications keep a
short page that links to them.

Guide steps and their captured stills are synced by guides_sync.py (see
`just guides`).
"""
from __future__ import annotations

import json
import re
import shutil
import subprocess
import sys
from pathlib import Path

import yaml

sys.path.insert(0, str(Path(__file__).resolve().parent))
from guides_sync import write_guides  # noqa: E402

SITE = Path(__file__).resolve().parent.parent
REPO = SITE.parent.parent
sys.path.insert(0, str(REPO / "scripts"))
from guide_order import WALKTHROUGH_GROUPS, walkthrough_order_ids  # noqa: E402
SPECS = REPO / "docs" / "specs"
PAGES = SITE / "src" / "pages"
GENERATED_DIR = SITE / "src" / "generated"
SPECS_OUT = PAGES / "specs"
GUIDES = REPO / "docs" / "guides"
NARRATION = GUIDES / "narration"
SHOTS = GUIDES / "shots"
RENDERS = GUIDES / "renders"
TRAILS = REPO / "trails" / "guides"
WALKTHROUGH_OUT = PAGES / "guides" / "walkthroughs"
MEDIA_OUT = SITE / "public" / "guides" / "media"
MEDIA_URL = "/alpha/sezs/docs/guides/media"
STEPS_OUT = GENERATED_DIR / "walkthrough-steps"

# ZecHub's community wiki is independent of Speak-Ez. Each entry is
# (title, path, one-line reason). Paths are checked against zechub.wiki; keep
# the list short and specific instead of linking the wiki home page everywhere.
ZECHUB_BASE = "https://zechub.wiki"
ZECHUB: dict[str, list[tuple[str, str, str]]] = {
    "onramp-zec": [
        ("Buying ZEC", "/using-zcash/buying-zec", "the ways to obtain ZEC and what each one exposes"),
        ("Custodial exchanges", "/using-zcash/custodial-exchanges", "what an exchange account can see"),
        ("Non-custodial exchanges", "/using-zcash/non-custodial-exchanges", "swap routes that never hold your funds"),
    ],
    "onramp-zec-coinbase": [
        ("Buying ZEC", "/using-zcash/buying-zec", "the exchange route and its trade-offs"),
        ("Custodial exchanges", "/using-zcash/custodial-exchanges", "identity, account, and withdrawal basics"),
    ],
    "onramp-zec-gemini": [
        ("Buying ZEC", "/using-zcash/buying-zec", "the exchange route and its trade-offs"),
        ("Custodial exchanges", "/using-zcash/custodial-exchanges", "identity, account, and withdrawal basics"),
    ],
    "onramp-zec-peer": [
        ("Buying ZEC", "/using-zcash/buying-zec", "peer and exchange routes side by side"),
        ("Non-custodial exchanges", "/using-zcash/non-custodial-exchanges", "swap without handing custody to a platform"),
    ],
    "registration-and-purchase": [
        ("Payment request URIs", "/using-zcash/payment-request-uris", "how a ZIP-321 request carries amount and memo"),
        ("Transactions", "/using-zcash/transactions", "what a shielded payment reveals and to whom"),
        ("Memos", "/using-zcash/memos", "the encrypted field a ticket payment uses"),
    ],
    "ticket-transfer": [
        ("Transactions", "/using-zcash/transactions", "fees, confirmations, and what the sender sees"),
        ("Memos", "/using-zcash/memos", "the encrypted field carried with the transfer"),
        ("Unified addresses", "/using-zcash/unified-addresses", "one address that spans transparent and shielded pools"),
    ],
    "usher-check-in": [
        ("Transactions", "/using-zcash/transactions", "what an on-chain admit does and does not reveal"),
        ("Memos", "/using-zcash/memos", "how the ticket payload travels without being public"),
        ("Who can see your Zcash payment?", "/start-here/who-can-see-your-zcash-payment", "the privacy boundary at the door"),
    ],
    "usher-zirc-chat": [
        ("Secure messengers", "/privacy-tools/secure-messengers", "sealed channels and their trust models"),
        ("Memos", "/using-zcash/memos", "encrypted fields and who can read them"),
        ("Who can see your Zcash payment?", "/start-here/who-can-see-your-zcash-payment", "what the chain exposes around a payment"),
    ],
    "payout-wallet": [
        ("Unified addresses", "/using-zcash/unified-addresses", "choose the pool a payout should land in"),
        ("TEX addresses", "/using-zcash/transparent-exchange-addresses", "when a venue needs a transparent address"),
        ("Transactions", "/using-zcash/transactions", "finality and what the recipient can see"),
    ],
    "cancel-and-refund": [
        ("Recovering funds", "/using-zcash/recovering-funds", "what recovery can and cannot undo"),
        ("Transactions", "/using-zcash/transactions", "refund mechanics and confirmation"),
        ("Memos", "/using-zcash/memos", "keeping the refund reference encrypted"),
    ],
    "admin-multisig-payments": [
        ("FROST", "/zcash-tech/frost", "the threshold-signature protocol behind the admin set"),
        ("FROST threshold custody", "/zcash-tech/frost-threshold-custody", "how a quorum controls funds"),
        ("FROST and viewing keys", "/research/frost-and-viewing-keys-zcash-dash-interop", "interoperability notes for threshold setups"),
    ],
    "email-sign-in": [
        ("Sign in with Zcash", "/zcash-use-cases/sign-in-with-zcash", "identity and sign-in patterns in the Zcash ecosystem"),
        ("Unified addresses", "/using-zcash/unified-addresses", "how one address can stand for a wallet"),
        ("Memos", "/using-zcash/memos", "what travels with a payment when identity is attached"),
    ],
}

PREAMBLE_RE = re.compile(r"^```(?:\w+)?\n(.*?)\n```", re.S)
ABSTRACT_RE = re.compile(r"^## Abstract\s*\n\n(.+?)(?:\n\n|\n## )", re.S)

# Source path is recorded at sync time in stdout only. Do not inject a
# visible "generated" banner into rendered pages.
BANNER = ""

# In-repo notes that are not numbered specifications. Copied so unique
# material (measured gas, gallery showcase, admin UI) still has a page.
# Event and ticketing SPEC.md files are stubs pointing at ZIP specs and
# are not copied.
NOTES: list[tuple[str, Path, str, str, str]] = [
    (
        "specs/event/benchmark.mdx",
        REPO / "contracts/cw-event-manifold/docs/BENCHMARK.md",
        "contracts/cw-event-manifold/docs/BENCHMARK.md",
        "Proof benchmarks",
        "Measured gas and prove times on a private development chain.",
    ),
    (
        "specs/gallery/index.mdx",
        REPO / "apps/sezs/src/gallery/docs/SPEC.md",
        "apps/sezs/src/gallery/docs/SPEC.md",
        "Digital gallery",
        "Showcase and collection viewer; planned escrow is marked as such.",
    ),
    (
        "specs/admin/index.mdx",
        REPO / "apps/sezs/src/frost/docs/SPEC.md",
        "apps/sezs/src/frost/docs/SPEC.md",
        "Admin capabilities",
        "cw420 usher hierarchy and the FROST admin UI.",
    ),
]

# Old hand-written / copied routes replaced by numbered specifications.
ABSORBED: list[tuple[str, str, list[str]]] = [
    (
        "specs/event/index.mdx",
        "Event contract",
        ["sezs-0003-session-coordinator", "sezs-0004-metadata-nip52"],
    ),
    (
        "specs/ticketing/index.mdx",
        "Ticketing",
        ["sezs-0001-ticketing-circuit", "sezs-0010-ticketing-process"],
    ),
    (
        "specs/gallery/index.mdx",
        "Digital gallery",
        ["sezs-0006-virtual-gallery", "sezs-0007-private-auction"],
    ),
    (
        "specs/admin/index.mdx",
        "Admin capabilities",
        ["sezs-0003-session-coordinator", "sezs-0022-frost-payroll"],
    ),
]


def mdx_escape_braces(text: str) -> str:
    """Escape curly braces outside fenced code so MDX does not treat them as JSX."""
    out: list[str] = []
    in_fence = False
    open_esc = "{" + "'" + "{" + "'}"
    close_esc = "{" + "'" + "}" + "'}"
    for line in text.splitlines(True):
        if line.lstrip().startswith("```"):
            in_fence = not in_fence
            out.append(line)
            continue
        if in_fence:
            out.append(line)
            continue
        escaped = []
        for ch in line:
            if ch == "{":
                escaped.append(open_esc)
            elif ch == "}":
                escaped.append(close_esc)
            else:
                escaped.append(ch)
        out.append("".join(escaped))
    return "".join(out)


def mdx_safe(text: str) -> str:
    text = re.sub(r"<!--.*?-->", "", text, flags=re.S)
    text = re.sub(r"<(https?://[^>\s]+)>", r"[\1](\1)", text)
    text = re.sub(r"^> \[!(\w+)\]\s*$", r"> **\1**", text, flags=re.M)
    text = rewrite_spec_links(text)
    return mdx_escape_braces(text)


SOURCE_TREE = "https://github.com/permissionlessweb/sezs/blob/main/docs/specs/"


def rewrite_spec_links(text: str) -> str:
    def repl(m: re.Match[str]) -> str:
        label, target = m.group(1), m.group(2)
        name = Path(target).name
        if re.fullmatch(r"sezs-\d{4}(?:-[a-z0-9-]+)?\.md", name):
            return f"[{label}](/specs/{name[:-3]})"
        return m.group(0)

    def to_source(m: re.Match[str]) -> str:
        label, target = m.group(1), m.group(2)
        if re.match(r"^(?:[a-z]+:|/|#)", target) or target.startswith("sezs-"):
            return m.group(0)
        clean = target[2:] if target.startswith("./") else target
        return f"[{label}]({SOURCE_TREE}{clean})"

    text = re.sub(r"\[([^\]]+)\]\(([^)]+\.md)\)", repl, text)
    # Other relative links (README.md, quint models, diagrams) point at the source tree.
    return re.sub(r"\[([^\]]+)\]\(((?:\./)?(?:README\.md|quint/[^)]+|diagrams/[^)]+))\)", to_source, text)


def parse_preamble(text: str) -> dict[str, str]:
    m = PREAMBLE_RE.match(text.lstrip())
    if not m:
        raise SystemExit("sync-from-source: missing ZIP preamble fence")
    headers: dict[str, str] = {}
    for line in m.group(1).splitlines():
        if ":" not in line:
            continue
        key, value = line.split(":", 1)
        headers[key.strip()] = value.strip()
    for req in ("ZIP", "Title", "Status", "Category", "Created"):
        if req not in headers:
            raise SystemExit(f"sync-from-source: preamble missing {req}")
    return headers


def first_sentence(text: str) -> str:
    m = ABSTRACT_RE.search(text)
    if not m:
        return ""
    para = re.sub(r"\s+", " ", m.group(1).strip())
    cut = re.split(r"(?<=[.!?])\s", para, maxsplit=1)[0]
    return cut.strip()


def frontmatter(title: str, description: str) -> str:
    # JSON strings are valid YAML scalars: a title or description containing a
    # colon must not be parsed as a mapping key (Vocs reads this as YAML).
    return "---\n" + f"title: {json.dumps(title)}\n" + f"description: {json.dumps(description)}\n" + "---\n\n"


def splice_banner(text: str, src_label: str) -> str:
    # Kept as a hook for callers; rendered pages must not show a generated tag.
    return text


def load_specs() -> list[dict]:
    files = sorted(SPECS.glob("sezs-*.md"))
    if not files:
        raise SystemExit(f"sync-from-source: no sezs-*.md in {SPECS}")
    specs = []
    for path in files:
        text = path.read_text()
        headers = parse_preamble(text)
        specs.append(
            {
                "path": path,
                "stem": path.stem,
                "zip": headers["ZIP"],
                "title": headers["Title"],
                "status": headers["Status"],
                "category": headers["Category"],
                "created": headers["Created"],
                "abstract": first_sentence(text),
                "text": text,
                "src": f"docs/specs/{path.name}",
            }
        )
    specs.sort(key=lambda s: s["zip"])
    return specs


def write_spec_pages(specs: list[dict]) -> None:
    for s in specs:
        body = frontmatter(
            f"{s['zip']} · {s['title']}",
            s["abstract"] or f"{s['zip']} — {s['title']}",
        )
        # Pages are derived at build time; do not display a generated tag.
        body += mdx_safe(s["text"])
        if not body.endswith("\n"):
            body += "\n"
        out = SPECS_OUT / f"{s['stem']}.mdx"
        out.write_text(body)
        print(f"synced {out.relative_to(SITE)} <- {s['src']}")


def write_index(specs: list[dict]) -> None:
    cards = []
    rows = []
    for s in specs:
        href = f"/specs/{s['stem']}"
        desc = s["abstract"] or f"{s['status']} · {s['category']}"
        desc_attr = desc.replace('"', "'")
        cards.append(
            f'  <Card title="{s["zip"]} · {s["title"]}" description="{desc_attr}" to="{href}" />'
        )
        rows.append(
            f"| [{s['zip']}]({href}) | {s['title']} | {s['status']} | {s['category']} |"
        )
    note_cards = [
        '  <Card title="Proof benchmarks" description="Measured gas and prove times on a private development chain." to="/specs/event/benchmark" />',
    ]
    text = (
        frontmatter(
            "Specifications",
            "Numbered SEZS specifications rendered from docs/specs at build time.",
        )
        + "import { Card, Cards } from 'vocs'\n\n"
        + "# Specifications\n\n"
        + "These pages are rendered from the numbered files in `docs/specs/` when "
        + "the site is built. Edit those files, then rebuild. They follow the "
        + "ZIP-0000 document shape. They are SEZS specifications, not Zcash "
        + "Improvement Proposals.\n\n"
        + "<Cards>\n"
        + "\n".join(cards)
        + "\n</Cards>\n\n"
        + "| ID | Title | Status | Category |\n"
        + "| --- | --- | --- | --- |\n"
        + "\n".join(rows)
        + "\n\n"
        + "Formal models live in `docs/specs/quint/`.\n\n"
        + "## Adjacent notes\n\n"
        + "`LINEUP-LANES.md` in `docs/specs/` is not a protocol specification. "
        + "The page below is still copied from an in-repo note that has not been "
        + "numbered yet.\n\n"
        + "<Cards>\n"
        + "\n".join(note_cards)
        + "\n</Cards>\n"
    )
    out = SPECS_OUT / "index.mdx"
    out.write_text(text)
    print(f"wrote {out.relative_to(SITE)}")


def write_notes() -> None:
    for dest_rel, src, label, title, description in NOTES:
        if not src.is_file():
            raise SystemExit(f"sync-from-source: missing note {src}")
        out = PAGES / dest_rel
        out.parent.mkdir(parents=True, exist_ok=True)
        body = frontmatter(title, description) + mdx_safe(src.read_text())
        out.write_text(splice_banner(body, label))
        print(f"synced {out.relative_to(SITE)} <- {label}")


def write_absorbed(specs: list[dict]) -> None:
    by_stem = {s["stem"]: s for s in specs}
    for dest_rel, title, stems in ABSORBED:
        links = []
        for stem in stems:
            s = by_stem[stem]
            links.append(f"- [{s['zip']} · {s['title']}](/specs/{s['stem']})")
        body = (
            frontmatter(title, f"See the numbered specifications for {title.lower()}.")
            + f"# {title}\n\n"
            + "This topic is covered by the numbered specifications:\n\n"
            + "\n".join(links)
            + "\n"
        )
        out = PAGES / dest_rel
        out.parent.mkdir(parents=True, exist_ok=True)
        note_dests = {n[0] for n in NOTES}
        if dest_rel in note_dests and out.is_file():
            extra = (
                "\nThis page is also covered by the numbered specifications:\n\n"
                + "\n".join(links)
                + "\n"
            )
            if extra.strip() not in out.read_text():
                out.write_text(out.read_text() + extra)
            print(f"linked absorbed specs on {out.relative_to(SITE)}")
            continue
        out.write_text(body)
        print(f"wrote absorbed stub {out.relative_to(SITE)}")


def load_guides() -> list[dict]:
    by_id: dict[str, dict] = {}
    for path in NARRATION.glob("*.yaml"):
        if path.name == "ste-lexicon.yaml":
            continue
        guide = yaml.safe_load(path.read_text()) or {}
        if not guide.get("steps"):
            continue
        guide["_path"] = path
        by_id[str(guide.get("id") or path.stem)] = guide
    order = walkthrough_order_ids()
    if set(by_id) != set(order):
        missing = ", ".join(sorted(set(order) - set(by_id))) or "none"
        extra = ", ".join(sorted(set(by_id) - set(order))) or "none"
        raise SystemExit(f"sync-from-source: guide order does not match narration (missing: {missing}; extra: {extra})")
    return [by_id[gid] for gid in order]


def probe_video(path: Path) -> tuple[int, int]:
    """Pixel size of the first video stream. (0, 0) when ffprobe cannot read it."""
    proc = subprocess.run(
        [
            "ffprobe",
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=p=0",
            str(path),
        ],
        capture_output=True,
        text=True,
        check=False,
    )
    parts = proc.stdout.strip().split(",") if proc.returncode == 0 else []
    if len(parts) < 2:
        return (0, 0)
    try:
        return (int(parts[0]), int(parts[1]))
    except ValueError:
        return (0, 0)


def extract_poster(video: Path, dest: Path) -> bool:
    """Write the first decoded frame so the poster and the film share one ratio."""
    proc = subprocess.run(
        ["ffmpeg", "-y", "-i", str(video), "-frames:v", "1", str(dest)],
        capture_output=True,
        text=True,
        check=False,
    )
    return proc.returncode == 0 and dest.is_file() and dest.stat().st_size > 0


def stage_media(guide: dict) -> dict:
    """Copy this guide's rendered media into the site's public tree.

    Only files that exist are staged. A guide with no render still gets a
    page: the transcript is the durable artifact, and the page says what is
    not filmed yet instead of linking a dead file.
    """
    gid = guide["id"]
    out = MEDIA_OUT / gid
    out.mkdir(parents=True, exist_ok=True)
    media = {"video": None, "poster": None, "width": 0, "height": 0, "trail": None, "stills": {}}

    render = RENDERS / f"{gid}.mp4"
    if render.is_file() and render.stat().st_size > 0:
        staged = out / f"{gid}.mp4"
        shutil.copyfile(render, staged)
        media["video"] = f"{MEDIA_URL}/{gid}/{gid}.mp4"
        media["width"], media["height"] = probe_video(staged)
        poster = out / f"{gid}-poster.png"
        if extract_poster(staged, poster):
            media["poster"] = f"{MEDIA_URL}/{gid}/{gid}-poster.png"

    trail = TRAILS / gid / "trail.yaml"
    if trail.is_file():
        shutil.copyfile(trail, out / "trail.yaml")
        media["trail"] = f"{MEDIA_URL}/{gid}/trail.yaml"

    for step in guide.get("steps") or []:
        shots = []
        for slot in step.get("video_slots") or []:
            if slot.get("type") != "still-screenshot" or slot.get("source_app") != "sezs-web":
                continue
            rel = slot.get("path") or ""
            src = REPO / rel
            if not src.is_file():
                continue
            dest = out / src.name
            shutil.copyfile(src, dest)
            shots.append(
                {
                    "src": f"{MEDIA_URL}/{gid}/{src.name}",
                    "alt": f"{gid} · {step['id']}",
                    "label": still_label(src.name),
                }
            )
        if shots:
            media["stills"][step["id"]] = shots
    return media


def still_label(name: str) -> str:
    """Viewport label for the two captures of the same step."""
    lower = name.lower()
    if "mobile" in lower:
        return "Mobile"
    if "desktop" in lower:
        return "Desktop"
    return ""


def collect_steps(guide: dict, media: dict) -> list[dict]:
    """The carousel payload: one slide per spoken step, with its stills."""
    steps = []
    for step in guide.get("steps") or []:
        if step.get("role") == "intro":
            continue
        title = re.sub(r"\s+", " ", str(step.get("narration_ste") or "")).strip()
        if not title:
            continue
        action = re.sub(
            r"\s+", " ", str(step.get("on_screen_action") or "")
        ).strip()
        steps.append(
            {
                "id": str(step.get("id") or len(steps)),
                "title": title,
                "action": action,
                "images": media["stills"].get(step["id"], []),
            }
        )
    return steps


def write_steps_module(gid: str, steps: list[dict]) -> None:
    """Write the typed props module the generated MDX imports.

    The page passes these as plain data to a client component. Keeping the
    module separate avoids inline JSON in JSX and keeps the static HTML
    generated from the same values the carousel hydrates.
    """
    STEPS_OUT.mkdir(parents=True, exist_ok=True)
    out = STEPS_OUT / f"{gid}.ts"
    body = (
        "// Generated by scripts/sync-from-source.py. Do not edit.\n"
        "import type { GuideStep } from '../../pages/_components/guide-types'\n\n"
        f"export const steps: GuideStep[] = {json.dumps(steps, indent=2, ensure_ascii=False)}\n"
    )
    out.write_text(body)
    print(f"wrote {out.relative_to(SITE)}")


def zechub_reading(gid: str) -> str:
    """Visible further-reading block, scoped to this flow's Zcash surface."""
    links = ZECHUB.get(gid)
    if not links:
        return ""
    body = "\n## Further reading (ZecHub Wiki)\n\n"
    body += (
        "The [ZecHub Wiki](https://zechub.wiki) is an independent community wiki; "
        "it goes deeper on the Zcash side of this flow.\n\n"
    )
    for title, path, blurb in links:
        body += f"- [{title}]({ZECHUB_BASE}{path}) — {blurb}.\n"
    return body + "\n"


def write_walkthrough_pages(guides: list[dict]) -> list[tuple[str, str]]:
    WALKTHROUGH_OUT.mkdir(parents=True, exist_ok=True)
    MEDIA_OUT.mkdir(parents=True, exist_ok=True)
    entries: list[tuple[str, str]] = []
    cards = []
    for guide in guides:
        gid = guide["id"]
        title = str(guide.get("title") or gid)
        media = stage_media(guide)
        steps = collect_steps(guide, media)
        write_steps_module(gid, steps)
        audience = str(guide.get("audience") or "").strip()
        intro = next((s for s in guide.get("steps") or [] if s.get("role") == "intro"), None)
        intro_text = re.sub(r"\s+", " ", str(intro.get("narration_ste") if intro else "")).strip()
        body = frontmatter(title, intro_text or f"Walkthrough for {title}.")
        body += "import { GuideSteps } from '../../_components/GuideSteps.client'\n"
        body += f"import {{ steps }} from '../../../generated/walkthrough-steps/{gid}'\n\n"
        body += f"# {title}\n\n"
        if audience:
            body += f"**Who this is for:** {mdx_safe(audience)}\n\n"
        if intro_text:
            body += f"{mdx_safe(intro_text)}\n\n"
        if media["video"]:
            poster = media.get("poster")
            width = int(media.get("width") or 0)
            height = int(media.get("height") or 0)
            extra = ""
            if width and height:
                orientation = "portrait" if height > width else "landscape"
                extra = f' width="{width}" height="{height}" data-orientation="{orientation}"'
            poster_attr = f' poster="{poster}"' if poster else ""
            body += (
                '<div className="sezs-guide-media">\n'
                f'<video controls playsInline preload="metadata" src="{media["video"]}"{poster_attr}{extra}></video>\n'
                "</div>\n\n"
            )
        else:
            body += (
                "> **Note.** The designed video for this walkthrough is not rendered yet. "
                "The steps and captured stills below are the source of truth.\n\n"
            )
        body += "## Steps\n\n"
        body += "<GuideSteps steps={steps} />\n\n" if steps else "_No spoken steps yet._\n\n"
        body += zechub_reading(gid)
        # Kept in the generated source for maintainers, hidden from the page:
        # the trail is a replay recipe, not reader-facing documentation.
        body += "\n{/* Reproduce this walkthrough (source only, hidden in the page):\n\n"
        if media["trail"]:
            body += f"[Download the trail ({gid}.yaml)]({media['trail']}) and replay it with `just guide-trail --guide {gid}`. "
        else:
            body += f"This guide does not have a trail yet; `just guide-trail --guide {gid}` will report that. "
        body += "A trail is a deterministic recipe: the same clicks, in order, against the real app. "
        body += "Steps the machine could not run are recorded as explicit skips, never faked.\n\n"
        body += f"Source: `docs/guides/narration/{gid}.yaml`.\n*/}}\n"
        out = WALKTHROUGH_OUT / f"{gid}.mdx"
        out.write_text(body)
        entries.append((gid, title))
        cards.append(f'  <Card title="{title.replace(chr(34), chr(39))}" description="{(intro_text or "Walkthrough").replace(chr(34), chr(39))}" to="/guides/walkthroughs/{gid}" />')
        print(f"wrote {out.relative_to(SITE)}")

    install_card = (
        '  <Card title="Install a wallet" '
        'description="Wallet setup is a written guide, not one of the filmed pages below." '
        'to="/guides/general/installing-a-wallet" />'
    )
    index = (
        frontmatter("Walkthroughs", "Step-by-step walkthroughs with screenshots, videos, and further reading.")
        + "import { Card, Cards } from 'vocs'\n\n"
        + "# Walkthroughs\n\n"
        + "Wallet setup is in [Install a wallet](/guides/general/installing-a-wallet).\n\n"
        + "Each page below is generated from the guide narration, in the order a reader meets the product. "
        + "Steps with captured screenshots run as a step-by-step carousel; a designed video is shown where "
        + "one is rendered, and the page says so where it is not. Each flow links to the ZecHub Wiki for "
        + "the Zcash background.\n\n"
        + "<Cards>\n" + "\n".join([install_card, *cards]) + "\n</Cards>\n"
    )
    (WALKTHROUGH_OUT / "index.mdx").write_text(index)
    print(f"wrote {(WALKTHROUGH_OUT / 'index.mdx').relative_to(SITE)}")
    prune_stale_walkthroughs({gid for gid, _title in entries})
    return entries


def prune_stale_walkthroughs(ids: set[str]) -> None:
    """Drop a page whose narration file is gone, so a removed guide cannot linger."""
    if WALKTHROUGH_OUT.is_dir():
        for path in WALKTHROUGH_OUT.glob("*.mdx"):
            if path.stem != "index" and path.stem not in ids:
                path.unlink()
                print(f"removed stale {path.relative_to(SITE)}")
    if STEPS_OUT.is_dir():
        for path in STEPS_OUT.glob("*.ts"):
            if path.stem not in ids:
                path.unlink()
                print(f"removed stale {path.relative_to(SITE)}")


def write_walkthrough_sidebar(entries: list[tuple[str, str]]) -> None:
    GENERATED_DIR.mkdir(parents=True, exist_ok=True)
    titles = {gid: title.replace('"', "'") for gid, title in entries}

    def item(gid: str, children: list[str]) -> str:
        link = f"/guides/walkthroughs/{gid}"
        head = f'{{ text: "{titles[gid]}", link: "{link}"'
        if not children:
            return head + " }"
        nested = ", ".join(item(child, []) for child in children)
        return head + f", items: [{nested}] }}"

    items = ['    { text: "All walkthroughs", link: "/guides/walkthroughs" }']
    for label, group in WALKTHROUGH_GROUPS:
        rows = [f"        {item(gid, children)}" for gid, children in group]
        items.append(
            "    {\n"
            f'      text: "{label}",\n'
            "      collapsed: false,\n"
            "      items: [\n"
            + ",\n".join(rows)
            + ",\n      ],\n"
            "    }"
        )
    text = (
        "// Generated by scripts/sync-from-source.py. Do not edit.\n"
        "export const walkthroughSidebarItems = [\n"
        + ",\n".join(items)
        + ",\n]\n"
    )
    (GENERATED_DIR / "walkthrough-sidebar.ts").write_text(text)
    print(f"wrote {(GENERATED_DIR / 'walkthrough-sidebar.ts').relative_to(SITE)}")


def write_sidebar(specs: list[dict]) -> None:
    GENERATED_DIR.mkdir(parents=True, exist_ok=True)
    items = ['    { text: "Index", link: "/specs" }']
    for s in specs:
        items.append(
            f'    {{ text: "{s["zip"]} · {s["title"]}", link: "/specs/{s["stem"]}" }}'
        )
    items.append('    { text: "Proof benchmarks", link: "/specs/event/benchmark" }')
    text = (
        "// Generated by scripts/sync-from-source.py. Do not edit.\n"
        "export const specSidebarItems = [\n"
        + ",\n".join(items)
        + ",\n]\n"
    )
    out = GENERATED_DIR / "spec-sidebar.ts"
    out.write_text(text)
    print(f"wrote {out.relative_to(SITE)}")


def prune_stale_generated(specs: list[dict]) -> None:
    keep = {f"{s['stem']}.mdx" for s in specs} | {"index.mdx"}
    if SPECS_OUT.is_dir():
        for p in SPECS_OUT.glob("sezs-*.mdx"):
            if p.name not in keep:
                p.unlink()
                print(f"removed stale {p.relative_to(SITE)}")


def main() -> None:
    if not SPECS.is_dir():
        raise SystemExit(f"sync-from-source: missing {SPECS}")
    SPECS_OUT.mkdir(parents=True, exist_ok=True)
    specs = load_specs()
    prune_stale_generated(specs)
    write_spec_pages(specs)
    write_index(specs)
    write_notes()
    write_absorbed(specs)
    write_sidebar(specs)
    guides = load_guides()
    entries = write_walkthrough_pages(guides)
    write_walkthrough_sidebar(entries)
    write_guides()
    print(f"sync-from-source: {len(specs)} specifications, {len(guides)} walkthroughs")


if __name__ == "__main__":
    main()

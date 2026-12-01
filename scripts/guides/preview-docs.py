#!/usr/bin/env python3
"""Serve the built docs at the same path the bucket/nginx serves.

    scripts/guides/preview-docs.py [--port 3054]

Vocs builds assets with `/alpha/sezs/docs/...` URLs, while the output tree is
root-relative. A plain `http.server` therefore 404s every asset. This strips
that prefix, so the preview matches production.
"""
from __future__ import annotations

import argparse
import http.server
import os
import socketserver
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2] / "websites/sezs-docs/out"
PREFIX = "/alpha/sezs/docs"


class Handler(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, directory=str(ROOT), **kwargs)

    def do_GET(self):
        if self.path.startswith(PREFIX):
            self.path = self.path[len(PREFIX) :] or "/"
        if self.path.endswith("/"):
            self.path += "index.html"
        return super().do_GET()

    def log_message(self, *args):
        pass


class Server(socketserver.TCPServer):
    allow_reuse_address = True


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--port", type=int, default=int(os.environ.get("SEZS_DOCS_PORT", "3054")))
    ap.add_argument("--host", default="127.0.0.1")
    args = ap.parse_args()
    if not (ROOT / "index.html").is_file():
        raise SystemExit(f"preview-docs: no build at {ROOT}; run `just docs`")
    with Server((args.host, args.port), Handler) as httpd:
        print(f"docs preview: http://{args.host}:{args.port}{PREFIX}/")
        httpd.serve_forever()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

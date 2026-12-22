#!/usr/bin/env python3
"""Serve a fake GitHub release for ytm update tests.

Serves GET /repos/heditwo/ytm/releases/latest (and .../tags/<tag>) as GitHub-shaped
JSON, plus the release files. The download URLs in the JSON point back at this
server using the Host header of the request, so the same server works from the
host (127.0.0.1) and from the VM (10.0.2.2).

Usage:
  fake-release.py --dir DIR --version 0.2.0 [--port 18080] [--log FILE]
                  [--host 0.0.0.0] [--sums FILE]

Files in DIR are the release assets. SHA256SUMS is served from --sums if given,
else from DIR/SHA256SUMS if present, else generated from the files in DIR
("<hex>  <name>" lines, like sha256sum output).
"""
import argparse
import datetime
import hashlib
import json
import os
import re
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit

LOCK = threading.Lock()


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def iso(dt):
    return dt.strftime("%Y-%m-%dT%H:%M:%SZ")


def make_handler(cfg):
    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"
        server_version = "fake-release/1.0"

        def log_message(self, fmt, *args):
            pass

        def log(self, status, size=0, note=""):
            line = f"{datetime.datetime.now().isoformat(timespec='seconds')} {self.client_address[0]} {self.command} {self.path} -> {status} {size} ua={self.headers.get('User-Agent', '')!r} {note}".rstrip()
            with LOCK:
                if cfg.log:
                    with open(cfg.log, "a", encoding="utf-8") as f:
                        f.write(line + "\n")
                print(line, flush=True)

        def base_url(self):
            host = self.headers.get("Host") or f"10.0.2.2:{cfg.port}"
            return f"http://{host}"

        def asset_names(self):
            names = sorted(p.name for p in cfg.dir.iterdir() if p.is_file() and p.name != "SHA256SUMS")
            if cfg.sums is not None or (cfg.dir / "SHA256SUMS").is_file():
                names.append("SHA256SUMS")
            return names

        def sums_bytes(self):
            if cfg.sums is not None:
                return Path(cfg.sums).read_bytes()
            existing = cfg.dir / "SHA256SUMS"
            if existing.is_file():
                return existing.read_bytes()
            lines = []
            for p in sorted(cfg.dir.iterdir()):
                if p.is_file() and p.name != "SHA256SUMS":
                    lines.append(f"{sha256_file(p)}  {p.name}\n")
            return "".join(lines).encode()

        def release_json(self):
            base = self.base_url()
            tag = cfg.version if cfg.version.startswith("v") else "v" + cfg.version
            now = datetime.datetime.now(datetime.timezone.utc)
            assets = []
            for i, name in enumerate(self.asset_names(), 1):
                size = len(self.sums_bytes()) if name == "SHA256SUMS" else (cfg.dir / name).stat().st_size
                url = f"{base}/repos/heditwo/ytm/releases/download/{tag}/{name}"
                assets.append({
                    "id": 1000 + i,
                    "node_id": f"RA_{name}",
                    "name": name,
                    "label": "",
                    "uploader": {"login": "heditwo", "id": 1, "type": "User"},
                    "content_type": "application/octet-stream",
                    "state": "uploaded",
                    "size": size,
                    "download_count": 0,
                    "created_at": iso(now),
                    "updated_at": iso(now),
                    "url": f"{base}/repos/heditwo/ytm/releases/assets/{1000 + i}",
                    "browser_download_url": url,
                })
            tag_clean = tag.lstrip("v")
            return {
                "id": 4242,
                "node_id": "RE_fake",
                "tag_name": tag,
                "target_commitish": "main",
                "name": f"ytm {tag}",
                "draft": False,
                "prerelease": False,
                "created_at": iso(now),
                "published_at": iso(now),
                "url": f"{base}/repos/heditwo/ytm/releases/4242",
                "html_url": f"{base}/heditwo/ytm/releases/tag/{tag}",
                "assets_url": f"{base}/repos/heditwo/ytm/releases/4242/assets",
                "upload_url": f"{base}/upload",
                "tarball_url": f"{base}/repos/heditwo/ytm/tarball/{tag}",
                "zipball_url": f"{base}/repos/heditwo/ytm/zipball/{tag}",
                "body": f"Fake release v{tag_clean} for ytm update tests.",
                "assets": assets,
            }

        def send_bytes(self, data, content_type, status=200, extra=None):
            self.send_response(status)
            self.send_header("Content-Type", content_type)
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Cache-Control", "no-store")
            self.send_header("Connection", "close")
            for k, v in (extra or {}).items():
                self.send_header(k, v)
            self.end_headers()
            if self.command != "HEAD":
                self.wfile.write(data)

        def send_file(self, path: Path):
            size = path.stat().st_size
            ctype = "application/octet-stream"
            rng = self.headers.get("Range")
            if rng:
                m = re.match(r"bytes=(\d*)-(\d*)$", rng.strip())
                if m:
                    start = int(m.group(1)) if m.group(1) else None
                    end = int(m.group(2)) if m.group(2) else None
                    if start is None and end is not None:
                        start = max(0, size - end)
                        end = size - 1
                    if start is None:
                        start = 0
                    if end is None or end >= size:
                        end = size - 1
                    if 0 <= start <= end < size:
                        length = end - start + 1
                        self.send_response(206)
                        self.send_header("Content-Type", ctype)
                        self.send_header("Content-Length", str(length))
                        self.send_header("Content-Range", f"bytes {start}-{end}/{size}")
                        self.send_header("Accept-Ranges", "bytes")
                        self.send_header("Connection", "close")
                        self.end_headers()
                        if self.command != "HEAD":
                            with path.open("rb") as f:
                                f.seek(start)
                                remaining = length
                                while remaining > 0:
                                    chunk = f.read(min(256 * 1024, remaining))
                                    if not chunk:
                                        break
                                    self.wfile.write(chunk)
                                    remaining -= len(chunk)
                        self.log(206, length, f"range={rng}")
                        return
            self.send_response(200)
            self.send_header("Content-Type", ctype)
            self.send_header("Content-Length", str(size))
            self.send_header("Accept-Ranges", "bytes")
            self.send_header("Connection", "close")
            self.end_headers()
            if self.command != "HEAD":
                with path.open("rb") as f:
                    while True:
                        chunk = f.read(256 * 1024)
                        if not chunk:
                            break
                        self.wfile.write(chunk)
            self.log(200, size)

        def resolve_file(self, name):
            if name == "SHA256SUMS":
                return None
            if not re.fullmatch(r"[A-Za-z0-9._+-]+", name):
                return None
            p = cfg.dir / name
            if p.is_file():
                return p
            return None

        def do_HEAD(self):
            self.do_GET()

        def do_GET(self):
            try:
                self.handle_get()
            except (BrokenPipeError, ConnectionResetError):
                pass

        def handle_get(self):
            path = urlsplit(self.path).path
            tag = cfg.version if cfg.version.startswith("v") else "v" + cfg.version

            if path in ("/health", "/healthz"):
                self.send_bytes(b"ok\n", "text/plain")
                self.log(200, 3)
                return

            api_paths = {
                "/repos/heditwo/ytm/releases/latest",
                "/repos/heditwo/ytm/releases/latest/",
                "/releases/latest",
                "/latest",
                "/",
                f"/repos/heditwo/ytm/releases/tags/{tag}",
                f"/repos/heditwo/ytm/releases/tags/{cfg.version}",
            }
            if path in api_paths:
                data = json.dumps(self.release_json()).encode()
                self.send_bytes(data, "application/json; charset=utf-8")
                self.log(200, len(data))
                return

            if path == "/SHA256SUMS" or path.endswith("/SHA256SUMS") or path.endswith("/SHA256SUMS/"):
                data = self.sums_bytes()
                self.send_bytes(data, "text/plain; charset=utf-8")
                self.log(200, len(data), "sums")
                return

            m = re.search(r"/releases/download/[^/]+/([^/]+)$", path)
            name = m.group(1) if m else None
            if name is None:
                m = re.search(r"/(?:assets|download)/([^/]+)$", path)
                name = m.group(1) if m else Path(path).name
            p = self.resolve_file(name)
            if p is None:
                msg = b"not found\n"
                self.send_bytes(msg, "text/plain", status=404)
                self.log(404, len(msg))
                return
            self.send_file(p)

        def do_POST(self):
            self.send_bytes(b"method not allowed\n", "text/plain", status=405)
            self.log(405, 18)

    return Handler


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--dir", required=True, type=Path, help="folder with release asset files")
    ap.add_argument("--version", required=True, help="release version, with or without leading v")
    ap.add_argument("--port", type=int, default=18080)
    ap.add_argument("--host", default="0.0.0.0")
    ap.add_argument("--log", type=Path, help="append request log to this file")
    ap.add_argument("--sums", type=Path, help="serve this file as SHA256SUMS instead of DIR/SHA256SUMS")
    cfg = ap.parse_args()
    if not cfg.dir.is_dir():
        ap.error(f"{cfg.dir} is not a directory")
    if cfg.log:
        cfg.log.parent.mkdir(parents=True, exist_ok=True)
    server = ThreadingHTTPServer((cfg.host, cfg.port), make_handler(cfg))
    server.daemon_threads = True
    print(f"fake-release: serving {cfg.dir} as {cfg.version} on http://{cfg.host}:{cfg.port}", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()

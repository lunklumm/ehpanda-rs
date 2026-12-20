# -*- coding: utf-8 -*-
"""CLI smoke-test fixture server.

Serves copied Swift HTML fixtures plus a tiny generated gallery so
`ehpanda-cli list / detail / read` can be exercised without contacting
E-Hentai.  Only for local verification; not part of the client.
"""
from __future__ import annotations

import struct
import sys
import zlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parent.parent
FIXTURES = ROOT / "tests" / "fixtures" / "html"


def make_png(width: int = 1, height: int = 1) -> bytes:
    def chunk(tag: bytes, data: bytes) -> bytes:
        crc = zlib.crc32(tag + data) & 0xFFFFFFFF
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)

    row = b"\x00" + bytes([255, 0, 0, 255]) * width
    raw = row * height
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(raw))
        + chunk(b"IEND", b"")
    )


PNG_1X1 = make_png()


def thumbnail_html(count: int = 4) -> bytes:
    anchors = []
    for page in range(1, count + 1):
        anchors.append(
            f'<a href="https://e-hentai.org/s/abc/{page}">'
            f'<div title="Page {page}: p{page}.png" '
            f'style="width:100px;height:145px;background:transparent url(https://img.local/thumb-{page}.png) -0px 0 no-repeat">'
            f"</div></a>"
        )
    return (
        "<html><body><div id='gdt'>"
        + "".join(anchors)
        + "</div></body></html>"
    ).encode("utf-8")


def image_page_html(page: int) -> bytes:
    return (
        f"<html><body><div id='i3'><img src='https://img.local/h/{page}.png'></div></body></html>"
    ).encode("utf-8")


class Handler(BaseHTTPRequestHandler):
    def log_message(self, format, *args):  # noqa: A002
        pass

    def _send(self, status: int, content_type: str, body: bytes) -> None:
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):  # noqa: N802
        split = urlsplit(self.path)
        path = split.path
        if path == "/":
            self._send(200, "text/html; charset=utf-8", (FIXTURES / "FrontPageCompactList.html").read_bytes())
            return
        if path == "/g/2725078/baseline/":
            self._send(200, "text/html; charset=utf-8", (FIXTURES / "GalleryDetail.html").read_bytes())
            return
        if path == "/g/3103480/token/":
            if "p=" in split.query:
                self._send(200, "text/html; charset=utf-8", thumbnail_html(4))
            else:
                self._send(200, "text/html; charset=utf-8", (FIXTURES / "GalleryDetail.html").read_bytes())
            return
        if path.startswith("/s/abc/"):
            try:
                page = int(path.rsplit("/", 1)[1])
            except ValueError:
                self._send(404, "text/html", b"Gallery not found.")
                return
            self._send(200, "text/html; charset=utf-8", image_page_html(page))
            return
        if path.startswith("/h/") and path.endswith(".png"):
            self._send(200, "image/png", PNG_1X1)
            return
        self._send(404, "text/html; charset=utf-8", b"<html><body>Gallery not found.</body></html>")

    def do_POST(self):  # noqa: N802
        length = int(self.headers.get("Content-Length", "0"))
        if length:
            self.rfile.read(length)
        self._send(404, "text/html; charset=utf-8", b"not found")


def main() -> None:
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 8791
    server = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    print(f"smoke server on http://127.0.0.1:{port}", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()

"""Serve the native reader and web preview on separate fixture origins.

The native fixture exercises loading, navigation and media independence. The
preview fixture serves production PWA files and deterministic HTTP API data.
Neither fixture tests Reddit access or playback.
"""
import json
from http.server import BaseHTTPRequestHandler, SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Event, Lock
from time import time

ROOT = Path(__file__).resolve().parents[2]


class Handler(SimpleHTTPRequestHandler):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, directory=str(ROOT / "reader"), **kwargs)

    def do_GET(self):
        path = self.path.split("?")[0]
        if path == "/__runner.html":
            data = b"<!doctype html><html><head><meta charset='utf-8'><style>html,body{margin:0;width:100%;height:100%;overflow:hidden}#reader-fixture{display:block;width:100vw;height:100vh;border:0}</style></head><body><iframe id='reader-fixture' src='/'></iframe></body></html>"
            kind = "text/html"
        elif path in ("/", "/index.html"):
            data = (ROOT / "reader/index.html").read_text().replace(
                '<script defer src="app.js">',
                '<script src="/__fixture.js"></script><script defer src="app.js">',
            ).encode()
            kind = "text/html"
        elif path == "/__fixture.js":
            data = Path(__file__).with_name("fixture.js").read_bytes()
            kind = "application/javascript"
        elif path.endswith("/thumb.png"):
            data = (ROOT / "reader/hrungnir.png").read_bytes()
            kind = "image/png"
        else:
            return super().do_GET()
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.end_headers()
        self.wfile.write(data)


# The production browser preview uses its own loopback origin with reader/pwa
# mounted at /. Keep this route table separate from the native reader fixture.
PWA_ROOT = ROOT / "reader" / "pwa"
SHELL_ROUTES = {
    "/": ("index.html", "text/html; charset=utf-8"),
    "/app.js": ("app.js", "text/javascript; charset=utf-8"),
}
WORKER_URL = "/sw.js"
PROBE_PAGE = "/__reader_ux_preview_setup"
MEDIA_URL = "/media/reader-ux-probe.png"
# Synthetic credentials used only by the isolated loopback fixture.
PREVIEW_TOKEN = "a3" * 32
PREVIEW_SESSION = "b7" * 32
POST_TITLE = "Reader UX saved post alpha"
SECOND_TITLE = "Reader UX saved post beta"


def preview_items():
    captured_at = int(time())
    return [
        {
            "id": post_id, "kind": "post", "collection": "Reader UX",
            "keep_forever": True, "saved_at": captured_at, "cached_comments": 0,
            "thread": {
                "id": post_id, "subreddit": "readerux", "title": title, "body": body,
                "captured_at": captured_at, "comments": [], "missing": [],
                "comment_count": 0, "media_urls": [],
            },
        }
        for post_id, title, body in (
            ("t3_uxalpha", POST_TITLE, "Reader UX fixture body: alpha discussion"),
            ("t3_uxbeta", SECOND_TITLE, "Reader UX fixture body: beta discussion"),
        )
    ]


class PreviewServer(ThreadingHTTPServer):
    def __init__(self):
        super().__init__(("127.0.0.1", 0), PreviewHandler)
        self.session_redeemed = False
        self.fail_shell = Event()
        self.session_lock = Lock()
        self.online_requests = set()
        self.items = preview_items()

    def verify_online_requests(self):
        expected = {"POST /api/session", "GET /api/library", f"GET {MEDIA_URL}"}
        with self.session_lock:
            missing = expected - self.online_requests
        if missing:
            raise AssertionError(f"preview fixture did not serve: {', '.join(sorted(missing))}")


class PreviewHandler(BaseHTTPRequestHandler):
    """Fixture the preview HTTP boundary, never its app, worker or storage."""

    def reply(self, body=b"", kind="text/plain", status=200):
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("Referrer-Policy", "no-referrer")
        self.send_header("Cross-Origin-Resource-Policy", "same-origin")
        self.send_header("Content-Security-Policy", "default-src 'none'; script-src 'self'; "
                         "connect-src 'self'; worker-src 'self'; img-src 'self'; "
                         "base-uri 'none'; frame-ancestors 'none'; form-action 'none'")
        self.end_headers()
        self.wfile.write(body)

    def reply_json(self, value):
        self.reply(json.dumps(value).encode(), "application/json")

    def do_GET(self):
        if self.path == "/" and self.server.fail_shell.is_set():
            body = b"<!doctype html><title>Preview temporarily unavailable</title>" + b" " * 512
            return self.reply(body, "text/html; charset=utf-8", 503)
        if self.path == "/api/library":
            with self.server.session_lock:
                authorized = (
                    self.server.session_redeemed
                    and self.headers.get("Authorization") == f"Bearer {PREVIEW_SESSION}"
                )
                if authorized:
                    self.server.online_requests.add("GET /api/library")
            if not authorized:
                return self.reply(status=401)
            return self.reply_json(self.server.items)
        if self.path == PROBE_PAGE:
            return self.reply(b"<!doctype html><title>Reader UX CacheStorage setup</title>", "text/html")
        if self.path == MEDIA_URL:
            image = (ROOT / "reader" / "hrungnir.png").read_bytes()
            with self.server.session_lock:
                self.server.online_requests.add(f"GET {MEDIA_URL}")
            return self.reply(image, "image/png")
        route = SHELL_ROUTES.get(self.path)
        if self.path == WORKER_URL:
            route = ("sw.js", "text/javascript; charset=utf-8")
        if route:
            file, kind = route
            path = PWA_ROOT / file
            if path.is_file():
                return self.reply(path.read_bytes(), kind)
        return self.reply(status=404)

    def do_POST(self):
        if self.path != "/api/session":
            return self.reply(status=404)
        if self.headers.get("Origin") != f"http://127.0.0.1:{self.server.server_port}":
            return self.reply(status=403)
        if self.headers.get_content_type() != "application/json":
            return self.reply(status=400)
        try:
            length = int(self.headers["Content-Length"])
            if not 0 < length <= 1024:
                return self.reply(status=400)
            value = json.loads(self.rfile.read(length))
        except (TypeError, ValueError):
            return self.reply(status=400)
        with self.server.session_lock:
            accepted = value == {"token": PREVIEW_TOKEN} and not self.server.session_redeemed
            if accepted:
                self.server.session_redeemed = True
                self.server.online_requests.add("POST /api/session")
        if not accepted:
            return self.reply(status=401)
        return self.reply_json({"session": PREVIEW_SESSION})


if __name__ == "__main__":
    ThreadingHTTPServer(("0.0.0.0", 18763), Handler).serve_forever()

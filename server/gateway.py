"""Owner-only Tailnet gateway. No TCP listener and no outbound network."""
from http.server import BaseHTTPRequestHandler
import json
import mimetypes
import os
from pathlib import Path
import re
import secrets
from socketserver import ThreadingUnixStreamServer
from urllib.parse import urlsplit

from shared import CACHE, QUEUE, JOB, POST, ASSET, read, publish, validate

APP = Path('/app/static')
HOST = os.environ['PUBLIC_HOST']
OWNER = os.environ['TAILNET_LOGIN']
SOCKET = Path('/socket/reader.sock')
FILES = {'index.html', 'app.js', 'sw.js', 'style.css', 'manifest.webmanifest',
         'Inter.ttf', 'Cinzel.ttf', 'IBMPlexMono.ttf', 'icon.png', 'icon-512.png'}
FEED = re.compile(r'feed-(?:[a-z0-9_]{2,21}-(?:hot|new|top|rising)|q-[a-f0-9]{16})')


class Reader(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def setup(self):
        super().setup()
        self.connection.settimeout(25)

    def start(self, status, kind, size):
        self.send_response(status)
        self.send_header('Content-Type', kind)
        self.send_header('Content-Length', str(size))
        self.send_header('Cache-Control', 'no-store')
        self.send_header('Content-Security-Policy',
                         "default-src 'self'; connect-src 'self'; img-src 'self'; media-src 'self'; "
                         "object-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'")
        self.send_header('X-Content-Type-Options', 'nosniff')
        self.send_header('Referrer-Policy', 'no-referrer')
        self.send_header('Cross-Origin-Resource-Policy', 'same-origin')

    def reply(self, status, result):
        body = json.dumps(result).encode()
        self.start(status, 'application/json', len(body))
        self.end_headers()
        if self.command != 'HEAD':
            self.wfile.write(body)

    def allowed(self):
        # Serve rewrites Host to localhost for a Unix upstream. The private
        # socket is the only listener. Mutations still require the public Origin.
        if (self.headers.get_all('Host') not in ([HOST], ['localhost']) or not OWNER or
                self.headers.get_all('Tailscale-User-Login') != [OWNER] or
                self.headers.get('Sec-Fetch-Site') == 'cross-site' and self.command != 'GET'):
            self.reply(403, {'error': 'Private reader'})
            return False
        return True

    def do_POST(self):
        if not self.allowed():
            return
        if (self.path != '/api/sync' or self.headers.get('Origin') != 'https://' + HOST
                or self.headers.get('Content-Type') != 'application/json'
                or 'Transfer-Encoding' in self.headers):
            return self.reply(403, {'error': 'Invalid source'})
        try:
            n = int(self.headers['Content-Length'])
            if not 0 < n <= 1024:
                raise ValueError()
            request = validate(json.loads(self.rfile.read(n)))
        except (ValueError, KeyError, TypeError):
            return self.reply(400, {'error': 'Invalid request'})
        if len(list(QUEUE.glob('*.job'))) >= 12:
            return self.reply(429, {'error': 'Queue full. Try again shortly.'})
        key = secrets.token_hex(12)
        publish(QUEUE / (key + '.job'), request)
        self.reply(202, {'job': key})

    def do_GET(self):
        if not self.allowed():
            return
        route = urlsplit(self.path).path
        if route.startswith('/api/jobs/') and JOB.fullmatch(route[10:]):
            key = route[10:]
            done = read(QUEUE / (key + '.done'))
            if done:
                return self.reply(200, done)
            if (QUEUE / (key + '.job')).is_file():
                return self.reply(202, {'pending': True})
            return self.reply(404, {'error': 'Request expired.'})
        if route.startswith('/api/cache/'):
            key = route[11:]
            if not (key == 'index' or FEED.fullmatch(key) or POST.fullmatch(key)):
                return self.reply(404, {})
            if key == 'index' and not (CACHE / 'index.json').exists():
                return self.reply(200, {'feeds': [], 'recent': []})
            path = CACHE / (key + '.json')
        elif route.startswith('/files/') and ASSET.fullmatch(route[7:]):
            path = CACHE / route[7:]
        elif route == '/' or route[1:] in FILES:
            path = APP / (route[1:] or 'index.html')
        else:
            return self.reply(404, {})
        if path.is_symlink() or not path.is_file():
            return self.reply(404, {})
        kind = mimetypes.guess_type(path.name)[0] or 'application/octet-stream'
        with path.open('rb') as f:
            length = os.fstat(f.fileno()).st_size
            first, last = 0, length - 1
            partial = 'Range' in self.headers and path.parent == CACHE and path.suffix != '.json'
            if partial:
                parts = re.fullmatch(r'bytes=(\d*)-(\d*)', self.headers['Range'])
                if not parts or not any(parts.groups()):
                    return self.reply(416, {})
                start, end = parts.groups()
                if len(start) + len(end) > 32:
                    return self.reply(416, {})
                first = int(start) if start else max(0, length - int(end))
                if end and start:
                    last = min(int(end), last)
                if first > last:
                    return self.reply(416, {})
            size = last - first + 1
            self.start(206 if partial else 200, kind, size)
            self.send_header('Accept-Ranges', 'bytes')
            if partial:
                self.send_header('Content-Range', f'bytes {first}-{last}/{length}')
            self.end_headers()
            if self.command != 'HEAD':
                f.seek(first)
                while size:
                    chunk = f.read(min(size, 131072))
                    if not chunk:
                        break
                    self.wfile.write(chunk)
                    size -= len(chunk)

    do_HEAD = do_GET


if __name__ == '__main__':
    os.umask(0o077)
    SOCKET.unlink(missing_ok=True)
    with ThreadingUnixStreamServer(str(SOCKET), Reader) as server:
        server.serve_forever()

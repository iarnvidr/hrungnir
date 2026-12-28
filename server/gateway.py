"""Owner-only Tailnet gateway. No TCP listener and no outbound network."""
from http.server import BaseHTTPRequestHandler
import gzip
import threading
import time
import json
import mimetypes
import os
from pathlib import Path
import re
import secrets
from socketserver import ThreadingUnixStreamServer
from urllib.parse import urlsplit

from shared import CACHE, QUEUE, JOB, POST, ASSET, read, publish, validate, feed_slug

APP = Path('/app/static')
HOST = os.environ['PUBLIC_HOST']
OWNER = os.environ['TAILNET_LOGIN']
SOCKET = Path('/socket/reader.sock')
FILES = {'index.html', 'app.js', 'feed.js', 'discussion.js', 'sw.js', 'style.css', 'manifest.webmanifest',
         'reader.wasm', 'storage.js', 'mobile.js', 'suggest.js', 'communities.txt', 'refresh.js', 'downloads.js',
         'Inter.ttf', 'Cinzel.ttf', 'IBMPlexMono.ttf', 'icon.png', 'icon-512.png'}
FEED = re.compile(r'feed-(?:[a-z0-9_]{2,21}-(?:hot|new|top|rising|top-(?:hour|week|month|year|all))|q-[a-f0-9]{16})')
LOCK = threading.Lock()


def feed_with_previews(path):
    """Include compact metadata even for feeds written before this update."""
    data = read(path)
    for row in data['rows']:
        if 'excerpt' in row or not POST.fullmatch(row['id']):
            continue
        item = read(CACHE / (row['id'] + '.json'), {})
        for field in ('link_url', 'permalink', 'opened', 'hint', 'assets', 'comment_count'):
            if field in item:
                row[field] = item[field]
        row['excerpt'] = item.get('body', '')[:240]
    return data


class Reader(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def setup(self):
        super().setup()
        self.connection.settimeout(25)

    def start(self, status, kind, size, compressed=False):
        self.send_response(status)
        self.send_header('Content-Type', kind)
        self.send_header('Content-Length', str(size))
        self.send_header('Cache-Control', 'no-store')
        self.send_header('Vary', 'Accept-Encoding')
        if compressed:
            self.send_header('Content-Encoding', 'gzip')
        self.send_header('Content-Security-Policy',
                         "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self'; img-src 'self'; media-src 'self'; "
                         "object-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'")
        self.send_header('X-Content-Type-Options', 'nosniff')
        self.send_header('Referrer-Policy', 'no-referrer')
        self.send_header('Cross-Origin-Resource-Policy', 'same-origin')

    def send_bytes(self, status, body, kind):
        compressed = len(body) > 1024 and 'gzip' in self.headers.get('Accept-Encoding', '')
        if compressed:
            body = gzip.compress(body, compresslevel=3, mtime=0)
        self.start(status, kind, len(body), compressed)
        self.end_headers()
        if self.command != 'HEAD':
            self.wfile.write(body)

    def reply(self, status, result):
        self.send_bytes(status, json.dumps(result, ensure_ascii=False, separators=(',', ':')).encode(),
                        'application/json')

    def library(self, request):
        key = request['target']
        with LOCK:
            library = read(QUEUE / 'library.json', {})
            if request['action'] == 'save':
                item = read(CACHE / (key + '.json'))
                if not item or not item.get('opened'):
                    return self.reply(409, {'error': 'Open this discussion before saving it.'})
                library[key] = {k: item[k] for k in ('id', 'title', 'subreddit', 'comment_count', 'hint') if k in item}
                library[key].update(collection=request['collection'], saved=int(time.time()))
            else:
                library.pop(key, None)
            publish(QUEUE / 'library.json', library)
        self.reply(200, library)

    def pending(self, key, preview=False):
        # A waiting reader gets the completed snapshot on this request. Older
        # clients keep their job IDs and can poll without a protocol change.
        wait = self.headers.get('Prefer') == 'wait=10'
        deadline = time.monotonic() + (10 if wait else 0)
        while True:
            done = read(QUEUE / (key + '.done'))
            if done:
                target = done.get('key', '')
                if wait and (POST.fullmatch(target) or FEED.fullmatch(target)):
                    done['snapshot'] = read(CACHE / (target + '.json'))
                return self.reply(200, done)
            if preview:
                page = read(QUEUE / (key + '.preview'))
                if page:
                    return self.reply(202, {'pending': True, 'job': key, 'preview': page})
            if time.monotonic() >= deadline:
                return self.reply(202, {'pending': True, 'job': key})
            time.sleep(0.03)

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
        if request['action'] in ('save', 'unsave'):
            return self.library(request)
        cold = (request['action'] == 'feed' and self.headers.get('Prefer') == 'wait=10'
                and self.headers.get('X-Feed-Mode') == 'cache-first')
        if cold:
            key = 'feed-' + feed_slug(request)
            path = CACHE / (key + '.json')
            if path.is_file():
                return self.reply(200, {'key': key, 'snapshot': feed_with_previews(path)})
        if request['action'] in ('open', 'media', 'article') and self.headers.get('Prefer') == 'wait=10':
            item = read(CACHE / (request['target'] + '.json'), {})
            field = {'open': 'opened', 'media': 'assets', 'article': 'article'}[request['action']]
            if item.get(field):
                return self.reply(200, {'key': request['target'], 'snapshot': item})
        with LOCK:
            jobs = list(QUEUE.glob('*.job'))
            key = None
            for path in jobs:
                try:
                    if read(path) == request:
                        key = path.stem
                        break
                except FileNotFoundError:
                    continue
            if not key:
                if len(jobs) >= 12:
                    return self.reply(429, {'error': 'Queue full. Try again shortly.'})
                key = secrets.token_hex(12)
                publish(QUEUE / (key + '.job'), request)
        if self.headers.get('Prefer') == 'wait=10':
            return self.pending(key, preview=cold)
        self.reply(202, {'job': key})

    def do_GET(self):
        if not self.allowed():
            return
        route = urlsplit(self.path).path
        if route.startswith('/api/jobs/') and JOB.fullmatch(route[10:]):
            key = route[10:]
            if (QUEUE / (key + '.job')).is_file() or (QUEUE / (key + '.done')).is_file():
                return self.pending(key)
            return self.reply(404, {'error': 'Request expired.'})
        if route == '/api/cache/library':
            return self.reply(200, read(QUEUE / 'library.json', {}))
        if route == '/api/cache/communities':
            return self.reply(200, read(CACHE / 'communities.json', {'names': [], 'updated': 0}))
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
        if path.parent == CACHE and FEED.fullmatch(path.stem):
            return self.reply(200, feed_with_previews(path))
        if path.suffix in ('.html', '.css', '.js', '.webmanifest', '.json', '.wasm', '.txt'):
            return self.send_bytes(200, path.read_bytes(), kind)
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

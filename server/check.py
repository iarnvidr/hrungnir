"""Linux-only CDP test using the real PWA files and response handler."""
import os
from pathlib import Path
import tempfile
import subprocess
from http.server import ThreadingHTTPServer
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'tests/reader-ux'))
from run import Cdp, http_json, start_fixture, wait_for_devtools, require_container
from pwa_check import load, wait_js
require_container()

os.environ.update(PUBLIC_HOST='localhost', TAILNET_LOGIN='test@example.org')
import gateway
from shared import publish, validate


class TestProxy(gateway.Reader):
    def allowed(self):
        if self.path != '/unauthenticated':
            self.headers['Tailscale-User-Login'] = gateway.OWNER
        if self.command == 'POST' and self.headers.get('Origin') == 'http://' + gateway.HOST:
            self.headers.replace_header('Origin', 'https://' + gateway.HOST)
        return super().allowed()


def check(tmp):
    gateway.APP = Path(__file__).resolve().parent / 'static'
    gateway.CACHE = tmp
    gateway.QUEUE = tmp
    file = 't3_test-' + 'a'*24 + '.png'
    (tmp / file).write_bytes((gateway.APP / 'icon.png').read_bytes())
    thread = dict(id='t3_test', subreddit='games', title='Reading offline', opened=1755555555,
                  assets=[dict(name=file, kind='image', size=(tmp / file).stat().st_size)],
                  comments=[dict(id='t1_c', parent_id='t3_test', body='Offline comment', score=10)])
    feed = dict(action='feed', target='games', sort='hot', pages=2, updated=1755555555)
    publish(tmp/'index.json', dict(feeds=[feed], recent=[]))
    publish(tmp/'feed-games-hot.json', dict(feed, rows=[thread]))
    publish(tmp/'t3_test.json', thread)
    for invalid in [dict(action='feed', target='../../'), dict(action='post', target='https://invalid'),
                    dict(action='feed', target='soccer', pages=200)]:
        try:
            validate(invalid)
        except ValueError:
            continue
        raise AssertionError('unsafe request accepted')
    server = ThreadingHTTPServer(('127.0.0.1', 0), TestProxy)
    url = start_fixture(server)
    gateway.HOST = url.split('/')[2]
    profile = tmp / 'profile'
    proc = subprocess.Popen(['chromium','--headless=new','--no-sandbox','--disable-dev-shm-usage',
                             '--disable-background-networking','--no-first-run','--remote-debugging-port=0',
                             f'--user-data-dir={profile}', 'about:blank'], stderr=subprocess.DEVNULL)
    try:
        port, _ = wait_for_devtools(profile/'DevToolsActivePort', proc)
        target = next(item for item in http_json(f'http://127.0.0.1:{port}/json/list') if item['type']=='page')
        c = Cdp(target['webSocketDebuggerUrl'], timeout=30, command_timeout=25)
        c.command('Page.enable')
        c.command('Network.enable')
        c.command('Runtime.enable')
        c.command('Emulation.setDeviceMetricsOverride', {'width':1280,'height':820,'deviceScaleFactor':1,'mobile':False})
        c.command('Page.setLifecycleEventsEnabled', {'enabled':True})
        load(c, url+'#feed-games-hot')
        wait_js(c, 'service worker control', '!!navigator.serviceWorker.controller')
        wait_js(c, 'feed', '!!document.querySelector(".row")')
        assert c.evaluate("fetch('/unauthenticated').then(r=>r.status)") == 403
        assert c.evaluate("fetch('/api/sync',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({action:'feed',target:'games'})}).then(r=>r.status)") == 202
        assert len(list(tmp.glob('*.job'))) == 1
        c.evaluate('document.querySelector(".row").click()')
        wait_js(c,'image', 'document.querySelector("article img")?.naturalWidth > 0')
        assert c.evaluate("document.querySelector('#content .meta').textContent.includes('Text offline')")
        c.evaluate('[...document.querySelectorAll("button")].find(b=>b.textContent.startsWith("Save offline")).click()')
        wait_js(c,'offline save', 'document.body.textContent.includes("Available offline")')
        assert c.evaluate('performance.getEntriesByType("resource").every(r=>new URL(r.name).origin===location.origin)')
        assert not c.page_errors, c.page_errors
        c.screenshot(Path('/tmp/desktop.png'))
        server.shutdown()
        server.server_close()
        c.command('Emulation.setDeviceMetricsOverride', {'width':390,'height':844,'deviceScaleFactor':1,'mobile':True})
        load(c, url, reload=True, offline=True)
        wait_js(c,'offline discussion', 'document.querySelector("details p")?.textContent === "Offline comment"')
        wait_js(c,'offline media', 'document.querySelector("article img")?.naturalWidth > 0')
        assert c.evaluate('document.documentElement.scrollWidth <= innerWidth')
        assert c.evaluate("document.querySelector('form button').offsetHeight <= 46")
        assert c.evaluate("fetch('/files/"+file+"',{headers:{Range:'bytes=0-9'}}).then(async r=>r.status===206 && (await r.blob()).size===10)")
        c.screenshot(Path('/tmp/mobile.png'))
        c.evaluate('document.querySelector("#shelf").click()')
        wait_js(c, 'local shelf', 'document.querySelector("#heading").textContent === "On this device" && !!document.querySelector(".row")')
        assert not c.page_errors, c.page_errors
        print('PASS: offline reload, comments, local image, byte range, shelf, mobile width and same-origin assets')
        c.close()
    finally:
        proc.terminate()
        proc.wait(timeout=10)


with tempfile.TemporaryDirectory() as work:
    check(Path(work))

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
                  comments=[dict(id='t1_c', parent_id='t3_test', author='reader', body='Offline comment', score=10,
                                 created='2025-01-02T00:00:00Z'),
                            dict(id='t1_r', parent_id='t1_c', author='reply', body='[Example]( https://example.org/ )'),
                            dict(id='t1_o', parent_id='t3_test', author='older', body='Other comment', score=1,
                                 created='2025-01-01T00:00:00Z')])
    feed = dict(action='feed', target='games', sort='hot', pages=2, updated=1755555555)
    publish(tmp/'index.json', dict(feeds=[feed], recent=[]))
    second = dict(id='t3_next',subreddit='games',title='Second thread',flair='Goal Clip',opened=1755555556,
                  comments=[dict(id=f't1_{i}',parent_id='t3_next',score=i,body=f'Text {i}') for i in range(1000)])
    publish(tmp/'t3_next.json',second)
    publish(tmp/'feed-games-hot.json', dict(feed, rows=[
        {k:v for k,v in post.items() if k not in ('comments','assets')} for post in (thread,second)]))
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
        assert c.evaluate("core.memory instanceof WebAssembly.Memory")
        assert c.evaluate("$('#flair').value='Goal Clip'; filterRows(); $('.row').dataset.id==='t3_next' && document.querySelectorAll('.row').length===1")
        c.evaluate("$('#flair').value=''; filterRows(); $('#favorite').click(); $('#density').click()")
        assert c.evaluate("fetch('/unauthenticated').then(r=>r.status)") == 403
        assert c.evaluate("fetch('/api/sync',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({action:'feed',target:'games'})}).then(r=>r.status)") == 202
        assert len(list(tmp.glob('*.job'))) == 1
        c.evaluate('document.querySelector(".row").click()')
        wait_js(c,'image', 'document.querySelector("article img")?.naturalWidth > 0')
        assert c.evaluate("document.querySelector('#content .meta').textContent.includes('Text offline')")
        assert c.evaluate("document.querySelector('details details .inline').textContent==='Example'")
        assert c.evaluate("$('.comments select').selectedIndex=2; $('.comments select').onchange(); $('details p').textContent==='Other comment'")
        assert c.evaluate("$('.comments input').value='offline'; $('.comments input').oninput(); document.querySelectorAll('details').length===1")
        c.evaluate("$('.comments input').value=''; $('.comments select').selectedIndex=0; $('.comments select').onchange()")
        c.evaluate("window.prompt=()=> 'Weekend'; $('#save button').click()")
        wait_js(c,'shared library', "!!$('#save .ready')")
        assert (tmp/'library.json').is_file()
        c.evaluate("$('#library').click()")
        wait_js(c,'collection', "$('#heading').textContent==='Library' && !!$('.row') && $('#flair').options[1]?.value==='Weekend'")
        c.evaluate("$('#tabs button').click()")
        wait_js(c,'return to tab', "!!$('#save .ready')")
        c.evaluate("$('#save button:last-child').click()")
        wait_js(c,'unsave', "$('#save button')?.textContent==='Save post' && !library.t3_test")
        c.evaluate("$('#query').value='r games'; $('#search').requestSubmit()")
        wait_js(c,'community shortcut', "$('#heading').textContent==='r/games' && document.querySelectorAll('.row').length===2")
        c.evaluate("$('.row[data-id=t3_next]').click()")
        wait_js(c,'large thread', "$('details p')?.textContent==='Text 999'")
        assert c.evaluate("document.querySelectorAll('details').length < 1000")
        assert c.evaluate("$('.comments input').value='Text 125'; $('.comments input').oninput(); $('details p').textContent==='Text 125'")
        before = c.evaluate("performance.getEntriesByName(location.origin+'/api/sync').length")
        times = c.evaluate("""(async()=>{
          const result=[];
          for(let i=0;i<9;i++){
            const start=performance.now();
            $('#tabs').children[i%2].firstChild.click();
            await new Promise(resolve=>{
              function frame(){
                if(current?.id===(i%2?'t3_next':'t3_test') && $('details p')) requestAnimationFrame(resolve);
                else requestAnimationFrame(frame);
              }
              requestAnimationFrame(frame);
            });
            result.push(Math.round(performance.now()-start));
          }
          return result;
        })()""")
        print('Cached tab click through next paint (ms)',times,flush=True)
        assert before == c.evaluate("performance.getEntriesByName(location.origin+'/api/sync').length")
        assert len(list(tmp.glob('*.job'))) == 1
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
        print('PASS: Rust/Wasm filters, nested sorts, library, tabs, offline reload, comments, image, range, shelf, width and same-origin assets')
        c.close()
    finally:
        proc.terminate()
        proc.wait(timeout=10)


with tempfile.TemporaryDirectory() as work:
    check(Path(work))

"""Linux-only CDP test using the real PWA files and response handler."""
import os
from pathlib import Path
import tempfile
import time
import subprocess
from http.server import ThreadingHTTPServer
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'tests/reader-ux'))
from run import Cdp, http_json, start_fixture, wait_for_devtools, require_container
from pwa_check import load, wait_js
require_container()

os.environ.update(PUBLIC_HOST='localhost', TAILNET_LOGIN='test@example.org')
import gateway
import worker
from shared import publish, validate


class TestProxy(gateway.Reader):
    def do_GET(self):
        if self.path=='/login-required':
            self.send_response(302)
            self.send_header('Location','/login')
            self.send_header('Content-Length','0')
            self.end_headers()
            return
        super().do_GET()

    def allowed(self):
        if self.path != '/unauthenticated':
            self.headers['Tailscale-User-Login'] = gateway.OWNER
        if self.command == 'POST' and self.headers.get('Origin') == 'http://' + gateway.HOST:
            self.headers.replace_header('Origin', 'https://' + gateway.HOST)
        return super().allowed()


def check_directory(tmp):
    from unittest.mock import patch
    with patch.object(worker, 'CACHE', tmp), patch.object(worker, 'QUEUE', tmp), patch.object(worker, 'INDEX', tmp/'index.json'):
        source = tmp/'t3_older.json'
        publish(source, {'subreddit':'PriorPlace', 'body':'r/UntrustedName'})
        worker.seed_directory()
        source.unlink()
        worker.seed_directory()
        assert worker.read(tmp/'communities.json')['names'] == ['PriorPlace']
        worker.observe([{'subreddit':name} for name in ('priorplace','u_person','saved_links','bad/name','../..',None)])
        assert worker.read(tmp/'communities.json')['names'] == ['PriorPlace']
        with patch.object(worker, 'cli') as upstream:
            upstream.return_value = {'result':{'threads':[{'id':'t3_fx','subreddit':'DiscoveryFixture'}]}}
            queued = tmp/'queued.job'
            queued.touch()
            worker.discover(100)
            upstream.assert_not_called()
            queued.unlink()
            worker.discover(101)
            worker.discover(102)
            upstream.assert_called_once_with('fetch-reddit', 'popular', '--sort', 'hot', '--period', 'day', '--pages', '2')
            assert not (tmp/'index.json').exists()
            upstream.return_value = {'result':{'threads':[{'id':'t3_ab','subreddit':'FromSearch'}]}}
            worker.fetch(validate({'action':'search','target':'NotACommunity'}))
            upstream.return_value = {'result':{'threads':[{'id':'t3_cd','subreddit':'FromListing'}]}}
            worker.fetch(validate({'action':'feed','target':'popular'}))
            names = worker.read(tmp/'communities.json')['names']
            assert names == ['FromListing','FromSearch','DiscoveryFixture','PriorPlace']
            link = 'https://www.reddit.com/r/PriorPlace/comments/test/title/'
            publish(tmp/'t3_test.json',dict(id='t3_test', permalink=link, subreddit='PriorPlace', title='Fixture',
                    comments=[dict(id='t1_old'),dict(id='t1_kept',body='old text')]))
            upstream.return_value = {'result':{'threads':[dict(id='t3_test',
                comments=[dict(id='t1_new'),dict(id='t1_kept',body='edited')])]}}
            worker.fetch(validate(dict(action='post',target='t3_test')))
            upstream.assert_called_with('fetch-comments',link,'--sort','new','--branches','0')
            rows = worker.read(tmp/'t3_test.json')['comments']
            assert [row['id'] for row in rows] == ['t1_old','t1_kept','t1_new'] and rows[1]['body']=='edited'
        assert worker.read(tmp/'communities.json')['names'] == ['PriorPlace','FromListing','FromSearch','DiscoveryFixture']
        print('PASS: directory backfill, validation, idle discovery, search and feed learning')


def check_jobs(tmp):
    from unittest.mock import patch
    with patch.object(worker,'QUEUE',tmp), patch.object(worker,'CACHE',tmp), patch.object(worker,'INDEX',tmp/'index.json'):
        # A real subprocess must deliver the preview before it may exit.
        fake=tmp/'cli'
        fake.write_text("""#!/usr/bin/env python3
import json, os, time
from pathlib import Path
assert os.getenv('HRUNGNIR_CLI_PREVIEW') == '1'
print(json.dumps({'preview': {'threads': [{'id':'t3_fx'}]}}),flush=True)
for _ in range(500):
    if Path(__file__).with_name('observed').exists(): break
    time.sleep(.01)
else: raise RuntimeError('No early delivery')
print(json.dumps({'result': 'complete'}))
""")
        fake.chmod(0o755)
        with patch.object(worker,'PROG',str(fake)):
            assert worker.cli('fetch-reddit',preview=lambda p:publish(tmp/'observed',p))=={'result':'complete'}
            assert worker.read(tmp/'observed')['threads'][0]['id']=='t3_fx'
        path=tmp/('1'*24+'.job')
        req=validate(dict(action='feed',target='games'))
        publish(path,req)
        def partial(*args,preview):
            preview(dict(threads=[dict(id='t3_fx',title='First',subreddit='Games')]))
            assert worker.read(path.with_suffix('.preview'))['partial']
            assert not (tmp/'feed-games-hot.json').exists()
            raise RuntimeError('Page two failed')
        with patch.object(worker,'cli',side_effect=partial):
            worker.work()
        assert not path.with_suffix('.preview').exists() and not (tmp/'feed-games-hot.json').exists()
        assert worker.read(path.with_suffix('.done'))['error']=='Page two failed'
        for i,action in enumerate(['media','article','open']):
            publish(tmp/(str(i)*24+'.job'),dict(action=action,target='t3_fx'))
        with patch.object(worker,'fetch',return_value='t3_fx') as calls:
            worker.work()
            assert [call.args[0]['action'] for call in calls.call_args_list]==['open','media','article']
        publish(tmp/'t3_fx.json',dict(id='t3_fx',title='First',subreddit='Games',permalink='/comments/fx/'))
        with patch.object(worker,'cli',return_value={'result':{'threads':[dict(id='t3_fx')]}}) as upstream:
            for sort in ['new','best']:
                worker.fetch(validate(dict(action='expand',target='t3_fx',sort=sort)))
                assert upstream.call_args.args[-4:]==('--sort',sort,'--branches','0')
            assert worker.read(tmp/'t3_fx.json')['expanded']
            assert 'deep_checked' not in worker.read(tmp/'t3_fx.json')
            worker.fetch(validate(dict(action='expand',target='t3_fx',sort='best',deep=True)))
            assert upstream.call_args.args[-4:]==('--sort','best','--branches','6')
            assert worker.read(tmp/'t3_fx.json')['deep_checked']
    print('PASS: CLI preview before exit, rollback, queue priority, incremental rankings')


def check(tmp):
    check_directory(tmp)
    gateway.APP = Path(__file__).resolve().parent / 'static'
    gateway.CACHE = tmp
    gateway.QUEUE = tmp
    file = 't3_test-' + 'a'*24 + '.png'
    (tmp / file).write_bytes((gateway.APP / 'icon.png').read_bytes())
    thread = dict(id='t3_test', subreddit='games', title='Reading offline', opened=1755555555, comment_count=3,
                  assets=[dict(name=file, kind='image', size=(tmp / file).stat().st_size)],
                  comments=[dict(id='t1_c', parent_id='t3_test', author='reader', body='Offline comment', score=10,
                                 created='2025-01-02T00:00:00Z'),
                            dict(id='t1_r', parent_id='t1_c', author='reply', body='[Example]( https://example.org/ )'),
                            dict(id='t1_o', parent_id='t3_test', author='older', body='Other comment', score=1,
                                 created='2025-01-01T00:00:00Z')])
    feed = dict(action='feed', target='games', sort='hot', pages=2, updated=1755555555)
    publish(tmp/'index.json', dict(feeds=[feed], recent=[]))
    second = dict(id='t3_next',subreddit='games',title='Second thread',flair='Goal Clip',opened=1755555556,comment_count=1000,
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
        assert not list(tmp.glob('*.job'))
        c.evaluate("void loadFeed('feed-cold-hot')")
        for _ in range(100):
            job=next(tmp.glob('*.job'),None)
            if job: break
            time.sleep(.02)
        assert job and worker.read(job)['target']=='cold'
        cold=dict(feed,target='cold',rows=[dict(id='t3_one',title='First page',subreddit='cold')])
        publish(job.with_suffix('.preview'),dict(cold,partial=True))
        wait_js(c,'preview before completion',"feed?.partial && $('.row')?.dataset.id==='t3_one' && $('#more').hidden")
        assert c.evaluate("local('feed-cold-hot').then(copy=>!copy)")
        cold['rows'].append(dict(id='t3_two',title='Second page',subreddit='cold'))
        publish(tmp/'feed-cold-hot.json',cold)
        publish(job.with_suffix('.done'),dict(key='feed-cold-hot'))
        wait_js(c,'final listing',"!feed.partial && feed.rows.length===2 && !$('#more').hidden")
        job.unlink()
        c.evaluate("loadFeed('feed-games-hot').then(()=>true)")
        print('PASS: cached listing, progressive first page and complete offline snapshot')
        assert c.evaluate("""(async()=>{
          window.pull=(pane,dx,dy,end='touchend')=>{
            const send=(type,x,y)=>pane.dispatchEvent(Object.assign(new Event(type,{cancelable:true,bubbles:true}),
              {touches:type===end?[]:[{clientX:x,clientY:y}]}));
            send('touchstart',0,0); send('touchmove',dx,dy); send(end,dx,dy);
          };
          const real=sync, calls=[];
          sync=async req=>{calls.push(req);return {...feed,updated:Date.now()/1000}};
          try {
            const setting=$('#feed-minutes');
            if (setting.value!=='10') return false;
            setting.value='0'; setting.onchange();
            await checkActive();
            pull($('#feed'),0,20);
            pull($('#feed'),150,90);
            pull($('#feed'),0,95,'touchcancel');
            if (calls.length || JSON.parse(localStorage.readerPrefs).feedMinutes!==0) return false;
            setting.value='10'; setting.onchange();
            await checkActive();
            await checkActive();
            if (calls.length!==1) return false;
            pull($('#feed'),0,110);
            await new Promise(resolve=>setTimeout(resolve,80));
            if (calls.length!==2 || !calls.every(req=>req.action==='feed' && req.target==='games' && req.pages===2)) return false;
            const original=feed;
            const rows=Array.from({length:50},(_,i)=>({id:'t3_roll'+i,title:'Post '+i,subreddit:'games'}));
            paintFeed({...feed,rows});
            $('#feed').scrollTop=750;
            const first=$('.row');
            sync=async()=>original;
            await checkActive(Date.now()+610000);
            if ($('.row')!==first || $('#feed').scrollTop!==750 || !$('.show-posts')) return false;
            $('.show-posts').click();
            return !waitingFeed && $('#feed').scrollTop===0 && $('.row').dataset.id==='t3_test';
          } finally {sync=real;status('');}
        })()""")
        assert c.evaluate("$('#flair').value='Goal Clip'; filterRows(); $('.row').dataset.id==='t3_next' && document.querySelectorAll('.row').length===1")
        c.evaluate("$('#flair').value=''; filterRows(); $('#favorite').click(); $('#density').click()")
        type_query = """window.typeQuery=value=>{
            const input=$('#query');
            input.focus(); input.value=value;
            input.dispatchEvent(new Event('input',{bubbles:true}));
            return [...$('#suggestions').children].map(el=>el.dataset.name.toLowerCase());
        };"""
        c.evaluate(type_query + "typeQuery('r worl')")
        wait_js(c,'directory loaded',"seed.length===20000 && discovered.length===4 && !$('#suggestions').hidden")
        assert c.evaluate("typeQuery('r discoveryfix')[0]==='discoveryfixture'")
        assert c.evaluate("typeQuery('/r/WORLDNEW')[0]==='worldnews' && typeQuery('world news')[0]==='worldnews'")
        assert c.evaluate("typeQuery('r bui').includes('buildapc') && typeQuery('r/buildap')[0]==='buildapc'")
        assert c.evaluate("typeQuery('football').includes('soccer') && typeQuery('soccre').includes('soccer')")
        assert c.evaluate("typeQuery('r gam')[0]==='games' && $('#suggestion-0 .small').textContent==='Starred'")
        assert c.evaluate("typeQuery('games').filter(name=>name==='games').length===1 && $('#suggestions').children.length<=7")
        c.screenshot(Path('/tmp/suggest-desktop.png'))
        c.command('Input.dispatchKeyEvent',{'type':'keyDown','key':'ArrowDown','code':'ArrowDown'})
        assert c.evaluate("$('#query').getAttribute('aria-activedescendant')==='suggestion-0'")
        c.command('Input.dispatchKeyEvent',{'type':'keyDown','key':'Escape','code':'Escape'})
        assert c.evaluate("$('#suggestions').hidden && $('#query').value==='games'")
        c.evaluate("typeQuery('r gam'); $('#query').dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowDown'})); $('#search').requestSubmit()")
        wait_js(c,'suggestion selection',"$('#query').value==='' && $('#suggestions').hidden && feed?.key==='feed-games-hot'")
        assert not list(tmp.glob('*.job'))
        assert c.evaluate("fetch('/unauthenticated').then(r=>r.status)") == 403
        assert c.evaluate("""(async()=>{
          try { await request('/login-required'); return false; }
          catch {
            if ($('#sign-in').hidden || $('#sign-in').getAttribute('href')!=='/?signin#feed-games-hot') return false;
            await request(api+'index');
            return $('#sign-in').hidden;
          }
        })()""")
        assert c.evaluate("fetch('/api/sync',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({action:'feed',target:'games'})}).then(r=>r.status)") == 202
        assert len(list(tmp.glob('*.job'))) == 1
        c.evaluate('document.querySelector(".row").click()')
        wait_js(c,'image', 'document.querySelector("article img")?.naturalWidth > 0')
        assert c.evaluate("document.querySelector('#content .meta').textContent.includes('Text offline')")
        assert c.evaluate("document.querySelector('details details .inline').textContent==='Example'")
        assert c.evaluate("$('.comments select').selectedIndex=2; $('.comments select').onchange(); $('details p').textContent==='Other comment'")
        assert c.evaluate("$('.comments input').value='offline'; $('.comments input').oninput(); document.querySelectorAll('.comments details').length===1")
        c.evaluate("$('.comments input').value=''; $('.comments select').selectedIndex=0; $('.comments select').onchange()")
        assert c.evaluate("""(async()=>{
          const real=sync, img=$('article img'), calls=[];
          const next={...current,opened:Math.floor(Date.now()/1000),comments:[...current.comments,
            {id:'t1_added',parent_id:'t1_r',body:'New nested comment'}]};
          sync=async req=>{calls.push(req);return next};
          try {
            document.activeElement.blur();
            $('details').open=false;
            await checkActive();
            await checkActive();
            if (calls.length!==1 || $('.show-new')?.textContent!=='Show 1 new' || $('details').open) return false;
            $('.show-new').click();
            if (document.querySelectorAll('.comments details').length!==3 || !$('.new-reply p')?.offsetHeight) return false;
            $('.show-new').nextElementSibling.click();
            $('#reader').scrollTop=0;
            pull($('#reader'),4,100);
            await new Promise(resolve=>setTimeout(resolve,40));
            return calls.length===2 && calls.every(req=>req.action==='post' && req.target==='t3_test') &&
              !$('.show-new') && img===$('article img') && $('#pull-hint').hidden;
          } finally {sync=real;status('');}
        })()""")
        print('PASS: timed checks, off switch, pull thresholds and cancellation, nested new replies, media retained')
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
        assert c.evaluate("document.querySelectorAll('.comments details').length < 1000")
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
        c.command('Emulation.setDeviceMetricsOverride', {'width':390,'height':844,'deviceScaleFactor':1,'mobile':True})
        c.command('Emulation.setTouchEmulationEnabled', {'enabled':True})
        c.evaluate("""window.realSync=sync; window.touchesSeen=0;
          sync=async req=>{if(req.action==='post') touchesSeen++; return current};
          $('#reader').scrollTop=0; document.activeElement.blur()""")
        for event, y in [('touchStart',105),('touchMove',138),('touchMove',218),('touchEnd',None)]:
            c.command('Input.dispatchTouchEvent', {'type':event, 'touchPoints':[dict(x=140,y=y)] if y else []})
        wait_js(c,'mobile pull refresh',"touchesSeen===1 && $('#pull-hint').hidden")
        c.evaluate("sync=realSync;status('')")
        print('PASS: emulated phone drag to refresh discussion')
        assert c.evaluate("""(async()=>{
          const real=sync, original=current, calls=[];
          const item={id:'t3_trip',title:'Trip reading',subreddit:'games',opened:100,comments:[],comment_count:6,
                      link_url:'https://example.org/news'};
          let latest=item;
          sync=async req=>{
            calls.push(req);
            if (req.action==='feed') return {rows:[item]};
            if (req.target!==item.id) throw Error('unexpected post');
            if (req.action==='expand') {
              const next={id:'t1_'+calls.length,parent_id:item.id,body:'pass '+req.sort};
              latest={...latest,comments:[...latest.comments,next]};
              if (req.sort==='best') latest.expanded=Date.now()/1000;
              if (req.deep) latest.deep_checked=latest.expanded;
            }
            if (req.action==='article') latest={...latest,article:{title:'Title',body:'Offline article text'}};
            return latest;
          };
          try {
            if (!$('#auto-replies').checked) return false;
            paintPost(item);
            scheduleReplies(item,view);
            await new Promise(resolve=>setTimeout(resolve,950));
            if (calls.map(r=>r.sort).join()!=='new,top,old,controversial,best' ||
                calls.some(r=>r.deep) || current.comments.length!==5 || filling.size) return false;
            prefs.manual=true;
            openDownloads();
            if ($('#pack-depth').value!=='deep' || !$('#post-picks input').checked) return false;
            $('#communities-list').value='games, r/games, soccer';
            $('#pack-articles').checked=true;
            await downloadSelection();
            const copy=await (await device).match(api+item.id);
            const stored=copy && await copy.json();
            return calls.filter(r=>r.action==='feed').length===2 && calls.filter(r=>r.action==='open').length===1 &&
              calls.filter(r=>r.deep).length===1 && stored?.comments.length===6 &&
              stored.article?.body==='Offline article text' && $('#pack-report').textContent.includes('1 of 1 posts offline');
          } finally {
            sync=real; prefs.manual=false; $('#pack').close(); paintPost(original);
          }
        })()""")
        print('PASS: default progressive loading, comprehensive upgrade, deduplicated multi-feed pack with manual caching')
        server.shutdown()
        server.server_close()
        c.command('Network.emulateNetworkConditions', dict(offline=True,latency=0,downloadThroughput=0,uploadThroughput=0))
        wait_js(c,'network disconnected','!navigator.onLine')
        c.command('Emulation.setDeviceMetricsOverride', {'width':390,'height':844,'deviceScaleFactor':1,'mobile':True})
        load(c, url, reload=True, offline=True)
        wait_js(c,'offline discussion', 'document.querySelector("details p")?.textContent === "Offline comment"')
        wait_js(c,'offline media', 'document.querySelector("article img")?.naturalWidth > 0')
        assert c.evaluate("""(async()=>{
          const post=await openThread('t3_trip');
          if (navigator.onLine || post?.comments.length!==6 || !post.deep_checked ||
              post.article?.body!=='Offline article text') return false;
          const previous=current;
          paintPost(post);
          const ok=$('.comments h2').textContent.includes('6 comments offline') &&
            $('#content').textContent.includes('Offline article text');
          paintPost(previous);
          await exclusive(async()=>removeText(await sizes(),[post.id]));
          return ok;
        })()""")
        print('PASS: offline reload of packed discussion, replies and linked article with server stopped')
        assert c.evaluate('document.documentElement.scrollWidth <= innerWidth')
        assert c.evaluate("!$('header').offsetHeight && !$('#dock').offsetHeight && $('#phone-head').offsetHeight < 68")
        assert c.evaluate("$('.comments h2').offsetWidth>=110 && $('.comments h2').offsetHeight<55")
        assert c.evaluate("$('#post-menu').click(); $('#panel').open && $('#panel form button').offsetHeight<=46")
        c.evaluate("dismissPanel(); $('#jump').click(); $('#reader').scrollTop=0")
        assert c.evaluate("fetch('/files/"+file+"',{headers:{Range:'bytes=0-9'}}).then(async r=>r.status===206 && (await r.blob()).size===10)")
        c.screenshot(Path('/tmp/mobile.png'))
        c.evaluate("$('#phone-back').click()")
        wait_js(c,'mobile feed', "!selected && $('#dock').offsetHeight>0 && !!$('.row')")
        assert c.evaluate("$('#feed').clientHeight>innerHeight*.8 && !$('#filters').offsetHeight")
        c.screenshot(Path('/tmp/feed.png'))
        assert c.evaluate("$('#options').click(); $('#filter').offsetWidth>0 && $('#panel').open")
        c.evaluate("$('#filter').value='second'; $('#filter').oninput(); $('#panel form button').click()")
        wait_js(c,'filter sheet dismissed', "!$('#panel').open && document.querySelectorAll('.row').length===1 && !!$('#feed #filter')")
        c.evaluate("$('#rows .note button').click(); $('#phone-search').click()")
        assert c.evaluate("$('#query').offsetWidth>0 && $('#controls nav button').offsetHeight>=44")
        wait_js(c,'offline directory',"seed.length===20000 && discovered.length===4")
        c.evaluate(type_query + 'true')
        assert c.evaluate("typeQuery('r priorplac')[0]==='priorplace'")
        assert c.evaluate("typeQuery('r/denm').includes('denmark') && $('#suggestion-0').offsetHeight>=44")
        assert c.evaluate("$('#suggestion-0 .small').textContent==='Needs network'")
        c.evaluate("dismissPanel(); $('#context').click(); typeQuery('gam')")
        assert c.evaluate("$('#suggestion-0 .small').textContent==='Cached'")
        assert c.evaluate("$('#scope').hidden && $('#suggestion-0').dataset.name.toLowerCase()==='games' && $('#panel').scrollWidth<=$('#panel').clientWidth")
        c.screenshot(Path('/tmp/suggest-mobile.png'))
        c.evaluate("$('#suggestion-0').click()")
        wait_js(c,'phone community tap',"!$('#panel').open && !$('#scope').hidden && feed?.key==='feed-games-hot'")
        c.evaluate("""(async()=>{
          dismissPanel();
          $('#filter').value='second';
          filterRows();
          await store('feed-soccer-top-week',{action:'feed',target:'soccer',sort:'top',period:'week',
            rows:Array.from({length:50},(_,i)=>({id:'t3_goal'+i,title:'Goal '+i,subreddit:'soccer',flair:'Goal Clip',excerpt:'Replay'}))});
          go('feed-soccer-top-week');
        })()""")
        wait_js(c,'second subreddit', "$('#heading').textContent==='r/soccer' && document.querySelectorAll('.row').length===50")
        c.evaluate("$('#feed').scrollTop=450; $('#switcher').click()")
        c.evaluate("""$('.sub-tabs [aria-label="Close r/cold"]').click()""")
        assert c.evaluate("$('#panel').classList.contains('drawer') && $('.sub-tabs').children.length===2 && !$('#tabs').offsetHeight")
        c.screenshot(Path('/tmp/subs.png'))
        assert c.evaluate("$('#tabs').hidden && $('.sub-tabs').offsetHeight>0")
        c.evaluate("$('.sub-tabs button').click()")
        wait_js(c,'restore filter', "$('#heading').textContent==='r/games' && $('#filter').value==='second' && document.querySelectorAll('.row').length===1")
        c.evaluate("$('#switcher').click(); $('.find-community').click(); typeQuery('socc'); $('#suggestion-0').click()")
        wait_js(c,'restore scroll', "$('#heading').textContent==='r/soccer' && $('#feed').scrollTop>350 && $('#period').value==='week'")
        print('PASS: offline directory, prefix, topic, typo, stars, keyboard, mobile tap and existing subreddit tabs')
        c.evaluate("$('#switcher').click(); $('.tab-choices button').click()")
        assert c.evaluate("$('#controls #tabs').offsetHeight>0 && $('#tabs').children.length===2")
        c.screenshot(Path('/tmp/tabs.png'))
        assert c.evaluate("$('.sub-tabs').hidden && $('#tabs').offsetHeight>0")
        c.evaluate("$('#tabs div:last-child button:last-child').click(); dismissPanel(); $('#downloads').click()")
        wait_js(c,'media shelf', "feed?.key==='offline' && !$('#offline-view').hidden")
        c.evaluate("$('#offline-media').click()")
        wait_js(c,'media title', "$('#file-list strong')?.textContent==='Reading offline'")
        c.evaluate("$('#file-list button').click()")
        wait_js(c,'file playback', "$('#file-list img')?.naturalWidth>0")
        c.evaluate("$('#offline-text').click(); $('#configure').click()")
        wait_js(c,'storage meters', "$('#text-used').textContent.startsWith('2 discussions') && $('#media-used').textContent.startsWith('1 file')")
        assert c.evaluate("$('#text-limit').value==='512' && !$('#trim').disabled")
        c.screenshot(Path('/tmp/device.png'))
        assert c.evaluate("""(()=>{
          const sizes=new Map([['t3_test',20],['t3_next',10],['t3_last',20]]);
          return candidates(sizes,40).remove.join()==='t3_next' && candidates(sizes,15).fits===false;
        })()""")
        c.evaluate("$('#mode').value='manual'; $('#mode').dispatchEvent(new Event('change')); $('#media-limit').value='128'; $('#media-limit').dispatchEvent(new Event('change'))")
        assert c.evaluate("$('#warm').disabled && prefs.manual && mediaLimit()===128*MiB")
        assert c.evaluate("""(async()=>{
          try { await saveFile('/files/test',new Response('x',{headers:{'Content-Length':String(mediaLimit())}})); }
          catch(e) { return e.message.includes('Media limit'); }
          return false;
        })()""")
        c.evaluate("window.confirm=()=>true; $('#trim').click()")
        wait_js(c,'closed discussions cleared', "known.size===1 && known.has('t3_test') && !hot.has('t3_next')")
        assert c.evaluate("""(async()=>{
          const post={id:'t3_next',title:'manual',opened:1};
          await cachePost(post);
          if (known.has(post.id)) return false;
          await cachePost(post,true);
          return known.has(post.id);
        })()""")
        c.evaluate("$('#clear-files').click()")
        wait_js(c,'media cleared', "$('#media-used').textContent.startsWith('0 files') && known.size===2")
        c.evaluate("$('#theme').value='light'; $('#size').value='145'; $('#size').dispatchEvent(new Event('input',{bubbles:true}))")
        assert c.evaluate("document.documentElement.dataset.theme==='light' && $('#content').style.fontSize==='145%'")
        c.command('Emulation.setDeviceMetricsOverride', {'width':320,'height':650,'deviceScaleFactor':1,'mobile':True})
        assert c.evaluate("$('#preferences').scrollWidth <= $('#preferences').clientWidth")
        c.evaluate("$('#theme').value='system'; $('#theme').dispatchEvent(new Event('input',{bubbles:true})); $('#preferences').close(); $('#downloads').click()")
        wait_js(c, 'local shelf', 'document.querySelector("#heading").textContent === "On this device" && !!document.querySelector(".row")')
        assert c.evaluate("$('#dock').scrollWidth <= innerWidth && $('#phone-head').scrollWidth <= innerWidth")
        assert c.evaluate("$('#plan').click(); $('#pack').open && $('#pack').scrollWidth <= $('#pack').clientWidth")
        c.evaluate("$('#pack').close()")
        c.evaluate("$('.row[data-id=t3_test]').click()")
        wait_js(c,'narrow reader', "!!$('details p') && $('.comments h2').offsetWidth>=110")
        assert c.evaluate("$('#reader').scrollWidth <= $('#reader').clientWidth && !!$('#reader .comments')")
        print('PASS: phone sheets, 320px layout, manual caching, FIFO protection, media limits, independent clearing')
        assert not c.page_errors, c.page_errors
        print('PASS: Rust/Wasm filters, nested sorts, library, tabs, offline reload, comments, image, range, shelf, width and same-origin assets')
        c.close()
    finally:
        proc.terminate()
        proc.wait(timeout=10)


with tempfile.TemporaryDirectory() as work:
    check_jobs(Path(work))
with tempfile.TemporaryDirectory() as work:
    check(Path(work))

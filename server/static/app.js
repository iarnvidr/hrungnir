'use strict';
const $ = selector => document.querySelector(selector);
const api = '/api/cache/';
const device = caches.open('hrungnir-test-reading');
const files = caches.open('hrungnir-test-files');
const hot = new Map(), pending = new Map(), known = new Set(), positions = new Map();
const prefs = JSON.parse(localStorage.readerPrefs || '{}');
if (location.search==='?signin') history.replaceState(null,'','/'+location.hash);
const tabs = prefs.tabs || [];
let view = 0, feed, current, library = {}, index = {feeds:[],recent:[]}, selected;
function persist() {
  prefs.tabs = tabs;
  localStorage.readerPrefs = JSON.stringify(prefs);
}
function node(tag, value = '', cls = '') {
  const el = document.createElement(tag);
  el.textContent = value;
  el.className = cls;
  return el;
}
function button(label, fn, cls) {
  const el = node('button',label,cls);
  el.type = 'button';
  el.onclick = fn;
  return el;
}
function status(text, error = false) {
  $('#status').classList.remove('update-notice');
  $('#status').textContent = text;
  $('#status').hidden = !text;
  $('#status').classList.toggle('error',error);
}
function connection(online) {
  document.body.classList.toggle('disconnected',!online);
  $('#network').textContent = online ? 'Online' : 'Offline';
  $('#network').classList.toggle('online', online);
}
function updated(stamp) {
  return stamp ? new Date(stamp * 1000).toLocaleString([], {dateStyle:'medium',timeStyle:'short'}) : '';
}
function remember(key, data) {
  hot.delete(key);
  hot.set(key,data);
  if (hot.size > 24) hot.delete(hot.keys().next().value);
  return data;
}
async function local(key) {
  if (hot.has(key)) return hot.get(key);
  const copy = await (await device).match(api + key);
  if (copy) return hot.get(key) || remember(key,await copy.json());
}
const inventory = device.then(async cache => {
  for (const q of await cache.keys()) {
    const id = q.url.split('/').pop();
    if (/^t3_[a-z0-9]+$/.test(id)) known.add(id);
    noteListing(id);
  }
  $('#count').textContent = known.size;
});
async function store(key, data) {
  remember(key,data);
  try {
    if (key.startsWith('t3_')) await cachePost(data);
    else {
      await (await device).put(api + key, new Response(JSON.stringify(data)));
      noteListing(key);
    }
  } catch {
    status('Could not save an offline copy. Check device storage.',true);
  }
  return data;
}
async function request(path, body, cacheFirst=false) {
  if (!navigator.onLine) throw Error('Offline. Reconnect to fetch from the server.');
  const controller = new AbortController();
  const timer = setTimeout(()=>controller.abort(),16000);
  try {
    const headers={'Content-Type':'application/json',Prefer:'wait=10'};
    if (cacheFirst) headers['X-Feed-Mode']='cache-first';
    const r = await fetch(path,{method:body ? 'POST' : 'GET', signal:controller.signal, redirect:'manual',
      headers, body:JSON.stringify(body)});
    if (r.type==='opaqueredirect' || r.status===401) {
      $('#sign-in').hidden=false;
      throw Error('Sign in to sync. Offline copies are still available.');
    }
    if (r.ok) $('#sign-in').hidden=true;
    connection(true);
    if (r.status === 404 && path.startsWith(api)) return null;
    const data = await r.json();
    if (data.error || !r.ok) throw Error(data.error || 'Server request failed.');
    return data;
  } catch (e) {
    if (e instanceof TypeError || e.name === 'AbortError') {
      connection(false);
      throw Error('Server unreachable. Offline copies are still available.');
    }
    throw e;
  } finally { clearTimeout(timer); }
}
async function runJob(req, onPreview) {
  let result = await request('/api/sync',req,!!onPreview);
  if (result.preview) onPreview?.(result.preview);
  for (let n=0; result.pending && n<18; n++) result = await request('/api/jobs/' + result.job);
  if (!result.snapshot) throw Error('Work still pending. Try again shortly.');
  await store(result.key,result.snapshot);
  return result.snapshot;
}
function sync(req, onPreview) {
  const id = JSON.stringify(req)+(onPreview?'#cache-first':'');
  if (!pending.has(id)) pending.set(id,runJob(req,onPreview).finally(()=>pending.delete(id)));
  return pending.get(id);
}
async function catalog() {
  const before = library;
  const refresh = async key => {
    const copy = await local(key);
    if (copy && key === 'index') index = copy;
    if (copy && key === 'library' && library === before) library = copy;
    const version = library;
    navigation();
    if (!navigator.onLine) return;
    const data = await request(api + key);
    if (!data) return;
    if (key === 'index') index = data;
    else if (library === version) {
      library = data;
      updateSave();
      if (feed?.key === 'library') showLibrary();
    } else return;
    navigation();
    await store(key,data);
  };
  await Promise.allSettled(['index','library'].map(refresh));
}
function go(key) {
  if (location.hash === '#' + key) void route();
  else location.hash = key;
}
function renderTabs() {
  phoneState();
  const bar = $('#tabs');
  bar.hidden = !tabs.length;
  if ($('#controls .empty-posts')) $('#controls .empty-posts').hidden=!!tabs.length;
  bar.replaceChildren(...tabs.map(({id,title,subreddit,feedKey},i)=>{
    const tab = node('div');
    const open = button(title,()=>{
      if (phone.matches && feedKey && feed?.key!==feedKey) void loadFeed(feedKey);
      go(id);
    });
    if (subreddit) open.prepend(node('span','r/'+subreddit,'tab-sub small'));
    open.title = title;
    open.setAttribute('aria-current',String(id === selected));
    const close = button('×',()=>{
      tabs.splice(i,1);
      persist();
      renderTabs();
      if (selected === id) go(tabs[i]?.id || tabs.at(-1)?.id || feed?.key || 'home');
    });
    close.setAttribute('aria-label','Close '+title);
    tab.append(open,close);
    return tab;
  }));
  const active = bar.querySelector('[aria-current=true]');
  if (active) bar.scrollLeft = Math.max(0,active.offsetLeft - bar.clientWidth/2 + active.offsetWidth/2);
}
async function openThread(id) {
  const copy = await local(id);
  return copy?.opened ? copy : sync({action:'open',target:id});
}
async function readPost(id,ticket) {
  const item = feed?.rows.find(r=>r.id===id) || tabs.find(t=>t.id===id);
  $('#content').replaceChildren(node('h1',item?.title || 'Discussion'),node('p','Opening discussion…','note'));
  try {
    const post = await openThread(id);
    if (view !== ticket) return;
    if (!tabs.some(t=>t.id===id)) {
      tabs.push({id,title:post.title,subreddit:post.subreddit,feedKey:feed?.key});
      if (tabs.length>20) tabs.shift();
      persist();
      renderTabs();
    }
    paintPost(post);
    $('#reader').scrollTop = positions.get(id) || 0;
    scheduleReplies(post,ticket);
    if (prefs.warm && feed) {
      const i = feed.rows.findIndex(row=>row.id === id);
      if (i>=0) for (const row of feed.rows.slice(i+1,i+3)) {
        if (view !== ticket || !prefs.warm || !navigator.onLine) break;
        await openThread(row.id).catch(()=>null);
      }
    }
  } catch (e) {
    if (view === ticket) $('#content').replaceChildren(node('p',e.message,'note'),button('Try again',route));
  }
}
function route() {
  $('#sign-in').href='/?signin'+location.hash;
  dismissPanel();
  saveFeedPosition();
  nextComments?.disconnect();
  if (current) positions.set(current.id,$('#reader').scrollTop);
  const ticket = ++view, key = location.hash.slice(1);
  selected = /^t3_[a-z0-9]{2,16}$/.test(key) ? key : null;
  current = null;
  status('');
  document.body.classList.toggle('reading',!!selected);
  $('#reader').scrollTop = 0;
  renderTabs();
  markRow();
  if (selected) {
    void readPost(selected,ticket);
    const source=tabs.find(t=>t.id===selected)?.feedKey;
    if (!feed) void loadFeed(source || localStorage.lastFeed || 'feed-popular-hot');
  } else {
    $('#content').replaceChildren(node('h1','Choose a post'),node('p','Opened discussions stay on this device for offline reading.','note'));
    const next = /^(offline|library|feed-[a-z0-9_-]+)$/.test(key) ? key :
      (!navigator.onLine && !key ? 'offline' : 'feed-popular-hot');
    if (feed?.key !== next || feed.action === 'local') void loadFeed(next);
    else if (phone.matches && feed.action==='feed') $('#feed').scrollTop=trackCommunity(feed).scroll || 0;
  }
}
$('#back').onclick = () => go(feed?.key || localStorage.lastFeed || 'home');
$('#shelf').onclick = () => go('offline');
$('#library').onclick = () => go('library');
const systemLight=matchMedia('(prefers-color-scheme:light)');
systemLight.addEventListener('change',appearance);
function appearance() {
  document.documentElement.dataset.theme = $('#theme').value==='system' ? (systemLight.matches?'light':'dark') : $('#theme').value;
  $('#content').style.fontSize = $('#size').value + '%';
}
$('#theme').value = prefs.theme || 'dark';
$('#size').value = prefs.size || 100;
$('#warm').checked = !!prefs.warm;
$('#preferences').oninput = ()=>{
  prefs.theme = $('#theme').value;
  prefs.size = $('#size').value;
  prefs.warm = $('#warm').checked;
  persist();
  appearance();
};
appearance();
window.addEventListener('keydown', e => {
  if (document.querySelector('dialog[open]')) return;
  const key = e.key.toLowerCase();
  const typing = e.target.matches('input,textarea,select');
  if (((e.metaKey || e.ctrlKey) && key==='l') || (!typing && key==='/')) {
    e.preventDefault();
    if (phone.matches) chooseCommunity(true);
    $('#query').focus(); $('#query').select(); return;
  }
  if (typing || e.metaKey || e.altKey || e.ctrlKey) return;
  if (key==='escape' && selected) return $('#back').click();
  if (e.target.closest('video,audio')) return;
  const step = ['j','arrowdown'].includes(key) ? 1 : ['k','arrowup'].includes(key) ? -1 : 0;
  const back = ['h','arrowleft'].includes(key);
  if (!step && !back && !['l','arrowright'].includes(key)) return;
  e.preventDefault();
  if (e.shiftKey && step && tabs.length) return go(tabs[(tabs.findIndex(t=>t.id===selected)+tabs.length+step)%tabs.length].id);
  const list = [...document.querySelectorAll(selected ? 'summary' : '.row')].filter(el=>el.offsetHeight);
  const i = list.indexOf(document.activeElement);
  if (step) list[Math.min(list.length-1,Math.max(0,i+step))]?.focus();
  else if (selected && i>=0) list[i].parentNode.open = !back;
  else if (back) $('#back').click();
  else list[Math.max(0,i)]?.click();
});
let core;
const encoder = new TextEncoder();
const clean = value => String(value ?? '').replace(/[\r\n\t]/g,' ');
function send(value) {
  const bytes = encoder.encode(value);
  const ptr = core.reserve(bytes.length);
  new Uint8Array(core.memory.buffer,ptr,bytes.length).set(bytes);
}
function buildIndex(slot,rows) {
  send(rows.map(r=>{
    const text = slot ? [r.author,r.body] : [r.title,r.subreddit,r.flair,r.excerpt,r.body,
      r.article?.body,r.comments?.map(c=>c.body).join(' ')];
    return [r.id,r.parent_id,r.score,Date.parse(r.created),r.collection || r.flair,text.join(' ')].map(clean).join('\t');
  }).join('\n'));
  core.index(slot);
}
function selectRows(slot,query,group='',order=0) {
  send(clean(query)+'\t'+clean(group));
  const length = core.select(slot,order);
  return new Uint32Array(core.memory.buffer,core.result(slot),length).slice();
}
window.addEventListener('offline', () => connection(false));
window.addEventListener('online', () => { connection(true); void catalog(); });
if ('serviceWorker' in navigator) navigator.serviceWorker.register('/sw.js').catch(() => status('Offline startup unavailable.',true));
connection(navigator.onLine);
WebAssembly.instantiateStreaming(fetch('/reader.wasm')).then(({instance})=>{
  core = instance.exports;
  bindSuggestions();
  bindMobile();
  bindStorage();
  bindDownloads();
  bindFeed();
  bindRefresh();
  window.addEventListener('hashchange', route);
  route();
  void catalog();
}).catch(()=>status('Could not start the Rust reader. Reconnect and reload.',true));

'use strict';
const $ = selector => document.querySelector(selector);
const api = '/api/cache/';
const device = caches.open('hrungnir-test-reading');
const files = caches.open('hrungnir-test-files');
const narrow = matchMedia('(max-width:740px)');
const inflight = new Map();
const known = new Map();
let index = { feeds: [], recent: [] };
let feed, current, view = 0, locationKey = '', messageId = 0;

function node(tag, value = '', cls = '') {
  const el = document.createElement(tag);
  if (cls) el.className = cls;
  if (value) el.textContent = value;
  return el;
}
function button(label, fn, cls) {
  const el = node('button', label, cls);
  el.type = 'button';
  el.onclick = fn;
  return el;
}
function status(text, error = false) {
  const id = ++messageId;
  $('#status').textContent = text;
  $('#status').classList.toggle('error', error);
  $('#status').hidden = !text;
  if (!error && text && !text.endsWith('…')) setTimeout(() => {
    if (id === messageId) status('');
  }, 4500);
}
function connection(online) {
  $('#network').textContent = online ? 'Connected' : 'Offline';
  $('#network').classList.toggle('online', online);
}
function updated(stamp) {
  return new Date(stamp * 1000).toLocaleString(undefined, {month:'short', day:'numeric', hour:'numeric', minute:'2-digit'});
}
async function local(key) {
  const response = await (await device).match(api + key);
  return response?.json();
}
async function cached(key) {
  let response;
  try {
    response = await fetch(api + key);
    connection(true);
  } catch {
    connection(false);
    return local(key);
  }
  if (response.status === 403) throw Error('This reader is private. Check your Tailnet connection.');
  if (!response.ok) return local(key);
  const data = await response.json();
  if (!key.startsWith('t3_') || data.opened) {
    try {
      await (await device).put(api + key, new Response(JSON.stringify(data)));
      if (data.opened) {
        known.set(data.id, data);
        $('#count').textContent = String(known.size);
      }
    } catch { status('Device storage is full. This copy is only on the server.', true); }
  }
  return data;
}
async function runJob(request) {
  const response = await fetch('/api/sync', {
    method:'POST', headers:{'Content-Type':'application/json'}, body:JSON.stringify(request)
  });
  const result = await response.json();
  if (!result.job) throw Error(result.error || 'Unable to queue this request.');
  for (let i=0; i<270; i++) {
    await new Promise(resolve => setTimeout(resolve, i<8 ? 600 : 1200));
    const reply = await fetch('/api/jobs/' + result.job);
    const row = await reply.json();
    if (row.error) throw Error(row.error);
    if (row.key) return row.key;
  }
  throw Error('The server is still busy. Reopen this page later.');
}
async function sync(request, label, ticket = view) {
  if (!navigator.onLine) { status('Offline. Open a copy from this device.', true); return; }
  const key = JSON.stringify(request);
  if (!inflight.has(key)) inflight.set(key, runJob(request).finally(() => inflight.delete(key)));
  status(label + '…');
  try {
    const target = await inflight.get(key);
    const result = await cached(target);
    if (!result) throw Error('The fetch finished but no cached copy was returned.');
    await catalog();
    if (view === ticket) {
      status('Updated ' + updated(result.updated || result.opened));
      return result;
    }
  } catch (e) {
    if (view === ticket) status(navigator.onLine ? e.message : 'Offline. Your previous copies are available.', true);
  }
}
function go(key) {
  if (location.hash === '#' + key) void route();
  else location.hash = key;
}
function community(name, sort = 'hot') { go('feed-' + name + '-' + sort); }
function openPost(id) { go(id); }
function strip(value) {
  return (value || '').replace(/\[([^\[\]\n]+)\]\s*\(\s*https:\/\/[^\s)]+\s*\)/gi, '$1')
    .replace(/\.buffering-track-fill\s*\{[^}]*\}\s*Sorry, something went wrong when loading this video\.\s*View in app/g, '[Video unavailable]');
}
async function inventory() {
  const store = await device;
  const rows = await Promise.all((await store.keys()).filter(q => q.url.includes('/api/cache/t3_')).map(async q => (await store.match(q)).json()));
  known.clear();
  for (const row of rows.sort((a,b) => b.opened - a.opened)) known.set(row.id, row);
  $('#count').textContent = String(known.size);
}
async function catalog() {
  index = await cached('index') || index;
  await inventory();
  const names = new Set([...index.feeds.filter(f => f.action === 'feed').map(f => f.target), 'popular','games','soccer']);
  for (const id of ['#communities','#feeds']) {
    $(id).replaceChildren(...Array.from(names, name => {
      const item = button('r/' + name, () => community(name));
      if (feed?.target === name) item.setAttribute('aria-current','true');
      return item;
    }));
  }
  $('#recent').replaceChildren(...index.recent.slice(0,12).map(row => {
    const item = button(row.title, () => openPost(row.id));
    item.title = row.title;
    return item;
  }));
}
function paintFeed(data) {
  feed = data;
  localStorage.lastFeed = data.key;
  $('#heading').textContent = data.action === 'feed' ? 'r/' + data.target : data.target;
  $('#sort').hidden = data.action !== 'feed';
  $('#sort').value = data.sort || 'hot';
  $('#refresh').hidden = data.action === 'local';
  $('#more').hidden = data.action !== 'feed' || !data.pages || data.pages >= 5;
  for (const el of document.querySelectorAll('#communities button,#feeds button')) {
    el.setAttribute('aria-current',String(el.textContent === 'r/' + data.target));
  }
  const list = $('#rows');
  list.replaceChildren();
  if (data.updated) list.append(node('div', data.rows.length + ' posts · ' + updated(data.updated), 'small note'));
  if (!data.rows.length) list.append(node('p', data.action === 'local' ?
    'Open a discussion to keep its text here. Download media separately for offline playback.' :
    'No copy on this device. Connect to the server to fetch posts.', 'note'));
  for (const row of data.rows) {
    const item = button('', () => openPost(row.id), 'row');
    item.dataset.id = row.id;
    item.setAttribute('aria-current', String(row.id === current?.id));
    const meta = node('div','','meta');
    meta.append(node('span','r/' + row.subreddit,'sub'));
    if (row.flair) meta.append(node('span',row.flair));
    if (row.comment_count != null) meta.append(node('span',row.comment_count + ' comments'));
    if (known.has(row.id)) meta.append(node('span','Offline','ready'));
    item.append(meta, node('strong',row.title));
    list.append(item);
  }
}
async function loadFeed(key, ticket, refresh = false, pages = 2) {
  if (key === 'offline') {
    paintFeed({key, target:'On this device', action:'local', rows:[...known.values()]});
    return;
  }
  const match = /^feed-([a-z0-9_]{2,21})-(hot|top|new|rising)$/.exec(key);
  const data = await local(key);
  if (ticket !== view) return;
  if (data && !refresh) paintFeed({...data, key});
  const copy = refresh ? null : await cached(key);
  if (ticket !== view) return;
  if (copy) { paintFeed({...copy, key}); return; }
  if (match || data?.action === 'search') {
    const req = match ? {action:'feed', target:match[1], sort:match[2], pages} : {action:'search',target:data.target};
    if (!data) paintFeed({...req, key, rows:[]});
    const result = await sync(req,'Fetching posts on the server', ticket);
    if (result) paintFeed({...result, key});
    else if (data && ticket === view) paintFeed({...data,key});
  }
}
function comments(post) {
  const root = node('section','','comments');
  const bar = node('div','','actions');
  const list = node('div');
  const items = post.comments || [];
  const count = items.length + (post.comment_count > items.length ? ' of ' + post.comment_count : '') +
    (items.length === 1 && !(post.comment_count > 1) ? ' comment cached' : ' comments cached');
  const sort = node('select');
  sort.setAttribute('aria-label','Sort cached comments');
  for (const name of ['Top','Newest','Oldest','Most replies']) sort.add(new Option(name,name));
  sort.value = localStorage.commentOrder || 'Top';
  const tree = new Map();
  for (const item of items) {
    if (!tree.has(item.parent_id)) tree.set(item.parent_id, []);
    tree.get(item.parent_id).push(item);
  }
  const render = () => {
    localStorage.commentOrder = sort.value;
    const visited = new Set();
    function rank(item) {
      if (sort.value === 'Most replies') return -(tree.get(item.id)?.length || 0);
      if (sort.value === 'Top') return item.score == null ? Infinity : -item.score;
      const date = Date.parse(item.created);
      return isNaN(date) ? Infinity : date * (sort.value === 'Oldest' ? 1 : -1);
    }
    function append(parent, id, depth) {
      for (const item of (tree.get(id) || []).sort((a,b) => rank(a)-rank(b))) {
        if (visited.has(item.id)) continue;
        visited.add(item.id);
        const box = node('details');
        box.open = true;
        const summary = node('summary',item.author || '[deleted]');
        const stats = [item.score != null ? item.score + ' pts' : '',item.created ? new Date(item.created).toLocaleDateString() : ''].filter(Boolean);
        summary.append(node('span','  ' + stats.join(' · ')));
        box.append(summary, node('p',strip(item.body)));
        parent.append(box);
        append(depth < 5 ? box : parent, item.id, depth+1);
      }
    }
    list.replaceChildren();
    append(list, post.id, 0);
  };
  sort.onchange = render;
  bar.append(node('h2',count), sort);
  if (post.comment_count == null || post.comment_count > items.length) bar.append(button('Download more', () => updatePost('more')));
  root.append(bar,list);
  render();
  return root;
}
async function downloadMedia(asset, control) {
  const path = '/files/' + asset.name;
  control.disabled = true;
  control.textContent = 'Saving…';
  try {
    const result = await fetch(path);
    if (result.status !== 200) throw Error('Could not download file.');
    await (await files).put(path, result);
    control.textContent = 'Available offline';
    status('Media saved on this device.');
  } catch {
    control.disabled = false;
    control.textContent = 'Retry offline save';
    status('Check your connection and free space.', true);
  }
}
async function paintPost(post) {
  current = post;
  const content = $('#content');
  const actions = node('div','','actions');
  const meta = node('div','','meta');
  meta.append(node('span','r/' + post.subreddit,'sub'), node('span',updated(post.opened)),node('span', known.has(post.id) ? 'Text offline' : 'Server copy', 'ready'));
  content.replaceChildren(meta,node('h1',post.title),actions);
  const body = node('div');
  actions.append(button('Refresh discussion', () => updatePost('post')));
  if (post.hint && !post.assets?.length) actions.append(button('Fetch media', () => updatePost('media'),'primary'));
  if (!post.hint && !post.article && post.link_url && !/https:\/\/(www\.)?reddit\.com\//i.test(post.link_url)) {
    actions.append(button('Fetch article', () => updatePost('article')));
  }
  if (post.body) body.append(node('p',strip(post.body)));
  if (post.article) body.append(node('h3',post.article.title),node('p',strip(post.article.body)));
  content.append(body,comments(post));
  for (const row of document.querySelectorAll('.row')) {
    row.setAttribute('aria-current',String(row.dataset.id === post.id));
    if (row.dataset.id === post.id && known.has(post.id) && !row.querySelector('.ready')) {
      row.querySelector('.meta').append(node('span','Offline','ready'));
    }
  }
  for (const asset of post.assets || []) {
    const path = '/files/' + asset.name;
    const saved = await (await files).match(path);
    const media = node(asset.kind === 'image' ? 'img' : asset.kind === 'audio' ? 'audio' : 'video');
    if (media.tagName !== 'IMG') { media.controls = true; media.playsInline = true; media.preload = 'metadata'; }
    else media.alt = post.title;
    media.src = path;
    const control = button(saved ? 'Available offline' : 'Save offline · ' + (asset.size/1048576).toFixed(1) + ' MB', () => downloadMedia(asset,control));
    control.disabled = Boolean(saved);
    body.append(media,control);
  }
}
async function updatePost(action) {
  const labels = {post:'Fetching discussion',more:'Checking additional replies',article:'Fetching article text',media:'Downloading media on the server'};
  const data = await sync({action,target:current.id},labels[action]);
  if (data) await paintPost(data);
}
async function readPost(id, ticket) {
  const saved = await local(id);
  if (ticket !== view) return;
  if (saved?.opened) await paintPost(saved);
  else $('#content').replaceChildren(node('p','Looking for a cached discussion…','note'));
  if (saved && !navigator.onLine) return;
  const post = await cached(id);
  if (ticket !== view) return;
  if (post?.opened) {
    if (!saved || JSON.stringify(saved) !== JSON.stringify(post)) await paintPost(post);
    await inventory();
    return;
  }
  if (saved) return;
  const data = await sync({action:'post',target:id},'Fetching discussion on the server',ticket);
  if (data) await paintPost(data);
  else if (view === ticket) $('#content').replaceChildren(node('p','No cached discussion available.','note'),button('Try again',route));
}
async function route() {
  const ticket = ++view;
  status('');
  current = null;
  const key = location.hash.slice(1);
  const post = /^t3_[a-z0-9]+$/.test(key);
  document.body.classList.toggle('reading',post);
  $('#reader').scrollTop = 0;
  try {
    if (post) {
      if (!feed) await loadFeed(localStorage.lastFeed || 'feed-popular-hot',ticket);
      if (ticket === view) await readPost(key,ticket);
    } else {
      locationKey = /^(offline|feed-[a-z0-9_-]+)$/.test(key) ? key : 'feed-popular-hot';
      $('#content').replaceChildren(node('h1','Choose a post'),node('p','Opened discussions stay on this device for offline reading.','note'));
      $('#feed').scrollTop = 0;
      await loadFeed(locationKey,ticket);
      if (ticket === view && !narrow.matches && feed?.rows?.length) {
        const first = feed.rows.find(row=>known.has(row.id) || index.recent.some(r=>r.id===row.id));
        if (first) {
          const preview = await cached(first.id);
          if (ticket === view && preview?.opened) await paintPost(preview);
        }
      }
    }
  } catch (e) { if (ticket === view) status(e.message,true); }
}
$('#search').onsubmit = async event => {
  event.preventDefault();
  const value = $('#query').value.trim();
  const match = /^(?:r\s+|\/?r\/)([a-z0-9_]{2,21})\/?$/i.exec(value);
  if (match) { $('#query').value = ''; community(match[1].toLowerCase()); return; }
  if (!navigator.onLine) {
    const rows = [...known.values()].filter(p=>JSON.stringify(p).toLowerCase().includes(value.toLowerCase()));
    ++view;
    document.body.classList.remove('reading');
    paintFeed({key:'offline',target:'Offline matches',action:'local',rows});
    return;
  }
  const result = await sync({action:'search',target:value},'Searching Reddit on the server',++view);
  if (result) go('feed-' + result.slug);
};
$('#back').onclick = () => go(feed?.key || 'home');
$('#shelf').onclick = () => go('offline');
$('#sort').onchange = e => community(feed.target,e.target.value);
$('#refresh').onclick = () => loadFeed(feed.key, ++view, true, feed.pages || 2);
$('#more').onclick = () => loadFeed(feed.key, ++view, true, feed.pages + 1);
window.addEventListener('keydown', e => {
  if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'l') {
    e.preventDefault(); $('#query').focus(); $('#query').select();
  }
  if (e.key === 'Escape' && document.body.classList.contains('reading')) $('#back').click();
});
window.addEventListener('hashchange', route);
window.addEventListener('offline', () => connection(false));
window.addEventListener('online', () => { connection(true); void catalog(); });
if ('serviceWorker' in navigator) navigator.serviceWorker.register('/sw.js').catch(() => status('Offline startup unavailable.',true));
catalog().then(route).catch(e=>status(e.message,true));

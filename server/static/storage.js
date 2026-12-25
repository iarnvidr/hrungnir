'use strict';
const MiB=1024*1024;
const formatSize=n=>n>=MiB ? (n/MiB).toFixed(1)+' MB' : n ? Math.ceil(n/1024)+' KB' : '0 KB';
const textLimit=()=>Number(prefs.textLimit || 512)*MiB;
const mediaLimit=()=>Number(prefs.mediaLimit || 0)*MiB;
const totalSize=entries=>Array.from(entries.values()).reduce((a,b)=>a+b,0);
let sequence=Promise.resolve();
function exclusive(fn) {
  // Coordinate writes made by the installed app and other tabs on this origin.
  const next=()=>navigator.locks ? navigator.locks.request('hrungnir-device',fn) : fn();
  sequence=sequence.then(next,next);
  return sequence;
}
function protectedPosts() {
  return new Set([selected,...tabs.map(t=>t.id),...JSON.parse(localStorage.readerPrefs || '{}').tabs?.map(t=>t.id) || []]);
}
function recordSizes(entries) {
  localStorage.discussionSizes=JSON.stringify([...entries]);
}
let indexed=false;
async function sizes() {
  await inventory;
  const entries=new Map(JSON.parse(localStorage.discussionSizes || '[]'));
  if (!indexed) {
    for (const id of entries.keys()) if (!known.has(id)) entries.delete(id);
    // Migrate old snapshots once, using cache insertion order for legacy data.
    const cache=await device;
    for (const id of known) {
      if (entries.has(id)) continue;
      const response=await cache.match(api+id);
      if (response) entries.set(id,(await response.blob()).size);
    }
    recordSizes(entries);
    indexed=true;
  }
  return entries;
}
function storageChanged() {
  $('#count').textContent=known.size;
  if (current) {
    const badge=$('#content .meta .ready');
    if (badge) badge.textContent=known.has(current.id)?'Text offline':'Server copy';
  }
  markRow();
}
async function removeText(entries,ids) {
  const cache=await device;
  for (const id of ids) {
    await cache.delete(api+id);
    entries.delete(id);
    known.delete(id);
    hot.delete(id);
  }
  recordSizes(entries);
  storageChanged();
  if (ids.length && feed?.key==='offline') void loadFeed('offline');
}
function candidates(entries,limit,id='',size=0) {
  const keep=protectedPosts();
  let projected=totalSize(entries)-(entries.get(id)||0)+size;
  const remove=[];
  for (const [key,bytes] of entries) {
    if (projected<=limit) break;
    if (key===id || keep.has(key)) continue;
    remove.push(key);
    projected-=bytes;
  }
  return {remove,fits:projected<=limit};
}
async function cachePost(post,manual=false) {
  const id=post.id;
  if (!post.opened || (!manual && prefs.manual && !known.has(id))) return;
  await exclusive(async()=>{
    const entries=await sizes();
    const body=new Blob([JSON.stringify(post)],{type:'application/json'});
    const {remove,fits}=candidates(entries,textLimit(),id,body.size);
    if (!fits) {
      status('Discussion cache full. Close tabs or increase the limit in Settings.',true);
      return;
    }
    // Only evict after a successful write so quota failures preserve old data.
    await (await device).put(api+id,new Response(body));
    entries.set(id,body.size);
    known.add(id);
    await removeText(entries,remove);
    if (manual) status('Discussion saved on this device.');
  });
}
async function fileSizes() {
  const cache=await files, entries=new Map();
  for (const req of await cache.keys()) {
    const response=await cache.match(req);
    if (response) entries.set(new URL(req.url).pathname,Number(response.headers.get('Content-Length')) || (await response.blob()).size);
  }
  return entries;
}
async function saveFile(path,response,title) {
  // Never evict manually saved media. The gateway supplies the exact length.
  const bytes=Number(response.headers.get('Content-Length'));
  await exclusive(async()=>{
    const cache=await files;
    if (await cache.match(path)) return;
    if (mediaLimit() && (!bytes || totalSize(await fileSizes())+bytes>mediaLimit())) {
      await response.body?.cancel();
      throw Error('Media limit reached. Free space or change the limit in Settings.');
    }
    await cache.put(path,response);
    localStorage.setItem('saved:'+path,title || '');
  });
}
function chooseFiles(show) {
  $('#rows').hidden=show;
  $('#file-list').hidden=!show;
  $('#offline-media').setAttribute('aria-pressed',String(show));
  $('#offline-text').setAttribute('aria-pressed',String(!show));
  $('#feed').classList.toggle('show-files',show);
  $('#options').hidden=show;
  $('#file-list').replaceChildren();
  if (show) void listFiles();
}
async function removeFile(cache,path) {
  await cache.delete(path);
  localStorage.removeItem('saved:'+path);
  for (const b of document.querySelectorAll('.save-files')) {
    if (!b.paths?.includes(path)) continue;
    b.disabled=false;
    b.textContent='Save offline';
  }
}
async function listFiles() {
  const entries=await fileSizes();
  const list=$('#file-list');
  list.replaceChildren(node('p',entries.size ? entries.size+' files · '+formatSize(totalSize(entries)) : 'Choose Save offline on a post to keep media here.','note'));
  for (const [path,size] of entries) {
    const name=path.slice('/files/'.length);
    const ext=name.split('.').pop();
    const kind=/^(mp4|webm)$/.test(ext)?'video':/^(mp3|m4a|ogg)$/.test(ext)?'audio':'image';
    const title=localStorage.getItem('saved:'+path) || name;
    const media=node('div'), entry=node('section');
    entry.append(node('strong',title),node('div',kind+' · '+formatSize(size),'small'));
    const play=button('View',()=>{
      if (media.childElementCount) {
        media.replaceChildren();
        play.textContent='View';
      } else {
        showAssets(media,{title,assets:[{name,kind}]});
        play.textContent='Hide';
      }
    });
    const remove=button('Remove',async()=>{
      if (!confirm('Remove this offline file from your device?')) return;
      await exclusive(async()=>removeFile(await files,path));
      await listFiles();
    });
    entry.append(play,remove,media);
    list.append(entry);
  }
}
function displayUsage(kind,entries,limit,noun) {
  const bytes=totalSize(entries), meter=$('#'+kind+'-meter');
  meter.hidden=!limit;
  meter.max=limit || 1;
  meter.value=bytes;
  $('#'+kind+'-used').textContent=entries.size+' '+noun+(entries.size===1?'':'s')+' · '+formatSize(bytes)+
    (limit && bytes>limit?' · over limit':'');
}
async function usage() {
  try {
    const entries=await exclusive(sizes);
    displayUsage('text',entries,textLimit(),'discussion');
    const keep=protectedPosts();
    $('#trim').disabled=![...entries.keys()].some(id=>!keep.has(id));
    const media=await fileSizes();
    displayUsage('media',media,mediaLimit(),'file');
    $('#clear-files').disabled=!media.size;
  } catch { $('#cache-message').textContent='Storage is unavailable in this browser.'; }
}
function bindStorage() {
  $('#offline-text').onclick=()=>chooseFiles(false);
  $('#offline-media').onclick=()=>chooseFiles(true);
  for (const n of [64,128,256,512,1024,2048]) $('#text-limit').add(new Option(n+' MB',n));
  for (const n of [0,128,256,512,1024,2048,4096]) $('#media-limit').add(new Option(n?n+' MB':'Device space',n));
  function settings() {
    $('#mode').value=prefs.manual?'manual':'auto';
    $('#warm').disabled=!!prefs.manual;
    $('#warm').checked=!prefs.manual && !!prefs.warm;
    $('#text-limit').value=textLimit()/MiB;
    $('#media-limit').value=mediaLimit()/MiB;
  }
  $('#settings').onclick=()=>{
    settings();
    $('#cache-message').textContent='';
    $('#preferences').showModal();
    $('#preferences').scrollTop=0;
    void usage();
  };
  $('#mode').onchange=()=>{
    prefs.manual=$('#mode').value==='manual';
    if (prefs.manual) prefs.warm=false;
    persist();
    settings();
  };
  $('#text-limit').onchange=async e=>{
    const limit=Number(e.target.value);
    await exclusive(async()=>{
      const entries=await sizes();
      const {remove}=candidates(entries,limit*MiB);
      if (remove.length && !confirm('Remove '+remove.length+' oldest closed discussions from this device to fit the new limit?')) return;
      prefs.textLimit=limit;
      persist();
      await removeText(entries,remove);
    });
    settings();
    await usage();
  };
  $('#media-limit').onchange=e=>{
    prefs.mediaLimit=Number(e.target.value);
    persist();
    void usage();
  };
  $('#trim').onclick=async()=>{
    if (!confirm('Clear closed discussions from this device? Open tabs and media will stay.')) return;
    await exclusive(async()=>{
      const entries=await sizes(), keep=protectedPosts();
      await removeText(entries,[...entries.keys()].filter(id=>!keep.has(id)));
    });
    await usage();
  };
  $('#clear-files').onclick=async()=>{
    if (!confirm('Remove all offline media from this device? Server copies will stay.')) return;
    await exclusive(async()=>{
      const cache=await files;
      for (const req of await cache.keys()) await removeFile(cache,new URL(req.url).pathname);
    });
    if (!$('#file-list').hidden) await listFiles();
    await usage();
  };
}

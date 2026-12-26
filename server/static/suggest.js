'use strict';

// Also cover newer communities, regional spellings and common topic names.
// This is a local lookup. No query or keystroke is sent to the server.
const topics = new Map([
  ['soccer','football futbol premier league champions league'],
  ['Games','gaming video games videogames'], ['gaming','video games videogames'],
  ['worldnews','international news global news current events'],
  ['geopolitics','international relations foreign policy'],
  ['Denmark','danmark dansk danish'], ['copenhagen','københavn kobenhavn'],
  ['europe','europa european union'], ['travel','travelling traveling tourism'],
  ['solotravel','solo trips backpacking'], ['JapanTravel','japan holidays'],
  ['homelab','home server networking'], ['selfhosted','home server self hosting'],
  ['buildapc','pc building computer hardware'], ['rust','rust programming'],
  ['programming','coding software engineering'], ['LocalLLaMA','local ai llm models'],
  ['ChatGPT','openai ai chatbot'], ['OpenAI','artificial intelligence'],
  ['ClaudeAI','anthropic'], ['StableDiffusion','ai images'], ['SteamDeck','handheld gaming'],
  ['BaldursGate3','bg3'], ['Helldivers','helldivers 2'], ['MapPorn','maps cartography'],
  ['EarthPorn','landscape photography'], ['Fauxmoi','pop culture'], ['formula1','f1 racing'],
  ['nba','basketball'], ['nfl','american football'], ['movies','films cinema']
]);
let directory, loading, activeOption=-1, searchDraft='';
let seed=[], discovered=[], syncingNames, lastDirectoryRefresh=0;
const prefix=/^(?:r\s+|\/?r\/)/i;
const validName=/^[a-z0-9_]{2,21}$/i;
const deviceListings=new Map();
function noteListing(key) {
  const sub=/^feed-([a-z0-9_]{2,21})-(hot|new|top|rising)(?:-\w+)?$/.exec(key);
  if (sub && (sub[2]==='hot' || !deviceListings.has(sub[1]))) deviceListings.set(sub[1],key);
}
const normalizeName=name=>name.toLowerCase().replace(/[\s_]+/g,'');

function rebuildDirectory() {
  const combined=new Map();
  for (const name of [...discovered,...seed]) combined.set(name.toLowerCase(),name);
  directory=[...combined.values()];
  send(directory.join('\n'));
  core.set_directory();
  if (document.activeElement===$('#query') && activeOption<0) refreshSuggestions();
}
function acceptDirectory(data) {
  if (!Array.isArray(data?.names) || !data.names.every(n=>typeof n==='string' && validName.test(n))) return false;
  if (data.names.length!==discovered.length || data.names.some((name,i)=>name!==discovered[i])) {
    discovered=data.names;
    rebuildDirectory();
  }
  return true;
}
async function syncDirectory() {
  if (syncingNames || (lastDirectoryRefresh && document.hidden) || Date.now()-lastDirectoryRefresh<15*60000) return;
  syncingNames=true;
  try {
    const saved=await local('communities');
    if (saved) acceptDirectory(saved);
    if (!navigator.onLine) return;
    const result=await request(api+'communities');
    if (acceptDirectory(result)) {
      lastDirectoryRefresh=Date.now();
      await store('communities',result);
    }
  } catch { /* The bundled and last successful directories work offline. */ }
  finally { syncingNames=false; }
}

function loadDirectory() {
  if (loading) return;
  loading=fetch('/communities.txt').then(async response=>{
    if (!response.ok) throw Error();
    const names=(await response.text()).trim().split('\n');
    if (!names.every(name=>validName.test(name))) throw Error();
    seed=names;
    rebuildDirectory();
  }).catch(error=>{
    loading=null; // Recent, starred and topic matches still work.
    console.warn('Community directory unavailable',error.message);
  });
}
function matchesFor(query) {
  const q=normalizeName(query);
  const hits=new Map();
  function add(name,rank,reason='') {
    if (!name || !validName.test(name)) return;
    const id=name.toLowerCase();
    const previous=hits.get(id);
    if (!previous || rank<previous.rank) hits.set(id,{name,rank,reason});
  }
  function personal(name,priority,why) {
    if (!name) return;
    const key=normalizeName(name);
    if (key===q) add(name,priority,why);
    else if (key.startsWith(q)) add(name,10+priority,why);
    else if (q.length>=3 && key.includes(q)) add(name,30+priority,why);
  }
  for (const name of prefs.stars || []) personal(name,0,'Starred');
  for (const tab of prefs.communities || []) personal(tab.name,1,'Open');
  for (const f of index.feeds) if (f.action==='feed') personal(f.target,2,'Recent');
  for (const p of index.recent) personal(p.subreddit,3,'Recent');
  for (const name of deviceListings.keys()) personal(name,4,'Cached');
  for (const row of feed?.rows || []) personal(row.subreddit,4,'In this feed');
  for (const name of ['popular','all',...topics.keys()]) {
    const key=normalizeName(name);
    if (key===q) add(name,5);
    else if (key.startsWith(q)) add(name,16);
    else if (q.length>=3 && topics.get(name)?.split(' ').some(word=>normalizeName(word).startsWith(q))) {
      const exact=topics.get(name).split(' ').some(word=>normalizeName(word)===q);
      add(name,exact?15:24,'Related');
    }
  }
  if (q && directory) {
    send(q);
    const count=core.suggest();
    const pairs=new Uint32Array(core.memory.buffer,core.matches_ptr(),count);
    for (let i=0;i<count;i+=2) {
      const bucket=pairs[i+1];
      add(directory[pairs[i]],[5,16,34,40][bucket],bucket===3?'Similar':'');
    }
  }
  return [...hits.values()].sort((a,b)=>a.rank-b.rank).slice(0,7);
}
function closeSuggestions() {
  activeOption=-1;
  $('#suggestions').hidden=true;
  $('#query').setAttribute('aria-expanded','false');
  $('#query').removeAttribute('aria-activedescendant');
}
function communityMode(only) {
  closeSuggestions();
  const field=$('#query'), form=$('#search');
  if (only && !form.classList.contains('communities-only')) {
    searchDraft=field.value;
    field.value='';
  } else if (!only && form.classList.contains('communities-only')) field.value=searchDraft;
  form.classList.toggle('communities-only',only);
  field.placeholder=only?'Type a subreddit or topic':'Search or r games';
  field.setAttribute('aria-label',only?'Find a subreddit':'Search Reddit or open a community');
  $('#scope').hidden=only;
  $('#search > button').textContent=only?'Open':'Go';
}
function openCommunity(name) {
  const id=name.toLowerCase();
  const existing=prefs.communities?.find(t=>t.name.toLowerCase()===id);
  if (!navigator.onLine && !existing) {
    if (deviceListings.has(id)) go(deviceListings.get(id));
    else status('Connect to load r/'+name+'. No listing is cached on this device.',true);
    return;
  }
  if (existing) go(existing.key);
  else community(name);
}
function pickSuggestion(name) {
  closeSuggestions();
  $('#query').value='';
  $('#query').blur();
  dismissPanel();
  openCommunity(name);
}
function submitSuggestion(value) {
  const only=$('#search').classList.contains('communities-only');
  const chosen=activeOption>=0 && !$('#suggestions').hidden ? $('#suggestions').children[activeOption] : null;
  if (chosen) { pickSuggestion(chosen.dataset.name); return true; }
  closeSuggestions();
  if (!only) return false;
  const name=value.replace(prefix,'').replace(/\/$/,'');
  if (validName.test(name)) pickSuggestion(name);
  else {
    const first=name && matchesFor(name)[0];
    if (first) pickSuggestion(first.name);
    else $('#query').reportValidity();
  }
  return true;
}
function refreshSuggestions() {
  const field=$('#query'), box=$('#suggestions'), value=field.value.trimStart();
  const only=$('#search').classList.contains('communities-only');
  const term=value.replace(prefix,'').trim().replace(/\/$/,'');
  closeSuggestions();
  if ((!value && !only) || (!only && !prefix.test(value) && $('#scope').value) ||
      (!term && !value) || term.length>32 || /[^\p{L}\d_ ]/u.test(term)) return;
  const hits=matchesFor(term);
  if (!hits.length) return;
  const q=normalizeName(term);
  box.replaceChildren(...hits.map(({name,reason},i)=>{
    const option=button('',()=>pickSuggestion(name));
    option.dataset.name=name;
    option.id='suggestion-'+i;
    option.setAttribute('role','option');
    option.setAttribute('aria-selected','false');
    option.tabIndex=-1;
    const label=node('span','r/');
    const start=name.toLowerCase().indexOf(q);
    if (q && start>=0) label.append(name.slice(0,start),node('strong',name.slice(start,start+q.length)),name.slice(start+q.length));
    else label.append(name);
    option.append(label);
    const hint=document.body.classList.contains('disconnected') ?
      (deviceListings.has(name.toLowerCase())?'Cached':'Needs network') : reason;
    if (hint) option.append(node('span',hint,'small'));
    option.onmousedown=e=>e.preventDefault();
    return option;
  }));
  box.hidden=false;
  box.scrollTop=0;
  field.setAttribute('aria-expanded','true');
}
function bindSuggestions() {
  void syncDirectory();
  window.addEventListener('online',syncDirectory);
  document.addEventListener('visibilitychange',syncDirectory);
  setInterval(syncDirectory,15*60000);
  const input=$('#query'), box=$('#suggestions');
  input.onfocus=()=>{ loadDirectory(); refreshSuggestions(); };
  input.oninput=()=>{ loadDirectory(); refreshSuggestions(); };
  // Focus can precede WebAssembly startup or be retained across a reload.
  // Warm from the installed shell without blocking the first feed.
  if ('serviceWorker' in navigator) navigator.serviceWorker.ready.then(loadDirectory);
  if (document.activeElement===input) input.onfocus();
  $('#scope').addEventListener('change',closeSuggestions);
  input.onkeydown=e=>{
    if (e.isComposing || box.hidden) return;
    if (e.key==='Escape') {
      e.preventDefault(); e.stopPropagation(); closeSuggestions(); return;
    }
    const step=e.key==='ArrowDown'?1:e.key==='ArrowUp'?-1:0;
    if (!step) return;
    e.preventDefault();
    const options=box.children;
    if (activeOption>=0) options[activeOption].setAttribute('aria-selected','false');
    activeOption=activeOption<0 ? (step>0?0:options.length-1) : (activeOption+options.length+step)%options.length;
    const option=options[activeOption];
    option.setAttribute('aria-selected','true');
    input.setAttribute('aria-activedescendant',option.id);
    option.scrollIntoView({block:'nearest'});
  };
  document.addEventListener('pointerdown',e=>{ if (!e.target.closest('#search')) closeSuggestions(); });
  document.addEventListener('focusin',e=>{ if (!e.target.closest('#search')) closeSuggestions(); });
}

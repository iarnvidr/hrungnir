'use strict';
let generation = 0, batch = 0;
let waitingFeed=null;
function applyWaitingFeed() {
  if (!waitingFeed || waitingFeed.key!==feed?.key || selected) return;
  const update=waitingFeed;
  waitingFeed=null;
  paintFeed(update);
  if ($('#status .show-posts')) status('');
}
const community = (name,sort='hot',period='day') => go('feed-'+name.toLowerCase()+'-'+sort+(sort==='top' && period!=='day' ? '-'+period : ''));
function navigation() {
  const names = new Set([...(prefs.stars || []),'popular','games','soccer',
    ...index.feeds.filter(f=>f.action==='feed').map(f=>f.target)]);
  if (feed?.action==='feed') names.add(feed.target);
  const recent = index.feeds.filter(f=>f.action==='search').slice(0,8);
  const searches = () => recent.map(f=>button(f.target,()=>go('feed-'+f.slug)));
  for (const id of ['#communities','#feeds']) {
    $(id).replaceChildren(...Array.from(names, name=>{
      const b = button((prefs.stars?.includes(name)?'★ ':'')+'r/'+name,()=>community(name));
      b.setAttribute('aria-current',String(feed?.target===name));
      return b;
    }));
  }
  $('#feeds').append(...searches());
  $('#history').replaceChildren(...searches());
  $('#history-title').hidden = !recent.length;
  $('#recent').replaceChildren(...index.recent.slice(0,12).map(row=>{
    const b = button(row.title,()=>go(row.id));
    b.title = row.title;
    return b;
  }));
}
function markRow(id) {
  for (const row of document.querySelectorAll('.row')) {
    if (id && row.dataset.id!==id) continue;
    row.setAttribute('aria-current',String(row.dataset.id===selected));
    if (!known.has(row.dataset.id)) row.querySelector('.ready')?.remove();
    if (known.has(row.dataset.id) && !row.querySelector('.ready')) row.querySelector('.meta').append(node('span','Offline','ready'));
  }
}
function filterRows() {
  phoneState();
  const rows = selectRows(0,$('#filter').value,$('#flair').value);
  const list = $('#rows');
  const fragment = document.createDocumentFragment();
  const compact = prefs.compact ?? phone.matches;
  const order = feed.sort ? $('#sort').selectedOptions[0].textContent+' · ' : '';
  const detail = feed.partial ? ' · Loading more…' : feed.updated ? ' · '+updated(feed.updated) : '';
  const info=node('div',order+rows.length/3+' posts'+detail,'small note');
  fragment.append(info);
  if ($('#filter').value || $('#flair').value) {
    info.append(button('Clear filters',()=>{
      $('#filter').value=$('#flair').value='';
      filterRows();
    },'inline'));
  }
  if (!rows.length) fragment.append(node('p',feed.empty || 'No matching posts.','note'));
  for (let i=0;i<rows.length;i+=3) {
    const row = feed.rows[rows[i]];
    const item = button('',()=>go(row.id),'row');
    item.dataset.id = row.id;
    const meta = node('div','','meta');
    if (feed.action!=='feed' || row.subreddit.toLowerCase()!==feed.target.toLowerCase()) meta.append(node('span','r/'+row.subreddit,'sub'));
    if (row.collection || row.flair) meta.append(node('span',row.collection || row.flair));
    if (row.comment_count!=null) meta.append(node('span',row.comment_count+' comments'));
    if (row.hint) meta.append(node('span',row.hint));
    item.append(meta,node('strong',row.title));
    if (!compact && row.excerpt) item.append(node('span',strip(row.excerpt),'excerpt'));
    fragment.append(item);
    if (!compact && (row.hint || row.assets?.length)) {
      const area = node('div','','preview');
      preview(area,row);
      fragment.append(area);
    }
  }
  list.replaceChildren(fragment);
  markRow();
}
function preview(area,row) {
  const show = () => {
    const holder = node('div');
    area.replaceChildren(button('Hide preview',()=>preview(area,row)),holder);
    showAssets(holder,row);
  };
  if (row.assets?.length) {
    area.replaceChildren(button('Preview '+(row.hint || 'media'),show),saveFiles(row));
  } else {
    const fetch = async save => {
      area.replaceChildren(node('span','Fetching '+row.hint+'…','small'));
      try {
        const post = await sync({action:'media',target:row.id});
        row.assets = post.assets;
        if (save) {
          preview(area,row);
          area.querySelector('.save-files').click();
        } else show();
      } catch(e) { preview(area,row); status(e.message,true); }
    };
    area.replaceChildren(button('Load '+row.hint,()=>fetch(false)),button('Save offline',()=>fetch(true)));
  }
}
function showLibrary() {
  paintFeed({key:'library',action:'local',target:'Library',rows:Object.values(library).sort((a,b)=>b.saved-a.saved),
    empty:'Save an open discussion to add it to your library.'});
}
function paintFeed(data) {
  waitingFeed=null;
  const same = feed?.key===data.key;
  const state=trackCommunity(data);
  $('#offline-view').hidden=data.key!=='offline';
  $('#prepare').hidden=data.key==='offline';
  if (data.key!=='offline' && data.rows.length && !data.partial) lastListing=data;
  if (!same || data.key!=='offline') chooseFiles(false);
  feed = data;
  if (data.action!=='local') localStorage.browseKey=data.key;
  localStorage.lastFeed = data.key;
  const sub = data.action==='feed', localView = data.action==='local';
  if (!same) {
    $('#feed').scrollTop = 0;
    $('#filter').value = state?.filter || '';
  }
  $('#heading').textContent = (sub?'r/':data.sub?'r/'+data.sub+' · ':'')+data.target;
  $('#favorite').hidden = !sub;
  $('#favorite').textContent = prefs.stars?.includes(data.target) ? '★' : '☆';
  $('#scope option[value=here]').disabled = !sub && !data.sub;
  $('#scope option[value=here]').textContent = sub || data.sub ? 'r/'+(data.sub || data.target) : 'This feed';
  if ($('#scope').selectedOptions[0].disabled) $('#scope').value='';
  $('#sort').hidden = localView;
  const sorts = sub ? ['hot','new','top','rising'] : ['relevance','new','top','comments'];
  $('#sort').replaceChildren(...sorts.map(k=>new Option(k[0].toUpperCase()+k.slice(1),k)));
  $('#sort').value = data.sort || sorts[0];
  $('#period').hidden = !sub || data.sort!=='top';
  $('#period').value = data.period || 'day';
  $('#refresh').hidden = data.key==='offline';
  $('#more').hidden = !sub || !data.pages || data.pages>=5 || !!data.partial;
  const group = $('#flair');
  const active = same ? group.value : state?.flair || '';
  const groups = [...new Set(data.rows.map(r=>r.collection || r.flair).filter(Boolean))].sort();
  group.hidden = !groups.length;
  group.replaceChildren(new Option(data.key==='library'?'All collections':'All flairs',''),...groups.map(g=>new Option(g,g)));
  if (groups.includes(active)) group.value=active;
  $('#density').textContent = (prefs.compact ?? phone.matches)?'Preview':'Compact';
  $('#media-controls').hidden = localView || !data.rows.some(r=>r.hint);
  $('#auto-scope').value = sub && !prefs.autoAll ? 'here':'all';
  $('#auto-scope option[value=here]').disabled = !sub;
  $('#auto').checked = !!(prefs.autoAll || (sub && prefs.auto?.includes(data.target)));
  buildIndex(0,data.rows);
  filterRows();
  if (!same && state?.scroll) $('#feed').scrollTop=state.scroll;
  navigation();
  if (!data.partial && !$('#media-controls').hidden && $('#auto').checked && navigator.onLine) void batchMedia();
}
async function loadFeed(key,force=false,pages=2,automatic=false) {
  if (key!==feed?.key) saveFeedPosition();
  const ticket = ++generation;
  stopBatch();
  try {
    if (key==='library') {
      const saved = await local('library');
      if (ticket!==generation) return;
      if (saved && !Object.keys(library).length) library=saved;
      showLibrary();
      if (navigator.onLine) {
        const version = library, fresh = await request(api+'library');
        if (fresh && version===library && ticket===generation) {
          library=fresh;
          showLibrary();
          await store('library',fresh);
        }
      }
      return;
    }
    if (key==='offline') {
      await inventory;
      const rows = [];
      const ids = [...known];
      for (let i=0;i<ids.length;i+=6) {
        if (ticket!==generation) return;
        const group = await Promise.all(ids.slice(i,i+6).map(local));
        rows.push(...group.filter(row=>row?.opened));
      }
      if (ticket===generation) paintFeed({key,action:'local',target:'On this device',rows:rows.sort((a,b)=>b.opened-a.opened),
        empty:'Open a discussion to keep its text here.'});
      return;
    }
    let data = await local(key);
    if (ticket!==generation) return;
    if (data && !force) {
      paintFeed({...data,key});
      if (data.rows.every(row=>'excerpt' in row) || !navigator.onLine || $('#auto').checked) return;
    }
    const match = /^feed-([a-z0-9_]{2,21})-(hot|top|new|rising)(?:-(hour|week|month|year|all))?$/.exec(key);
    if (!force && !match) {
      const copy = await request(api+key);
      if (copy) {
        await store(key,copy);
        if (ticket===generation) paintFeed({...copy,key});
        return;
      }
    }
    if (ticket!==generation) return;
    const req = match ? {action:'feed',target:match[1],sort:match[2],period:match[3]||'day',pages} :
      data && {action:'search',target:data.target,sort:data.sort,sub:data.sub};
    if (!req) throw Error('No cached listing for this address.');
    if (!data && !(feed?.key===key && feed.rows.length))
      paintFeed({...req,key,rows:[],partial:true,empty:'Loading posts…'});
    if (force) refreshAttempts.set(key,Date.now());
    if (!automatic) status('Fetching posts on the server…');
    const result = await sync(req,match && !force ? page=>{
      if (ticket===generation && feed?.key===key && !feed.rows.length)
        paintFeed({...page,key});
    }:undefined);
    if (ticket===generation) {
      const previous = feed?.key===key ? feed.rows : [];
      const anchor = previous.length ? capturePosition($('#feed'),'.row') : null;
      const sameSize=!feed?.partial && feed?.pages===result.pages;
      const ids = new Set(previous.map(row=>row.id));
      const added=result.rows.filter(row=>!ids.has(row.id)).length;
      const label=added+' new '+(added===1?'post':'posts');
      // The server can replace the whole ranking. Keep the current copy
      // on screen until the reader wants to move back to the top.
      if (automatic && anchor && (added || !result.rows.some(row=>row.id===anchor.id))) {
        waitingFeed={...result,key};
        if (!selected) notice(button(added?'Show '+label:'Show updated feed',()=>{
          $('#feed').scrollTop=0;
          applyWaitingFeed();
        },'inline show-posts'));
        return;
      }
      if (!automatic && !selected) status('');
      paintFeed({...result,key});
      anchor?.restore();
      if (force && previous.length && !selected && sameSize) {
        if (added) notice(button(label+' · Go to top',()=>{
          $('#feed').scrollTop=0;
          status('');
        },'inline'));
        else if (!automatic) notice('Feed up to date');
      }
    }
  } catch(e) {
    if (ticket!==generation) return;
    if (feed?.key===key && feed.partial) {
      feed.partial=false;
      feed.empty='No cached posts. Refresh to try again.';
      filterRows();
    }
    if (!automatic && !selected) status(e.message,true);
  }
}
async function search(target,sub='',sort='relevance') {
  const ticket = ++generation, page = view;
  status('Searching on the server…');
  try {
    const result = await sync({action:'search',target,sub,sort});
    if (ticket!==generation || page!==view) return;
    index.feeds = [result,...index.feeds.filter(f=>f.slug!==result.slug)].slice(0,36);
    if (feed?.key==='feed-'+result.slug) feed=null;
    go('feed-'+result.slug);
  } catch(e) { if (ticket===generation && page===view) status(e.message,true); }
}
function stopBatch() {
  batch++;
  $('#batch').textContent='Fetch all media';
  $('#batch-status').textContent='';
}
async function batchMedia() {
  const ticket = ++batch;
  const rows = feed.rows.filter(r=>r.hint && !r.assets?.length);
  $('#batch').textContent='Stop';
  let done=0, failed=0;
  for (const row of rows) {
    if (batch!==ticket) return;
    $('#batch-status').textContent = 'Fetching '+(done+1)+' / '+rows.length;
    try {
      const result = await sync({action:'media',target:row.id});
      row.assets = result.assets;
      if (ticket!==batch) return;
      const el = $('#rows .row[data-id="'+CSS.escape(row.id)+'"]');
      if (el?.nextElementSibling?.matches('.preview')) preview(el.nextElementSibling,row);
      if (current?.id===row.id && !current.assets?.length) paintPost({...current,assets:row.assets});
    } catch { failed++; }
    done++;
  }
  if (ticket!==batch) return;
  stopBatch();
  $('#batch-status').textContent = done ? (done-failed)+' fetched · '+failed+' failed' : 'Media ready on server';
  await store(feed.key,feed);
}
function bindFeed() {
  $('#search').onsubmit = async e=>{
    e.preventDefault();
    const q = $('#query').value.trim(), scope = $('#scope').value;
    if (submitSuggestion(q)) return;
    dismissPanel();
    const match = /^(?:r\s+|\/?r\/)([a-z0-9_]{2,21})\/?$/i.exec(q);
    if (match) { $('#query').value=''; openCommunity(match[1]); return; }
    if (!q) return;
    if (scope==='local' || !navigator.onLine) {
      history.pushState(null,'','#offline');
      ++view;
      selected=current=null;
      document.body.classList.remove('reading');
      renderTabs();
      await loadFeed('offline');
      if (feed?.key==='offline') { chooseFiles(false); $('#filter').value=q; filterRows(); }
    } else await search(q,scope==='here' ? feed?.sub || feed?.target : '');
  };
  $('#filter').oninput = $('#flair').onchange = filterRows;
  $('#sort').onchange = $('#period').onchange = () => feed.action==='search' ?
    search(feed.target,feed.sub,$('#sort').value) : community(feed.target,$('#sort').value,$('#period').value);
  $('#refresh').onclick = () => feed.action==='search' ? search(feed.target,feed.sub,feed.sort) : loadFeed(feed.key,true,feed.pages||2);
  $('#more').onclick = () => loadFeed(feed.key,true,feed.pages+1);
  $('#density').onclick = ()=>{
    prefs.compact=!(prefs.compact ?? phone.matches);
    persist();
    $('#density').textContent=prefs.compact?'Preview':'Compact';
    filterRows();
  };
  $('#favorite').onclick = ()=>{
    const stars = new Set(prefs.stars);
    if (stars.has(feed.target)) stars.delete(feed.target); else stars.add(feed.target);
    prefs.stars=[...stars]; persist();
    $('#favorite').textContent = stars.has(feed.target)?'★':'☆';
    navigation();
  };
  $('#batch').onclick = () => $('#batch').textContent==='Stop' ? stopBatch() : batchMedia();
  $('#auto-scope').onchange = ()=>{
    $('#auto').checked = !!($('#auto-scope').value==='all' ? prefs.autoAll : prefs.auto?.includes(feed.target));
  };
  $('#auto').onchange = ()=>{
    const enabled = $('#auto').checked;
    if ($('#auto-scope').value==='all') prefs.autoAll=enabled;
    else {
      const subs=new Set(prefs.auto);
      if (enabled) subs.add(feed.target); else subs.delete(feed.target);
      prefs.auto=[...subs];
    }
    persist();
    if (enabled) void batchMedia(); else stopBatch();
  };
}

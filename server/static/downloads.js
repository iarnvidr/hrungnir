'use strict';
// A pass is shared by the reader and an explicit offline download.
const filling=new Map(), replyFailures=new Set();
let lastListing, downloading=false, stopping=false;
const incomplete=post=>post.comment_count==null || (post.comments?.length||0)<post.comment_count;
const checkedRecently=(post,deep=false)=>Date.now()-1000*((deep?post.deep_checked:post.expanded)||0)<6*3600000;
function replyControl(post) {
  const running=filling.has(post.id);
  const title=running?'Loading replies…':replyFailures.has(post.id)?'Retry loading replies':
    checkedRecently(post)?'Check again':'Load remaining replies';
  const control=button(title,()=>void loadReplies(current).catch(()=>{}),'more-replies');
  control.disabled=running || !navigator.onLine;
  if (checkedRecently(post)) control.title='Reddit may not return every comment.';
  return control;
}
function renderReplies(post) {
  const old=$('.comments');
  if (current?.id!==post.id || !old) return;
  const find=old.querySelector('input');
  const focus=find && find===document.activeElement;
  const anchor=capturePosition($('#reader'),'details > summary');
  current=post;
  old.replaceWith(comments(post,old,anchor?.id));
  $('#content .meta .stamp').textContent=updated(post.opened);
  anchor?.restore();
  if (focus) {
    const input=$('.comments input');
    input.focus({preventScroll:true});
    input.setSelectionRange(find.selectionStart,find.selectionEnd);
  }
}
function loadReplies(post,{pack=false,deep=false,automatic=false}={}) {
  const id=post.id;
  const active=filling.get(id);
  if (active) {
    if (pack) active.pack=true;
    if (deep) active.deep=true;
    return active.promise;
  }
  const task={pack,deep};
  filling.set(id,task);
  replyFailures.delete(id);
  function refreshControl() {
    if (current?.id===id) $('.more-replies')?.replaceWith(replyControl(current));
  }
  refreshControl();
  task.promise=(async()=>{
    const proceed=()=>incomplete(post) && navigator.onLine && (task.pack ? !stopping :
      current?.id===id && (!automatic || prefs.autoReplies!==false));
    const pass=async(sort,branches=false)=>{
      const req={action:'expand',target:id,sort};
      if (branches) req.deep=true;
      post=await sync(req);
      if (current?.id===id) renderReplies(post);
    };
    if (!pack || !checkedRecently(post)) {
      for (const sort of ['new','top','old','controversial','best']) {
        if (!proceed()) break;
        if (sort==='best' && task.deep) break;
        await pass(sort);
      }
    }
    // A pack can join an in-flight read, even during the last ranking.
    if (task.deep && proceed() && !checkedRecently(post,true)) await pass('best',true);
    return post;
  })().catch(error=>{
    replyFailures.add(id);
    throw error;
  }).finally(()=>{
    filling.delete(id);
    refreshControl();
  });
  return task.promise;
}
function scheduleReplies(post,ticket) {
  // Avoid starting work for a discussion the reader skips straight past.
  setTimeout(()=>{
    if (ticket===view && current?.id===post.id && navigator.onLine &&
        prefs.autoReplies!==false && incomplete(current) && !checkedRecently(current))
      void loadReplies(current,{automatic:true}).catch(()=>{});
  },650);
}
function pick(container,value,title,checked=false) {
  const label=node('label'), box=node('input');
  box.type='checkbox';
  box.value=value;
  box.checked=checked;
  label.append(box,node('span',title));
  container.append(label);
}
function openDownloads() {
  const dialog=$('#pack');
  if (!downloading) {
    const subs=$('#community-picks'), posts=$('#post-picks');
    subs.replaceChildren();
    posts.replaceChildren();
    const listing=feed?.key==='offline'?lastListing:feed;
    const names=[listing?.action==='feed' && listing.target,...(prefs.stars||[]),
      ...(prefs.communities||[]).map(t=>t.name)];
    for (const name of new Set(names.filter(Boolean))) pick(subs,name,'r/'+name);
    const seen=new Set();
    for (const row of [current,...tabs,...(listing?.rows||[]),...Object.values(library)]) {
      if (!row?.id || seen.has(row.id)) continue;
      seen.add(row.id);
      pick(posts,row.id,row.title,current?.id===row.id);
    }
    if (!seen.size) posts.append(node('p','Open a feed or save posts to choose them here.','small'));
  }
  dialog.showModal();
  dialog.scrollTop=downloading?dialog.scrollHeight:0;
}
function checked(selector) {
  return Array.from(document.querySelectorAll(selector+' input:checked'),el=>el.value);
}
async function downloadSelection() {
  if (downloading) return;
  const report=$('#pack-report'), meter=$('#pack-meter'), issues=$('#pack-issues');
  const names=new Set([...checked('#community-picks'),...$('#communities-list').value.split(/[\s,]+/)]
    .filter(Boolean).map(s=>s.toLowerCase().replace(/^\/?r\//,'')));
  const ids=new Map(checked('#post-picks').map(id=>[id,$('#post-picks input[value="'+id+'"]').nextElementSibling.textContent]));
  const limit=Number($('#per-sub').value);
  const deep=$('#pack-depth').value==='deep', articles=$('#pack-articles').checked;
  const images=$('#pack-images').checked, video=$('#pack-video').checked;
  const wanted=kind=>kind==='image'?images:kind==='media'?images||video:video;
  if (!names.size && !ids.size) { report.textContent='Choose a subreddit or post first.'; return; }
  if ([...names].some(s=>!/^[a-z0-9_]{2,21}$/.test(s))) { report.textContent='Check your subreddit names.'; return; }
  if (!navigator.onLine) { report.textContent='Reconnect to download.'; return; }
  downloading=true;
  stopping=false;
  $('#choices').disabled=true;
  $('#start-pack').hidden=$('#view-pack').hidden=issues.hidden=meter.hidden=true;
  $('#stop-pack').hidden=false;
  $('#pack-issues ul').replaceChildren();
  const issue=text=>{
    issues.hidden=false;
    $('#pack-issues ul').append(node('li',text));
  };
  const saved=new Set();
  const partial=new Set();
  let failed=0, done=0, fileCount=0, articleCount=0;
  try {
    for (const name of names) {
      if (stopping || !navigator.onLine) break;
      report.textContent='Fetching r/'+name+'…';
      try {
        const listing=await sync({action:'feed',target:name,sort:'hot',period:'day',pages:limit>25?3:2});
        for (const row of listing.rows.slice(0,limit)) ids.set(row.id,row.title);
        if (listing.rows.length<limit) issue('r/'+name+' returned '+listing.rows.length+' posts.');
      } catch(e) { failed++; issue('r/'+name+' · '+e.message); }
    }
    meter.value=0;
    meter.max=ids.size||1;
    meter.hidden=!ids.size;
    for (const [id,title] of ids) {
      if (stopping || !navigator.onLine) break;
      report.textContent=(done+1)+' of '+ids.size+' · '+title;
      try {
        let post=await sync({action:'open',target:id});
        if (!stopping && incomplete(post) && !checkedRecently(post,deep)) {
          try { post=await loadReplies(post,{pack:true,deep}); }
          catch(e) { post=hot.get(id)||post; issue(title+' · '+e.message); }
        }
        try {
          if (!stopping && articles && !post.hint && !post.assets?.length && !post.article &&
              /^https:\/\//.test(post.link_url) && !/^https:\/\/(www\.)?reddit\.com\//i.test(post.link_url))
            post=await sync({action:'article',target:id});
          if (!stopping && post.hint && wanted(post.hint) && !post.assets?.length)
            post=await sync({action:'media',target:id});
          for (const asset of post.assets||[]) {
            if (stopping || !wanted(asset.kind)) continue;
            await saveAsset('/files/'+asset.name,post.title);
            fileCount++;
          }
        } catch(e) {
          failed++;
          issue(title+' · Linked content · '+e.message);
        }
        // Manual mode needs an explicit write. A successful request alone
        // does not prove that the browser has room for this discussion.
        if (!known.has(id)) await cachePost(post,true);
        const copy=await (await device).match(api+id);
        const stored=copy && await copy.json();
        if (!stored?.opened || stored.opened!==post.opened ||
            stored.comments?.length!==post.comments?.length || stored.article?.body!==post.article?.body ||
            stored.assets?.length!==post.assets?.length) throw Error('Could not save the latest copy. Check device space.');
        saved.add(id);
        if (articles && stored.article?.body) articleCount++;
        if (incomplete(stored)) {
          partial.add(id);
          issue(title+' · '+(stored.comments?.length||0)+' of '+(stored.comment_count??'unknown')+' comments');
        }
      } catch(e) { failed++; issue(title+' · '+e.message); }
      meter.value=++done;
    }
    for (const id of saved) {
      if (!await (await device).match(api+id)) {
        saved.delete(id);
        partial.delete(id);
        failed++;
        issue(ids.get(id)+' · Evicted. Increase the discussion limit in Settings.');
      }
    }
    report.textContent=(stopping || !navigator.onLine?'Stopped · ':'')+saved.size+' of '+ids.size+' posts offline'+
      (partial.size?' · '+partial.size+' with partial comments':'')+(articleCount?' · '+articleCount+' articles':'')+
      (fileCount?' · '+fileCount+' files':'')+(failed?' · '+failed+' failed':'');
  } catch(e) { report.textContent='Download interrupted. '+e.message; }
  finally {
    downloading=false;
    $('#choices').disabled=$('#start-pack').hidden=false;
    $('#stop-pack').hidden=true;
    $('#view-pack').hidden=!saved.size;
    if (feed?.key==='offline' && !selected) void loadFeed('offline');
    if (!$('#pack').open) status(report.textContent,!!failed);
  }
}
function bindDownloads() {
  $('#plan').onclick=$('#prepare').onclick=openDownloads;
  $('#start-pack').onclick=downloadSelection;
  $('#stop-pack').onclick=()=>{stopping=true; $('#pack-report').textContent='Stopping after this request…';};
  $('#view-pack').onclick=()=>{ $('#pack').close(); go('offline'); };
  $('#auto-replies').checked=prefs.autoReplies!==false;
  $('#auto-replies').onchange=e=>{
    prefs.autoReplies=e.target.checked;
    persist();
    if (current && prefs.autoReplies) scheduleReplies(current,view);
  };
  window.addEventListener('online',()=>{ if (current) scheduleReplies(current,view); });
}

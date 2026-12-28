'use strict';
function strip(value) {
  return (value || '').replace(/\.buffering-track-fill\s*\{[^}]*\}\s*Sorry, something went wrong when loading this video\.\s*View in app/g,'[Video unavailable]');
}
function richText(value) {
  const p = node('p'), text = strip(value);
  let start=0;
  // Do not navigate to third parties or load remote embeds in the PWA.
  for (const match of text.matchAll(/\[([^\[\]\n]+)\]\s*\(\s*(https?:\/\/[^\s)]+)\s*\)|(https?:\/\/[^\s<>]+)/gi)) {
    const url = match[2] || match[3];
    let parsed;
    try { parsed = new URL(url); } catch { continue; }
    p.append(text.slice(start,match.index));
    const thread = /(^|\.)reddit\.com$/.test(parsed.hostname) && parsed.pathname.match(/\/comments\/([a-z0-9]+)\//i);
    const link = button(match[1]?.trim() || parsed.hostname+parsed.pathname,
      thread ? ()=>go('t3_'+thread[1]) : ()=>copyLink(url),'inline');
    link.title = (thread?'Open discussion':'Copy link')+' · '+url;
    p.append(link);
    start=match.index+match[0].length;
  }
  p.append(text.slice(start));
  return p;
}
async function copyLink(url) {
  try {
    await navigator.clipboard.writeText(url);
    status('Link copied.');
  } catch { status(url); }
}
async function saveAsset(path,title) {
  if (await (await files).match(path)) return;
  const response=await fetch(path,{redirect:'error'});
  if (response.status!==200 || !/^(image|video|audio)\//.test(response.headers.get('Content-Type')||''))
    throw Error('Could not download media.');
  await saveFile(path,response,title);
}
function saveFiles(post) {
  const assets = post.assets;
  const paths = assets.map(a=>'/files/'+a.name);
  const control = button('Save offline · '+(assets.reduce((n,a)=>n+a.size,0)/1048576).toFixed(1)+' MB',async()=>{
    control.disabled = true;
    try {
      for (let i=0;i<paths.length;i++) {
        const path = paths[i];
        control.textContent='Saving '+(i+1)+' / '+paths.length+'…';
        await saveAsset(path,post.title);
      }
      ready();
      status('Media saved on this device.');
    } catch (e) {
      control.disabled=false;
      control.textContent='Retry offline save';
      status(e.message.startsWith('Media limit') ? e.message : 'Could not save media. Check connection and available space.',true);
    }
  },'save-files');
  control.paths=paths;
  function ready() {
    control.disabled=true;
    control.textContent='Available offline';
  }
  files.then(async cache=>{
    for (const path of paths) if (!await cache.match(path)) return;
    ready();
  });
  return control;
}
function showAssets(parent,post) {
  for (const asset of post.assets) {
    const media = node(asset.kind==='image'?'img':asset.kind==='audio'?'audio':'video');
    if (media.tagName==='IMG') media.alt=post.title;
    else { media.controls=true; media.playsInline=true; media.preload='metadata'; }
    media.src='/files/'+asset.name;
    parent.append(media);
  }
}
function updateSave() {
  phoneState();
  const area = $('#save');
  if (!area || !current) return;
  const id = current.id;
  const saved = library[id];
  const change = async (action,collection)=>{
    if (action==='save' && !collection?.trim()) return;
    for (const b of area.children) b.disabled=true;
    try {
      library = await request('/api/sync',{action,target:id,collection});
      await store('library',library);
      if (feed?.key==='library') showLibrary();
      status(action==='save'?'Saved in '+library[id].collection:'Removed from library. Offline copy kept.');
    } catch (e) { status(e.message,true); }
    updateSave();
  };
  area.replaceChildren(button(saved?'Saved · '+saved.collection:'Save post',
    ()=>change('save',prompt('Collection',saved?.collection || 'Reading')),saved?'ready':''));
  if (saved) area.append(button('Remove',()=>change('unsave')));
}
let nextComments;
const unreadReplies = new Map();
function comments(post, previous=null, anchor=null) {
  nextComments?.disconnect();
  const root=node('section','','comments'), bar=node('div','','actions'), list=node('div');
  const items = post.comments || [];
  const pendingIds = unreadReplies.get(post.id);
  const fresh = new Set(items.filter(item=>pendingIds?.has(item.id)).map(item=>item.id));
  const folded = new Set(Array.from(previous?.querySelectorAll('details:not([open])') || [], el=>el.dataset.id));
  let onlyNew = fresh.size>0 && !!previous?.querySelector('.show-new[aria-pressed=true]');
  const total = post.comment_count>items.length ? ' of '+post.comment_count : '';
  const count = node('h2',items.length+total+' comments'+(known.has(post.id)?' offline':''));
  const sort=node('select');
  sort.setAttribute('aria-label','Sort cached comments');
  for (const name of ['Top','Newest','Oldest','Most replies']) sort.add(new Option(name,name));
  sort.value=localStorage.commentOrder || 'Top';
  const filter=node('input');
  filter.type='search';
  filter.placeholder='Find in comments';
  filter.setAttribute('aria-label',filter.placeholder);
  filter.value = previous?.querySelector('input')?.value || '';
  const toggle = button('Collapse all',()=>{
    const expand=toggle.textContent==='Expand all';
    for (const box of list.querySelectorAll('details')) box.open=expand;
    toggle.textContent=expand?'Collapse all':'Expand all';
  });
  if (previous?.querySelector('.collapse')?.textContent==='Expand all') toggle.textContent='Expand all';
  const review = button('',()=>{
    onlyNew=!onlyNew;
    filter.value='';
    render();
  },'show-new');
  review.title='Newly downloaded comments and their parents';
  const clear=button('Mark read',()=>{
    onlyNew=false;
    fresh.clear();
    unreadReplies.delete(post.id);
    review.remove();
    clear.remove();
    render();
  });
  buildIndex(1,items);
  function render() {
    nextComments?.disconnect();
    localStorage.commentOrder=sort.value;
    review.textContent=onlyNew?'All comments':'Show '+fresh.size+' new';
    review.setAttribute('aria-pressed',String(onlyNew));
    let rows = selectRows(1,filter.value,'',sort.selectedIndex);
    if (onlyNew) {
      const keep=new Set(), parents=[];
      for (let i=0;i<rows.length;i+=3) {
        parents.length=rows[i+1];
        parents.push(i);
        if (fresh.has(items[rows[i]].id)) parents.forEach(n=>keep.add(n));
      }
      rows=rows.filter((_,i)=>keep.has(i-i%3));
    }
    const stack=[];
    let i=0;
    list.replaceChildren();
    count.textContent=filter.value ? rows.length/3+' matches' : onlyNew ? fresh.size+' new with context' :
      items.length+total+' comments'+(known.has(post.id)?' offline':'');
    if (!rows.length) list.append(node('p',filter.value?'No matching comments.':'No comments in this copy.','note'));
    const more = button('Show more cached comments',append);
    function append() {
      let end = Math.min(rows.length,i+120);
      if (anchor) {
        const index=rows.findIndex((n,k)=>k%3===0 && items[n].id===anchor);
        end=Math.max(end,Math.min(rows.length,index+120));
        anchor=null;
      }
      const fragment=document.createDocumentFragment();
      for (;i<end;i+=3) {
        const item=items[rows[i]], depth=rows[i+1], replies=rows[i+2];
        const box=node('details');
        box.dataset.id=item.id;
        box.open=onlyNew || (toggle.textContent==='Collapse all' && !folded.has(item.id));
        const summary=node('summary',item.author || '[deleted]');
        if (fresh.has(item.id)) {
          box.className='new-reply';
          summary.append(node('strong',' · New'));
        }
        const stats=[item.score!=null?item.score+' pts':'',item.created?new Date(item.created).toLocaleDateString():'',
          replies?replies+(replies===1?' reply':' replies'):''].filter(Boolean);
        summary.append(node('span','  '+stats.join(' · ')));
        box.append(summary,richText(item.body));
        (stack[Math.min(depth,6)-1] || fragment).append(box);
        stack[depth]=box;
      }
      list.append(fragment);
      if (i===rows.length) { more.remove(); nextComments?.disconnect(); }
      else list.append(more);
    }
    append();
    if (i<rows.length) {
      nextComments=new IntersectionObserver(entries=>{
        if (more.isConnected && entries.some(e=>e.isIntersecting)) append();
      },{root:$('#reader'),rootMargin:'500px'});
      nextComments.observe(more);
    }
  }
  sort.onchange=filter.oninput=render;
  bar.append(count,sort);
  if (fresh.size) bar.append(review,clear);
  if (post.comment_count==null || total) bar.append(replyControl(post));
  if (items.length) {
    const tools=button('Find',()=>{
      bar.classList.toggle('expanded');
      tools.textContent=bar.classList.contains('expanded')?'Done':'Find';
      if (bar.classList.contains('expanded')) filter.focus();
      else { filter.value=''; render(); }
    },'phone');
    if (previous?.querySelector('.expanded')) {
      bar.classList.add('expanded');
      tools.textContent='Done';
    }
    toggle.className='collapse';
    bar.append(tools,toggle,filter);
  }
  root.append(bar,list);
  render();
  return root;
}
async function updatePost(action,save=false,automatic=false) {
  if (!current || (action==='post' && pending.has(JSON.stringify({action,target:current.id})))) return;
  const ticket=view;
  const before=current;
  if (action==='post') refreshAttempts.set(before.id, Date.now());
  const labels={post:'Refreshing discussion',more:'Checking for additional replies',article:'Fetching article text',media:'Fetching media'};
  if (!automatic) status(labels[action]+'…');
  try {
    const post=await sync({action,target:current.id});
    if (ticket!==view) return;
    const knownIds=new Set(before.comments?.map(row=>row.id));
    const added=(post.comments || []).filter(row=>!knownIds.has(row.id));
    if (action==='post' || action==='more') {
      if (action==='post' && added.length) {
        const fresh=unreadReplies.get(post.id) || new Set();
        added.forEach(row=>fresh.add(row.id));
        unreadReplies.set(post.id,fresh);
      }
      if (!automatic) status('');
      const old=$('.comments');
      const anchor=capturePosition($('#reader'),'details > summary');
      current=post;
      old.replaceWith(comments(post,old,anchor?.id));
      $('#content .meta .stamp').textContent=updated(post.opened);
      anchor?.restore();
      if (added.length && action==='post') {
        const show=button('Show '+added.length+' new '+(added.length===1?'comment':'comments'),()=>{
          const review=$('.show-new');
          if (review?.getAttribute('aria-pressed')==='false') review.click();
          $('.comments').scrollIntoView({block:'start'});
          status('');
        },'inline');
        notice(show);
      } else if (!automatic) notice(added.length ? added.length+' additional comments cached' :
        action==='post'?'Discussion up to date':'No additional replies returned');
    } else { status(''); paintPost(post); }
    if (save && post.assets?.length) $('#content .save-files').click();
  } catch(e) { if (ticket===view && !automatic) status(e.message,true); }
}
function paintPost(post) {
  current=post;
  const content=$('#content'), actions=node('div','','actions'), meta=node('div','','meta'), save=node('span');
  save.id='save';
  meta.append(button('r/'+post.subreddit,()=>community(post.subreddit),'inline sub'),node('span',updated(post.opened),'stamp'),
    node('span',known.has(post.id)?'Text offline':'Server copy','ready'));
  content.replaceChildren(meta,node('h1',post.title),actions);
  actions.append(save,button('Refresh discussion',()=>updatePost('post')));
  if (!known.has(post.id)) {
    const keep=button('Keep text offline',async()=>{
      try {
        await cachePost(current,true);
        if (known.has(post.id)) keep.remove();
      } catch { status('Could not save this discussion. Check device storage.',true); }
    },'keep-text');
    actions.append(keep);
  }
  updateSave();
  if (post.permalink) actions.append(button('Copy thread link',()=>copyLink(new URL(post.permalink,'https://www.reddit.com').href)));
  if (post.assets?.length) {
    actions.append(saveFiles(post));
    showAssets(content,post);
  } else if (post.hint) {
    actions.append(button('Load '+post.hint,()=>updatePost('media'),'primary'),button('Save offline',()=>updatePost('media',true)));
  } else if (!post.article && post.link_url && !/^https:\/\/(www\.)?reddit\.com\//i.test(post.link_url)) {
    actions.append(button('Fetch article',()=>updatePost('article'),'article-action'));
  }
  if (post.body) content.append(richText(post.body));
  if (post.article) content.append(node('h3',post.article.title),richText(post.article.body));
  content.append(comments(post));
  markRow();
}

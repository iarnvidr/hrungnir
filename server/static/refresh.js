'use strict';
const refreshAttempts = new Map();

function notice(content) {
  const box=$('#status');
  const message=typeof content==='string'?node('span',content):content;
  box.replaceChildren(message);
  box.hidden=false;
  box.classList.remove('error');
  box.classList.add('update-notice');
  setTimeout(()=>{ if (box.contains(message)) status(''); },7000);
}

function capturePosition(pane,selector) {
  if (pane.scrollTop<=0) return null;
  const edge=pane.getBoundingClientRect().top;
  const row=Array.from(pane.querySelectorAll(selector)).find(el=>{
    const rect=el.getBoundingClientRect();
    return rect.bottom>edge && rect.height;
  });
  const id=row?.closest('[data-id]')?.dataset.id;
  if (!id) return null;
  const offset=row.getBoundingClientRect().top-edge;
  const focused=pane.contains(document.activeElement)?document.activeElement.closest('[data-id]')?.dataset.id:null;
  return {id,restore(){
    const next=pane.querySelector('[data-id="'+CSS.escape(id)+'"]');
    if (next) pane.scrollTop+=next.getBoundingClientRect().top-pane.getBoundingClientRect().top-offset;
    if (focused) {
      const el=pane.querySelector('[data-id="'+CSS.escape(focused)+'"]');
      (el?.querySelector('summary')||el)?.focus({preventScroll:true});
    }
  }};
}

function checkActive(now=Date.now()) {
  if (document.hidden || !navigator.onLine || pending.size || $('dialog[open]') ||
      document.activeElement?.matches('input,textarea,[contenteditable]') ||
      !getSelection()?.isCollapsed || [...document.querySelectorAll('audio,video')].some(el=>!el.paused)) return;
  const post=!!selected;
  if (post ? !current : feed?.action!=='feed' || $('#batch').textContent==='Stop') return;
  const minutes=Number($(post?'#post-minutes':'#feed-minutes').value);
  if (!minutes) return;
  const key=post?current.id:feed.key;
  const stamp=Number(post?current.opened:feed.updated)*1000 || 0;
  if (now-Math.max(stamp,refreshAttempts.get(key)||0)<minutes*60000) return;
  if (post) return updatePost('post',false,true);
  return loadFeed(key,true,feed.pages||2,true);
}

function bindPull(pane,post,hint) {
  let start=null;
  const available=()=>navigator.onLine && (post ? current && current.id===selected : feed?.action==='feed');
  function cancel() {
    start=null;
    hint.hidden=true;
  }
  pane.addEventListener('touchstart',event=>{
    cancel();
    if (pane.scrollTop>0 || !available() || event.touches.length!==1 ||
        event.target.closest('input,button:not(.row),select,a,video,audio,textarea,[contenteditable]') ||
        !getSelection()?.isCollapsed) return;
    const touch=event.touches[0];
    start={x:touch.clientX,y:touch.clientY,view,generation,armed:false};
  },{passive:true});
  pane.addEventListener('touchmove',event=>{
    if (!start) return;
    if (event.touches.length!==1 || pane.scrollTop>0) return cancel();
    const dy=event.touches[0].clientY-start.y, dx=Math.abs(event.touches[0].clientX-start.x);
    if (dy<0 || (dx>8 && dx>dy)) return cancel();
    if (event.cancelable && dy>0) event.preventDefault();
    start.armed=dy>=78;
    hint.hidden=dy<12;
    hint.classList.toggle('ready',start.armed);
    hint.textContent=start.armed?'Release to refresh':'Pull to refresh';
  },{passive:false});
  pane.addEventListener('touchcancel',cancel);
  pane.addEventListener('touchend',event=>{
    const trigger=start?.armed && start.view===view && (post || start.generation===generation) &&
      available() && pane.scrollTop<=0 && !event.touches.length;
    cancel();
    if (!trigger) return;
    if (event.cancelable) event.preventDefault();
    if (post) void updatePost('post');
    else void loadFeed(feed.key,true,feed.pages||2);
  },{passive:false});
}

function bindRefresh() {
  $('#feed').addEventListener('scroll',()=>{
    if ($('#feed').scrollTop<=0 && !selected) applyWaitingFeed();
  },{passive:true});
  for (const [kind,initial] of [['feed',10],['post',5]]) {
    const select=$('#'+kind+'-minutes');
    const choices=[0,1,5,10,15,30,60];
    for (const n of choices) select.add(new Option(n?n+' min':'Off',String(n)));
    const key=kind+'Minutes';
    select.value=String(choices.includes(prefs[key])?prefs[key]:initial);
    select.onchange=()=>{ prefs[key]=Number(select.value); persist(); };
  }
  const hint=node('div');
  hint.id='pull-hint';
  hint.hidden=true;
  hint.setAttribute('role','status');
  document.body.append(hint);
  bindPull($('#feed'),false,hint);
  bindPull($('#reader'),true,hint);
  setInterval(()=>checkActive(),15000);
  document.addEventListener('visibilitychange',()=>checkActive());
  window.addEventListener('online',()=>checkActive());
}

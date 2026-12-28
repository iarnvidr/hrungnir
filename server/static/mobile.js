'use strict';
const phone = matchMedia('(max-width:740px)');
const paths = {
  'phone-back':'M20 12H4m7-7-7 7 7 7',
  'phone-search':'M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0m-2 5 6 6',
  options:'M3 7h5m4 0h9M3 17h10m4 0h4M8 5h4v4H8zM13 15h4v4h-4z',
  jump:'M3 4h18v13H10l-6 4v-4H3zM8 9h8m-8 4h5',
  bookmark:'M6 3h12v18l-6-4-6 4z',
  'post-menu':'M5 11a1 1 0 1 0 0 2 1 1 0 0 0 0-2m7 0a1 1 0 1 0 0 2 1 1 0 0 0 0-2m7 0a1 1 0 1 0 0 2 1 1 0 0 0 0-2',
  browse:'M3 4h18v16H3zM7 8h10M7 12h10M7 16h6',
  collection:'M4 4v16M9 4v16M14 5l6 14',
  downloads:'M12 3v12m-5-5 5 5 5-5M4 15v5h16v-5',
  switcher:'M3 5h18M3 12h18M3 19h18',
  configure:'M9 3h6l.6 3 2 1.2 2.8-.8 2 4-2.4 2v2l2 2-2.5 4-3-1-2 1-.5 2h-5l-.8-2.7-2-1-2.7.7-2-4 2.5-2v-2l-2-2 2.5-4 2.8 1 2-1zM15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0'
};
function phoneState() {
  const local = feed?.action==='local';
  const label = selected ? (current?'r/'+current.subreddit:'Discussion') : $('#heading').textContent;
  $('#context').textContent = label;
  $('#context').setAttribute('aria-label',label+' · Choose community');
  $('#bookmark').setAttribute('aria-pressed',String(!!library[selected]));
  $('#bookmark').setAttribute('aria-label',library[selected]?'Edit saved post':'Save post');
  for (const id of ['jump','bookmark','post-menu']) $('#'+id).disabled = !current;
  const destination = local ? (feed.key==='offline'?'downloads':'collection') : 'browse';
  for (const b of $('#dock').children) b.setAttribute('aria-current',String(destination===b.id));
  const filtered = $('#filter').value || $('#flair').value;
  $('#options').classList.toggle('active',!!filtered);
  $('#options').setAttribute('aria-label',filtered?'Feed options, filters active':'Feed options');
}

// Temporarily present the same controls in a modal on narrow screens. This
// keeps input, queue progress, focus targets and tab handlers in one place.
const moved = [];
function restoreControls() {
  if ($('#controls #search')) communityMode(false);
  $('#panel').classList.remove('drawer');
  if ($('#controls #tabs')) $('#tabs').hidden=!tabs.length;
  for (const [marker,element] of moved.splice(0)) marker.replaceWith(element);
  $('#controls').replaceChildren();
}
function dismissPanel() {
  if ($('#panel').open) $('#panel').close();
  restoreControls();
}
function panel(title,build) {
  dismissPanel();
  const slot = $('#controls');
  $('#panel-title').textContent=title;
  function move(selector) {
    const element=$(selector), marker=document.createComment(selector);
    element.replaceWith(marker);
    moved.push([marker,element]);
    slot.append(element);
  }
  build(slot,move);
  $('#panel').showModal();
  $('#panel').scrollTop=0;
}
function chooseCommunity(focus=false,only=false) {
  panel(only?'Find a subreddit':'Find posts',(slot,move)=>{
    communityMode(only);
    move('#search');
    move('nav');
  });
  if (focus) { $('#query').focus(); $('#query').select(); }
}
function saveFeedPosition() {
  if (!feed || feed.action!=='feed' || !$('#feed').offsetWidth) return;
  const tab=prefs.communities?.find(t=>t.key===feed.key);
  if (!tab) return;
  Object.assign(tab,{scroll:$('#feed').scrollTop,filter:$('#filter').value,flair:$('#flair').value});
  persist();
}
function trackCommunity(data) {
  if (data.action!=='feed') return;
  const list=prefs.communities ||= [];
  let tab=list.find(t=>t.name===data.target);
  if (tab?.key!==data.key) {
    const entry={name:data.target,key:data.key,sort:data.sort,period:data.period};
    if (tab) list.splice(list.indexOf(tab),1,entry);
    else list.push(entry);
    persist();
    tab=entry;
  }
  return tab;
}
function showTabs() {
  panel('Tabs',(slot,move)=>{
    $('#panel').classList.add('drawer');
    const choices=node('div','','tab-choices'), subs=node('div','','sub-tabs');
    choices.setAttribute('role','group');
    choices.setAttribute('aria-label','Tab list');
    const postList=$('#tabs');
    const empty=node('p','Open a discussion to keep a tab here.','note empty-posts');
    function choose(posts) {
      postList.hidden=!posts || !tabs.length;
      empty.hidden=!posts || !!tabs.length;
      subs.hidden=posts;
      find.textContent=posts?'Find a post':'Find a subreddit';
      for (const [b,on] of [[postsButton,posts],[subsButton,!posts]]) b.setAttribute('aria-pressed',String(on));
    }
    const postsButton=button('Posts',()=>choose(true));
    const subsButton=button('Subreddits',()=>choose(false));
    choices.append(postsButton,subsButton);
    slot.append(choices);
    move('#tabs');
    slot.append(empty,subs);
    function draw() {
      const list=prefs.communities || [];
      subs.replaceChildren(...list.map((tab,i)=>{
        const row=node('div');
        const open=button('r/'+tab.name,()=>go(tab.key));
        open.append(node('span',tab.sort+(tab.sort==='top'?' · '+tab.period:''),'small'));
        open.setAttribute('aria-current',String(tab.key===feed?.key));
        const close=button('×',()=>{
          list.splice(i,1);
          for (const t of tabs) if (t.feedKey===tab.key) delete t.feedKey;
          persist();
          draw();
          if (localStorage.browseKey===tab.key) localStorage.browseKey=list[i]?.key || list.at(-1)?.key || 'home';
          if (tab.key===feed?.key) {
            if (selected) {
              feed=null;
              localStorage.lastFeed=list[i]?.key || list.at(-1)?.key || 'offline';
            } else go(list[i]?.key || list.at(-1)?.key || 'offline');
          }
        });
        close.setAttribute('aria-label','Close r/'+tab.name);
        row.append(open,close);
        return row;
      }));
      if (!list.length) subs.append(node('p','Open a subreddit to keep it here.','note'));
    }
    draw();
    const find=button('',()=>chooseCommunity(true,!subs.hidden),'find-community');
    slot.append(find);
    choose(!!selected || !prefs.communities?.length);
  });
}
function feedOptions() {
  if (!feed) return;
  panel('Feed options',(slot,move)=>{
    if (feed.action!=='local') {
      slot.append(node('h2','Order'));
      move('#sort'); move('#period');
    }
    move('#refresh');
    if (feed.key!=='offline') slot.append(button('Download for offline…',()=>{
      dismissPanel();
      openDownloads();
    }));
    if (!$('#favorite').hidden) {
      const pin=button(prefs.stars?.includes(feed.target)?'Unstar community':'Star community',()=>{
        $('#favorite').click(); dismissPanel();
      });
      slot.append(pin);
    }
    slot.append(node('h2','Show posts'));
    move('#filters');
    slot.append(button('Reset filters',()=>{
      $('#filter').value=$('#flair').value='';
      filterRows();
      dismissPanel();
    }));
    if (!$('#media-controls').hidden) {
      slot.append(node('h2','Media on the server'));
      move('#media-controls');
      slot.append(node('p','Auto fetches media as you load posts. Use Save offline to keep a file on this device.','small'));
    }
  });
}
function discussionMenu() {
  if (!current) return;
  panel('Discussion',slot=>{
    const proxy = (label,target)=>button(label,()=>{ dismissPanel(); target.click(); });
    for (const control of document.querySelectorAll('#content > .actions button:not(.primary)')) {
      if (!navigator.onLine && !control.matches('.save-files') && !control.textContent.startsWith('Copy')) continue;
      if (control.disabled || control.matches('#save button:first-child')) continue;
      slot.append(proxy(control.textContent,control));
    }
    slot.append(node('h2','Reader'),proxy('Settings',$('#settings')));
  });
}
function bindMobile() {
  for (const [id,d] of Object.entries(paths)) {
    const icon=document.createElementNS('http://www.w3.org/2000/svg','svg');
    icon.setAttribute('viewBox','0 0 24 24');
    icon.setAttribute('aria-hidden','true');
    const path=document.createElementNS(icon.namespaceURI,'path');
    path.setAttribute('d',d); icon.append(path);
    $('#'+id).prepend(icon);
  }
  $('#panel').onclose=()=>{ if (!$('#panel').open) restoreControls(); };
  for (const d of document.querySelectorAll('dialog')) d.addEventListener('click',event=>{
    if (event.target!==d) return;
    const rect=d.getBoundingClientRect();
    if (event.clientY<rect.top || event.clientY>rect.bottom || event.clientX<rect.left || event.clientX>rect.right) d.close();
  });
  phone.addEventListener('change',dismissPanel);
  window.addEventListener('pagehide',saveFeedPosition);
  $('#phone-search').onclick=()=>chooseCommunity(true);
  $('#context').onclick=()=>chooseCommunity(true,true);
  $('#options').onclick=feedOptions;
  $('#phone-back').onclick=()=>$('#back').click();
  $('#jump').onclick=()=>$('.comments')?.scrollIntoView({block:'start'});
  $('#bookmark').onclick=()=>$('#save button')?.click();
  $('#post-menu').onclick=discussionMenu;
  $('#browse').onclick=()=>{
    if (feed && feed.action!=='local') $('#feed').scrollTop=0;
    else go(localStorage.browseKey || 'home');
  };
  $('#collection').onclick=()=>$('#library').click();
  $('#downloads').onclick=()=>$('#shelf').click();
  $('#switcher').onclick=showTabs;
  $('#configure').onclick=()=>$('#settings').click();
  phoneState();
}

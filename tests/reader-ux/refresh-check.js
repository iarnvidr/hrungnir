async (page)=>{
  await page.setViewportSize({width:1280,height:900});
  await page.evaluate(()=>localStorage.clear());
  await page.reload();
  const check=(ok,what)=>{if(!ok)throw new Error(what)};
  await page.waitForFunction(()=>document.querySelectorAll('.thread-item').length===28);
  await page.locator('#subreddit-input').fill('soccer');
  await page.locator('#browse-submit').click();
  await page.waitForFunction(()=>!document.querySelector('#browse-submit').disabled);
  const simulate=minutes=>page.evaluate(n=>{
    if(!window.realClock)window.realClock=Date.now;
    Date.now=()=>window.realClock()+60000*n;
    window.dispatchEvent(new Event('focus'));
  },minutes);
  const feeds=()=>page.evaluate(()=>window.__ux.calls.filter(c=>c.command==='fetch_subreddit').length);
  const posts=()=>page.evaluate(()=>window.__ux.calls.filter(c=>c.command==='fetch_thread'&&c.args.refresh).length);
  const prior=await feeds();
  await page.evaluate(async()=>{ await document.fonts.ready; await new Promise(resolve=>setTimeout(resolve,300)) });
  await page.evaluate(async()=>{
    document.querySelector('.thread-open').focus();
    window.scrollTo(0,600); await new Promise(resolve=>setTimeout(resolve,300));
    const el=Array.from(document.querySelectorAll('.thread-item')).find(el=>el.getBoundingClientRect().bottom>80);
    window.expected=[el.dataset.threadId,el.getBoundingClientRect().top,scrollY];
    window.__ux.threads.unshift({...window.__ux.threads[0],id:'t3_added',title:'New post'});
  });
  await simulate(9);
  check(await feeds()===prior,'too early');
  await simulate(11);
  check(await feeds()===prior+1,'no feed check');
  await page.waitForFunction(()=>document.querySelector('[data-thread-id="t3_added"] img'));
  check(await page.evaluate(()=>Math.abs(document.querySelector('.thread-item[data-thread-id="'+window.expected[0]+'"]').getBoundingClientRect().top-window.expected[1])<4),'thumbnail arrival moved the visible post');
  await simulate(12);
  check(await feeds()===prior+1,'repeated');
  await page.locator('.thread-item[data-thread-id="t3_article"] .thread-open').click();
  await page.waitForFunction(()=>window.__ux.posts.has('t3_article'));
  await page.evaluate(()=>window.__ux.releasePost('t3_article'));
  await page.waitForFunction(()=>document.querySelector('.discussion-refresh'));
  await simulate(16);
  check(await posts()===0,'early comment fetch');
  await simulate(18);
  check(await posts()===1,'missing timed refresh');
  await page.waitForFunction(()=>document.querySelector('.show-new'));
  check(await page.evaluate(()=>document.querySelector('.show-new').textContent==='Show 1 new'),'new label');
  await page.evaluate(()=>{
    const input=document.querySelector('#comment-refresh-minutes');
    input.value='0';
    input.dispatchEvent(new Event('change'));
  });
  await simulate(90);
  check(await posts()===1,'off failed');
  await page.evaluate(()=>window.dispatchEvent(new KeyboardEvent('keydown',{key:'r',metaKey:true,cancelable:true})));
  check(await posts()===2,'manual shortcut');
  check(await feeds()===prior+1,'hidden feed fetched');
  await page.evaluate(()=>{ Date.now=window.realClock; localStorage.clear(); });
  return {passed:['timer boundaries','no duplicate','scroll preserved','new nested reply','off','cmd+r','inactive feed']};
}

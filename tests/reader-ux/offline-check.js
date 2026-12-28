async page => {
  const check = (ok, message) => { if (!ok) throw new Error(message); };
  await page.setViewportSize({width:1280,height:900});
  await page.evaluate(() => localStorage.clear());
  await page.reload();
  await page.waitForFunction(() => document.querySelectorAll('.thread-item').length === 28);
  await page.evaluate(() => {
    const {threads,search} = window.__ux;
    const post = threads.find(row => row.id === 't3_discussion');
    const replies = Array.from({length:5}, (_,i) => ({
      id:i ? 't1_next'+i : 't1_parent', parent_id:i ? 't1_parent' : post.id, body:'Reply '+i,
    }));
    search.rankingPages = [2,3,3,3,3].map(n => replies.slice(0,n));
    search.offlineListing = [post];
    search.commentPage = {thread:{...post,comments_status:'partial_proxy',comments:replies},added:2};
  });
  await page.locator('.thread-item[data-thread-id="t3_discussion"] .thread-open').click();
  await page.waitForFunction(() => window.__ux.posts.has('t3_discussion'));
  await page.evaluate(() => window.__ux.releasePost('t3_discussion'));
  await page.waitForFunction(() => document.querySelector('.comments-header')?.textContent === '1 of 5 downloaded');
  await page.waitForFunction(() => window.__ux.calls.filter(c=>c.command==='fetch_comment_listing').length===5);
  check(await page.evaluate(() => {
    const {calls, search, threads} = window.__ux;
    const post = threads.find(t=>t.id==='t3_discussion');
    search.offlineCapture = {...post,comments_status:'partial_proxy',comments:search.commentPage.thread.comments.slice(0,3)};
    search.focusedCommentIds = ['t1_parent'];
    return document.querySelector('#auto-replies').checked &&
      document.querySelectorAll('#discussion-comments .comment').length===3 &&
      !calls.some(c=>c.command==='fetch_comment_page') &&
      calls.filter(c=>c.command==='fetch_comment_listing').map(c=>c.args.sort).join()==='new,top,old,controversial,best';
  }), 'Default reading should merge five rankings and skip branch requests.');
  await page.locator('.header-tools summary').click();
  await page.locator('#offline-open').click();
  check(await page.evaluate(() => document.querySelector('#offline-depth').value==='deep' &&
    document.querySelector('#offline-posts input:checked')?.value==='t3_discussion'), 'Current post should be selected for comprehensive saving.');
  await page.locator('#offline-names').fill('space, r/space, soccer');
  await page.locator('#offline-start').click();
  await page.waitForFunction(()=>document.querySelector('#offline-report').textContent.includes('1 of 1 posts offline'));
  check(await page.evaluate(() => {
    const {calls,search:{packed}} = window.__ux;
    return packed?.comments.length===5 && calls.filter(c=>c.command==='save_offline_post').length===1 &&
      calls.filter(c=>c.command==='fetch_comment_listing').length===5 &&
      calls.filter(c=>c.command==='fetch_comment_page').length===1 &&
      !calls.some(c=>c.command==='fetch_thread' && c.args.include_media===true);
  }), 'Comprehensive should upgrade recent rankings without fetching linked content.');
  await page.locator('#offline-view').click();
  await page.waitForFunction(()=>!document.querySelector('#library-panel').hidden);
  await page.evaluate(()=>localStorage.clear());
  return {passed:['progressive reading','six-hour ranking reuse','deduplicated offline selection','deep replies','text without media']};
}

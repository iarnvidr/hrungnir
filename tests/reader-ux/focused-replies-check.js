async (page) => {
  const assert = (value, message) => { if (!value) throw new Error(message); };
  await page.evaluate(() => localStorage.clear());
  await page.reload();
  await page.waitForFunction(() => document.querySelectorAll('.thread-item').length === 28);
  await page.evaluate(() => {
    const search = window.__ux.search;
    search.focusedCommentIds = ['t1_parent'];
    window.__ux.mediaHints.t3_article = {kind:'video', count:1};
    search.provideMedia = true;
    search.holdMedia = true;
    search.mediaFocusedCommentIds = []; // An older native snapshot must not revoke the live reply owner.
    search.comments = [{id:'t1_parent', parent_id:'t3_article', body:'Existing parent'}, {id:'t1_child', parent_id:'t1_parent', body:'Existing child'}];
  });
  await page.evaluate(() => { window.__ux.search.holdCommunityFor = 'space'; });
  await page.locator('#subreddit-input').fill('space');
  await page.locator('#browse-submit').click();
  await page.waitForFunction(() => typeof window.__ux.search.releaseCommunity === 'function');
  await page.locator('[data-thread-id="t3_article"] .thread-open').click();
  await page.waitForFunction(() => window.__ux.calls.some(call => call.command === 'fetch_thread' && call.args.id === 't3_article'));
  await page.evaluate(() => window.__ux.releasePost('t3_article'));
  await page.waitForFunction(() => document.querySelector('[data-testid="focused-replies-t1_parent"]'));
  await page.waitForFunction(() => typeof window.__ux.search.releaseMedia === 'function');
  await page.evaluate(() => {
    const search = window.__ux.search;
    search.focusedCommentIds = ['t1_other'];
    search.commentPage = {thread:{id:'t3_article', missing:[], comments_status:'partial_proxy', comments:[...search.comments, {id:'t1_unrelated', parent_id:'t3_article', body:'Unrelated branch'}]}, added:1};
  });
  const before = await page.evaluate(() => window.__ux.calls.filter(call => call.command === 'fetch_comment_page').length);
  await page.evaluate(() => document.querySelector('[data-testid="focused-replies-t1_parent"]').click());
  await page.waitForFunction(count => window.__ux.calls.filter(call => call.command === 'fetch_comment_page').length === count + 1, before);
  await page.waitForFunction(() => document.querySelector('[data-testid="focused-replies-status-t1_parent"]')?.textContent.includes('invalid comment branch'));
  assert(await page.locator('[data-comment-id="t1_child"]').count() === 1, 'wrong-branch page mutated the discussion');
  assert(await page.locator('[data-comment-id="t1_unrelated"]').count() === 0, 'unrelated comment was appended');
  const wrongCall = await page.evaluate(() => window.__ux.calls.filter(call => call.command === 'fetch_comment_page').at(-1));
  assert(wrongCall.args.post_id === 't3_article' && wrongCall.args.comment_id === 't1_parent', 'native action used the wrong post/comment scope');
  await page.evaluate(() => {
    const search = window.__ux.search;
    search.commentPage = {thread:{id:'t3_article', missing:[], comments_status:'partial_proxy', comments:[
      {id:'t1_parent', parent_id:'t3_article', body:'Existing parent'},
      {id:'t1_child', parent_id:'t1_parent', body:'Existing child'},
      {id:'t1_nested', parent_id:'t1_child', body:'Nested new reply'},
    ]}, added:1};
  });
  await page.evaluate(() => { window.__ux.search.holdCommentPage = true; });
  await page.evaluate(() => document.querySelector('[data-testid="focused-replies-t1_parent"]').click());
  await page.waitForFunction(() => typeof window.__ux.search.releaseCommentPage === 'function');
  await page.evaluate(() => window.__ux.search.releaseCommunity());
  await page.waitForFunction(() => window.__ux.search.completedCommunities.includes('space'));
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  await page.evaluate(() => {
    const search = window.__ux.search;
    search.holdCommentPage = false;
    search.releaseCommentPage();
    search.releaseCommentPage = null;
  });
  await page.waitForFunction(() => document.querySelector('[data-comment-id="t1_nested"]'));
  assert(await page.locator('[data-comment-id="t1_nested"].depth-2').count() === 1, 'appended grandchild did not match its mounted depth');
  const summary = await page.locator('#discussion-comments .comments-header').evaluate(node => node.textContent);
  assert(summary.includes('3 downloaded'), `downloaded reply count was not updated: ${summary}`);
  assert(await page.evaluate(() => document.querySelector('.next-branch').hidden),
    'checking a branch should advance past the checked parent');
  assert((await page.locator('[data-testid="focused-replies-t1_parent"]').innerText()) === 'Check for more replies', 'reply action must distinguish updates from local expansion');
  assert(await page.locator('#thread-view .comment').count() === 3, 'nested reply was not appended under existing child');
  assert((await page.locator('[data-testid="collapse-t1_parent"]').innerText()).includes('hide 1 reply'), 'existing collapse state/count was not preserved');
  assert(await page.locator('#thread-view h1').count() === 1 && await page.locator('[data-comment-id="t1_child"]').count() === 1, 'existing reader nodes were replaced');
  // The held native download captured the original two rows before the reply commit.
  await page.evaluate(() => {
    const search = window.__ux.search;
    search.holdMedia = false;
    search.releaseMedia();
  });
  await page.waitForFunction(() => document.querySelector('.reader-media-slot video'));
  await page.evaluate(() => {
    window.__ux.search.commentPage.added = 0;
    document.querySelector('[data-testid="focused-replies-t1_parent"]').click();
  });
  await page.waitForFunction(() => document.querySelector('[data-testid="focused-replies-status-t1_parent"]')?.textContent.includes('No new replies'));
  assert(await page.locator('[data-comment-id="t1_nested"]').count() === 1, 'late media download rolled back the cached discussion');
  await page.evaluate(() => {
    const search = window.__ux.search;
    search.focusedCommentIds = ['t1_parent'];
    search.holdCommentPage = true;
    search.commentPage = {thread:{id:'t3_article', missing:[], comments_status:'partial_proxy', comments:[
      {id:'t1_parent', parent_id:'t3_article', body:'Existing parent'},
      {id:'t1_child', parent_id:'t1_parent', body:'Existing child'},
      {id:'t1_nested', parent_id:'t1_child', body:'Nested new reply'},
      {id:'t1_stale', parent_id:'t1_child', body:'Previously unseen stale reply'},
     ]}, added:1};
  });
  await page.locator('[data-testid="focused-replies-t1_parent"]').click();
  await page.waitForFunction(() => typeof window.__ux.search.releaseCommentPage === 'function');
  await page.evaluate(() => document.querySelector('[data-comment-id="t1_parent"]').focus());
  await page.locator('#tab-library').click();
  await page.waitForFunction(() => !document.querySelector('#library-panel').hidden);
  const opens = await page.evaluate(() => window.__ux.calls.filter(call => call.command === 'fetch_thread' && call.args.include_media === false).length);
  await page.evaluate(() => {
    const search = window.__ux.search;
    search.comments = search.commentPage.thread.comments.slice(0, 3);
  });
  await page.locator('.post-tab-open').first().click();
  await page.waitForFunction(count => window.__ux.calls.filter(call => call.command === 'fetch_thread' && call.args.include_media === false).length === count + 1, opens);
  await page.waitForFunction(() => document.activeElement?.dataset.commentId === 't1_parent');
  const beforeNewSelection = await page.evaluate(() => {
    const count = window.__ux.calls.filter(call => call.command === 'save_position').length;
    document.querySelector('[data-comment-id="t1_child"]').focus();
    const parentAction = document.querySelector('[data-testid="collapse-t1_parent"]');
    parentAction.focus();
    if (document.activeElement !== parentAction) throw new Error('fixture did not focus the parent action');
    return count;
  });
  await page.evaluate(() => window.__ux.releasePost('t3_article'));
  await page.waitForFunction(() => document.querySelector('#connection-status')?.textContent === 'Ready');
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  const selection = await page.evaluate(before => ({
    focused: document.activeElement?.dataset.commentId,
    marked: document.querySelector('.comment.anchor-target')?.dataset.commentId,
    tab: JSON.parse(localStorage.getItem('offline-reader.preferences.v1')).postTabs.find(tab => tab.id === 't3_article')?.anchor,
    writes: window.__ux.calls.filter(call => call.command === 'save_position').slice(before).map(call => call.args.anchor),
  }), beforeNewSelection);
  assert(selection.focused === 't1_parent' && selection.marked === 't1_child' && selection.tab === 't1_child' &&
    selection.writes.length === 1 && selection.writes[0] === 't1_child', 'late tab restore overrode the newer comment selection');
  await page.evaluate(() => document.querySelector('[data-comment-id="t1_parent"]').click());
  await page.waitForFunction(() => !document.querySelector('#reader-panel').hidden && document.querySelector('[data-comment-id="t1_nested"]'));
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  assert(await page.locator('#thread-view .comment').count() === 3, 'post tab did not restore reader comments');
  await page.locator('[data-testid="collapse-t1_parent"]').click();
  await page.evaluate(() => {
    window.__focusedBefore = document.querySelector('[data-comment-id="t1_parent"]');
  });
  const count = await page.locator('#thread-view .comment').count();
  const completedBefore = await page.evaluate(() => window.__ux.search.completedCommentPages);
  await page.evaluate(() => { const search = window.__ux.search; search.releaseCommentPage(); });
  await page.waitForFunction(value => window.__ux.search.completedCommentPages === value + 1, completedBefore);
  assert(await page.locator('#thread-view .comment').count() === count, 'stale reply completion mutated same reader after round trip');
  assert(await page.evaluate(() => {
    const parent = document.querySelector('[data-comment-id="t1_parent"]');
    const nested = document.querySelector('[data-comment-id="t1_nested"]');
    return parent === window.__focusedBefore && nested?.parentElement?.parentElement?.dataset.commentId === 't1_child' && parent.querySelector('[data-testid="collapse-t1_parent"]').getAttribute('aria-expanded') === 'false';
  }), 'reader DOM parentage, node identity, or collapsed state changed');
  assert(await page.locator('#thread-view [data-comment-id="t1_stale"]').count() === 0, 'stale completion appended an unseen reply');
  // Native persisted the reply, but the reopened reader snapshot predates that commit.
  await page.evaluate(() => {
    const search = window.__ux.search;
    search.holdCommentPage = false;
    search.commentPage.added = 0;
    search.commentPage.thread.comments.push({id:'t1_sibling', parent_id:'t3_article', body:'Another previously persisted branch'});
  });
  await page.locator('[data-testid="focused-replies-t1_parent"]').click();
  await page.waitForFunction(() => document.querySelector('[data-comment-id="t1_stale"]'));
  assert(await page.locator('[data-testid="collapse-t1_parent"]').getAttribute('aria-expanded') === 'false', 'cached reply replay expanded the comment');
  assert(await page.locator('.comment-list > [data-comment-id="t1_sibling"]').count() === 1, 'persisted sibling branch was not reconciled');
  // The actual shared-link response omits owner IDs, rather than clearing them.
  await page.evaluate(() => {
    const search = window.__ux.search;
    search.refreshHold = true;
    search.refreshedComments = search.comments;
    document.querySelector('.discussion-refresh').click();
  });
  await page.waitForFunction(() => typeof window.__ux.search.releaseRefresh === 'function');
  const sharedSaveCount = await page.evaluate(() => {
    const schedule = window.requestAnimationFrame;
    window.requestAnimationFrame = callback => {
      window.requestAnimationFrame = schedule;
      window.__sharedAnchorFrame = callback;
      return 0;
    };
    window.__ux.search.holdPositionAnchor = 't1_child';
    window.__ux.search.holdSavePosition = true;
    return window.__ux.calls.filter(call => call.command === 'save_position').length;
  });
  await page.evaluate(() => {
    const thread = window.__ux.threads.find(thread => thread.id === 't3_article');
    window.__ux.search.appLinks = [{kind:'post', id:thread.id, subreddit:thread.subreddit, url:thread.permalink, sort:'hot', top_period:'all', anchor:'t1_child'}];
    window.__ux.emit('hrungnir-app-links');
  });
  await page.waitForFunction(() => document.querySelector('#connection-status')?.textContent.startsWith('Opened shared post'));
  assert(await page.locator('[data-testid="focused-replies-t1_parent"]').count() === 1, 'shared link erased an omitted owner list');
  await page.evaluate(() => {
    if (!window.__sharedAnchorFrame) throw new Error('shared comment did not schedule an anchor frame');
    window.__beforeRefreshAnchor = document.querySelector('[data-comment-id="t1_child"]');
    window.__ux.search.releaseRefresh();
  });
  await page.waitForFunction(() => {
    const anchor = document.querySelector('[data-comment-id="t1_child"]');
    return anchor && anchor !== window.__beforeRefreshAnchor;
  });
  await page.evaluate(() => {
    window.__ux.search.refreshedComments = null;
    window.__sharedAnchorFrame(performance.now());
  });
  await page.waitForFunction(() => {
    const target = document.querySelector('[data-comment-id="t1_child"].anchor-target');
    return target && target === document.activeElement && target.getClientRects().length > 0;
  });
  assert(await page.locator('[data-testid="collapse-t1_parent"]').getAttribute('aria-expanded') === 'true', 'shared comment link did not expand its cached ancestor');
  const sharedPositions = await page.evaluate(count => window.__ux.calls.filter(call => call.command === 'save_position').slice(count).map(call => call.args), sharedSaveCount);
  assert(sharedPositions.length === 1 && sharedPositions[0].id === 't3_article' && sharedPositions[0].anchor === 't1_child',
    'shared link must save the exact comment once');
  // Capture owners before saving; the late refresh may update discussion but
  // must not reinstall the revoked action.
  await page.evaluate(() => {
    window.__ux.search.refreshHold = true;
    document.querySelector('#save-post-forever').checked = true;
  });
  await page.locator('.discussion-refresh').click();
  await page.waitForFunction(() => typeof window.__ux.search.releaseRefresh === 'function');
  await page.locator('#save-post-button').click();
  await page.waitForFunction(() => document.querySelector('#save-post-status')?.textContent === 'Saved for offline reading.');
  assert(await page.locator('[data-testid="focused-replies-t1_parent"]').count() === 0, 'Keep forever did not remove the reply control');
  await page.evaluate(() => window.__ux.search.releaseRefresh());
  await page.waitForFunction(() => document.querySelector('.discussion-refresh-status')?.textContent.includes('Discussion updated'));
  assert(await page.locator('[data-testid="focused-replies-t1_parent"]').count() === 0, 'late refresh restored a revoked reply control');
  // An explicit refresh after Keep forever must retain the frozen comments and policy.
  const retainedDiscussion = await page.locator('#discussion-comments .comment-list').innerText();
  const frozenRefreshCount = await page.evaluate(() => {
    const search = window.__ux.search;
    search.refreshHold = false;
    search.frozenRefreshComments = [
      {id:'t1_parent', parent_id:'t3_article', body:'Updated parent comment.'},
      {id:'t1_reply', parent_id:'t1_parent', body:'A newly downloaded reply.'},
    ];
    search.refreshedComments = [
      {id:'t1_parent', parent_id:'t3_article', body:'Refreshed after freezing'},
      {id:'t1_frozen_reply', parent_id:'t1_parent', body:'New reply after freezing'},
    ];
    return window.__ux.calls.filter(call => call.command === 'fetch_thread' && call.args.refresh).length;
  });
  await page.locator('.discussion-refresh').click();
  await page.waitForFunction(() => document.querySelector('.discussion-refresh-status')?.textContent.includes('Discussion updated'));
  assert(await page.locator('#discussion-comments .comment-list').innerText() === retainedDiscussion &&
    await page.locator('[data-comment-id="t1_frozen_reply"]').count() === 0, 'frozen refresh replaced the retained cached discussion');
  const frozenRefreshCalls = await page.evaluate(() => window.__ux.calls.filter(call => call.command === 'fetch_thread' && call.args.refresh));
  assert(frozenRefreshCalls.length === frozenRefreshCount + 1 &&
    JSON.stringify(frozenRefreshCalls.at(-1).args) === JSON.stringify({id:'t3_article', include_media:false, refresh:true}),
  'frozen discussion refresh sent the wrong fetch_thread payload');
  assert(await page.locator('[data-testid="focused-replies-t1_parent"]').count() === 0, 'frozen refresh re-enabled focused reply acquisition');
  // A second queued link must be accepted while the first link's save is still held.
  const openWithoutComment = async (anchor, from = '#cache-search-input') => {
    const count = await page.evaluate(({target, from}) => {
      const thread = window.__ux.threads.find(item => item.id === 't3_article');
      document.querySelector(from).focus();
      if (!document.activeElement.matches(from)) throw new Error('fixture could not focus the starting element');
      const calls = window.__ux.calls.filter(call => call.command === 'save_position').length;
      window.__ux.search.appLinks = [{kind:'post', id:thread.id, subreddit:thread.subreddit, url:thread.permalink, sort:'hot', top_period:'all', anchor:target}];
      window.__ux.emit('hrungnir-app-links');
      return calls;
    }, {target: anchor, from});
    await page.waitForFunction(() => document.activeElement === document.querySelector('#thread-view'));
    const state = await page.evaluate(before => ({
      writes: window.__ux.calls.filter(call => call.command === 'save_position').slice(before).map(call => call.args),
      anchor: JSON.parse(localStorage.getItem('offline-reader.preferences.v1')).postTabs.find(tab => tab.id === 't3_article')?.anchor,
    }), count);
    assert(state.anchor === 't3_article' && (anchor === 't1_missing' ? state.writes.length === 1 : state.writes.length <= 1) &&
      state.writes.every(write => write.id === 't3_article' && write.anchor === 't3_article'),
    'shared focus fallback retained an invalid anchor or overwrote the post position');
  };
  await page.evaluate(() => document.querySelector('[data-comment-id="t1_parent"]').focus());
  await openWithoutComment('t1_missing');
  await openWithoutComment(null);
  await openWithoutComment(null, '[data-comment-id="t1_parent"]');
  await page.locator('#tab-library').click();
  await page.evaluate(() => {
    window.__ux.search.holdSavePosition = false;
    window.__ux.search.releaseSavePosition('fixture: stale position rejected');
  });
  await page.waitForFunction(() => window.__ux.search.rejectedPosition === 't1_child');
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(resolve)));
  assert(await page.locator('#library-panel').isVisible(), 'late shared position write reopened Reader');
  assert(await page.evaluate(() => {
    const toast = document.querySelector('#toast');
    return toast.hidden || !toast.textContent.includes('stale position rejected');
  }), 'late shared position rejection displayed a stale error');
  // Same media identity, but the newer native owner list is empty. A held reply
  // must not commit into this mounted discussion after the owner is revoked.
  await page.evaluate(() => localStorage.clear());
  await page.reload();
  await page.waitForFunction(() => document.querySelectorAll('.thread-item').length === 28);
  await page.evaluate(() => {
    const search = window.__ux.search;
    search.focusedCommentIds = ['t1_parent'];
    search.mediaFocusedCommentIds = [];
    search.comments = [{id:'t1_parent', parent_id:'t3_article', body:'Existing parent'}];
    search.provideMedia = true;
    search.holdMedia = true;
    search.holdCommentPage = true;
    search.commentPage = { thread: { id:'t3_article', missing:[], comments_status:'partial_proxy', comments:[...search.comments, {id:'t1_late', parent_id:'t1_parent', body:'Late reply'}] }, added:1 };
    window.__ux.mediaHints.t3_article = {kind:'video', count:1};
  });
  await page.locator('#tab-browse').click();
  await page.locator('[data-thread-id="t3_article"] .thread-open').click();
  await page.waitForFunction(() => window.__ux.posts.has('t3_article'));
  await page.evaluate(() => window.__ux.releasePost('t3_article'));
  await page.waitForFunction(() => typeof window.__ux.search.releaseMedia === 'function');
  await page.locator('[data-testid="focused-replies-t1_parent"]').click();
  await page.waitForFunction(() => typeof window.__ux.search.releaseCommentPage === 'function');
  await page.evaluate(() => {
    window.__focusedBefore = document.querySelector('[data-comment-id="t1_parent"]');
    window.__ux.search.releaseMedia();
  });
  await page.waitForFunction(() => document.querySelector('.reader-media-slot video'));
  assert(await page.locator('[data-testid="focused-replies-t1_parent"]').count() === 0, 'same-source media did not revoke the reply owner');
  await page.evaluate(() => window.__ux.search.releaseCommentPage());
  await page.waitForFunction(() => window.__ux.search.completedCommentPages === 1);
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  assert(await page.evaluate(() => document.querySelector('[data-comment-id="t1_parent"]') === window.__focusedBefore && !document.querySelector('[data-comment-id="t1_late"]')), 'revocation remounted the discussion or let the held reply append');
  for (const refreshFirst of [false, true]) {
    // Reselect a downloaded post while native refresh is held. The cached read
    // returns the same old owners and must not supersede the refresh's explicit [].
    await page.evaluate(() => localStorage.clear());
    await page.reload();
    await page.waitForFunction(() => document.querySelectorAll('.thread-item').length === 28);
    await page.evaluate(() => {
      const search = window.__ux.search;
      search.hits = [{ id:'t3_article', title:'Cached discussion', subreddit:'space', comment_id:'t1_parent' }];
      search.focusedCommentIds = ['t1_parent'];
    });
    await page.locator('#cache-search-input').fill('cached discussion');
    await page.locator('#search-scope').selectOption('cache');
    await page.locator('#header-search-submit').click();
    await page.waitForFunction(() => document.querySelector('#thread-list .cache-search-hit'));
    if (refreshFirst) await page.evaluate(() => {
      const schedule = window.requestAnimationFrame;
      window.requestAnimationFrame = callback => {
        window.requestAnimationFrame = schedule;
        window.__delayedCommentJump = callback;
        return 0;
      };
    });
    await page.locator('#thread-list .cache-search-hit').click();
    await page.waitForFunction(() => document.querySelector('#connection-status')?.textContent.includes('Opened cached post') && document.querySelector('[data-testid="focused-replies-t1_parent"]'));
    if (refreshFirst) assert(await page.evaluate(() => {
      const button = document.querySelector('.discussion-refresh');
      button.focus();
      window.__delayedCommentJump(performance.now());
      return document.activeElement === button;
    }), 'deferred comment navigation took focus from Refresh');
    await page.evaluate(() => {
      const search = window.__ux.search;
      search.focusedCommentIds = [];
      search.refreshHold = true;
    });
    await page.locator('.discussion-refresh').press('Enter');
    await page.waitForFunction(() => typeof window.__ux.search.releaseRefresh === 'function');
    await page.evaluate(refreshFirst => {
      window.__ux.search.focusedCommentIds = ['t1_parent'];
      window.__ux.search.holdCachedThread = refreshFirst;
    }, refreshFirst);
    await page.locator('.post-tab-open[aria-selected="true"]').evaluate(node => node.click());
    const waitForRestore = () => page.waitForFunction(() => window.__ux.calls.filter(call => call.command === 'open_cached_thread').length === 2 && document.querySelector('#connection-status')?.textContent === 'Ready');
    if (refreshFirst) await page.waitForFunction(() => typeof window.__ux.search.releaseCachedThread === 'function');
    else await waitForRestore();
    await page.evaluate(() => window.__ux.search.releaseRefresh());
    await page.waitForFunction(() => document.querySelector('.discussion-refresh-status')?.textContent.includes('Discussion updated'));
    if (refreshFirst) {
      await page.evaluate(() => window.__ux.search.releaseCachedThread());
      await waitForRestore();
    }
    assert(await page.locator('[data-testid="focused-replies-t1_parent"]').count() === 0, 'cached restore superseded the refresh owner list');
    assert(await page.locator('[data-comment-id="t1_reply"]').count() === 1, 'cached restore reverted refreshed discussion');
  }
  // Ordinary restores go through fetch_thread, rather than open_cached_thread.
  await page.evaluate(() => localStorage.clear());
  await page.reload();
  await page.waitForFunction(() => document.querySelectorAll('.thread-item').length === 28);
  await page.evaluate(() => {
    const search = window.__ux.search;
    search.focusedCommentIds = ['t1_parent'];
    search.comments = [{ id:'t1_parent', parent_id:'t3_article', body:'Cached parent' }];
  });
  await page.locator('[data-thread-id="t3_article"] .thread-open').click();
  await page.waitForFunction(() => window.__ux.posts.has('t3_article'));
  await page.evaluate(() => window.__ux.releasePost('t3_article'));
  await page.waitForFunction(() => document.querySelector('#connection-status')?.textContent === 'Ready');
  await page.evaluate(() => {
    const search = window.__ux.search;
    search.focusedCommentIds = [];
    search.refreshHold = true;
  });
  await page.locator('.discussion-refresh').press('Enter');
  await page.waitForFunction(() => typeof window.__ux.search.releaseRefresh === 'function');
  await page.evaluate(() => {
    const search = window.__ux.search;
    search.capturePostBeforeRelease = true;
    search.focusedCommentIds = ['t1_parent'];
    window.__ux.posts.delete('t3_article');
  });
  await page.locator('.post-tab-open[aria-selected="true"]').evaluate(node => node.click());
  await page.waitForFunction(() => window.__ux.posts.has('t3_article'));
  await page.evaluate(() => window.__ux.search.releaseRefresh());
  await page.waitForFunction(() => document.querySelector('.discussion-refresh-status')?.textContent.includes('Discussion updated'));
  await page.evaluate(() => window.__ux.releasePost('t3_article'));
  await page.waitForFunction(() => document.querySelector('#connection-status')?.textContent === 'Ready');
  assert(await page.locator('[data-comment-id="t1_reply"]').count() === 1, 'ordinary restore reverted refreshed discussion');
  assert(await page.locator('[data-testid="focused-replies-t1_parent"]').count() === 0, 'ordinary restore restored a stale reply owner');
  // Freeze then unfreeze during refresh. Both Library clicks must share the
  // old cached read without letting the stripped summary replace new replies.
  await page.evaluate(() => {
    const search = window.__ux.search;
    search.focusedCommentIds = ['t1_parent'];
    search.refreshedComments = [
      { id:'t1_parent', parent_id:'t3_article', body:'Newest parent' },
      { id:'t1_library_refresh', parent_id:'t1_parent', body:'Newest reply' },
    ];
    search.releaseRefresh = null;
    document.querySelector('#save-post-forever').checked = true;
  });
  await page.locator('.discussion-refresh').press('Enter');
  await page.waitForFunction(() => typeof window.__ux.search.releaseRefresh === 'function');
  await page.locator('#save-post-button').press('Enter');
  await page.waitForFunction(() => document.querySelector('#save-post-status')?.textContent === 'Saved for offline reading.');
  await page.locator('#save-post-button').press('Enter');
  await page.evaluate(() => { document.querySelector('#save-post-forever').checked = false; });
  await page.locator('.reader-save-fields button.secondary').press('Enter');
  await page.waitForFunction(() => window.__ux.calls.filter(call => call.command === 'save_library_post').length === 2 && document.querySelector('#save-post-status')?.textContent === 'Saved for offline reading.');
  await page.locator('#tab-library').press('Enter');
  await page.evaluate(() => { window.__ux.search.holdCachedThread = true; });
  const libraryOpen = page.locator('[data-library-id="t3_article"] .library-item-actions button.secondary');
  await libraryOpen.evaluate(node => node.click());
  await page.waitForFunction(() => typeof window.__ux.search.releaseCachedThread === 'function');
  await page.evaluate(() => {
    window.__ux.tabBeforeLibraryRefresh = document.querySelector('.post-tab-open');
    window.__ux.search.releaseRefresh();
  });
  // Even with Reader hidden, accepting the refresh rebuilds the post tabs.
  await page.waitForFunction(() => window.__ux.tabBeforeLibraryRefresh && !window.__ux.tabBeforeLibraryRefresh.isConnected);
  await libraryOpen.evaluate(node => {
    window.__ux.tabBeforeSecondLibraryOpen = document.querySelector('.post-tab-open');
    window.__ux.tabModeBeforeSecondLibraryOpen = window.__ux.tabBeforeSecondLibraryOpen?.getAttribute('aria-selected');
    node.click();
  });
  assert(await page.evaluate(() => window.__ux.tabBeforeSecondLibraryOpen?.isConnected &&
    window.__ux.tabBeforeSecondLibraryOpen.getAttribute('aria-selected') === window.__ux.tabModeBeforeSecondLibraryOpen),
  'held cached response mutated the existing live post tab before acceptance');
  assert(await page.evaluate(() => window.__ux.calls.filter(call => call.command === 'open_cached_thread').length === 1), 'Library opens did not coalesce');
  await page.evaluate(() => window.__ux.search.releaseCachedThread());
  await page.waitForFunction(() => document.querySelector('#connection-status')?.textContent.includes('Opened saved post'));
  assert(await page.locator('[data-comment-id="t1_library_refresh"]').count() === 1, 'coalesced Library restore discarded the refreshed discussion');
  assert(await page.locator('[data-testid="focused-replies-t1_parent"]').count() === 0, 'refresh restored owners revoked by Keep forever');
  // C was visible at the post only because detail omitted its bodyless parent P.
  await page.evaluate(() => localStorage.clear());
  await page.reload();
  await page.waitForFunction(() => document.querySelectorAll('.thread-item').length === 28);
  await page.evaluate(() => {
    const search = window.__ux.search;
    search.focusedCommentIds = ['t1_focus'];
    const focus = { id:'t1_focus', parent_id:'t3_article', body:'Focus' };
    const child = { id:'t1_child', parent_id:'t3_article', source_parent_id:'t1_p', body:'Cached child' };
    const grand = { id:'t1_grand', parent_id:'t1_child', body:'Cached grandchild' };
    const root = { id:'t1_root', parent_id:'t3_article', body:'Unmarked root' };
    const parent = { id:'t1_p', parent_id:'t1_focus', body:'New parent text' };
    const repaired = { id:'t1_child', parent_id:'t1_p', body:'Do not overwrite' };
    search.comments = [focus, child, grand, root];
    search.refreshedComments = [focus, { ...repaired, body:'Refreshed child' }, grand, root, parent];
    search.commentPage = { thread: { id:'t3_article', missing:[], comments_status:'partial_proxy', comments:[
      focus, repaired, grand, { ...root, parent_id:'t1_p' }, parent,
    ] }, added:1 };
  });
  await page.locator('[data-thread-id="t3_article"] .thread-open').click();
  await page.waitForFunction(() => window.__ux.posts.has('t3_article'));
  await page.evaluate(() => window.__ux.releasePost('t3_article'));
  await page.waitForFunction(() => document.querySelector('#connection-status')?.textContent === 'Ready');
  const loadAncestry = () => page.evaluate(() => document.querySelector('[data-testid="focused-replies-t1_focus"]').click());
  const waitAncestry = (message) => page.waitForFunction(text => {
    const button = document.querySelector('[data-testid="focused-replies-t1_focus"]');
    return button && !button.hasAttribute('aria-disabled') && button.nextElementSibling?.textContent.includes(text);
  }, message);
  await loadAncestry();
  await waitAncestry('changed an existing comment');
  assert(await page.locator('.comment-list > [data-comment-id="t1_child"]').count() === 1 &&
    await page.locator('.comment-list > [data-comment-id="t1_root"]').count() === 1 &&
    await page.locator('[data-comment-id="t1_p"]').count() === 0, 'genuine conflict partially applied a valid repair');
  // Retrying with added:1 also checks that the failed response did not put P
  // in the reader cache or otherwise overwrite the cached source edges.

  await page.evaluate(() => {
    const search = window.__ux.search;
    search.commentPage.thread.comments[3] = search.comments[3];
    const child = document.querySelector('[data-comment-id="t1_child"]');
    const grand = document.querySelector('[data-comment-id="t1_grand"]');
    const root = document.querySelector('[data-comment-id="t1_root"]');
    const parentButton = child.querySelector('[data-testid="parent-t1_child"]');
    const heading = document.querySelector('#thread-view h1');
    const slot = document.querySelector('.reader-media-slot');
    child.querySelector('[data-testid="collapse-t1_child"]').click();
    parentButton.click();
    const peek = child.querySelector('.parent-peek');
    child.focus({ preventScroll: true });
    parentButton.focus({ preventScroll: true });
    window.__ancestryBefore = { child, grand, root, parentButton, peek, heading, slot };
  });
  await loadAncestry();
  await waitAncestry('Loaded 1 reply');
  const repairedSelector = '[data-comment-id="t1_p"] > .children > [data-comment-id="t1_child"]';
  assert(await page.locator(repairedSelector).count() === 1, 'cached child was not attached to its proven parent');
  assert(await page.evaluate(() => {
    const { child, grand, root, parentButton, peek, heading, slot } = window.__ancestryBefore;
    const children = child.querySelector(':scope > .children');
    const parent = child.parentElement.parentElement;
    return parent.dataset.commentId === 't1_p' && child.isConnected &&
      child.classList.contains('depth-2') && grand.classList.contains('depth-3') &&
      child.querySelector(':scope > .comment-card .comment-body').textContent === 'Cached child' &&
      children.firstElementChild === grand && children.hidden &&
      parent.querySelector('[data-testid="collapse-t1_p"]').dataset.childCount === '1' &&
      child.querySelector('.parent-peek') === peek && peek.textContent === 'New parent text' &&
      child.classList.contains('anchor-target') && document.activeElement === parentButton &&
      root.parentElement === document.querySelector('.comment-list') && heading.isConnected && slot.isConnected;
  }), 'repair replaced nodes or lost depth, collapse state, focus, anchor, or parent preview');
  await page.evaluate(() => { window.__ux.search.commentPage.added = 0; });
  await loadAncestry();
  await waitAncestry('No new replies');
  assert(await page.locator('#discussion-comments .comment').count() === 5 &&
    await page.locator(repairedSelector).count() === 1, 'repair replay duplicated or flattened a row');

  // Native refresh returns a fresh child joined to the parent retained in SQLite.
  await page.locator('.discussion-refresh').press('Enter');
  await page.waitForFunction(() => document.querySelector('.discussion-refresh-status')?.textContent.includes('Discussion updated'));
  assert(await page.locator(`${repairedSelector} > .comment-card .comment-body`).innerText() === 'Refreshed child', 'partial refresh flattened or dropped the child');
  await page.evaluate(() => {
    const search = window.__ux.search;
    search.comments = search.refreshedComments;
    search.commentPage.thread.comments = search.comments;
    window.__ux.posts.delete('t3_article');
  });
  await page.locator('.post-tab-open[aria-selected="true"]').evaluate(node => node.click());
  await page.waitForFunction(() => window.__ux.posts.has('t3_article'));
  await page.evaluate(() => window.__ux.releasePost('t3_article'));
  await page.waitForFunction(() => document.querySelector('#connection-status')?.textContent === 'Ready');
  await loadAncestry();
  await waitAncestry('No new replies');
  assert(await page.locator(`${repairedSelector} > .comment-card .comment-body`).innerText() === 'Refreshed child' &&
    await page.locator('#discussion-comments .comment').count() === 5, 'reopen/replay failed to retain the repaired graph and refreshed text');
  // Cross-post shared links retain separate scroll positions for post-only opens.
  const openSharedPost = async id => {
    await page.evaluate(postId => {
      const thread = window.__ux.threads.find(item => item.id === postId);
      thread.body = Array.from({length: 100}, (_, i) => `${postId} paragraph ${i}`).join('\n\n');
      window.__ux.search.appLinks = [{kind:'post', id:postId, subreddit:thread.subreddit, url:thread.permalink, sort:'hot', top_period:'all', anchor:null}];
      window.__ux.emit('hrungnir-app-links');
    }, id);
    await page.waitForFunction(postId => document.querySelector('.thread-body')?.textContent.includes(`${postId} paragraph 99`) &&
      document.querySelector('#connection-status')?.textContent.startsWith('Opened shared post'), id);
  };
  await openSharedPost('t3_article');
  await page.evaluate(() => window.scrollTo(0, 340));
  assert(await page.evaluate(() => Math.abs(window.scrollY - 340) < 2), 'first shared fixture post must be scrollable');
  await openSharedPost('t3_discussion');
  assert(await page.evaluate(() => window.scrollY < 2), 'second shared post inherited the first post position');
  await page.evaluate(() => window.scrollTo(0, 580));
  assert(await page.evaluate(() => Math.abs(window.scrollY - 580) < 2), 'second shared fixture post must be scrollable');
  await openSharedPost('t3_article');
  assert(await page.evaluate(() => Math.abs(window.scrollY - 340) < 2), 'first shared post lost its scroll position');
  await openSharedPost('t3_discussion');
  assert(await page.evaluate(() => Math.abs(window.scrollY - 580) < 2), 'second shared post lost its scroll position');
  await page.evaluate(() => localStorage.clear());
  await page.reload();
  await page.waitForFunction(() => document.querySelectorAll('.thread-item').length === 28);
  await page.evaluate(() => {
    const search = window.__ux.search;
    search.focusedCommentIds = ['t1_clip', 't1_code'];
    search.emptyBranch = 't1_code';
    search.comments = [
      {id:'t1_clip', parent_id:'t3_article', author:'Gardener', body:'.buffering-track-fill { stroke-dasharray: 100; stroke-dashoffset: 50; } Sorry, something went wrong when loading this video. View in app'},
      {id:'t1_child', parent_id:'t1_clip', author:'Fern', body:'A grow light helped my plants through winter.'},
      {id:'t1_code', parent_id:'t3_article', author:'Coder', score:9, created:'2026-03-04T12:00:00Z', body:'.buffering-track-fill { stroke-dasharray: 100; }'},
      ...Array.from({length: 100}, (_, i) => ({id:'t1_more' + i, parent_id:'t3_article', body:'More advice ' + i})),
    ];
    Object.assign(search.comments[0], {score:2, created:'2026-03-02T12:00:00Z'});
  });
  await page.locator('[data-thread-id="t3_article"] .thread-open').click();
  await page.waitForFunction(() => window.__ux.posts.has('t3_article'));
  await page.evaluate(() => window.__ux.releasePost('t3_article'));
  await page.waitForFunction(() => document.querySelector('[data-comment-id="t1_more99"]'));
  await page.evaluate(() => document.querySelector('[data-comment-id="t1_clip"]').scrollIntoView({block:'center'}));
  await page.waitForFunction(() => document.querySelector('.comment-video video'));
  assert(await page.evaluate(() => document.querySelector('#discussion-comments .comments-header').textContent === '103 downloaded' &&
    !document.querySelector('[data-testid="parent-t1_clip"]') && document.querySelector('[data-testid="parent-t1_child"]') !== null),
    'stale source count or redundant post-level parent preview');
  assert(await page.evaluate(() => {
    const clip = document.querySelector('[data-comment-id="t1_clip"]');
    const video = clip.querySelector('.comment-video video');
    const request = window.__ux.calls.find(c => c.command === 'fetch_comment_video');
    return video?.controls && video.playsInline && !video.autoplay &&
      video.src.endsWith('/t3_comment_article_clip/asset-0.mp4') &&
      request?.args.post_id === 't3_article' && request.args.comment_id === 't1_clip' &&
      !('url' in request.args) && !clip.querySelector('a.comment-video') &&
      !clip.textContent.includes('stroke-dashoffset') && !clip.textContent.includes('View in app') &&
      document.querySelector('[data-comment-id="t1_code"] .comment-body').innerText.includes('stroke-dasharray');
  }), 'recover old player failures inline, preserve replies and retain authored CSS');
  assert(await page.evaluate(() => {
    const calls = window.__ux.calls.length;
    const select = document.querySelector('.comment-sort');
    const clip = document.querySelector('[data-comment-id="t1_clip"]');
    const first = mode => {
      select.value = mode;
      select.dispatchEvent(new Event('change', {bubbles:true}));
      return document.querySelector('.comment-list').firstElementChild.dataset.commentId;
    };
    return first('top') === 't1_code' && first('old') === 't1_clip' && first('new') === 't1_code' &&
      first('replies') === 't1_clip' && !select.textContent.includes('Downloaded order') &&
      clip.contains(document.querySelector('[data-comment-id="t1_child"]')) && calls === window.__ux.calls.length;
  }), 'offline comment sorting should preserve reply subtrees without fetching');
  await page.screenshot({path:'artifacts/reader-ux/reader-comments.png'});
  const cost = await page.evaluate(() => {
    const first = document.querySelector('[data-comment-id="t1_clip"]');
    first.focus();
    const measure = Element.prototype.getClientRects;
    let reads = 0;
    Element.prototype.getClientRects = function() {
      if (this.matches('.comment')) reads++;
      return measure.call(this);
    };
    const move = key => {
      document.activeElement.dispatchEvent(new KeyboardEvent('keydown', {key, bubbles:true, cancelable:true}));
      return document.activeElement.dataset.commentId;
    };
    try {
      const down = move('j'), up = move('k');
      first.querySelector('[data-testid="collapse-t1_clip"]').click();
      first.focus();
      const skip = move('j'), back = move('k');
      return {down, up, skip, back, reads};
    } finally { Element.prototype.getClientRects = measure; }
  });
  assert(cost.down === 't1_child' && cost.up === 't1_clip' && cost.skip === 't1_code' && cost.back === 't1_clip',
    'navigation missed a reply or entered a folded branch');
  assert(cost.reads <= 8, 'keyboard navigation measured unrelated comment rows');
  await page.locator('#find-replies').click();
  await page.locator('#reply-query').fill('grow light');
  assert(await page.evaluate(() => document.querySelector('.reply-match')?.parentElement.dataset.commentId === 't1_child' &&
    document.querySelector('[data-testid="collapse-t1_clip"]').getAttribute('aria-expanded') === 'true'),
    'reply search did not reveal the collapsed branch');
  await page.locator('#reply-query').fill('more advice');
  await page.locator('#reply-next').click();
  assert(await page.evaluate(() => document.querySelector('#reply-count').textContent === '2 / 100'), 'reply search did not advance');
  await page.locator('#reply-close').click();
  await page.evaluate(() => {
    const search = window.__ux.search;
    search.holdCommentPage = false;
    search.commentPage = {thread:{id:'t3_article', missing:[], comments_status:'partial_proxy',
      comments:[...search.comments, {id:'t1_added', parent_id:'t1_clip', body:'Another tip.'}]}, added:1};
  });
  await page.locator('.next-branch').click();
  await page.waitForFunction(() => document.querySelector('[data-comment-id="t1_added"]') &&
    window.__ux.search.completedCommentPages === 2);
  assert(await page.evaluate(() => document.querySelector('.next-branch').hidden &&
    !document.querySelector('.discussion-refresh-status').classList.contains('error') &&
    document.querySelector('.discussion-refresh-status').textContent.includes('Loaded 1 reply')),
    'header check should report the number of replies and advance past the checked branch');

  // One action should merge multiple Reddit rankings with duplicates, allow
  // cancellation, and leave the first successful result readable on error.
  await page.evaluate(() => localStorage.clear());
  await page.reload();
  await page.waitForFunction(() => document.querySelectorAll('.thread-item').length === 28);
  await page.evaluate(() => {
    const search = window.__ux.search;
    const first = {id:'t1_first', parent_id:'t3_article', score:3, body:'First'};
    const second = {id:'t1_second', parent_id:'t3_article', score:9, body:'Popular'};
    const nested = {id:'t1_third', parent_id:'t1_first', score:100, body:'Nested'};
    search.comments = [first];
    search.holdRanking = true;
    search.rankingPages = [[second,first], [second,first,nested]];
  });
  await page.locator('[data-thread-id="t3_article"] .thread-open').click();
  await page.waitForFunction(() => window.__ux.posts.has('t3_article'));
  await page.evaluate(() => window.__ux.releasePost('t3_article'));
  await page.waitForFunction(() => document.querySelector('[data-comment-id="t1_first"]'));
  await page.evaluate(() => { window.__ux.firstComment = document.querySelector('[data-comment-id="t1_first"]'); });
  await page.locator('.next-branch').click();
  await page.waitForFunction(() => typeof window.__ux.search.releaseRanking === 'function');
  assert(await page.locator('.next-branch').innerText() === 'Stop', 'missing batch stop action');
  await page.locator('.next-branch').click();
  await page.evaluate(() => {
    window.__ux.search.holdRanking = false;
    window.__ux.search.releaseRanking();
  });
  await page.waitForFunction(() => document.querySelector('.discussion-refresh-status').textContent.includes('Stopped'));
  assert(await page.evaluate(() => document.querySelector('.comments-header').textContent === '2 of 3 downloaded' &&
    document.querySelector('.comment-list').firstElementChild.dataset.commentId === 't1_second' &&
    window.__ux.calls.filter(c => c.command === 'fetch_comment_listing').length === 1), 'stop failed to retain the first page in score order');
  await page.evaluate(() => { window.__ux.search.failRanking = true; });
  await page.locator('.next-branch').click();
  await page.waitForFunction(() => document.querySelector('.discussion-refresh-status').textContent.includes('Kept 2 comments'));
  await page.evaluate(() => { window.__ux.search.failRanking = false; });
  await page.locator('.next-branch').click();
  await page.waitForFunction(() => document.querySelector('[data-comment-id="t1_third"]'));
  assert(await page.evaluate(() => {
    const calls = window.__ux.calls.filter(c => c.command === 'fetch_comment_listing');
    return calls.map(c => c.args.sort).join(',') === 'top,new,new' &&
      document.querySelectorAll('.comment-list .comment').length === 3 &&
      window.__ux.firstComment.contains(document.querySelector('[data-comment-id="t1_third"]')) &&
      document.querySelector('.next-branch').hidden;
  }), 'retry lost nesting, duplicated rows, or repeated a completed page');
  return {passed:['native focused-comment eligibility','wrong-branch response non-mutation','held same-reader round-trip stale completion','native committed reply replay with added zero','atomic source-parent repair and refresh/reopen/replay']};
}

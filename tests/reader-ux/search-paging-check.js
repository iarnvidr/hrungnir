async (page) => {
  const assert = (value, message) => { if (!value) throw new Error(message); };
  await page.evaluate(() => localStorage.clear());
  await page.reload();
  await page.waitForFunction(() => document.querySelectorAll('.thread-item').length === 28);
  await page.evaluate(() => {
    const search = window.__ux.search;
    search.rows = window.__ux.threads.slice(0, 2);
    search.searchPage = {cursor: '0123456789abcdef0123456789abcdef', exhausted: false};
    const row = (id, subreddit, title) => {
      const permalink = `https://www.reddit.com/r/${subreddit}/comments/${id}/title/`;
      return {id:`t3_${id}`, subreddit, title, body:'', captured_at:0, comments:[], missing:[], media_urls:[], source:'proxy', comments_status:'not_loaded', permalink, link_url:permalink};
    };
    search.pageRows = [row('video', 'soccer', 'Match highlights with audio'), row('discussion', 'space', 'New search result')];
  });
  await page.locator('#cache-search-input').fill('title: space OR body: fixture');
  await page.locator('#search-scope').selectOption('all');
  await page.locator('#header-search-submit').click();
  await page.waitForFunction(() => document.querySelectorAll('.thread-item').length === 2 && !document.querySelector('#header-search-submit').disabled);
  assert(await page.locator('#listing-load-more').isVisible(), 'native search continuation button is not visible');
  const initial = await page.evaluate(() => window.__ux.calls.findLast(call => call.command === 'search_reddit'));
  assert(initial.args.query === 'title: space OR body: fixture', 'native search grammar was altered');
  await page.locator('#listing-load-more').focus();
  await page.locator('#listing-load-more').click();
  await page.waitForFunction(() => window.__ux.search.searchPageCalls.length === 1 && document.querySelectorAll('.thread-item').length === 3);
  assert(await page.evaluate(() => document.activeElement?.id === 'listing-pagination-status'), 'terminal continuation did not move focus to pagination status');
  const call = await page.evaluate(() => window.__ux.search.searchPageCalls[0]);
  assert(call.query === initial.args.query && call.subreddit === null && call.sort === initial.args.sort && call.period === initial.args.period && call.cursor === '0123456789abcdef0123456789abcdef', 'native page request did not retain the original search spec and cursor');
  assert(await page.locator('.thread-item').count() === 3 && await page.locator('[data-thread-id="t3_video"]').count() === 1, 'fresh page did not append uniquely identified results');

  assert((await page.locator('[data-thread-id="t3_discussion"] .thread-comment-count').innerText()).includes('5 comments'), 'new card discarded cached listing metadata');
  const nativePageCount = await page.evaluate(() => window.__ux.search.searchPageCalls.length);
  await page.evaluate(() => { window.__ux.search.searchPage = {cursor:'fedcba9876543210fedcba9876543210', exhausted:false}; window.__ux.search.holdSearchPage = true; });
  await page.locator('#cache-search-input').fill('held native search');
  await page.locator('#header-search-submit').click();
  await page.waitForFunction(() => !document.querySelector('#header-search-submit').disabled);
  await page.locator('#listing-load-more').click();
  await page.waitForFunction(() => typeof window.__ux.search.releaseSearchPage === 'function');
  const count = await page.locator('.thread-item').count();
  await page.locator('#tab-library').click();
  await page.waitForFunction(() => !document.querySelector('#library-panel').hidden);
  await page.locator('#tab-browse').click();
  await page.waitForFunction(() => !document.querySelector('#browse-panel').hidden);
  await page.locator('#tab-browse').focus();
  const focusBefore = await page.evaluate(() => ({id:document.activeElement.id, text:document.activeElement.textContent}));
  const completedBefore = await page.evaluate(() => window.__ux.search.completedSearchPages);
  await page.evaluate(() => { window.__ux.search.holdSearchPage = false; window.__ux.search.releaseSearchPage(); });
  await page.waitForFunction(before => window.__ux.search.completedSearchPages === before + 1, completedBefore);
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  assert(await page.locator('.thread-item').count() === count, 'held search page appended after leaving and returning to Browse');
  assert(JSON.stringify(await page.evaluate(() => ({id:document.activeElement.id, text:document.activeElement.textContent}))) === JSON.stringify(focusBefore), 'held search completion changed focus');
  assert((await page.locator('#listing-load-more').innerText()) === 'Restart search', 'discarded native success did not require a restart');
  await page.evaluate(() => { window.__ux.search.hold = true; });
  await page.locator('#listing-load-more').click();
  await page.waitForFunction(() => typeof window.__ux.search.release === 'function' && document.querySelector('#header-search-submit').disabled);
  assert(await page.evaluate(() => document.querySelector('#listing-load-more').getAttribute('aria-disabled') === 'true'), 'replacement search did not disable old paging');
  await page.evaluate(() => document.querySelector('#listing-load-more').click());
  assert(await page.evaluate(countBefore => window.__ux.search.searchPageCalls.length === countBefore, nativePageCount + 1), 'paging started while replacement search owned the list');
  const restart = await page.evaluate(() => window.__ux.calls.filter(call => call.command === 'search_reddit').slice(-2).map(call => call.args));
  assert(JSON.stringify(restart[0]) === JSON.stringify(restart[1]), 'restart changed the native search specification');
  await page.evaluate(() => { window.__ux.search.hold = false; window.__ux.search.release(); });
  await page.waitForFunction(() => !document.querySelector('#header-search-submit').disabled && !document.querySelector('#thread-list')?.inert);
  await page.evaluate(() => { window.__ux.search.pageRows.push({id:'invalid'}); });
  await page.locator('#listing-load-more').click();
  await page.waitForFunction(() => document.querySelector('#listing-load-more').textContent === 'Restart search');
  assert(await page.locator('.thread-item').count() === count, 'malformed native page committed a valid prefix');
  await page.evaluate(() => {
    const search = window.__ux.search;
    search.release = null;
    search.hold = true;
  });
  await page.locator('#listing-load-more').click();
  await page.waitForFunction(() => typeof window.__ux.search.release === 'function');
  await page.locator('#tab-library').click();
  await page.waitForFunction(() => !document.querySelector('#library-panel').hidden);
  await page.evaluate(() => { window.__ux.search.hold = false; window.__ux.search.release(); });
  await page.waitForFunction(() => !document.querySelector('#header-search-submit').disabled);
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  assert(await page.locator('#library-panel').isVisible(), 'held restart navigated away from Library');
  await page.locator('#tab-browse').click();
  assert((await page.locator('#listing-load-more').innerText()) === 'Restart search', 'held restart replaced the initiating Browse view');
  // An existing post tab starts a newer Reader operation before leaving Browse.
  await page.locator('[data-thread-id="t3_article"] .thread-open').click();
  await page.waitForFunction(() => window.__ux.posts.has('t3_article'));
  await page.evaluate(() => window.__ux.releasePost('t3_article'));
  await page.waitForFunction(() => document.querySelector('#connection-status').textContent === 'Ready');
  await page.locator('#tab-browse').click();
  await page.evaluate(() => {
    const search = window.__ux.search;
    search.release = null;
    search.hold = true;
    window.__ux.posts.delete('t3_article');
  });
  await page.locator('#listing-load-more').click();
  await page.waitForFunction(() => typeof window.__ux.search.release === 'function');
  await page.locator('.post-tab-open').first().click();
  await page.waitForFunction(() => window.__ux.posts.has('t3_article'));
  await page.evaluate(() => {
    const search = window.__ux.search;
    search.hold = false;
    search.release();
    window.__ux.releasePost('t3_article');
  });
  await page.waitForFunction(() => !document.querySelector('#reader-panel').hidden && document.querySelector('#connection-status').textContent === 'Ready');
  await page.locator('#tab-browse').click();
  await page.evaluate(() => { window.__ux.search.searchPage = null; });
  await page.locator('#listing-load-more').focus();
  await page.locator('#listing-load-more').click();
  await page.waitForFunction(() => document.querySelector('#listing-pagination').hidden);
  assert(await page.evaluate(() => document.activeElement?.id === 'current-subreddit'), 'restart without pagination did not focus the results heading');
  await page.evaluate(() => { window.__ux.search.hits = [{id:'t3_local',title:'Downloaded result',subreddit:'space',snippet:'offline'}]; });
  await page.locator('#cache-search-input').fill('offline-only');
  await page.locator('#search-scope').selectOption('cache');
  await page.waitForFunction(() => document.querySelector('#current-subreddit')?.textContent.includes('Downloaded results for “offline-only”'));
  assert(!(await page.locator('#listing-load-more').isVisible()), 'downloaded search exposed native paging');
  assert(await page.evaluate(countBefore => window.__ux.search.searchPageCalls.length === countBefore, nativePageCount + 2), 'downloaded search requested a native page');

  // An outgoing native search stays visible until the community fetch succeeds.
  await page.evaluate(() => {
    const search = window.__ux.search;
    search.searchPage = {cursor:'abcdef0123456789abcdef0123456789', exhausted:false};
    search.pageRows = search.pageRows.filter(row => row.id !== 'invalid');
    search.exhaustedSpaceListing = true;
  });
  await page.locator('#cache-search-input').fill('outgoing native search');
  await page.locator('#search-scope').selectOption('all');
  const heading = page.locator('#current-subreddit');
  const searchHeading = 'Reddit results for “outgoing native search”';
  await page.waitForFunction(text => document.querySelector('#current-subreddit').textContent === text
    && !document.querySelector('#header-search-submit').disabled, searchHeading);
  const pagination = page.locator('#listing-load-more');
  const listingStatus = page.locator('#listing-pagination-status');
  const outgoingCount = await page.locator('.thread-item').count();
  const holdCommunityFetch = async () => {
    await page.evaluate(() => {
      const search = window.__ux.search;
      search.releaseCommunity = null;
      search.holdCommunityFor = 'space';
    });
    await page.locator('#subreddit-input').fill('space');
    await page.locator('#browse-submit').click();
    await page.waitForFunction(() => typeof window.__ux.search.releaseCommunity === 'function'
      && document.querySelector('#browse-submit').disabled);
  };
  const settleCommunityFetch = async fail => {
    await page.evaluate(fail => {
      const search = window.__ux.search;
      search.holdCommunityFor = null;
      search.releaseCommunity(fail ? 'Community source unavailable' : null);
    }, fail);
    await page.waitForFunction(() => !document.querySelector('#browse-submit').disabled);
  };
  const browseWithOutgoingPagination = async (label, { fail = false, supersede } = {}) => {
    assert(await pagination.isVisible() && await pagination.innerText() === label && await pagination.getAttribute('aria-disabled') === 'false',
      `${label} was not usable before fetching the community`);
    await holdCommunityFetch();
    assert(await pagination.isVisible() && await pagination.innerText() === label && await pagination.getAttribute('aria-disabled') === 'true',
      `${label} was not disabled during the community fetch`);
    const requestedSearch = await pagination.evaluate(button => {
      const {calls} = window.__ux;
      const before = calls.length;
      button.focus({preventScroll:true});
      // aria-disabled does not suppress click events; the handler must do so.
      button.click();
      return calls.slice(before).some(call => ['search_reddit', 'fetch_search_page'].includes(call.command));
    });
    assert(!requestedSearch, `${label} issued search IPC during the community fetch`);
    if (supersede) {
      await supersede();
      assert(await page.locator('#browse-submit').isDisabled(), 'community settled before testing superseding pagination');
    }
    await settleCommunityFetch(fail);
    if (fail) {
      assert((await page.locator('#reader-feedback').innerText()).includes('Could not fetch /r/space'), 'held community fetch did not report failure');
      assert(await heading.innerText() === searchHeading && await page.locator('.thread-item').count() === outgoingCount,
        'failed community fetch replaced the outgoing search');
      assert(await pagination.isVisible() && await pagination.innerText() === label && await pagination.getAttribute('aria-disabled') === 'false',
        `${label} did not re-enable after the community fetch failed`);
      assert(await pagination.evaluate(button => document.activeElement === button), 'failed community fetch moved focus from pagination');
    }
  };
  const expireSearchPage = async () => {
    // Expire a valid continuation through native IPC so Restart is actionable.
    await page.evaluate(() => { window.__ux.search.searchPageExpired = true; });
    await pagination.click();
    await page.waitForFunction(() => document.querySelector('#listing-load-more').textContent === 'Restart search');
  };
  // Tab switches alone invalidate the visit: do not page or start a new search.
  for (const fail of [false, true]) {
    const outcome = fail ? 'failure' : 'success';
    await holdCommunityFetch();
    assert(await pagination.getAttribute('aria-disabled') === 'true', 'the initiating search could page while its community fetch was held');
    await page.locator('#tab-library').click();
    await page.waitForFunction(() => !document.querySelector('#library-panel').hidden);
    await page.locator('#tab-browse').click();
    await page.waitForFunction(() => !document.querySelector('#browse-panel').hidden);
    assert(await page.locator('#browse-submit').isDisabled(), `community fetch settled before the Library round trip (${outcome})`);
    assert(await heading.innerText() === searchHeading && await pagination.isVisible()
      && await pagination.innerText() === 'Load more posts' && await pagination.getAttribute('aria-disabled') === 'false',
      `returning from Library did not re-enable pagination before the held community ${outcome}`);
    await settleCommunityFetch(fail);
    assert(await heading.innerText() === searchHeading && await page.locator('.thread-item').count() === outgoingCount
      && await pagination.isVisible() && await pagination.getAttribute('aria-disabled') === 'false',
      `late community ${outcome} displaced the search after a Library round trip`);
    assert(await page.evaluate(() => !document.querySelector('#thread-list').hasAttribute('aria-busy')
      && !document.querySelector('#subreddit-input').disabled && !document.querySelector('#browse-refresh').disabled),
      `late community ${outcome} did not release its form and busy state`);
    if (fail) {
      assert(await page.evaluate(() => !document.querySelector('#reader-feedback').classList.contains('error')
        && !document.querySelector('#reader-feedback .retry-action')
        && !document.querySelector('#connection-status').textContent.startsWith('Fetch failed')),
        'late community failure published error feedback after a Library round trip');
    }
  }

  await browseWithOutgoingPagination('Load more posts', { fail: true });
  await expireSearchPage();
  await browseWithOutgoingPagination('Restart search', { fail: true });

  await browseWithOutgoingPagination('Restart search', { supersede: async () => {
    await page.evaluate(() => {
      window.__ux.posts.delete('t3_article');
      window.__ux.search.searchPageExpired = false;
    });
    await page.locator('[data-thread-id="t3_article"] .thread-open').click();
    await page.waitForFunction(() => !document.querySelector('#reader-panel').hidden && window.__ux.posts.has('t3_article'));
    await page.evaluate(() => window.__ux.releasePost('t3_article'));
    await page.waitForFunction(() => document.querySelector('#connection-status').textContent === 'Ready');
    await page.locator('#tab-browse').click();
    assert(await heading.innerText() === searchHeading && await pagination.getAttribute('aria-disabled') === 'false',
      'returning from a result did not re-enable Restart while the community was held');
    await pagination.click();
    await page.waitForFunction(() => document.querySelector('#listing-load-more').textContent === 'Load more posts' && !document.querySelector('#header-search-submit').disabled);
  } });
  assert(await heading.innerText() === searchHeading && await page.locator('.thread-item').count() === outgoingCount
    && await pagination.getAttribute('aria-disabled') === 'false' && await pagination.innerText() === 'Load more posts',
    'late community success displaced the restarted search after returning from a result');

  const winnerQuery = 'newer native search';
  const winnerHeading = `Reddit results for “${winnerQuery}”`;
  const submitWinner = async () => {
    await page.locator('#cache-search-input').fill(winnerQuery);
    await page.locator('#header-search-submit').click();
    await page.waitForFunction(text => document.querySelector('#current-subreddit').textContent === text
      && !document.querySelector('#header-search-submit').disabled, winnerHeading);
  };
  await browseWithOutgoingPagination('Load more posts', { supersede: async () => {
    await submitWinner();
    assert(await pagination.getAttribute('aria-disabled') === 'false', 'newer search could not page while the community was held');
    await pagination.click();
    await page.waitForFunction(() => document.querySelector('#listing-pagination-status').textContent === 'End of search results.');
    assert(await page.evaluate(query => window.__ux.search.searchPageCalls.at(-1)?.query === query, winnerQuery),
      'pagination did not request the winning search');
  } });
  assert(await heading.innerText() === winnerHeading && await page.locator('.thread-item').count() === outgoingCount + 1
    && await page.locator('[data-thread-id="t3_discussion"]').isVisible() && await listingStatus.innerText() === 'End of search results.',
    'late community success displaced the newer search or its appended page');

  await submitWinner();
  await expireSearchPage();
  await browseWithOutgoingPagination('Restart search');
  assert(await heading.innerText() === 'Posts in r/space' && await page.locator('.thread-item').count() === 14
    && await page.locator('.thread-item .thread-subreddit:not([href="https://www.reddit.com/r/space/"])').count() === 0,
    'held community success did not replace the search with r/space posts');
  assert(await listingStatus.isVisible() && await listingStatus.innerText() === 'End of this listing · 14 posts loaded.',
    'successful community fetch did not announce the exhausted listing');
  assert(!(await pagination.isVisible()) && await pagination.innerText() !== 'Restart search',
    'successful community fetch left stale search pagination');
  return {passed:[
    'native search paging preserves query/spec and cursor',
    'unseen results append and overlapping IDs deduplicate',
    'late page completion after Library preserves Browse results and focus',
    'replacement search excludes old paging and restarts the original spec',
    'malformed continuations leave results unchanged',
    'offline results do not request native paging',
    'owning community fetch blocks outgoing pagination and restart; failure restores pagination and success opens an exhausted community listing',
    'returning from Library restores pagination while community IPC is held, and late success or failure cannot replace the search or report an error',
    'opening a result and returning or submitting a newer search restores paging before the superseded community settles',
  ]};
}

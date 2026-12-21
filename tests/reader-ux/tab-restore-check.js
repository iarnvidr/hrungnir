async (page) => {
  const assert = (ok, message) => { if (!ok) throw new Error(message); };
  const startup = () => page.waitForFunction(() => window.__ux.calls.some(c => c.command === 'library_state') &&
    !document.querySelector('#library-import').disabled);
  const opens = () => page.evaluate(() => window.__ux.calls
    .filter(c => c.command === 'fetch_thread' || c.command === 'open_cached_thread')
    .map(c => `${c.command}:${c.args.id}`).join(' '));
  const reload = async (prefs, position = null, libraryFocus = false) => {
    await page.evaluate(({prefs, position, libraryFocus}) => {
      localStorage.setItem('offline-reader.preferences.v1', JSON.stringify(prefs));
      localStorage.setItem('reader-ux.snapshot-position', JSON.stringify(position));
      localStorage.setItem('reader-ux.library-focus', libraryFocus ? '1' : '0');
    }, {prefs, position, libraryFocus});
    await page.reload();
  };
  const position = ['t3_article', 't1_parent'];
  try {
    await reload({tab: 'browse', postTabs: []}, position);
    await startup();
    assert(await page.locator('.post-tab-open').count() === 0 && await opens() === '',
      'an explicitly empty tab list reopened a post from native position');

    await reload({tab: 'reader'}, position);
    await page.waitForFunction(() => window.__ux.posts.has('t3_article'));
    await page.evaluate(() => { window.__ux.releasePost('t3_article'); });
    await startup();
    assert(await page.locator('.post-tab-open[aria-selected="true"]').count() === 1 &&
      await opens() === 'fetch_thread:t3_article', 'legacy preferences did not restore the native position');

    const inactive = Array.from({length: 30}, (_, i) => ({id: `t3_unknown${i}`}));
    await reload({tab: 'reader', activePostId: 't3_article', postTabs: [...inactive,
      {id: 't3_article', anchor: 't1_parent', cachedOnly: true}]});
    await startup();
    const strip = await page.evaluate(() => [...document.querySelectorAll('.post-tab-open')]
      .map(node => ({label: node.getAttribute('aria-label'), selected: node.getAttribute('aria-selected')})));
    const restoredAnchor = () => page.waitForFunction(() =>
      document.activeElement.matches('.comment[data-comment-id="t1_parent"].anchor-target'));
    assert(strip.length === 31 && inactive.every(({id}, i) => strip[i].label === `Open ${id}` && strip[i].selected === 'false') &&
      strip[30].selected === 'true' && await opens() === 'open_cached_thread:t3_article',
    'the ordered 31-tab strip or its active cached-only tab was not restored');
    const protectedTabs = await page.evaluate(() => window.__ux.calls.filter(c => c.command === 'set_open_posts').at(-1)?.args.ids);
    assert(protectedTabs?.length === 31 && protectedTabs.includes('t3_article') &&
      inactive.every(tab => protectedTabs.includes(tab.id)), 'restored background tabs were left out of the protected set');
    await restoredAnchor();

    const nonLastTabs = [
      {id: 't3_article', anchor: 't1_parent', cachedOnly: true},
      {id: 't3_inactive'},
    ];
    await reload({tab: 'reader', activePostId: 't3_article', postTabs: nonLastTabs});
    await startup();
    assert(await page.evaluate(() => Array.from(document.querySelectorAll('.post-tab-open'),
      node => node.getAttribute('aria-selected')).join(' ') === 'true false') &&
      await opens() === 'open_cached_thread:t3_article', 'a non-last active tab was not restored');
    await restoredAnchor();

    await reload({tab: 'browse', postTabs: [{id: 't3_video', cachedOnly: true}]}, null, true);
    await startup();
    const libraryTab = page.locator('#tab-library');
    const browseTab = page.locator('#tab-browse');
    const open = '#library-items [data-library-id="t3_article"] .library-item-actions button.secondary';
    const openSaved = async () => {
      await page.waitForFunction(selector => document.querySelector(selector), open);
      await page.locator(open).click();
    };
    await libraryTab.click();
    await page.evaluate(() => { window.__ux.search.holdCachedThread = true; });
    await openSaved();
    await page.waitForFunction(() => typeof window.__ux.search.releaseCachedThread === 'function');
    await browseTab.click();
    await libraryTab.click();
    await page.evaluate(() => {
      window.__ux.tabBeforeStaleReply = document.querySelector('.post-tab-open');
      window.__ux.search.holdCachedThread = false;
      window.__ux.search.releaseCachedThread();
    });
    await page.evaluate(() => new Promise(resolve => setTimeout(resolve, 0)));
    assert(await page.evaluate(() => !document.querySelector('#library-panel').hidden &&
      window.__ux.tabBeforeStaleReply?.isConnected && document.querySelectorAll('.post-tab-open').length === 1 &&
      !document.querySelector('#library-status').textContent.toLowerCase().includes('opening')),
    'a stale cached open changed the newer Library visit or left pending status');
    await page.evaluate(() => {
      window.__ux.search.holdCachedThread = true;
      window.__ux.search.releaseCachedThread = null;
      window.__ux.search.error = true;
    });
    await openSaved();
    await page.waitForFunction(() => typeof window.__ux.search.releaseCachedThread === 'function');
    const headerSearch = page.locator('#cache-search-input');
    await headerSearch.fill('fixture search failure');
    await headerSearch.press('Enter');
    await page.waitForFunction(() => document.querySelector('#connection-status').textContent === 'Reddit search failed');
    await page.evaluate(() => {
      window.__ux.search.holdCachedThread = false;
      window.__ux.search.releaseCachedThread();
    });
    await page.evaluate(() => new Promise(resolve => setTimeout(resolve, 0)));
    assert(await page.evaluate(() => !document.querySelector('#library-panel').hidden &&
      document.querySelector('#connection-status').textContent === 'Reddit search failed' &&
      !document.querySelector('#library-status').textContent.includes('Opening')),
    'the superseded open left its pending message or overwrote the search failure');

    await openSaved();
    const collapse = id => `[data-testid="collapse-${id}"]`;
    await page.waitForFunction(() => !document.querySelector('#reader-panel').hidden &&
      document.querySelector('[data-testid="collapse-t1_parent"]'));
    await page.locator(collapse('t1_parent')).click();
    await page.locator(collapse('t1_other')).click();
    await libraryTab.click();
    await page.evaluate(() => { window.__ux.search.holdSavePosition = true; });
    await page.locator('#library-search').fill('cached comment');
    await page.waitForFunction(() => document.querySelector('#library-items .library-item-meta')?.textContent.includes('Comment match'));
    await openSaved();
    await page.waitForFunction(() => typeof window.__ux.search.releaseSavePosition === 'function' &&
      !document.querySelector('#reader-panel').hidden &&
      document.activeElement.matches('.comment[data-comment-id="t1_reply"].anchor-target'));
    assert(await page.evaluate(() =>
      document.querySelector('[data-testid="collapse-t1_parent"]').getAttribute('aria-expanded') === 'true' &&
      document.querySelector('[data-testid="collapse-t1_other"]').getAttribute('aria-expanded') === 'false'),
    'opening a nested comment did not expand only its ancestors');
    assert(await opens() === ['open_cached_thread:t3_video', ...Array(4).fill('open_cached_thread:t3_article')].join(' ') && await page.evaluate(() => {
      const saves = window.__ux.calls.filter(c => c.command === 'save_position' && c.args.anchor === 't1_reply');
      return saves.length === 1 && saves[0].args.id === 't3_article';
    }), 'opening the Library comment fetched source content or saved the wrong anchor');
    assert(await page.evaluate(() => document.querySelector('#library-status').textContent === 'Opened saved post from the local cache.'),
      'cached open success waited for save_position');
    await browseTab.click();
    const state = () => page.evaluate(() => ({browse: !document.querySelector('#browse-panel').hidden,
      activeId: document.activeElement.id, status: document.querySelector('#connection-status').textContent}));
    const before = await state();
    await page.evaluate(() => { window.__ux.search.releaseSavePosition(); });
    await page.waitForFunction(() => window.__ux.search.completedPosition === 't1_reply');
    assert(before.browse && JSON.stringify(await state()) === JSON.stringify(before),
      'a completed position save changed the newer Browse view');
  } finally {
    await page.evaluate(() => {
      for (const key of ['offline-reader.preferences.v1', 'reader-ux.snapshot-position', 'reader-ux.library-focus']) localStorage.removeItem(key);
    });
  }
  return {passed: ['explicit empty tabs', 'legacy native position', 'ordered 31-tab restore', 'non-last active tab restore', 'cached Library comment focus', 'stale Library open and save do not override newer navigation']};
}

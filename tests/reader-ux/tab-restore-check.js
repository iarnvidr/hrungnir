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
    assert(strip.length === 31 && inactive.every(({id}, i) => strip[i].label === `Open ${id}` && strip[i].selected === 'false') &&
      strip[30].selected === 'true' && await opens() === 'open_cached_thread:t3_article',
    'the ordered 31-tab strip or its active cached-only tab was not restored');

    await reload({tab: 'browse', postTabs: []}, null, true);
    await startup();
    await page.evaluate(() => { window.__ux.search.holdSavePosition = true; });
    await page.locator('#tab-library').click();
    await page.locator('#library-search').fill('cached comment');
    const open = '#library-items [data-library-id="t3_article"] .library-item-actions button.secondary';
    await page.waitForFunction(selector => window.__ux.calls.some(c => c.command === 'search_saved_library') &&
      document.querySelector(selector), open);
    await page.locator(open).click();
    await page.waitForFunction(() => typeof window.__ux.search.releaseSavePosition === 'function' &&
      !document.querySelector('#reader-panel').hidden &&
      document.activeElement.matches('.comment[data-comment-id="t1_parent"].anchor-target'));
    assert(await opens() === 'open_cached_thread:t3_article' && await page.evaluate(() => {
      const saves = window.__ux.calls.filter(c => c.command === 'save_position');
      return saves.length === 1 && saves[0].args.id === 't3_article' && saves[0].args.anchor === 't1_parent';
    }), 'opening the Library comment fetched source content or saved the wrong anchor');
    await page.evaluate(() => { window.__ux.search.releaseSavePosition(); });
    await page.waitForFunction(() => document.querySelector('#library-status').textContent === 'Opened saved post from the local cache.');
  } finally {
    await page.evaluate(() => {
      for (const key of ['offline-reader.preferences.v1', 'reader-ux.snapshot-position', 'reader-ux.library-focus']) localStorage.removeItem(key);
    });
  }
  return {passed: ['explicit empty tabs', 'legacy native position', 'ordered 31-tab restore', 'cached Library comment focus']};
}

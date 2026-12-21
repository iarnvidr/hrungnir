async (page) => {
  const assert = (condition, message) => { if (!condition) throw new Error(message); };
  const articleCalls = () => page.evaluate(() => window.__ux.calls
    .filter(call => call.command === 'fetch_link_article').map(call => call.args));
  const body = page.locator('.reader-article-slot .link-article-body');
  const fetchArticle = page.getByRole('button', {name: 'Fetch article', exact: true});
  const retryLocal = page.getByRole('button', {name: 'Retry local lookup', exact: true});
  const liveRow = page.locator('[data-thread-id="t3_article"] .thread-open');
  const workspace = page.getByRole('tab', {name: 'Subreddits & posts', exact: true});
  const openLibrary = async () => {
    await page.locator('#tab-library').click();
    await page.locator('[data-library-id="t3_article"] .library-item-actions button.secondary').click();
  };
  const waitForMiss = () => page.waitForFunction(() => !document.querySelector('#reader-panel').hidden &&
    document.querySelector('.reader-article-slot button')?.textContent === 'Fetch article');

  await page.evaluate(() => localStorage.clear());
  await page.reload();
  await page.waitForFunction(() => document.querySelectorAll('.thread-item').length === 28 &&
    !document.querySelector('#header-search-submit').disabled);
  await liveRow.click();
  await page.waitForFunction(() => window.__ux.articles.has('t3_article') && window.__ux.posts.has('t3_article'));
  await page.evaluate(() => window.__ux.releasePost('t3_article'));
  await page.waitForFunction(() => document.querySelector('#connection-status')?.textContent === 'Ready');
  await page.locator('#save-post-button').click();
  await page.waitForFunction(() => document.querySelector('#save-post-button')?.textContent === 'Saved to Library');
  await openLibrary();
  await waitForMiss();
  let calls = await articleCalls();
  assert(calls.length === 2 && calls[0].cached_only === false && calls[1].cached_only === true &&
    calls.every(call => call.expected_source === 'https://example.org/story0'), 'Library did not check disk independently of the held online request');
  await page.evaluate(() => window.__ux.releaseArticle('t3_article'));
  await page.waitForFunction(() => window.__ux.articleCompleted.includes('t3_article'));
  assert(await body.count() === 0 && await fetchArticle.isVisible(), 'old live reply attached to the Library visit');

  // Applying cache settings redraws the same reader with the same source.
  await page.evaluate(() => window.__ux.emit('tab-shortcut', 'settings'));
  await page.waitForFunction(() => document.querySelector('#cache-settings-status').textContent.startsWith('Saved'));
  await page.locator('#post-cache-apply').click();
  await page.waitForFunction(() => document.querySelector('#cache-settings-status').textContent.startsWith('Saved') &&
    window.__ux.calls.some(call => call.command === 'set_cache_settings'));
  await page.locator('#settings-close').click();
  assert((await articleCalls()).length === 2 && await fetchArticle.isVisible(), 'redraw retried or upgraded the cache miss');

  await page.evaluate(() => window.__ux.articleDisk.set('t3_article', 'Library article text already on disk.'));
  await openLibrary();
  await page.waitForFunction(() => !document.querySelector('#reader-panel').hidden &&
    document.querySelector('.reader-article-slot .link-article-body')?.textContent.includes('Library article text'));
  calls = await articleCalls();
  assert(calls.length === 3 && calls[2].cached_only === true, 'Library disk hit triggered a live fetch');
  await page.locator('.reader-article-slot .save-cached-article').click();
  await page.waitForFunction(() => window.__ux.calls.some(c => c.command === 'save_cached_content' &&
    c.args.content === 'article' && c.args.id === 't3_article' && c.args.collection === 'Articles'));
  assert((await articleCalls()).length === 3, 'saving a cached article contacted its publisher again');
  await page.evaluate(() => window.__ux.articleDisk.delete('t3_article'));

  await workspace.click();
  const discussionCalls = () => page.evaluate(() => window.__ux.calls.filter(call => call.command === 'fetch_thread').length);
  const beforeBackground = await discussionCalls();
  await liveRow.click({modifiers: ['Control']});
  assert(await discussionCalls() === beforeBackground, 'same-ID background open requested discussion online');
  assert(await page.evaluate(() => JSON.parse(localStorage.getItem('offline-reader.preferences.v1'))
    .postTabs.find(tab => tab.id === 't3_article').cachedOnly), 'same-ID background open changed the saved tab mode');
  await page.locator('.post-tab-open').filter({hasText: 'A readable article'}).click();
  await waitForMiss();
  await page.reload();
  await waitForMiss();
  calls = await articleCalls();
  assert(calls.length === 1 && calls[0].cached_only === true, 'restored cached-only tab attempted a live fetch');
  await fetchArticle.click();
  await page.waitForFunction(() => window.__ux.articles.has('t3_article'));
  calls = await articleCalls();
  assert(calls.length === 2 && calls[1].cached_only === false, 'Fetch article did not opt into an online request');
  await page.evaluate(() => window.__ux.releaseArticle('t3_article'));
  await page.waitForFunction(() => document.querySelector('.reader-article-slot .link-article-body'));
  assert((await body.innerText()).includes('Paragraph 1'), 'explicit fetch did not render the article');

  // A new cached visit can opt in to an exact-match live request already in flight.
  await workspace.click();
  await liveRow.click();
  await page.waitForFunction(() => window.__ux.articles.has('t3_article'));
  // Use Downloaded search to switch the same ID back to cached mode.
  const openDownloaded = async (id) => {
    await workspace.click();
    await page.evaluate(id => {
      window.__ux.search.hits = [{ id, title: 'Downloaded article post', subreddit: 'space', snippet: 'A saved match' }];
    }, id);
    await page.locator('#cache-search-input').fill('downloaded article');
    await page.locator('#search-scope').selectOption('cache');
    await page.locator('#header-search-submit').click();
    const selector = `#thread-list .cache-search-hit[data-thread-id="${id}"]`;
    await page.waitForFunction(selector => document.querySelector(selector), selector);
    await page.locator(selector).click();
  };
  await openDownloaded('t3_article');
  await waitForMiss();
  const beforeJoin = (await articleCalls()).length;
  await fetchArticle.click();
  assert((await articleCalls()).length === beforeJoin, 'Fetch article did not join the matching in-flight request');
  await page.evaluate(() => window.__ux.releaseArticle('t3_article'));
  await page.waitForFunction(() => document.querySelector('.reader-article-slot .link-article-body'));

  const refreshDiscussion = async () => {
    await page.evaluate(() => { window.__ux.previousDiscussion = document.querySelector('#discussion-comments'); });
    await page.locator('.discussion-refresh').press('Enter');
    await page.waitForFunction(() => document.querySelector('#discussion-comments') !== window.__ux.previousDiscussion &&
      document.querySelector('.discussion-refresh-status')?.textContent.startsWith('Discussion updated'));
  };
  // Cross a task boundary so the fixture reply and its reader continuations have run.
  const finishArticle = async () => {
    const completed = await page.evaluate(() => new Promise(resolve => {
      const { articles, releaseArticle } = window.__ux;
      releaseArticle('t3_article');
      setTimeout(() => resolve(!articles.has('t3_article')), 0);
    }));
    assert(completed, 'held article response did not complete');
  };

  // Downloaded search must read local text; a DB error is not a cache miss.
  await page.evaluate(() => window.__ux.articleErrors.add('t3_fixture4'));
  await openDownloaded('t3_fixture4');
  await page.waitForFunction(() => document.querySelector('.reader-article-slot .error-text')?.textContent.includes('database unavailable'));
  assert(await retryLocal.isVisible() && await fetchArticle.count() === 0, 'DB error was presented as a cache miss');
  const beforeErrorRefresh = (await articleCalls()).length;
  await refreshDiscussion();
  assert((await articleCalls()).length === beforeErrorRefresh && await retryLocal.isVisible(), 'same-source refresh retried a local error');
  await page.evaluate(() => {
    window.__ux.articleErrors.delete('t3_fixture4');
    window.__ux.articleDisk.set('t3_fixture4', 'Readable article text already on disk.');
  });
  await retryLocal.click();
  await page.waitForFunction(() => document.querySelector('.reader-article-slot .link-article-body')?.textContent.includes('already on disk'));
  calls = await articleCalls();
  const downloaded = calls.filter(call => call.id === 't3_fixture4');
  assert(downloaded.length === 2 && downloaded.every(call => call.cached_only && call.expected_source === 'https://example.org/story4'),
    'Downloaded search or its explicit retry contacted the publisher');

  // Refresh the same ID while an explicitly requested live article is held.
  await openDownloaded('t3_article');
  await waitForMiss();
  const beforeRefresh = (await articleCalls()).length;
  await refreshDiscussion();
  assert((await articleCalls()).length === beforeRefresh && await fetchArticle.isVisible(), 'same-source refresh retried a cache miss');
  await fetchArticle.click();
  await page.waitForFunction(() => window.__ux.articles.has('t3_article'));
  const newSource = 'https://news.example.org/refreshed-story';
  await page.evaluate(source => {
    window.__ux.readerHeading = document.querySelector('#thread-view h1');
    window.__ux.threads.find(thread => thread.id === 't3_article').link_url = source;
  }, newSource);
  await refreshDiscussion();
  await waitForMiss();
  const [held, replacement, ...extra] = (await articleCalls()).slice(beforeRefresh);
  assert(held?.expected_source === 'https://example.org/story0' && held.cached_only === false &&
    replacement?.expected_source === newSource && replacement.cached_only === true && !extra.length,
    'source refresh did not start one new lookup in the visit’s cached-only mode');
  assert(await page.evaluate(() => window.__ux.articles.has('t3_article') &&
    document.querySelector('#thread-view h1') === window.__ux.readerHeading), 'refresh lost the pending reply or redrew the reader');
  await finishArticle();
  assert(await body.count() === 0 && await fetchArticle.isVisible(), 'late old-source article replaced the new source’s cache miss');

  // An unchanged URL can become ineligible from a hint alone, before any media is downloaded.
  await fetchArticle.click();
  await page.waitForFunction(() => window.__ux.articles.has('t3_article'));
  const loadImage = page.locator('.reader-media-slot').getByRole('button', {name: 'Load image', exact: true});
  await page.evaluate(() => {
    window.__ux.mediaHints.t3_article = { kind: 'image', count: 1 };
    window.__ux.search.refreshedMedia = [];
  });
  await refreshDiscussion();
  assert(await page.locator('.reader-article-slot').count() === 0 && await loadImage.isVisible() && await loadImage.isEnabled(),
    'hint-only refresh did not replace the article slot with a Load image control');
  await finishArticle();
  assert(await page.locator('.reader-article-slot').count() === 0 && (await articleCalls()).length === beforeRefresh + 3,
    'ineligible refresh kept the article slot or fetched another article');
  await page.evaluate(() => { window.__ux.search.refreshedMedia = [{ kind: 'image', name: 'Previous image' }]; });
  await refreshDiscussion();
  assert(await page.locator('.reader-media-slot .media-section').isVisible() && await loadImage.count() === 0,
    'downloaded media did not replace the pending Load image control');
  await page.evaluate(() => { delete window.__ux.mediaHints.t3_article; });
  await refreshDiscussion();
  assert(await page.locator('.reader-article-slot').count() === 0 && (await articleCalls()).length === beforeRefresh + 3,
    'downloaded media did not keep the same source ineligible without a hint');
  const finalSource = 'https://news.example.org/newly-eligible';
  await page.evaluate(source => {
    window.__ux.search.refreshedMedia = [];
    window.__ux.threads.find(thread => thread.id === 't3_article').link_url = source;
    window.__ux.articleDisk.set('t3_article', 'Refreshed source already on disk.');
  }, finalSource);
  await refreshDiscussion();
  await page.waitForFunction(() => document.querySelector('.reader-article-slot .link-article-body')?.textContent === 'Refreshed source already on disk.');
  calls = await articleCalls();
  assert(calls.length === beforeRefresh + 4 && calls.at(-1).cached_only && calls.at(-1).expected_source === finalSource,
    'newly eligible source did not get a fresh local lookup');
  return {passed: [
    'online automatic load',
    'Library disk hit and isolation from late live reply',
    'redraw and same-ID background open',
    'cached tab restore and explicit fetch',
    'explicit join for matching source',
    'Downloaded local error and disk hit',
    'same-source refresh does not retry misses or errors',
    'source refresh fences a pending article and keeps the visit mode',
    'hint-only refresh drops the article and offers Load image',
    'refresh removes and restores the article slot as eligibility changes',
  ]};
}

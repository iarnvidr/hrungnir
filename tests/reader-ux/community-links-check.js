async (page) => {
  const assert = (ok, message) => { if (!ok) throw new Error(message); };
  await page.setViewportSize({width: 1280, height: 900});
  await page.evaluate(() => localStorage.clear());
  await page.reload();
  await page.waitForFunction(() => document.querySelectorAll('.thread-item').length === 28);
  await page.screenshot({path:'artifacts/reader-ux/feed-preview.png'});
  await page.locator('#feed-style [value="compact"]').click();
  assert(await page.evaluate(() => document.documentElement.dataset.feedStyle === 'compact'), 'compact mode');
  await page.screenshot({path:'artifacts/reader-ux/feed-compact.png'});
  await page.evaluate(() => window.__ux.emit('tab-shortcut', 'settings'));
  await page.locator('#web-destination').selectOption('browser');
  await page.locator('#youtube-destination').selectOption('muninn');
  await page.locator('#article-display').selectOption('preview');
  await page.locator('#article-collection').fill('Long reads');
  await page.locator('#settings-close').click();
  await page.reload();
  await page.waitForFunction(() => document.querySelectorAll('.thread-item').length === 28);
  assert(await page.evaluate(() => document.documentElement.dataset.feedStyle === 'compact' &&
    document.querySelector('#youtube-destination').value === 'muninn'), 'reload preferences');
  await page.locator('#feed-style [value="cards"]').click();
  await page.locator('[data-thread-id="t3_article"] .open-web-link').click();
  assert(await page.evaluate(() => window.__ux.calls.some(c => c.command === 'open_web_link' &&
    c.args.destination === 'browser' && c.args.url === 'https://example.org/story0')), 'system browser routing');
  await page.locator('[data-thread-id="t3_article"] .choose-link').click();
  assert(!/Muninn/.test(await page.locator('#link-options').innerText()), 'invalid Muninn destination shown');
  await page.locator('#link-picker [data-dismiss]').click();
  await page.locator('#community-directory').click();
  await page.locator('.directory-filter').fill('space');
  await page.locator('.directory-row button:last-child').click();
  assert(await page.locator('.graph-node').count() === 6, 'bounded community neighborhood');
  assert(await page.evaluate(() => {
    const map = document.querySelector('.connection-graph');
    window.__mapBefore = map;
    return map.querySelectorAll('path').length >= 6 && map.querySelector('.graph-peers').textContent.includes('example.org');
  }), 'missing edges to shared sites');
  await page.screenshot({path:'artifacts/reader-ux/connections-desktop.png'});
  await page.getByRole('button', {name:'Shared sites', exact:true}).click();
  assert(await page.evaluate(() => document.querySelector('.graph-node')?.textContent.includes('example.org') &&
    document.querySelectorAll('.source-group').length >= 2), 'shared domain lost its communities');
  await page.screenshot({path:'artifacts/reader-ux/shared-sites.png'});
  await page.locator('.source-group').click();
  assert(await page.evaluate(() => document.querySelector('.map-board.as-list') &&
    document.querySelectorAll('.graph-node').length > 6 &&
    document.querySelector('.graph-hub').textContent.includes('example.org')), 'community drill-down kept the six-node limit');
  await page.getByRole('button', {name:'Back', exact:true}).click();
  await page.getByRole('button', {name:'Back', exact:true}).click();
  await page.evaluate(() => { window.__mapBefore = document.querySelector('.connection-graph'); });
  await page.locator('.map-tools input').fill('episode discussion');
  assert(await page.locator('.graph-node').count() === 1, 'map search missed local post');
  await page.locator('.map-tools input').fill('');
  await page.getByRole('button', {name: 'Zoom in', exact: true}).click();
  await page.locator('.graph-node').click();
  assert(await page.evaluate(() => document.querySelector('.connection-graph') === window.__mapBefore &&
    document.querySelector('.graph-node[aria-pressed=true]') && document.querySelector('path.active')),
    'selection rebuilt the graph or failed to highlight its edge');
  await page.getByRole('button', {name: 'Explore connections', exact: true}).click();
  assert(await page.evaluate(() => document.querySelector('.graph-branches').textContent.includes('example.org')),
    'post did not point to its source');
  await page.getByRole('button', {name: 'Back', exact: true}).click();
  assert(await page.evaluate(() => document.querySelector('.connection-graph').style.getPropertyValue('--map-zoom') === '1.25'),
    'lost zoom after going back');
  await page.getByRole('button', {name: 'Local feed', exact: true}).click();
  await page.locator('#explore .directory-filter').fill('episode discussion');
  assert(await page.locator('.local-post').count() === 1, 'cached community filter');
  await page.locator('#explore [data-dismiss]').click();
  assert(await page.evaluate(() => !window.__ux.calls.some(c => ['fetch_subreddit','fetch_thread'].includes(c.command))),
    'graph navigation fetched a source');
  await page.evaluate(() => {
    window.__ux.articleDisk.set('t3_article', 'Offline story\n\nhttps://youtu.be/abcdef12345?t=34');
  });
  await page.locator('#open-connections').click();
  await page.locator('.node-preview button').click();
  await page.waitForFunction(() => document.querySelector('.reader-article-slot .article-preview'));
  assert(await page.evaluate(() => !document.querySelector('.article-preview').open), 'collapsed article');
  await page.locator('.reader-article-slot .feed-tools button').click();
  await page.locator('#article-text a').click();
  assert(await page.evaluate(() => window.__ux.calls.some(c => c.command === 'open_web_link' &&
    c.args.destination === 'muninn' && c.args.url === 'https://youtu.be/abcdef12345?t=34')), 'Muninn handoff');
  await page.locator('#article-reader [data-dismiss]').click();
  await page.locator('.save-cached-article').click();
  assert(await page.evaluate(() => window.__ux.calls.some(c => c.command === 'save_cached_content' &&
    c.args.collection === 'Long reads')), 'custom article collection');
  assert(await page.evaluate(() => window.__ux.calls.filter(c => c.command === 'fetch_link_article')
    .every(c => c.args.cached_only)), 'unexpected network article request');
  await page.locator('#tab-browse').click();
  await page.locator('#quick-sort [value="new"]').click();
  await page.waitForFunction(() => window.__ux.calls.some(c => c.command === 'fetch_subreddit' && c.args.sort === 'new') &&
    document.querySelector('#quick-sort [value="new"]').getAttribute('aria-pressed') === 'true');
  assert(await page.evaluate(() => !document.querySelector('#quick-sort [value="top"]').disabled),
    'refresh left sort controls disabled');
  await page.setViewportSize({width: 500, height: 800});
  await page.locator('#open-connections').click();
  assert(await page.evaluate(() => {
    const dialog = document.querySelector('#explore');
    return dialog.open && dialog.scrollWidth <= dialog.clientWidth;
  }), 'narrow graph overflow');
  assert(await page.evaluate(() => !!document.querySelector('.map-board.as-list')), 'narrow view should use the list');
  await page.screenshot({path:'artifacts/reader-ux/connections-narrow.png'});
  await page.keyboard.press('Escape');
  await page.setViewportSize({width: 1360, height: 900});
  await page.evaluate(() => localStorage.clear());
  await page.reload();
  await page.waitForFunction(() => document.querySelectorAll('.thread-item').length === 28);
  await page.evaluate(() => {
    window.__firstFeedRow = document.querySelector('.thread-item');
    window.__ux.search.comments = [{id:'t1_first', parent_id:'t3_article', body:'First local reply'}];
  });
  await page.locator('[data-thread-id="t3_article"] .thread-open').click();
  await page.waitForFunction(() => window.__ux.posts.has('t3_article'));
  await page.evaluate(() => window.__ux.releasePost('t3_article'));
  await page.waitForFunction(() => document.querySelector('[data-comment-id="t1_first"]'));
  assert(await page.evaluate(() => !document.querySelector('#reading-index').hidden &&
    document.querySelector('.index-post[aria-current]')?.dataset.post === 't3_article' &&
    document.querySelector('.thread-item') === window.__firstFeedRow), 'opening a post lost the feed or reading index');
  await page.screenshot({path:'artifacts/reader-ux/reading-desktop.png'});
  await page.locator('#focus-reading').click();
  assert(await page.evaluate(() => !document.querySelector('.rail').getClientRects().length &&
    document.querySelector('#reading-index').hidden && document.querySelector('[data-comment-id="t1_first"]')),
    'focus mode did not isolate the open discussion');
  await page.screenshot({path:'artifacts/reader-ux/reading-focus.png'});
  await page.keyboard.press('Escape');
  await page.waitForFunction(() => !document.querySelector('#reading-index').hidden &&
    !document.querySelector('#reader-panel').hidden);
  await page.evaluate(() => window.__ux.emit('tab-shortcut', 'settings'));
  await page.locator('#subreddit-tabs-layout').selectOption('horizontal');
  await page.locator('#post-tabs-layout').selectOption('vertical');
  await page.locator('#settings-close').click();
  await page.locator('#focus-reading').click();
  assert(await page.evaluate(() => ['.workspace-tabs', '.rail', '.masthead'].every(s =>
    !document.querySelector(s).getClientRects().length)), 'alternate orientation obscured focus mode');
  await page.locator('#focus-reading').click();
  await page.waitForFunction(() => document.querySelector('.rail').getClientRects().length &&
    document.querySelector('.workspace-tabs').getClientRects().length);
  const before = await page.evaluate(() => window.__ux.calls.filter(c=>c.command === 'fetch_thread').length);
  await page.locator('#index-filter').fill('episode discussion');
  assert(await page.locator('.index-post').count() === 1 && await page.evaluate(n =>
    window.__ux.calls.filter(c=>c.command === 'fetch_thread').length === n, before), 'filter changed the source');
  await page.locator('#index-filter').press('Escape');
  assert(await page.locator('.index-post').count() === 28, 'clearing index filter lost the original feed');
  await page.locator('#next-post').click();
  await page.waitForFunction(() => window.__ux.posts.has('t3_video'));
  await page.evaluate(() => window.__ux.releasePost('t3_video'));
  await page.waitForFunction(() => document.querySelector('.index-post[aria-current]')?.dataset.post === 't3_video');
  await page.locator('#reading-back').click();
  assert(await page.evaluate(() => !document.querySelector('#browse-panel').hidden &&
    window.__firstFeedRow === document.querySelector('.thread-item')), 'feed rebuilt on return');
  return {passed: ['feed layout', 'community connections', 'link routing', 'article presentation and save']};
}

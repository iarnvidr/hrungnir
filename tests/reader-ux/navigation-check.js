async (page) => {
  const assert = (value, message) => { if (!value) throw new Error(message); };
  await page.setViewportSize({ width: 1100, height: 600 });
  // Restart into a mixed-community feed whose saved order differs from the snapshot.
  const preferencesKey = 'offline-reader.preferences.v1';
  const survivingIds = ['t3_video', 't3_article'];
  await page.evaluate(({ preferencesKey, survivingIds }) => {
    localStorage.setItem(preferencesKey, JSON.stringify({
      tab: 'browse', lastSubreddit: 'popular',
      listings: { popular: [survivingIds[0], 't3_expired', survivingIds[1]] },
      postTabs: [], activePostId: null,
    }));
  }, { preferencesKey, survivingIds });
  for (const restart of ['first reload', 'second reload']) {
    await page.reload();
    // Wait for startup to finish, even if it restores the wrong listing.
    await page.waitForFunction(() => !document.querySelector('#browse-submit').disabled);
    const restored = await page.evaluate((key) => ({
      browseVisible: !document.querySelector('#browse-panel').hidden,
      heading: document.querySelector('#current-subreddit').textContent,
      ids: [...document.querySelectorAll('.thread-item')].map(row => row.dataset.threadId),
      prefs: JSON.parse(localStorage.getItem(key)),
      fetchedListing: window.__ux.calls.some(({ command }) => ['fetch_subreddit', 'fetch_listing_page'].includes(command)),
      hasPagination: !document.querySelector('#listing-pagination').hidden,
    }), preferencesKey);
    assert(restored.browseVisible && restored.heading === 'Posts in r/popular', `${restart}: did not show the popular feed in Browse (heading: ${restored.heading})`);
    assert(JSON.stringify(restored.ids) === JSON.stringify(survivingIds), `${restart}: rendered the wrong rows or order: ${restored.ids}`);
    assert(restored.prefs.lastSubreddit === 'popular' && JSON.stringify(restored.prefs.listings.popular) === JSON.stringify(survivingIds), `${restart}: did not persist the repaired popular listing`);
    assert(!restored.fetchedListing, `${restart}: restoring from cache unexpectedly fetched a listing`);
    assert(!restored.hasPagination, `${restart}: restored feed offered pagination without a cursor`);
  }
  await page.evaluate(() => localStorage.clear());
  await page.reload();
  await page.waitForFunction(() => document.querySelectorAll('.thread-item').length === 28);
  const browse = page.locator('#tab-browse');
  const fetch = async (name) => {
    await page.locator('#subreddit-input').fill(name);
    await page.locator('#browse-submit').click();
    await page.waitForFunction(name => document.querySelector('#current-subreddit').textContent.includes(name) && !document.querySelector('#browse-submit').disabled, name);
  };
  await fetch('soccer');
  await page.evaluate(() => window.scrollTo(0, 650));
  const soccerScroll = await page.evaluate(() => window.scrollY);
  assert(soccerScroll > 500, 'fixture must scroll enough to exercise navigation');
  await page.locator('#browse-refresh').click();
  await page.waitForFunction(() => !document.querySelector('#browse-submit').disabled);
  assert(Math.abs(await page.evaluate(() => window.scrollY) - soccerScroll) < 2, 'refresh lost the current listing position');
  const tabs = await page.locator('.workspace-tabs').boundingBox();
  const rail = await page.locator('.rail').boundingBox();
  assert(Math.abs(tabs.y) < 1 && rail.y >= tabs.height - 1 && rail.y < tabs.height + 2, 'tabs and navigator must stay visible while scrolling');
  assert(await page.evaluate(() => document.querySelector('.reader-tabs [role="tab"]').id === 'tab-browse'), 'navigator is not the first tab');
  await fetch('space');
  assert(await page.evaluate(() => window.scrollY) === 0, 'new subreddit inherited previous scroll');
  await page.evaluate(() => window.scrollTo(0, 300));
  await page.getByRole('button', {name: 'r/soccer', exact: true}).click();
  await page.waitForFunction(() => !document.querySelector('#browse-submit').disabled);
  assert(Math.abs(await page.evaluate(() => window.scrollY) - soccerScroll) < 2, 'subreddit scroll was not restored');
  await page.getByRole('button', {name: 'r/space', exact: true}).click();
  await page.waitForFunction(() => !document.querySelector('#browse-submit').disabled);
  assert(Math.abs(await page.evaluate(() => window.scrollY) - 300) < 2, 'second subreddit lost its own position');
  await page.locator('#tab-library').click();
  await browse.click();
  assert(Math.abs(await page.evaluate(() => window.scrollY) - 300) < 2, 'library round trip lost listing position');
  // Open a visible post without scrolling the listing back to its first row.
  await page.evaluate(() => document.querySelector('[data-thread-id="t3_discussion"] .thread-open').click());
  await page.waitForFunction(() => !document.querySelector('#reader-panel').hidden);
  await page.evaluate(() => {
    window.__ux.threads.find(thread => thread.id === 't3_discussion').body = Array.from({length: 100}, (_, index) => `Discussion paragraph ${index}.`).join('\n\n');
    window.__ux.releasePost('t3_discussion');
  });
  await page.waitForFunction(() => document.querySelector('.thread-body')?.textContent.includes('Discussion paragraph 99'));
  await page.evaluate(() => window.scrollTo(0, 450));
  await browse.click();
  assert(Math.abs(await page.evaluate(() => window.scrollY) - 300) < 2, 'post round trip lost listing position');
  await browse.focus();
  await page.keyboard.press('ArrowRight');
  assert(await page.locator('#reader-panel').isVisible(), 'keyboard navigation skipped the open post');
  assert(Math.abs(await page.evaluate(() => window.scrollY) - 450) < 2, 'post lost its own reading position');
  await page.keyboard.press('Home');
  assert(await page.locator('#browse-panel').isVisible(), 'Home did not return to navigator');
  await page.setViewportSize({width: 500, height: 800});
  assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), 'narrow layout overflows');
  await page.evaluate(() => window.scrollTo(0, 700));
  const narrowRail = await page.locator('.rail').boundingBox();
  const narrowList = await page.locator('.post-browser').boundingBox();
  assert(narrowRail.y >= 0 && narrowRail.x + narrowRail.width <= narrowList.x + 1, 'narrow navigator covers the listing');
  await page.screenshot({path: '/tmp/hrungnir-navigation-narrow.png'});
  await page.setViewportSize({width: 1100, height: 700});
  await page.screenshot({path: '/tmp/hrungnir-navigation-desktop.png'});
  return {passed: ['surviving feed rows across reloads', 'sticky navigator', 'tabs above header', 'navigator first', 'independent subreddit positions', 'post and library round trips', 'keyboard tab navigation', 'narrow layout']};
}

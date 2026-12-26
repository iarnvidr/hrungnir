async (page) => {
  const assert = (ok, message) => { if (!ok) throw new Error(message); };
  const reset = async () => {
    await page.evaluate(() => localStorage.clear());
    await page.reload();
    await page.waitForFunction(() => document.querySelectorAll('.thread-item').length === 28);
  };
  const visit = async name => {
    await page.evaluate(() => window.dispatchEvent(new KeyboardEvent('keydown', {key:'l', metaKey:true})));
    const input = page.locator('#cache-search-input');
    assert(await input.evaluate(node => node === document.activeElement), 'Cmd+L did not focus the header');
    await input.fill('r ' + name);
    assert(await page.locator('#cache-search-list .cache-search-hit').innerText() === 'Go to r/' + name,
      'community command did not take priority over cached matches');
    await page.keyboard.press('Enter');
    await page.waitForFunction(value => window.__ux.search.completedCommunities.includes(value) &&
      !document.querySelector('#browse-submit').disabled, name);
  };
  await reset();
  await page.locator('#cache-search-input').fill('r buildap');
  assert(await page.evaluate(() => document.querySelector('#community-matches button')?.textContent.toLowerCase().startsWith('r/buildapc')),
    'missing offline subreddit suggestions in command search');
  await page.locator('#subreddit-input').fill('directory_fix');
  await page.waitForFunction(() => document.querySelector('#browse-matches button')?.textContent.includes('directory_fixture'));
  assert(await page.evaluate(() => {
    const list = window.communityDirectory;
    list.observe([{subreddit:'NewFixturePlace'}, {subreddit:'bad/name'}]);
    return list.lookup('newfixture', [], [], 5)[0]?.name === 'newfixtureplace' &&
      list.lookup('soccre', [], [], 5).some(hit => hit.name.toLowerCase()==='soccer') &&
      !localStorage.getItem('hrungnir.communities.v1').includes('bad/name');
  }), 'community learning, name validation or typo suggestions failed');
  await page.reload();
  await page.waitForFunction(() => document.querySelectorAll('.thread-item').length === 28);
  assert(await page.evaluate(() => window.communityDirectory.lookup('newfixture', [], [], 5)[0]?.name === 'newfixtureplace'),
    'observed community did not survive reload');
  await visit('games');
  assert(await page.evaluate(() => !window.__ux.calls.some(c => c.args?.query === 'r games') &&
    document.querySelector('#current-subreddit').textContent.includes('r/games')), 'command became a search');
  await page.evaluate(() => {
    window.__ux.search.comments = [{ id:'t1_quest', parent_id:'t3_article',
      body:'[ The cut quest. ]( https://github.com/glassfish777/WhatLiesUnseen/releases ) See [more](https://example.org/a_(b)). [bad](https://user:pass@example.org/) https://example.org/end.' }];
  });
  await page.locator('[data-thread-id="t3_article"] .thread-open').click();
  await page.waitForFunction(() => window.__ux.posts.has('t3_article'));
  await page.evaluate(() => window.__ux.releasePost('t3_article'));
  await page.waitForFunction(() => document.querySelector('[data-comment-id="t1_quest"]'));
  assert(await page.evaluate(() => {
    const body = document.querySelector('[data-comment-id="t1_quest"] .comment-body');
    const links = [...body.querySelectorAll('a')];
    return links.length === 3 && links[0].textContent === 'The cut quest.' && !body.textContent.includes('github.com') &&
      links[0].href === 'https://github.com/glassfish777/WhatLiesUnseen/releases' &&
      links[1].href === 'https://example.org/a_(b)' && links[2].href === 'https://example.org/end';
  }), 'Markdown labels, unsafe destinations or bare URLs were mishandled');

  await reset();
  await page.evaluate(() => Object.assign(window.__ux.search, {provideMedia:true, holdMedia:true}));
  const row = '[data-thread-id="t3_video"]';
  await page.locator(row + ' .thread-card-actions .save-cached-media').click();
  await page.waitForFunction(() => typeof window.__ux.search.releaseMedia === 'function');
  assert(await page.evaluate(() => !window.__ux.calls.some(c => c.command === 'save_cached_content')), 'saved before download');
  await page.evaluate(() => window.__ux.search.releaseMedia());
  await page.waitForFunction(() => document.querySelector('.thread-card-actions .save-cached-media')?.textContent === 'Saved to Library');
  assert(await page.evaluate(() => {
    const saves = window.__ux.calls.filter(c => c.command === 'save_cached_content');
    return saves.length === 1 && saves[0].args.content === 'media' && saves[0].args.collection === 'Media' &&
      document.querySelector('[data-thread-id="t3_video"] .inline-media video')?.src.includes('/t3_video/clip.mp4');
  }), 'pre-load save failed to keep a playable local file');

  await reset();
  await page.evaluate(() => Object.assign(window.__ux.search, {enablePaging:true, provideMedia:true, holdMedia:true}));
  await visit('soccer');
  await page.locator('#auto-media').click();
  await page.waitForFunction(() => typeof window.__ux.search.releaseMedia === 'function');
  await page.locator(row + ' .thread-card-actions .save-cached-media').click();
  await page.evaluate(() => {
    window.__ux.search.holdMedia = false;
    window.__ux.search.releaseMedia();
  });
  await page.waitForFunction(() => document.querySelector('.thread-card-actions .save-cached-media')?.textContent === 'Saved to Library');
  for (let count = 27; count <= 28; count++) {
    await page.evaluate(() => document.querySelector('#listing-sentinel').scrollIntoView({block:'center'}));
    await page.waitForFunction(n => document.querySelectorAll('.thread-item').length >= n, count);
  }
  await page.waitForFunction(() => document.querySelector('[data-thread-id="t3_fixture27"] .inline-media video'));
  assert(await page.evaluate(() => {
    const calls = window.__ux.calls.filter(c => c.command === 'fetch_thread' && c.args.include_media !== false);
    return calls.length === 2 && new Set(calls.map(c => c.args.id)).size === 2 &&
      window.__ux.calls.filter(c => c.command === 'save_cached_content').length === 1;
  }), 'auto fetch duplicated downloads or permanently saved unrequested media');
  await visit('games');
  assert(await page.evaluate(() => !document.querySelector('#auto-media').checked), 'auto fetch leaked to another subreddit');
  await page.locator('#auto-media-scope').selectOption('all');
  await page.locator('#auto-media').click();
  await page.waitForFunction(() => document.querySelector('#fetch-all-media-status').textContent.startsWith('Finished'));
  await page.reload();
  await page.waitForFunction(() => document.querySelector('#auto-media').checked && window.__ux.calls.some(c => c.command === 'fetch_thread'));
  assert(await page.locator('#auto-media-scope').inputValue() === 'all', 'global auto fetch did not persist');
  await page.evaluate(() => localStorage.clear());
  return {passed:['Cmd+L direct community navigation','safe labeled comment links','save before playback',
    'automatic media on continued pages','shared in-flight save','subreddit and global preferences']};
}

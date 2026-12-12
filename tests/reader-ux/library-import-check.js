async (page) => {
  const assert = (condition, message) => { if (!condition) throw new Error(message); };
  const importButton = page.locator('#library-import');
  const libraryStatus = page.locator('#library-status');
  const refreshFailed = 'Library bundle imported, but the library view could not be refreshed. Library view unavailable Reopen the Library to try again.';
  const waitForStatus = (text) => page.waitForFunction(text =>
    document.querySelector('#library-status').textContent === text &&
    !document.querySelector('#library-import').disabled, text);
  const shownItems = () => page.evaluate(() => [...document.querySelectorAll('#library-items [data-library-id]')]
    .map(row => row.dataset.libraryId).join(' '));
  let callStart = 0;
  const libraryCalls = () => page.evaluate(start => window.__ux.calls.slice(start)
    .map(call => call.command).filter(command => ['import_library_bundle', 'library_state', 'remove_library_item'].includes(command)).join(' '), callStart);
  const startImport = async (mode, id, failRead, holdRead = false) => {
    callStart = await page.evaluate(options => {
      Object.assign(window.__ux.libraryImport, options);
      return window.__ux.calls.length;
    }, { mode, id, failRead, holdRead });
    await importButton.click();
  };
  const attempt = async (mode, id, failRead, status) => {
    await startImport(mode, id, failRead);
    await waitForStatus(status);
  };
  const reopenLibrary = async () => {
    await page.locator('#tab-browse').click();
    assert(await page.locator('#library-panel').isHidden(), 'Browse did not close the Library');
    await page.locator('#tab-library').click();
  };
  const waitForHeldRead = () => page.waitForFunction(() => typeof window.__ux.libraryImport.releaseRead === 'function');
  const finishFallback = async () => {
    await page.evaluate(() => window.__ux.libraryImport.releaseRead());
    await page.waitForFunction(() => !document.querySelector('#library-import').disabled);
  };

  // All checks share the fixture frame and viewport. Reload with fresh defaults,
  // and wait for the startup Library IPC to render before testing imports.
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.evaluate(() => localStorage.clear());
  await page.reload();
  await waitForStatus('0 saved items.');
  await page.locator('#tab-library').click();
  assert(await page.locator('#library-panel').isVisible() && await shownItems() === '' && await libraryCalls() === 'library_state',
    'Library did not open with the empty startup view');

  await attempt('view', 't3_article', false, 'Library bundle imported.');
  assert(await shownItems() === 't3_article' && await libraryCalls() === 'import_library_bundle',
    'normal success did not render the original view response directly');

  await attempt('cancel', null, false, 'Import cancelled.');
  assert(await shownItems() === 't3_article' && await libraryCalls() === 'import_library_bundle',
    'cancelled import changed the view or triggered a reload');

  await attempt('fail', null, false, 'Could not import the library. Invalid library ZIP');
  assert(await shownItems() === 't3_article' && await libraryCalls() === 'import_library_bundle',
    'failed core import changed the view or triggered a reload');

  await attempt('committed', 't3_video', false, 'Library bundle imported.');
  assert(await shownItems() === 't3_video' && await libraryCalls() === 'import_library_bundle library_state',
    'committed fallback did not recover through one view reload');

  await attempt('committed', 't3_discussion', true, refreshFailed);
  assert(await shownItems() === 't3_video' && await libraryCalls() === 'import_library_bundle library_state',
    'failed refresh erased the prior view or retried the import');

  await page.evaluate(() => { window.__ux.libraryImport.failRead = false; });
  await reopenLibrary();
  await waitForStatus('1 saved item.');
  assert(await shownItems() === 't3_discussion' && await libraryCalls() === 'import_library_bundle library_state library_state',
    'reopening Library did not recover the committed restore without reimporting');

  // Commit a restore and hold its successful fallback reply until the newer
  // read has failed. The stale success must not change the view or its status.
  await startImport('committed', 't3_article', false, true);
  await waitForHeldRead();
  await page.evaluate(() => { window.__ux.libraryImport.failRead = true; });
  await reopenLibrary();
  await page.waitForFunction(() => document.querySelector('#library-status').textContent.includes('Library view unavailable'));
  const statusBeforeFallback = await libraryStatus.innerText();
  await finishFallback();
  assert(statusBeforeFallback === refreshFailed && await libraryStatus.innerText() === refreshFailed &&
    await shownItems() === 't3_discussion' && await libraryCalls() === 'import_library_bundle library_state library_state',
    'newer read failure lost the restore confirmation, applied a stale view, or retried the import');

  await page.evaluate(() => { window.__ux.libraryImport.failRead = false; });
  await reopenLibrary();
  await waitForStatus('1 saved item.');
  assert(await shownItems() === 't3_article' && await libraryCalls() === 'import_library_bundle library_state library_state library_state',
    'reopening after overlapping reads did not repair the view without reimporting');

  // The newer read can also repair the view before the fallback fails.
  await startImport('committed', 't3_video', true, true);
  await waitForHeldRead();
  await page.evaluate(() => { window.__ux.libraryImport.failRead = false; });
  await reopenLibrary();
  await page.waitForFunction(() => document.querySelector('#library-items [data-library-id="t3_video"]'));
  await finishFallback();
  assert(await libraryStatus.innerText() === 'Library bundle imported.' &&
    await shownItems() === 't3_video' && await libraryCalls() === 'import_library_bundle library_state library_state',
    'newer read success lost the restore confirmation or was overwritten by the stale failure');

  // Restore the currently visible item so it can be removed while the
  // fallback holds a snapshot that still contains it.
  await startImport('committed', 't3_video', false, true);
  await waitForHeldRead();
  assert(await libraryStatus.innerText() === 'Library bundle imported. Refreshing the library view…',
    'pending fallback did not confirm the restore');
  await page.locator('#library-items [data-library-id="t3_video"]').getByRole('button', { name: 'Remove', exact: true }).click();
  await page.waitForFunction(() => document.querySelector('#library-count').textContent === '0 of 0 saved items');
  const statusAfterRemoval = await libraryStatus.innerText();
  await finishFallback();
  const removalCalls = 'import_library_bundle library_state remove_library_item';
  assert(await shownItems() === '' && await libraryCalls() === removalCalls,
    'the stale fallback resurrected the removed item or triggered extra IPC');
  assert(statusAfterRemoval === 'Library bundle imported. Saved item removed; cached post text and media are no longer protected by the library.' &&
    await libraryStatus.innerText() === statusAfterRemoval,
    'the removal or stale reply lost the committed restore confirmation or removal status');

  await reopenLibrary();
  assert(await shownItems() === '' && await libraryStatus.innerText() === statusAfterRemoval && await libraryCalls() === removalCalls,
    'reopening Library refreshed an already repaired view');
  await page.keyboard.press('Control+,'); // Settings explicitly refreshes the Library view.
  await waitForStatus('0 saved items.');
  await page.locator('#settings-close').click();
  assert(await shownItems() === '' && await libraryCalls() === `${removalCalls} library_state`,
    'the next explicit refresh did not run normally with the restore refresh cleared');

  return { passed: [
    'normal view', 'cancel', 'core error', 'committed refresh recovery', 'committed refresh failure', 'reopen repair',
    'newer refresh failure after commit', 'reopen repair after overlap', 'newer refresh success after commit',
    'removal supersedes stale restore fallback', 'post-mutation refresh cleared',
  ] };
}

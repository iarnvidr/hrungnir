async (page) => {
  const assert = (condition, message) => { if (!condition) throw new Error(message); };
  const importButton = page.locator('#library-import');
  const waitForStatus = (text) => page.waitForFunction(text =>
    document.querySelector('#library-status').textContent === text &&
    !document.querySelector('#library-import').disabled, text);
  const shownItems = () => page.evaluate(() => [...document.querySelectorAll('#library-items [data-library-id]')]
    .map(row => row.dataset.libraryId).join(' '));
  let callStart = 0;
  const libraryCalls = () => page.evaluate(start => window.__ux.calls.slice(start)
    .map(call => call.command).filter(command => ['import_library_bundle', 'library_state'].includes(command)).join(' '), callStart);
  const attempt = async (mode, id, failRead, status) => {
    callStart = await page.evaluate(options => {
      Object.assign(window.__ux.libraryImport, options);
      return window.__ux.calls.length;
    }, { mode, id, failRead });
    await importButton.click();
    await waitForStatus(status);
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

  await attempt('committed', 't3_discussion', true,
    'Library bundle imported, but the library view could not be refreshed. Library view unavailable Reopen the Library to try again.');
  assert(await shownItems() === 't3_video' && await libraryCalls() === 'import_library_bundle library_state',
    'failed refresh erased the prior view or retried the import');

  await page.evaluate(() => { window.__ux.libraryImport.failRead = false; });
  await page.locator('#tab-browse').click();
  assert(await page.locator('#library-panel').isHidden(), 'Browse did not close the Library');
  await page.locator('#tab-library').click();
  await waitForStatus('1 saved item.');
  assert(await shownItems() === 't3_discussion' && await libraryCalls() === 'import_library_bundle library_state library_state',
    'reopening Library did not recover the committed restore without reimporting');

  return { passed: ['normal view', 'cancel', 'core error', 'committed refresh recovery', 'committed refresh failure', 'reopen repair'] };
}

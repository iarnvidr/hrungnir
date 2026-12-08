# Reader UX browser checks

The `*-check.js` files exercise the real native reader page with deterministic
API fixtures. The PWA shell check uses the real browser preview in a separate
Chromium target. The Python runner drives Chromium through its DevTools Protocol
(CDP); it does not use Node, Playwright, Selenium, or a browser driver.

Run only inside the Linux CI browser container. The container must provide
Python 3, Chromium, and network access to localhost. The runner creates a
temporary Chromium profile and starts the fixture server on an ephemeral local
port.

```sh
python3 -m pip install -r tests/reader-ux/requirements.txt
READER_UX_CONTAINER=1 CHROMIUM_BIN=/usr/bin/chromium python3 tests/reader-ux/run.py
```

CI can set `CHROMIUM_BIN` to the installed Chromium executable. The only Python
package is pinned in `requirements.txt`.

## Controller frame

The runner keeps check code alive in a controller page and places the reader
fixture in a same-origin, full-viewport iframe. Reload and navigation target
that iframe and wait for its load event. This preserves the existing rendered
UI assertions and scroll/viewport behavior. The PWA check does not use the frame,
native API fixture or browser facade.

## Native reader baseline coverage

| Check | Existing assertion calls | Main coverage |
| --- | ---: | --- |
| `check.js` | 24 | Listing filters, thumbnails, background tabs, immediate post/article reading, save behavior, stalled-media comments, late focus, narrow layout |
| `navigation-check.js` | 14 | Sticky navigator, independent subreddit scroll positions, library/post round trips, keyboard tab navigation, narrow layout |
| `settings-update-check.js` | 14 | Update check/failure/retry, release notes, progress, signature failure, explicit install and restart |
| `search-keyboard-check.js` | 37 | Post/comment/community hjkl, collapsed replies and redraw, search races/scopes, offline results, error/retry, narrow layout |
| `search-layout-check.js` | 19 | Search focus and arrows, community refinements, tab shortcuts, four combined layouts, overflow and persisted orientations |

The table describes the original five checks; the runner also runs the search
recovery, search paging, and focused reply checks. The facade implements only
the methods those files use. Pointer and keyboard input go through CDP input
events; viewport changes, clipboard grants, navigation, and screenshots use
CDP directly. Form fill and select/check changes use DOM value changes with
standard input/change events.

## Browser preview shell

The PWA regression runs after the desktop reader UX checks, through the same
PR `reader-ux` job. It serves the shipped preview HTML, script and worker from
a separate loopback origin using a Python HTTP fixture. Chromium uses real
service workers and Cache Storage. The fixture supplies the session and Library
endpoints; a same-origin media probe exists only for the test. This is not a
Rust-server or Tauri WebView test.

The check verifies that activation replaces a seeded stale shell cache without
changing an unrelated cache, that authenticated and media traffic does not
enter Cache Storage, and that Chromium can reload and bootstrap the shell
with the fixture server stopped. The report includes `pwa-shell:` stages and
`pwa-shell-offline.png` (or a best-effort `failure-pwa-shell.png`).

Only `/` and `/app.js` are precached. Bump `VERSION` in `reader/pwa/sw.js`
when either shell asset changes. Offline use requires prior installation and
a normal navigation under worker control at the same origin. A desktop
preview relaunch may assign a different port and therefore a different origin.
The preview cannot read the Library offline; use the desktop reader for posts
already in its native cache. The existing session flow is unchanged.

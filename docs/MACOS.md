# Apple Silicon build and acceptance

Version 0.6.31 requires **macOS 14+ on Apple Silicon** for the native per-view proxy API. Quit the previous version before replacing **Hrungnir.app**, then enter `/r/soccer` in the subreddit panel and fetch posts. The header shows cached matches while typing. Press Enter for live Reddit results. Click a post to read it while comments and media load independently. Configure the browser and YouTube destinations in **Settings → Links and articles**. The bundle identifier is `io.github.iarnvidr.hrungnir`.

Install in Applications to register `hrungnir://open?url=…` links. Direct delivery also uses `open -a Hrungnir 'https://www.reddit.com/r/soccer/'`; see [app links](APP_LINKS.md). Native Mac Launch Services, cold/running delivery and window focus remain acceptance items; Linux tests and packaged scheme metadata do not prove those Mac behaviors.

The app bundles its reader, Rust/SQLite core, yt-dlp and FFmpeg. No Node, Python, Rust or Homebrew installation is needed to run the Mac app. Local media files supply playback. Site/download failures are shown with Retry and preserve the previous reader content.

## Prepare for offline reading

Open a discussion to read its first comments while Hrungnir checks additional
rankings. Change this in Settings under **Load more comments as I read**.
Opening posts from Library stays local. Automatic checks skip frozen posts.

Choose **Library → Download for offline** or **More → Download for offline**.
Choose posts or enter subreddit names separated by commas. Each subreddit
contributes up to 5, 10, 25 or 50 hot posts. Standard checks up to five
comment rankings. Comprehensive is the offline default and also checks up
to six reply branches. Recently completed rankings are reused for six hours
in the current session. Linked articles, images, video and audio are optional.

Leave the app running. The report lists any failed or partial discussions.
Reddit may omit some replies. New discussions appear in the Offline collection
under normal cache limits. Existing collections and retention choices stay intact.

## Run from Terminal

Invoke the executable directly. The CLI leaves the reader closed and does not activate a running copy. DuckDuckGo search runs over HTTP. Live Reddit commands use a hidden WebKit worker for proxy capture. Use the same data directory across commands to read the saved thread.

```sh
reader=/Applications/Hrungnir.app/Contents/MacOS/offline-reader-desktop
"$reader" --cli search-web "how to learn rust programming"
"$reader" --cli fetch-post "https://www.reddit.com/r/rust/comments/134wzoz/what_is_the_best_way_to_learn_rust_from_a/"
"$reader" --cli read t3_134wzoz
```

## Searching fresh posts

Select **Live Popular** or **Live r/…** in **Search in**. The reader fetches up to five Hot pages and checks all query words locally against titles, the first 2,000 characters of post bodies, flairs and community names. Results retain feed order and show the number of posts examined. The normal feed cache also stores scanned posts. Downloaded search includes saved comments. For older posts, **Options → Search Reddit via DuckDuckGo** sends the query to DuckDuckGo on click and opens a separate web window.

The native CLI supports the same scan with a choice of listing sort. For example, run `/Applications/Hrungnir.app/Contents/MacOS/offline-reader-desktop --cli search-feed "discussion" --subreddit soccer --sort hot --pages 5`. Omit the subreddit for Popular. The page limit is 1–20. Inspect `result.diagnostics.feed_scanned` and `listing_page_counts` alongside `thread_count`. This is a bounded search of fresh listings. It does not call Reddit’s search endpoint.

## Open a DuckDuckGo result

Enter a query and choose **Options → Search Reddit via DuckDuckGo**. For a single community, first select it under **Search in**. Selecting a matching Reddit discussion opens a reader tab and fetches available comments. Use **Options → Back to DuckDuckGo results** to return to the last open search window. The results window has no local reader permissions. Only validated Reddit discussion URLs are handed to the native post loader.

**Try inline DuckDuckGo results** and `--cli search-web QUERY [--subreddit NAME]` ask DuckDuckGo for HTML results. The service may request interactive verification. The CLI reports that as an error. In the reader, **Open interactive DuckDuckGo** starts an interactive request. Web searches are explicit and include the selected community when applicable.

Pass a returned `result[].link.url` to `--cli fetch-post REDDIT_POST_URL`. Compare `result.threads[0].comments.length` with `comment_count` for the downloaded and reported totals. Use `--cli read POST_ID` in the same data directory to read the cached discussion offline.

## Build verification versus native Mac verification

The app is cross-compiled from Linux, assembled as a native ARM bundle and ad-hoc signed. Structural checks cover main executable architecture/system dependencies and code/resource hashes; media helpers are independently signed before the bundle. These checks do not prove native Mac launch, WKWebView behavior, Apple's codesign assessment or Gatekeeper acceptance.

The user's 0.5.2 Mac screenshot and support ZIP now establish launch, local reading and successful proxy acquisition after using certificate recovery: three completed TLS/HTTP captures, including a 943 ms listing. They also exposed the article-thumbnail media failure corrected in 0.5.3. This is user-provided native evidence, not an automated Mac test. Native verification of the revised 0.5.4 search, settings and video playback remains pending.

The archive is ad-hoc signed, not Developer ID signed or notarized. Ad-hoc signing is not a Gatekeeper approval or notarization. The updater signature verifies update packages only; it is separate from the app's code signature and notarization. macOS may require approval in Privacy & Security. On the destination Mac:

```sh
shasum -a 256 Hrungnir-0.6.31-macos-arm64.zip
codesign --verify --deep --strict --verbose=2 'Hrungnir.app'
open 'Hrungnir.app'
```

Compare with the adjacent checksum asset. Native Mac acceptance remains pending for this revision. Record the SHA-256 of the exact downloaded archive; a successful hosted connection check does not qualify the archive for release.

The acquisition proxy terminates TLS for public www Reddit HTML. Its CA is generated inside the app data directory. The primary trust path is the acquisition webview's exact-host delegate. If macOS still rejects the connection, Diagnostics offers **Allow proxy certificate…**. After explicit native confirmation, this adds only Hrungnir's public CA to the login Keychain, with a user-level SSL policy for `www.reddit.com`. Other apps in the same user account may also use that host trust. It does not install system/admin trust or read credentials; no certificate is installed automatically. Fetch posts again after installation. This follows Muninn's recovery approach with an additional hostname restriction.

0.5.1 refreshed WebKit's delegate capability cache and added the exact-host ATS exception for manual server-trust evaluation. User diagnostics subsequently showed delegate acceptance followed by EOF, which triggered premature worker destruction. In 0.5.2 an EOF/reset remains retryable within the existing 25-second acquisition deadline; explicit TLS alerts still fail promptly. EOF alone does not prove a certificate rejection. Logs distinguish retries, trust decisions and actual TLS successes. If acquisition fails, export a fresh support ZIP.

For an executable connection check, quit Hrungnir and run:

```sh
'/Applications/Hrungnir.app/Contents/MacOS/offline-reader-desktop' --connection-test "$HOME/Desktop/Hrungnir-native-check.zip"
```

Choose a new ZIP filename. This fetches a soccer listing and one comments page through two native workers, checks actual proxy capture, exports results and exits. It isolates test content/logs while retaining Hrungnir's own CA and app webview store. It does not install certificates or download media. A successful cross-build or Linux run does not establish this check passes on macOS.

## Native acceptance (owner record, keyed to archive SHA-256)

Candidate archive SHA-256: **pending** (record the full `shasum -a 256` value).
Mac model / macOS version: **pending** · Owner / date: **pending**

Do not mark an item passed unless tested on this exact extracted archive. Mark unavailable behavior **BLOCKED**, not passed. The hosted connection check is only a network diagnostic, not owner acceptance.

- [ ] Install and launch from Applications; record Gatekeeper/ad-hoc approval behavior.
- [ ] Home listing loads.
- [ ] Subreddit listing loads.
- [ ] Live search returns results.
- [ ] Post comments load.
- [ ] Image downloads and displays locally.
- [ ] Local video plays with audio and seeking.
- [ ] Save content to a named collection and verify it.
- [ ] Quit; disable networking; reopen and play the saved collection offline.
- [ ] Run the connected CLI successfully.
- [ ] Export and inspect a redacted support ZIP; attach it to the owner record.

1. Fetch `/r/soccer`; only the app's local classic-style reader should be visible.
2. Select an image post: wait for comments and a local image, without opening Reddit separately.
3. Select a supported video post: wait for download, play and seek the local file, and check audio.
4. Quit/reopen with networking disabled: the selected cached post/comments/media should still open and play.
5. Reconnect, change subreddit, try Retry after a download failure, resize, collapse replies and check parent previews/reading position.
6. Confirm no ads, cookie overlays, Live/Saved switches or “open live to get comments” notices appear.
7. Open Settings, switch System/Classified Dark/Classified Light and accents, then reopen to confirm appearance persistence. Check the media presentation preference there. Open Diagnostics and export a support ZIP; check that the native save dialog writes a readable archive. Reproduce slow behavior and attach that ZIP with the action/time; see [SUPPORT.md](SUPPORT.md).

Data lives under `~/Library/Application Support/io.github.iarnvidr.hrungnir/`. Structured content is `cache.sqlite`; completed media is in `media/`; website data belongs to the app's own webview store. Text pruning does not delete independently cached media or shrink SQLite allocation.

## Rebuild and Linux verification

For local Mac development, install the Rust Tauri CLI and use `sh scripts/dev.sh`; it uses a separate app identity and data directory. Prepare media helpers with `python3 scripts/fetch-media-tools.py`. See the README for the distributable source build. Release packaging from Linux uses `bash scripts/build-macos.sh` and a disposable SDK/zigbuild/rcodesign container.

Linux development needs yt-dlp, FFmpeg, GTK/WebKit and the Tauri build prerequisites. Native checks use Xvfb, OS clicks, screenshots, SQLite inspection and WebDriver. WebKitWebDriver can invalidate its inspector when a background source window is destroyed; the acquisition flow is therefore also checked with OS clicks and persisted results. Cached rendering/playback can be checked after a fresh process start without an acquisition window.

`scripts/live-smoke.py` is the historical 0.2.0 Live/Saved harness; it does not describe the 0.3.0 contract. `scripts/unified-smoke.py` exercises the current local reader/media flow.

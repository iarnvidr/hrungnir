# Hrungnir CLI

The installed app has a CLI for local cache/library operations and live public Reddit acquisition. Existing local commands run headlessly. `fetch-reddit` and `search-reddit` start the native Tauri/WKWebView worker and return one JSON result to stdout. On macOS:

```sh
alias hrungnir='/Applications/Hrungnir.app/Contents/MacOS/offline-reader-desktop'
hrungnir --cli --help
hrungnir --cli library list
hrungnir --cli --running library list
hrungnir --cli --running search 'cached comment'
hrungnir --cli library search 'goal clip'
hrungnir --cli search 'cached comment'
hrungnir --cli fetch-reddit soccer --sort hot --period day
hrungnir --cli fetch-reddit soccer --sort hot --period day --pages 3
hrungnir --cli fetch-reddit all
hrungnir --cli search-reddit 'goal clip' --subreddit soccer
hrungnir --cli search-reddit rust --sort relevance --period all
hrungnir --cli library save t3_POST_ID Football
hrungnir --cli library save-url 'https://example.org/article' article Reading
hrungnir --cli library save-url 'https://www.youtube.com/watch?v=VIDEO_ID' video Clips
hrungnir --cli library save-url 'https://example.org/photo.jpg' image Photos
hrungnir --cli library export "$HOME/Desktop/Hrungnir-library.zip"
hrungnir --cli library import "$HOME/Desktop/Hrungnir-library.zip"
hrungnir --cli import links "$HOME/Desktop/bookmarks.html" Imported
hrungnir --cli library export-links "$HOME/Desktop/links.json"
hrungnir --cli groups list
hrungnir --cli groups put "$HOME/Desktop/football-group.json"
hrungnir --cli cache settings 72
hrungnir --cli doctor
hrungnir --cli fetch-post https://www.reddit.com/r/soccer/comments/example/
hrungnir --cli fetch-comments https://www.reddit.com/r/soccer/comments/example/ --sort more --branches 6
hrungnir --cli media fetch t3_example
hrungnir --cli media fetch t3_example t1_comment
hrungnir --cli media status
hrungnir --cli media status t3_example
```

## Download comments

`fetch-comments` fetches public Reddit discussion pages and merges them by comment ID. The default `--sort more` requests Top, New, Old, Controversial and Best, stopping if the saved count reaches the reported total. Pass `--sort top`, `new`, `old`, `controversial` or `best` to request a single ranking. The optional `--branches N` also checks up to eight reply threads witnessed in the last response. Each completed request is saved before the next starts. Use `read POST_ID` for offline access. Reddit may return only a subset of its reported count.

## Download post media

Supply a comment ID to download a Reddit video captured from that specific comment. The clip has its own cache entry so the post’s gallery stays intact. A comment captured before 0.6.26 may need a discussion refresh to recover the video address.

`media fetch POST_ID` runs the reader’s media downloader on one already cached post and returns its local assets. A valid cached copy is reused. This uses the ordinary media cache and does not pin the clip or add a Library item. Run `fetch-post` first to acquire the discussion. Use `library save-media POST_ID` to keep a separate offline copy.

Replace example URLs/IDs with the chosen item. `library save` protects an already-cached post; `save-url` downloads one explicitly selected linked article/video/image. Saves default to forever. `library remove ID` releases library membership/protection without immediately deleting files. `groups delete ID` removes the policy and membership, returning those subreddits to global defaults.

On Unix, `--cli --running` talks only to an already-running app; it does not start the app or open the cache itself. Running-mode `library list` returns a bounded JSON array of saved-item summaries, not the legacy `{groups, items}` object. Running-mode `search QUERY` searches saved items (including their cached comments), not the whole cache as legacy `search QUERY` does.

To view saved Library items in a browser, quit any running Hrungnir instance and start the desktop app from a terminal with `hrungnir --browser-preview`. The read-only preview is off by default and listens only on `127.0.0.1`. Open the one-time link printed to stdout within five minutes (macOS also tries to open it automatically). **Treat the link as a secret:** don't paste it into chats, issue reports, or shared logs. It can appear in captured stdout or, on macOS, briefly in the browser opener's process arguments. It stops working as soon as the first browser session is issued. That session lasts up to one hour while the desktop app is running. To start a new session, relaunch with preview enabled.

`search QUERY` and `library search QUERY` stay local. In standalone CLI mode (without `--running`), both can expire cache entries before searching, so they are not read-only operations. `search-reddit QUERY` acquires public Reddit search results; add `--subreddit NAME` for a community-scoped search. Live commands accept `--sort` and `--period` options and return a nonzero process status with JSON error output if acquisition fails. An empty search is a successful empty result. Reddit routes that redirect outside public community pages, such as the current `/r/all` redirect, remain unavailable; the CLI does not follow them into account or home pages.

`fetch-reddit --pages N` requests 1–20 subreddit-listing pages (default 1). The first page contains the posts Reddit server-rendered for that listing; it can have fewer than 25 posts. Each later page consumes one validated continuation fragment and returns at most 25 posts, along with an opaque cursor and explicit exhaustion state. Pagination deduplicates post IDs and keeps complete cached post bodies/comments locally; listing rows carry source-reported `comment_count` separately from the cached comment subset. A listing refresh can update that total without replacing the cached discussion. Search results do not currently paginate. Cursors are tied to the listing scope and expire after 15 minutes; refresh the listing if one expires.

Example group JSON:

```json
{"id":"football","name":"Football","subreddits":["soccer"],"post_cache_hours":72,"watched_media_hours":24}
```

Use JSON `null` instead of hours for forever. Each subreddit can belong to one group. The numeric range is 1–8,760 hours.

Before running either ZIP command (`library export` or `library import`), quit the desktop app and make sure no other process writes to the same data directory until the command finishes. Neither command takes a cross-process lock on the data directory. Export and import reject listed zero-byte media files; the import rule also applies to legacy schema-1 ZIPs. Linked articles with no images and metadata-only entries with no bundled media are still supported. See [Library import and export](LIBRARY.md#import-and-export) for details.

Link imports accept an array of HTTPS URL strings or `{"items":[{"url":"https://example.org/story","title":"Story"}]}`, plus Netscape bookmark HTML. The optional collection applies to the imported list. These are bookmarks, not downloaded articles; import reports `downloads_started: 0`. JSON/HTML imports are limited to 4 MiB/10,000 entries.

`media status` is a read-only standalone command (not available with `--running`). It returns `status`, `file_count`, and `logical_bytes` for the selected data directory’s `media` folder. A missing folder reports `"missing"` and zero counts; an existing folder reports `"inventory"`. Counts include direct regular files, even partial or stale ones, in directories named `t3_` plus a nonempty ASCII alphanumeric/underscore suffix, at most 128 bytes total (including matching linked saves), excluding `complete.json`, symlink entries, and nested files. A symlinked `media` folder is an error. This is not a playback-readiness check or a measure of total disk use. Quit the app and stop other writers before inspection; it is not an atomic snapshot. The command does not create directories or open SQLite. Standalone mode defaults to the production profile even in development builds; use `--data-dir DIR` or `HRUNGNIR_DATA_DIR` to inspect an isolated development profile.

Pass a single media directory ID, for example `media status t3_example`, to inspect only that directory. The result also includes `post_id`. An absent selected directory reports `"missing"` and zero counts; an existing empty directory reports `"inventory"` and zero counts. The ID must follow the same naming rule as above, and lookup uses the filesystem's case rules. A symlink or regular file at the selected directory path is an error.

The default data directory is the installed app's existing identifier namespace. In running mode, the client uses the same default resolver as the desktop app, including the identifier compiled into that build (so development and production builds are separate). To select a nondefault running endpoint, pass `--data-dir DIR` or set `HRUNGNIR_DATA_DIR` to the data directory used by that app instance. `--data-dir` takes precedence over the environment variable. Both overrides also apply to local and live CLI commands. To work on an isolated library:

```sh
hrungnir --cli --data-dir /path/to/library library list
```

For a live development smoke check, build or launch the separate development app with `sh scripts/dev.sh`, then use its debug binary and a new absolute data directory for each operation:

```sh
BIN=/Users/et/Documents/Codex/2026-10-31/sim/hrungnir/src-tauri/target/debug/offline-reader-desktop
"$BIN" --cli fetch-reddit soccer --data-dir /private/tmp/hrungnir-live-soccer
"$BIN" --cli fetch-reddit soccer --sort hot --period day --pages 3 --data-dir /private/tmp/hrungnir-live-soccer-pages
"$BIN" --cli search-reddit rust --data-dir /private/tmp/hrungnir-live-global-search
"$BIN" --cli search-reddit goal --subreddit soccer --data-dir /private/tmp/hrungnir-live-soccer-search
"$BIN" --cli --data-dir /private/tmp/hrungnir-local-search search 'cached comment'
```

Live commands print one JSON object. Successful acquisition, including an empty result, exits 0; invalid arguments exit 2; acquisition errors exit 1. These commands exercise native Reddit acquisition without opening the production app's data directory. Live Reddit commands use the same native public-only acquisition path as the desktop UI and do not use account credentials.

Development builds provide the same interface through `cargo run -- --cli …`. `HRUNGNIR_MEDIA_TOOLS` selects a helper directory for the standalone Rust development binary. The packaged app uses its bundled helpers. The older `reddit-offline DB import/read/list/position/prune/doctor` exploration commands remain supported.

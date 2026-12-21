# Groups and the saved library

Subreddit groups control caching; Library collections organize saved items. Both live in SQLite and are shared by the app and CLI.

Posts and comments share a 512 MiB cache. Reading, updating and fetching more comments leave a discussion in its original place in the queue. When a write exceeds the budget, Hrungnir drops the oldest eligible discussions first. Open tabs (including background and restored tabs) count toward the budget but cannot be evicted. If the write cannot fit, it rolls back. The limit covers serialized discussions, excluding SQLite indexes, protected saves, articles and media.

Choose **Save media** or **Save all media** on completed downloads, or **Save article text** on a readable article. These copy the cached content into a separate Library entry without fetching again or pinning the Reddit discussion. To also fetch available article images, use **Save article or link separately…**. The CLI equivalents for local copies are `library save-media POST_ID [COLLECTION]` and `library save-article POST_ID [COLLECTION]`.

In **Settings → Subreddit groups**, set an article and unwatched media lifetime and a watched media lifetime. The defaults are 48 hours from download and 24 hours after 95% actual playback. Cache hits do not restart either clock. Existing group protection and Keep forever saves remain in effect. Groups do not start background downloads.

In a downloaded post, choose **Save post to Library**, select a collection and optionally **Keep post and its media forever**. New saves default to forever. Protected discussions and completed media survive automatic expiry, cache-budget pressure and **Clear cached posts**. Completed protected discussions are frozen against later automatic Reddit captures; an incomplete listing-only save can still receive its first discussion capture. Explicit backup restoration can replace content.

Forever items sit outside the 512 MiB discussion and 512 MiB media budgets. Removing a Library item releases protection. Temporary saves follow the cache policy for their content type. Export a backup for protection against disk loss.

## Articles, videos and photos

**Library → Add link** is available without an open post. The reader's **Save linked content…** action prefills the current post's target URL.

- **Article:** downloads public static HTML, extracts readable headings/paragraphs and retains up to six available raster images. Text and attribution are searchable; the original HTML/scripts are never rendered. This is a basic extractor, not full browser rendering or a complete page archive. JavaScript-only, login-only and paywalled pages can fail; unavailable optional images are skipped.
- **Video:** uses bundled yt-dlp and FFmpeg for supported public YouTube, Vimeo, Reddit, Streamin and Streamable links. Extraction is explicit, one item at a time, without browser profiles, credentials, cookies or playlists. Video helpers use their own network clients; this is not proxy response capture or a guarantee that every extractor URL is constrained by the article downloader's DNS filter. A complete local file is required before playback.
- **Image:** downloads a public HTTPS PNG, JPEG, GIF, WebP or AVIF file. SVG and HTML image viewers are not treated as direct photos.

The original URL is retained with each saved item. Article text is capped at 512 KiB; article images at 8 MiB each; standalone images/videos at 128 MiB each. Temporary linked media must fit the evictable media budget. HTTPS article/image requests reject private-network destinations, including redirects/resolution; selected video pages are limited to the providers above.

The Library has collections, type filters and ranked full-text search over saved titles, bodies and comments. Comment results open the matching cached comment. Opening saved content does not fetch the original site. List responses contain summaries; opening an item loads the full text and completed local files.

## Import and export

Before running either CLI ZIP command (`library export` or `library import`), quit the desktop app and make sure no other process writes to the same data directory until the command finishes. Neither command takes a cross-process lock on the data directory.

**Library → Export library…** (CLI: `library export`) writes a portable ZIP containing saved post/comment text, linked-article text, collection/forever metadata, subreddit groups and completed saved media. It excludes raw databases, CA keys, browser data, logs, UI preferences and watch-progress history. It is a library backup rather than a full application backup. Choose a new filename; existing files and managed application paths are never overwritten.
Export requires hard-link support at the ZIP destination. It fails if an existing media completion declaration (`complete.json`) is invalid or unreadable, or if any file it lists is missing or zero bytes long. Exporting text-only entries does not require downloading media.

**Import library…** (CLI: `library import`) validates and stages the archive before applying it. Import rejects listed media files that are zero bytes long, even in legacy schema-1 ZIPs. Linked articles with no images and metadata-only entries with no bundled media are still valid for both export and import.

Reimport restores missing bundle media alongside byte-identical originals. A conflict at a bundle path causes import to fail rather than overwrite existing bytes. Unrelated files are left untouched. If hard links are unavailable, import copies staged media into newly created files without replacing existing paths. A missing completion marker is written after its assets. Fallback copies may be visible before they finish and need extra disk space while staging is still present.

Imports preserve existing forever protection. A failed restore rolls back the library merge and attempts to remove only media added by that restore; media cleanup failures are reported. Database initialization or an upgrade, if needed, can remain even when the merge fails. Restore is not crash-atomic; an interruption may leave staged or partially restored files. The archive limit is 2 GiB expanded, 10,000 entries and 128 MiB per file. Large libraries currently need smaller separately managed libraries/backups; there is no split-archive exporter yet.

The CLI also imports JSON URL lists and Netscape browser-bookmark HTML. Those imports create searchable, protected **bookmarks only**, with an explicit not-downloaded message. They never start bulk downloads. Use Add link/save-url to download a selected item afterward. ZIP backups preserve actual downloaded content; URL-list exports do not.

See [CLI.md](CLI.md) for headless commands and [MACOS.md](MACOS.md) for verification limits.

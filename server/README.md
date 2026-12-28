# Hrungnir Tailnet test reader

This is a standalone Linux deployment. It does not use a Mac, the desktop
profile, or the desktop library preview. Its cache starts empty. Open a
community by typing `r games`, or enter search terms. Refresh, Load more
posts, comment loading, Fetch article and Fetch media enqueue server work.
The feed remembers the last successful refresh. Each new listing request
fetches up to five pages from the beginning. On a cold multi-page listing
the worker can show the first page while the same CLI session continues.
Only a completed listing replaces the offline copy.

## Comments and offline downloads

Opening a post shows the saved discussion or initial capture immediately.
After 650 ms the reader starts checking additional rankings on incomplete
discussions. It stops when you leave or when the reported count is reached.
Turn this off in Settings. The worker prioritizes a new open between passes.
The reader reuses a completed ranking check for six hours.

Choose **Offline → Download** to select individual posts and subreddits.
Each subreddit contributes up to 5, 10, 25 or 50 hot posts. Duplicate posts
are saved once. Standard checks up to five rankings. Comprehensive is the
offline default and also checks up to six reply branches if needed. The
reader can upgrade a recent standard copy without repeating every ranking.
Article text, images and video/audio are optional. Keep the app open and
online until it finishes. Closing the dialog allows reading during downloads.
The final report checks device copies and lists partial or failed items.
Normal storage limits and eviction rules still apply.

## Refresh while reading

The visible subreddit checks for new posts every ten minutes. An open post
checks the newest comment ranking every five minutes. Settings can change
each interval or turn it off on this device. Checks pause while offline,
hidden, playing media or editing text. Pull down at the top of a feed or
discussion to check immediately, or use Refresh in the corresponding menu.

Show new filters to comments added by refresh and their parents. Mark read
clears these session highlights. An older reply can be new to the downloaded
copy. Check again repeats the ranking checks on a partial discussion.
Reddit may omit comments from all available pages.

## Community suggestions

Start typing in search, use `r gam` or `r/gam`, or tap a community name in
the phone header. Choose a suggestion by tapping it or using the arrow keys
and Enter. Escape hides the list. With no selection, ordinary search still
searches posts. An explicit `r/name` also opens names outside the directory.
Open subreddits keep their selected sort. Names and queries are matched
locally. The service worker keeps the directory available offline. Opening
an uncached feed still requires the server.

The bundled `static/communities.txt` is a historical seed list, not a live
membership count or a guarantee of availability. It uses only community
names from the [CC0 reddit_mining data](https://github.com/chapmanjacobd/reddit_mining/tree/956f2e5a1617f0575c13180feb00d04fde1a9d73).
The list combines top_link_subreddits.csv and top_text_subreddits.csv by
case-insensitive name, drops user profiles and invalid names, requires activity
in 2022 and at least 500 distinct authors in either table, and orders the
first 20,000 by the larger author count. A filter excludes names with common
adult terms and rows with at least 8% adult flags in either table. This is
an approximate filter. Topic aliases and newer names live in `suggest.js`.
Starred, open and recently encountered communities supplement the seed.

The worker backfills `communities.json` from existing post snapshots on
first start. It learns from captured subreddit fields in listings, search
results and discussions. It ignores typed queries, author profiles, free
text and malformed names. When idle, it also samples up to two pages of
Popular sorted by Hot every six hours. The schedule survives
restarts. Background samples leave the visible listings unchanged.

The owner-only `/api/cache/communities` endpoint serves up to 50,000 recently
observed names and a single update time. A name is evidence of a past post,
not a guarantee that the community is still available. The PWA refreshes
the list on startup and every 15 minutes while visible, retaining its last
copy offline. Hrungnir for Mac 0.6.29 can read the same list when configured
with the Tailnet HTTPS origin in its private `community-origin.txt`.

The browser runs the Rust indexes in `server/reader.rs` as WebAssembly.
JavaScript handles the DOM, navigation, same-origin requests and Cache Storage.
The module filters feed text and flair, builds the reply tree, orders siblings
and searches all cached comments. The reader inserts comments in batches of 40.
Use / to search, J/K to move, L to open, H to go back and Shift+J/K to switch
tabs. Star a community to pin it. Settings can prefetch the next two discussions.
Fetch all media queues server copies one at a time. Auto can apply to one
subreddit or all feeds. Save offline copies individual files to this browser.

Save post adds a discussion to a collection in the server library. Other
devices on the same account see these collections when they open Library.
Removing a library entry keeps the server snapshot and device copies.

The reader has no network interface. It serves the app and cached responses
over a private Unix socket, proxied by Tailscale Serve. Only the configured
Tailnet user can reach it. It queues typed requests in a shared directory.
The worker uses a single CLI process at a time, the native Rust capture proxy,
WebKitGTK on Xvfb, and the normal Hrungnir cache. Only the worker fetches
Reddit, article and media content. There is no arbitrary URL endpoint.

## Test deployment

Use a dedicated directory on a Linux host with Docker Compose, Tailscale,
Dagger and UID/GID 1000. Build from the repository root in an isolated source
copy. Never send a populated state directory or environment file to the build.
Use the shared engine's admission wrapper where applicable.

```sh
dagger core directory with-directory --path=/ --source=. docker-build --dockerfile=server/Worker.Dockerfile export --path=../worker.tar
docker load -i ../worker.tar
dagger core directory with-directory --path=/ --source=. docker-build --dockerfile=server/Check.Dockerfile directory --path=/tmp export --path=../proof
cd server
cp ../../proof/reader.wasm static/
umask 077
mkdir -p state/data state/cache state/queue state/socket
cp ../reader/fonts/*.ttf static/
cp ../reader/hrungnir.png static/icon-512.png
cp ../src-tauri/icons/128x128@2x.png static/icon.png
```

Set `HRUNGNIR_IMAGE` to the loaded image ID, `PUBLIC_HOST` to the exact
Tailnet DNS name with port 8443, and `TAILNET_LOGIN` to the allowed user's
full Tailscale login in a private `.env` file. Check that the port is free.

```sh
docker compose up -d
tailscale serve --bg --https=8443 unix:$PWD/state/socket/reader.sock
```

Keep Serve as the only ingress. It supplies the user identity and terminates
HTTPS. Do not mount the socket into other services, publish a container port
or enable Funnel. To stop the test, remove only that listener with
`tailscale serve --https=8443 off` then run `docker compose down`.
The state directory persists.

## Browser storage

On phones, tap the hamburger button to switch between two vertical lists of
open posts and subreddits. Each subreddit remembers its order, filters and
reading position. Tap the subreddit name to choose another community.
Feed options contains filtering, display density and server media controls.
Reading a post hides the bottom bar. The discussion menu also has Settings.

Use a private device profile. Open the HTTPS address while online once to
install the service worker, then add the site to your home screen.
Settings applies to this browser profile. Opened discussions, including
fetched article text, use a 512 MB FIFO by default. Refreshing a post
preserves its insertion order. Open post tabs are protected. If protected
posts leave insufficient space, the reader reports the failed save.
Manual mode stops adding new discussions until you choose Keep text offline.
Feed listings, preferences, indexes and the app shell are outside this limit.

Use Save offline to copy media separately. Offline lists discussions and
individual media files even when their discussion is absent. Media has an
optional hard limit for new saves. Lowering it keeps existing files. Sizes
measure stored response bodies without browser overhead. The browser may
reclaim storage under space pressure. Test-server snapshots and exported files
are separate from the desktop FIFO and currently require manual cleanup.
The worker pauses new jobs when the data volume has under 2 GiB free.

## Verification

Run the following through the same shared Dagger engine from a clean source tree.

```sh
dagger core directory with-directory --path=/ --source=. docker-build --dockerfile=server/Check.Dockerfile directory --path=/tmp export --path=../proof
```

This compiles the browser module, runs Rust tests and the repository's
Linux Chromium CDP harness with fixture data,
closes the HTTP server and checks offline app startup, discussion
rendering, local media ranges, the device shelf, identity checks and mobile layout.
Live Reddit fetches require a separate check on the running deployment.
Deploy the tested `reader.wasm` with its corresponding web assets. Bump the
shell version in `sw.js` on every change to cached assets, including Wasm.

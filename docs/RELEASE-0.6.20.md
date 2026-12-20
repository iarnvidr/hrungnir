# Hrungnir 0.6.20

For Apple Silicon Macs running macOS 14 or later.

Run the packaged executable with `--cli` to search and fetch in the background. Live commands skip reader window creation and desktop link handling. On macOS they run with activation prohibited.

- `search-web QUERY` contacts DuckDuckGo directly, without starting the desktop runtime. Verification requests are reported in JSON.
- Pass a discussion URL from the results to `fetch-post URL`. The hidden WebKit worker captures the post and available comments through Hrungnir's proxy.
- `fetch-reddit`, `search-feed` and `search-reddit` also run in the background.

Quit Hrungnir before replacing it. Download the Apple Silicon ZIP and its checksum, then run `shasum -a 256 -c Hrungnir-0.6.20-macos-arm64.zip.sha256` in the download folder. Extract the ZIP and move Hrungnir.app to Applications.

The app is ad-hoc signed and has not been notarized. The built-in updater verifies a separately signed update package.

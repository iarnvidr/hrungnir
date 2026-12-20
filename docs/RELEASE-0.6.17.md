# Hrungnir 0.6.17

For Apple Silicon Macs running macOS 14 or later.

The desktop reader can now request additional feed pages and start eligible video streams. Previously the local command permissions blocked these actions, even when the first few posts loaded successfully.

- Retry a missing page without losing the current posts, keyboard focus or scroll position.
- See the HTTP status when an unsuccessful Reddit request times out. Previously downloaded discussions remain available.
- Browse Popular from Home, continue Reddit searches, follow shared comment links, and load focused replies.
- Restore tabs, open cached articles offline, repair incomplete Library restores and inspect cached media with the CLI.

Quit Hrungnir before replacing it. Download the Apple Silicon ZIP and its checksum, then run `shasum -a 256 -c Hrungnir-0.6.17-macos-arm64.zip.sha256` in the download folder. Extract the ZIP and move Hrungnir.app to Applications.

The app is ad-hoc signed and has not been notarized. The built-in updater verifies a separately signed update package.

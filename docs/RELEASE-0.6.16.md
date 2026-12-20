# Hrungnir 0.6.16

For Apple Silicon Macs running macOS 14 or later.

## What changed

- Retry a missing feed page without losing the posts you already loaded, your keyboard focus or your scroll position. Hrungnir checks that a response belongs to the requested page.
- If a Reddit page times out after an HTTP error, the reader can show the status code. Cached discussions remain available.
- Browse Popular from Home, continue Reddit searches, follow shared comment links and load focused replies. Downloaded comments and Reddit’s reported total are shown separately.
- Restore saved tabs, open cached articles offline, repair incomplete Library restores and inspect cached media with the CLI.

## Install

Quit Hrungnir before replacing it. Download `Hrungnir-0.6.16-macos-arm64.zip` and its matching `.sha256` file, then run `shasum -a 256 -c Hrungnir-0.6.16-macos-arm64.zip.sha256` in the download folder. Extract the ZIP and move Hrungnir.app to Applications.

The app is ad-hoc signed and has not been notarized. The built-in updater verifies its own signed update package.

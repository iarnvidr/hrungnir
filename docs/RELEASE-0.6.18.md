# Hrungnir 0.6.18

For Apple Silicon Macs running macOS 14 or later.

- Use **Search in → Live Popular** or **Live r/…** to search up to five fresh Hot pages. Matching runs on your Mac without requesting Reddit’s search page. The count shows how many posts were checked.
- Choose **Options → Search Reddit via DuckDuckGo** to find older or wider results. This button sends your query to DuckDuckGo and opens a separate web window. Web results are not imported.
- When Reddit refuses a search, you can still search downloaded posts or open web results. HTTP 403 also offers a live feed scan. No provider switch happens automatically.
- Run `--cli search-feed "discussion" --subreddit soccer --pages 5` for JSON results from the same feed scanner. The command defaults to Popular and accepts up to 20 pages.

Feed search checks all words against titles, summaries, flairs and community names. Results cover the scanned pages only. Use downloaded search for saved comments.

Quit Hrungnir before replacing it. Download the Apple Silicon ZIP and its checksum, then run `shasum -a 256 -c Hrungnir-0.6.18-macos-arm64.zip.sha256` in the download folder. Extract the ZIP and move Hrungnir.app to Applications.

The app is ad-hoc signed and has not been notarized. The built-in updater verifies a separately signed update package.

# Hrungnir 0.6.19

For Apple Silicon Macs running macOS 14 or later.

Enter a query and choose **Options → Search Reddit via DuckDuckGo**. Select a Reddit discussion in the results window. Hrungnir opens it in a reader tab and downloads available comments. Choose **Options → Back to DuckDuckGo results** to open another discussion.

- Use **Try inline DuckDuckGo results** to request a plain list of discussion links. If DuckDuckGo requests verification, choose **Open interactive DuckDuckGo**. The app does not solve verification prompts.
- The new CLI commands are `search-web QUERY [--subreddit NAME]` and `fetch-post REDDIT_POST_URL`. Fetching a post uses the same native reader operation as selecting it in the app.
- Short post addresses can follow a title correction for the same community and post. The reader shows which comments were actually downloaded.

Quit Hrungnir before replacing it. Download the Apple Silicon ZIP and its checksum, then run `shasum -a 256 -c Hrungnir-0.6.19-macos-arm64.zip.sha256` in the download folder. Extract the ZIP and move Hrungnir.app to Applications.

The app is ad-hoc signed and has not been notarized. The built-in updater verifies a separately signed update package.

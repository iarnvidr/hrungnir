# Hrungnir 0.6.21

Posts and comments stay cached until the 512 MiB discussion budget fills. Hrungnir removes the oldest added discussions first and skips open tabs. Reading or refreshing a post preserves its place in the queue.

Use **Save media** on a downloaded item or **Save article text** on a readable article. The Library keeps an independent offline copy after the discussion leaves the cache. Existing protected saves remain protected.

The CLI supports `library save-media POST_ID`, `library save-article POST_ID` and an optional collection name. Use `doctor` to check discussion usage. The lifetime in Settings now applies to linked content.

For Apple Silicon Macs running macOS 14 or later. Quit Hrungnir before replacing it. Verify the download with `shasum -a 256 -c Hrungnir-0.6.21-macos-arm64.zip.sha256`. The app is ad-hoc signed and has not been notarized. The built-in updater verifies a separately signed update package.

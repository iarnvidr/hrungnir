# Community suggestions

Search the sidebar or type `r gam` in Cmd+L. Choose a match with the pointer
or Down and Enter. Enter without selecting preserves direct navigation or
post search. Names learned from captured posts persist on this Mac independently
of the post cache. The directory stores no typed queries.

The seed in `reader/community-names.js` contains 20,000 subreddit names from
[CC0 reddit_mining](https://github.com/chapmanjacobd/reddit_mining/tree/956f2e5a1617f0575c13180feb00d04fde1a9d73).
It is a historical list combining the top link and text tables by distinct
author count, filtered for 2022 activity, at least 500 authors and low adult
flag rates. It cannot guarantee current availability.

## Optional private directory

To receive community names discovered by a Hrungnir Tailnet server, put
its HTTPS origin (including any port) in `community-origin.txt` under
`~/Library/Application Support/io.github.iarnvidr.hrungnir/`. Restart Hrungnir.
Only HTTPS origins under ts.net are supported. The desktop client reads
`/api/cache/communities` at startup and every 15 minutes while visible. It
keeps the previous names when offline. This is one-way. The client never
uploads searches, subscriptions or local browsing history to the directory.
Remove the file and restart to disable remote suggestions. No server is
configured by default.

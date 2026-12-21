# Hrungnir 0.6.25

* Streama goal clips use the video player. Unsupported Goal Clip links open on the host without attempting to extract an article.
* Saving a v.redd.it link in the library uses the same Reddit playlist and audio selection as a post.
* Open Reddit links with percent-encoded accented names in their titles.
* Sort downloaded comment branches by score, newest, oldest, direct reply count or original order. Refresh older posts for scores and dates where available. Sorting keeps replies under their parents and works offline.
* Refresh checks the main thread. Check next branch requests one set of replies and reports the result. Reddit may omit replies or withhold scores and dates.
* Older video-only comments link to the original comment when the cache only contains player errors. Newly captured players retain a public Reddit video link when available.

# Hrungnir 0.6.26

* Play Reddit video comments inline with standard playback controls. Captions, nested replies and the parent post’s media stay separate.
* Recover old player errors and truncated Reddit video links when opening a visible clip. Cached-only views wait for an explicit download if the video is missing.
* Use `media fetch POST_ID COMMENT_ID` in the windowless CLI to download or reuse that comment's clip.

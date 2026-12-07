//! One focused branch, addressed by cached identities rather than a caller URL.
use reddit_offline::{
    browsing::strip_challenge_params, desktop::{DesktopStore, FocusedCommentTarget}, reddit_html,
    response_capture::CapturedResponse, Comment, Thread,
};
use std::time::{Duration, Instant};
use tauri::Url;

#[derive(Clone)]
pub(crate) struct FocusedCommentRequest {
    target: FocusedCommentTarget,
}

#[derive(Debug, serde::Serialize)]
pub(crate) struct CommentPageResponse {
    pub(crate) thread: Thread,
    pub(crate) added: usize,
}

impl FocusedCommentRequest {
    pub(crate) fn from_cache(
        store: &DesktopStore,
        post_id: String,
        comment_id: String,
    ) -> Result<Self, String> {
        let target = store
            .focused_comment_target(&post_id, &comment_id, Instant::now() + Duration::from_secs(3))
            .map_err(|error| error.to_string())?
            .ok_or("Comment has no eligible native focused branch observation")?;
        Ok(Self { target })
    }

    pub(crate) fn url(&self) -> &str {
        self.target.url()
    }

    pub(crate) fn matches_url(&self, input: &str) -> bool {
        let base = input.split(['?', '#']).next().unwrap_or_default();
        if base.strip_suffix('/').unwrap_or(base) != self.url() {
            return false;
        }
        let Ok(mut url) = Url::parse(input) else {
            return false;
        };
        strip_challenge_params(&mut url);
        url.query().is_none()
    }

    /// Ignore unrelated captures from this worker, including listing fragments.
    pub(crate) fn parse_capture(
        &self,
        mut response: CapturedResponse,
    ) -> Result<Option<Vec<Comment>>, String> {
        if !self.matches_url(&response.url) {
            return Ok(None);
        }
        // The exact branch was checked above. Normalize the optional slash,
        // fragment and Reddit's verification fields before the parser's URL check.
        response.url = self.url().to_owned();
        reddit_html::parse_focused_comment_page(
            response, self.target.post_id(), self.target.comment_id(), self.url(),
        )
            .map(Some)
            .map_err(|error| error.to_string())
    }

    pub(crate) fn commit(
        self,
        store: &DesktopStore,
        comments: Vec<Comment>,
    ) -> Result<CommentPageResponse, String> {
        let (thread, added) = store
            .merge_native_comment_page(self.target, comments)
            .map_err(|error| error.to_string())?;
        Ok(CommentPageResponse { thread, added })
    }
}

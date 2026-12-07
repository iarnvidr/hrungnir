//! One focused branch, addressed by cached identities rather than a caller URL.
use reddit_offline::{
    browsing::strip_challenge_params, desktop::DesktopStore, reddit_html,
    response_capture::CapturedResponse, Comment, Thread,
};
use std::time::{Duration, Instant};
use tauri::Url;

#[derive(Clone)]
pub(crate) struct FocusedCommentRequest {
    post_id: String,
    comment_id: String,
    permalink: String,
    pub(crate) url: String,
}

#[derive(Debug, serde::Serialize)]
pub(crate) struct CommentPageResponse {
    pub(crate) thread: Thread,
    pub(crate) added: usize,
}

fn short_id<'a>(fullname: &'a str, prefix: &str) -> Option<&'a str> {
    let id = fullname.strip_prefix(prefix)?;
    (!id.is_empty() && fullname.len() <= 32 && id.bytes().all(|b| b.is_ascii_alphanumeric()))
        .then_some(id)
}

impl FocusedCommentRequest {
    pub(crate) fn from_cache(
        store: &DesktopStore,
        post_id: String,
        comment_id: String,
    ) -> Result<Self, String> {
        let post = short_id(&post_id, "t3_").ok_or("Invalid Reddit post ID")?;
        let focus = short_id(&comment_id, "t1_").ok_or("Invalid Reddit comment ID")?;
        let thread = store
            .read_comment_page_thread(&post_id, Instant::now() + Duration::from_secs(3))
            .map_err(|error| error.to_string())?
            .ok_or("Post is not an eligible cached Reddit discussion")?;
        if !thread.comments.iter().any(|comment| comment.id == comment_id) {
            return Err("Comment is not in the cached discussion".into());
        }
        // Preflight validated the cached permalink's post and community. Use
        // only its community spelling, not its host, slug, query or fragment.
        let permalink = thread.permalink.ok_or("Missing cached post permalink")?;
        let base = Url::parse(&permalink).map_err(|_| "Invalid cached post permalink")?;
        let subreddit = base.path().split('/').nth(2).ok_or("Missing post community")?;
        let url = format!("https://www.reddit.com/r/{subreddit}/comments/{post}/comment/{focus}");
        Ok(Self {
            post_id,
            comment_id,
            permalink,
            url,
        })
    }

    pub(crate) fn matches_url(&self, input: &str) -> bool {
        let base = input.split(['?', '#']).next().unwrap_or_default();
        if base.strip_suffix('/').unwrap_or(base) != self.url.as_str() {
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
        response.url.clone_from(&self.url);
        reddit_html::parse_focused_comment_page(response, &self.post_id, &self.comment_id, &self.url)
            .map(Some)
            .map_err(|error| error.to_string())
    }

    pub(crate) fn commit(
        self,
        store: &DesktopStore,
        comments: Vec<Comment>,
    ) -> Result<CommentPageResponse, String> {
        let (thread, added) = store
            .merge_comment_page(&self.post_id, &self.permalink, &self.comment_id, comments)
            .map_err(|error| error.to_string())?;
        Ok(CommentPageResponse { thread, added })
    }
}

//! Invisible acquisition worker. Remote website content never becomes the UI.
use crate::focused_comments::{CommentPageResponse, FocusedCommentRequest};
use reddit_offline::{
    browsing::{classic_url, listing_url, reddit_url},
    reddit_html::NativePage,
    desktop::DesktopStore,
    proxy::BrowserProxy,
    response_capture::CapturedResponse,
    Comment,
};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

mod search_pages;
use search_pages::{SearchCapture, SearchPages, SearchRequest};
pub(crate) use search_pages::{SearchPageResponse, SearchPageState};

const WORKER: &str = "reddit-live";
const ACQUISITION_TIMEOUT: &str = "Reddit acquisition timed out; cached content is preserved";

fn normalize_listing_scope(input: &str) -> Result<String, String> {
    let url = tauri::Url::parse(input).map_err(|_| "Invalid listing scope")?;
    if url.scheme() != "https"
        || url.host_str() != Some("www.reddit.com")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some_and(|port| port != 443)
        || url.fragment().is_some()
    {
        return Err("Listing scope must be a canonical public Reddit URL".into());
    }
    let parts: Vec<_> = url.path().trim_matches('/').split('/').collect();
    if parts.len() != 3 || parts[0] != "r" || parts[1].eq_ignore_ascii_case("all") {
        return Err("Listing scope must name a public community listing".into());
    }
    let sort = parts[2];
    let period = if sort == "top" {
        let mut values = url.query_pairs();
        let Some((key, value)) = values.next() else {
            return Err("Top listing scope requires a time period".into());
        };
        if key != "t" || values.next().is_some() {
            return Err("Unsupported listing scope query".into());
        }
        value.into_owned()
    } else {
        if url.query().is_some() {
            return Err("Unsupported listing scope query".into());
        }
        "day".to_owned()
    };
    listing_url(parts[1], sort, &period).map_err(|error| error.to_string())
}

fn has_listing_page_path(url: &str) -> bool {
    tauri::Url::parse(url).is_ok_and(|url| {
        let parts: Vec<_> = url.path().trim_matches('/').splitn(4, '/').collect();
        matches!(
            parts.as_slice(),
            ["r", _] | ["r", _, "hot" | "new" | "top" | "rising"]
        )
    })
}

fn cursor_matches_scope(scope: &str, cursor: &str) -> bool {
    let (Ok(scope), Ok(cursor)) = (tauri::Url::parse(scope), tauri::Url::parse(cursor)) else {
        return false;
    };
    if !reddit_url(cursor.as_str())
        || !reddit_offline::browsing::listing_partial_path(cursor.path(), cursor.query())
    {
        return false;
    }
    if reddit_offline::browsing::popular_feed_partial_path(cursor.path(), cursor.query()) {
        return scope.path() == "/r/popular/hot/";
    }
    let fields: BTreeMap<_, _> = cursor.query_pairs().collect();
    let subreddit = scope.path().trim_matches('/').split('/').nth(1).unwrap_or_default();
    let sort = scope.path().trim_matches('/').split('/').nth(2).unwrap_or_default();
    let continuation_sort = cursor.path().trim_matches('/').split('/').last().unwrap_or_default();
    fields.get("name").is_some_and(|name| name.eq_ignore_ascii_case(subreddit))
        && (continuation_sort == sort || (sort == "hot" && continuation_sort == "best"))
}

fn cursor_state_matches(requested_scope: &str, registered_scope: &str, cursor: &str) -> bool {
    requested_scope == registered_scope && cursor_matches_scope(registered_scope, cursor)
}

fn unseen_page_ids(ids: impl IntoIterator<Item = String>, seen: &BTreeSet<String>) -> Vec<String> {
    let mut page_seen = BTreeSet::new();
    ids.into_iter()
        .filter(|id| !seen.contains(id) && page_seen.insert(id.clone()))
        .take(25)
        .collect()
}

/// Keep explicit live CLI data roots on separate macOS WebKit profiles. Hash
/// canonical paths instead of exposing paths in the fixed-size store ID.
pub fn webview_store_identifier(data_dir: &Path, live_cli: bool) -> Result<[u8; 16], String> {
    if !live_cli {
        return Ok(if cfg!(debug_assertions) {
            *b"OfflineRedditDev"
        } else {
            *b"OfflineReddit001"
        });
    }
    let canonical = std::fs::canonicalize(data_dir).map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    hasher.update(b"hrungnir-wkwebview-cli-store-v1\0");
    hasher.update(canonical.as_os_str().as_encoded_bytes());
    let digest = hasher.finalize();
    let mut identifier = [0; 16];
    identifier.copy_from_slice(&digest[..16]);
    Ok(identifier)
}

#[cfg(test)]
mod listing_cursor_tests {
    use super::*;

    #[test]
    fn spelling_correction_keeps_top_period_and_is_once_per_generation() {
        let scope = "https://www.reddit.com/r/denmark/top/?t=week";
        let mut progress = Progress {
            generation: 4,
            page_scope: scope.into(),
            url: scope.trim_end_matches("?t=week").into(),
            ..Progress::default()
        };
        let spelling = reddit_offline::reddit_html::ListingCase {
            path: "/r/denmark/top/".into(),
            name: "Denmark".into(),
        };
        assert!(progress.corrected_listing_url(3, &spelling).is_none());
        assert_eq!(
            progress.corrected_listing_url(4, &spelling).unwrap().as_str(),
            "https://www.reddit.com/r/Denmark/top/?t=week"
        );
        assert!(progress.corrected_listing_url(4, &spelling).is_none());
    }

    #[test]
    fn listing_scope_and_cursor_are_bound_to_community_sort_and_period() {
        let scope = normalize_listing_scope("https://www.reddit.com/r/rust/top/?t=week").unwrap();
        assert_eq!(scope, "https://www.reddit.com/r/rust/top/?t=week");
        let cursor = "https://www.reddit.com/svc/shreddit/community-more-posts/top?name=rust&after=t3_x";
        assert!(cursor_matches_scope(&scope, cursor));
        assert!(!cursor_matches_scope("https://www.reddit.com/r/rust/new/", cursor));
        assert!(!cursor_matches_scope("https://www.reddit.com/r/go/top/?t=week", cursor));
        assert!(!cursor_state_matches("https://www.reddit.com/r/rust/top/?t=month", &scope, cursor));
        assert!(!cursor_matches_scope(&scope, "https://evil.example/svc/shreddit/community-more-posts/top?name=rust"));
    }

    #[test]
    fn next_page_deduplicates_prior_and_repeated_ids_and_caps_results() {
        let seen = ["t3_old".to_owned()].into_iter().collect();
        let ids = ["t3_old", "t3_new", "t3_new", "t3_last"].into_iter().map(str::to_owned);
        assert_eq!(unseen_page_ids(ids, &seen), ["t3_new", "t3_last"]);
    }

    #[test]
    fn scope_rejects_redirecting_or_unbounded_listing_targets() {
        assert!(normalize_listing_scope("https://www.reddit.com/r/all/hot/").is_err());
        assert!(normalize_listing_scope("https://example.com/r/rust/hot/").is_err());
        assert!(normalize_listing_scope("https://www.reddit.com/r/rust/hot/?after=x").is_err());
        assert!(normalize_listing_scope("https://www.reddit.com/r/rust/hot/#fragment").is_err());
    }
}

#[derive(Default)]
struct Progress {
    generation: u64,
    url: String,
    revision: u64,
    error: Option<String>,
    document_failure: Option<String>,
    corrected_listing_case: bool,
    corrected_post_title: bool,
    rejected_path: Option<String>,
    captured: bool,
    native_capture_closed: bool,
    ids: Vec<String>,
    layout: Option<String>,
    preference_present: bool,
    /// A listing's remaining posts arrive in a follow-up response; until this
    /// instant the acquisition keeps waiting for it.
    more_until: Option<Instant>,
    page_scope: String,
    requested_cursor: Option<String>,
    more_url: Option<String>,
    focused: Option<FocusedCapture>,
    search_fragment: Option<SearchCapture>,
    search_first: Option<SearchRequest>,
}

struct FocusedCapture {
    request: FocusedCommentRequest,
    comments: Option<Vec<Comment>>,
}

#[derive(Debug, PartialEq, Eq)]
enum FocusedCaptureOutcome {
    Ignored,
    Waiting,
    Complete,
    Failed(String),
}

fn receive_focused_capture(
    progress: &Mutex<Progress>,
    request: &FocusedCommentRequest,
    response: CapturedResponse,
) -> FocusedCaptureOutcome {
    let generation = response.generation;
    // Parsing can be slow; don't hold the navigation callback's lock during it.
    let parsed = request.parse_capture(response);
    progress
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .apply_focused_capture(generation, parsed)
}

impl Progress {
    fn accepts_capture(&self, generation: u64) -> bool {
        self.generation == generation && !self.url.is_empty()
    }

    fn corrected_post_url(
        &mut self,
        generation: u64,
        title: &reddit_offline::reddit_html::PostTitlePath,
    ) -> Option<tauri::Url> {
        if !self.accepts_capture(generation) || self.corrected_post_title || self.focused.is_some()
            || self.captured || self.error.is_some() || self.native_capture_closed
        {
            return None;
        }
        let mut requested = tauri::Url::parse(&self.page_scope).ok()?;
        if requested.path() != title.from || tauri::Url::parse(&self.url).ok()?.path() != title.from {
            return None;
        }
        requested.set_path(&title.path);
        self.corrected_post_title = true;
        Some(requested)
    }

    fn corrected_listing_url(
        &mut self,
        generation: u64,
        spelling: &reddit_offline::reddit_html::ListingCase,
    ) -> Option<tauri::Url> {
        if !self.accepts_capture(generation) || self.corrected_listing_case
            || self.captured || self.error.is_some() || self.native_capture_closed
        {
            return None;
        }
        let mut requested = tauri::Url::parse(&self.page_scope).ok()?;
        if !has_listing_page_path(&self.page_scope)
            || requested.path() != spelling.path
            || tauri::Url::parse(&self.url).ok()?.path() != spelling.path
            || !requested.path().split('/').nth(2)?.eq_ignore_ascii_case(&spelling.name)
        {
            return None;
        }
        // Keep the original host, sort, period, cursor and acquisition deadline.
        let sort = requested.path().split('/').nth(3)?;
        let path = format!("/r/{}/{sort}/", spelling.name);
        requested.set_path(&path);
        self.corrected_listing_case = true;
        Some(requested)
    }

    fn awaits_listing_fragment(&self, target: &str) -> bool {
        self.error.is_none()
            && self.more_until.is_some()
            && self.requested_cursor.as_deref().is_some_and(|route| {
                target.strip_prefix("https://www.reddit.com") == Some(route)
            })
    }

    fn accepts_native_page(&self, capture: &NativePage, partial: bool) -> bool {
        self.accepts_capture(capture.generation())
            && !self.native_capture_closed
            && self.error.is_none()
            && self.focused.is_none()
            && self.search_fragment.is_none()
            && self.url == capture.page().url
            // The parser attributes a listing fragment to the active URL.
            // Require both the requested and current pages to be listings.
            && (!partial
                || (self.more_until.is_some()
                    && has_listing_page_path(&self.page_scope)
                    && has_listing_page_path(&self.url)))
    }

    // Called with the progress lock held through the cache write.
    fn commit_native_page(
        &mut self,
        store: &DesktopStore,
        capture: NativePage,
        partial: bool,
    ) -> Result<usize, String> {
        if !self.accepts_native_page(&capture, partial) {
            return Err("Expired acquisition request".into());
        }
        let actual = capture.page().url.parse::<tauri::Url>().map_err(|e| e.to_string())?;
        let route = capture.page().more_url.clone();
        self.commit_page_in_scope(&actual, route.as_deref(), || {
            store.capture_native_page(capture).map_err(|e| e.to_string())
        })
    }

    fn complete_acquisition_if_ready(&mut self, now: Instant) -> Option<Result<(), String>> {
        if let Some(error) = &self.error {
            return Some(Err(error.clone()));
        }
        if !self.captured {
            return None;
        }
        // The listing shell starts the fragment request. Only a received
        // fragment clears the wait, even if it contains no unseen posts.
        if let Some(until) = self.more_until {
            if now < until {
                return None;
            }
            return Some(Err(self.mark_acquisition_timeout()));
        }
        if self.focused.is_none() && self.search_fragment.is_none() {
            // Close native cache writes under the commit lock, before teardown.
            self.native_capture_closed = true;
        }
        Some(Ok(()))
    }

    fn note_document_failure(&mut self, generation: u64, path: &str, message: String) {
        // A worker can still navigate successfully after an intermediate
        // response. Keep the cause for the deadline, never abort that recovery.
        if self.accepts_capture(generation) && !self.captured && self.error.is_none()
            && tauri::Url::parse(&self.url).is_ok_and(|url| url.path() == path)
        {
            self.document_failure = Some(message);
        }
    }

    fn mark_acquisition_timeout(&mut self) -> String {
        self.error
            .get_or_insert_with(|| {
                self.document_failure.take().unwrap_or_else(|| ACQUISITION_TIMEOUT.into())
            })
            .clone()
    }

    fn focused_navigation(&mut self, url: &tauri::Url) -> Option<bool> {
        let focused = self.focused.as_ref()?;
        // Do not let a redirect replace the scope of a branch fetch.
        let allowed = focused.request.matches_url(url.as_str());
        if !allowed {
            self.error = Some("Reddit navigated outside the requested comment branch".into());
        }
        Some(allowed)
    }

    fn apply_focused_capture(
        &mut self,
        generation: u64,
        parsed: Result<Option<Vec<Comment>>, String>,
    ) -> FocusedCaptureOutcome {
        use FocusedCaptureOutcome::*;
        if !self.accepts_capture(generation) || self.captured || self.error.is_some() {
            return Ignored;
        }
        let Some(focused) = self.focused.as_mut() else {
            return Ignored;
        };
        match parsed {
            Ok(None) => Ignored,
            Err(error) if reddit_offline::reddit_html::is_interim(&error) => Waiting,
            Err(error) => {
                self.error = Some(error.clone());
                Failed(error)
            }
            Ok(Some(comments)) => {
                focused.comments = Some(comments);
                self.captured = true;
                Complete
            }
        }
    }

    fn finish_focused_capture(&mut self, result: Result<(), String>) -> Result<Vec<Comment>, String> {
        if !self.url.is_empty() {
            return Err("Focused comment acquisition is still active".into());
        }
        let comments = self.focused.take().and_then(|capture| capture.comments);
        result?;
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        comments.ok_or_else(|| "No focused comment response was captured".into())
    }
}

#[derive(Clone)]
struct ListingCursor {
    scope: String,
    url: String,
    seen: BTreeSet<String>,
    created_at: Instant,
}

fn invalidate_listing_generation(cursors: &mut BTreeMap<String, ListingCursor>, scope: &str) {
    cursors.retain(|_, cursor| cursor.scope != scope);
}

#[cfg(test)]
mod listing_generation_tests {
    use super::*;

    #[test]
    fn refreshing_one_feed_invalidates_its_cursor_but_keeps_other_feed_context() {
        let mut cursors = BTreeMap::new();
        for (token, scope) in [
            ("old-rust", "https://www.reddit.com/r/rust/hot/"),
            ("soccer", "https://www.reddit.com/r/soccer/hot/"),
        ] {
            cursors.insert(token.into(), ListingCursor {
                scope: scope.into(), url: "/svc/shreddit/community-more-posts/hot/?name=x".into(),
                seen: BTreeSet::new(), created_at: Instant::now(),
            });
        }
        invalidate_listing_generation(&mut cursors, "https://www.reddit.com/r/rust/hot/");
        assert!(!cursors.contains_key("old-rust"));
        assert!(cursors.contains_key("soccer"));
    }
}
pub struct Browser {
    app: AppHandle,
    pub store: DesktopStore,
    webview_store_identifier: [u8; 16],
    proxy: BrowserProxy,
    progress: Mutex<Progress>,
    pub gate: tokio::sync::Mutex<()>,
    pub trust_gate: tokio::sync::Mutex<()>,
    trust_recovery: Mutex<serde_json::Value>,
    operations: Mutex<VecDeque<serde_json::Value>>,
    active: Mutex<BTreeMap<String, (u64, u64)>>,
    ready: tokio::sync::Notify,
    listing_cursors: Mutex<BTreeMap<String, ListingCursor>>,
    search_pages: Mutex<SearchPages>,
}

impl Browser {
    pub fn new(
        app: AppHandle,
        store: DesktopStore,
        proxy: BrowserProxy,
        webview_store_identifier: [u8; 16],
    ) -> Arc<Self> {
        proxy.set_online(false);
        let captures = proxy.take_captures();
        let failures = proxy.take_failures();
        let browser = Arc::new(Self {
            app,
            store,
            webview_store_identifier,
            proxy,
            progress: Mutex::new(Progress::default()),
            gate: tokio::sync::Mutex::new(()),
            trust_gate: tokio::sync::Mutex::new(()),
            trust_recovery: Mutex::new(
                serde_json::json!({"available":cfg!(target_os="macos"),"state":"delegate_only","detail":null}),
            ),
            operations: Mutex::new(VecDeque::new()),
            active: Mutex::new(BTreeMap::new()),
            ready: tokio::sync::Notify::new(),
            listing_cursors: Mutex::new(BTreeMap::new()),
            search_pages: Mutex::default(),
        });
        if let Some(mut failures) = failures {
            let weak = Arc::downgrade(&browser);
            tauri::async_runtime::spawn(async move {
                while let Some(failure) = failures.recv().await {
                    let Some(browser) = weak.upgrade() else {
                        break;
                    };
                    if let Some(path) = failure.document_path {
                        browser.progress.lock().unwrap_or_else(|e| e.into_inner())
                            .note_document_failure(failure.generation, &path, failure.error);
                    } else if failure.retryable {
                        // WebKit may abandon a certificate-probe connection and
                        // reconnect after its trust challenge is accepted. A
                        // single socket EOF is not a failed page acquisition.
                        reddit_offline::diagnostics::event(
                            "source.connection_retry",
                            serde_json::json!({"generation":failure.generation,"error":failure.error,"deadline":"existing acquisition deadline"}),
                        );
                    } else {
                        browser.fail_generation(failure.generation, &failure.error);
                    }
                }
            });
        }
        if let Some(mut captures) = captures {
            let weak = Arc::downgrade(&browser);
            tauri::async_runtime::spawn(async move {
                while let Some(response) = captures.recv().await {
                    let Some(browser) = weak.upgrade() else {
                        break;
                    };
                    tauri::async_runtime::spawn_blocking(move || {
                        let generation = response.generation;
                        let started = Instant::now();
                        let (focused, search_fragment) = {
                            let progress = browser.progress.lock().unwrap_or_else(|e| e.into_inner());
                            if !progress.accepts_capture(generation) {
                                return;
                            }
                            if progress.focused.is_some() && (progress.captured || progress.error.is_some()) {
                                return;
                            }
                            (
                                progress.focused.as_ref().map(|capture| capture.request.clone()),
                                progress.search_fragment.is_some(),
                            )
                        };
                        if search_fragment {
                            browser.receive_search_fragment(response);
                            return;
                        }
                        browser.record_detail("parse", "running", 0, None, serde_json::json!({"generation":generation,"compressed_bytes":response.bytes.len()}));
                        if let Some(request) = focused {
                            let outcome = receive_focused_capture(&browser.progress, &request, response);
                            let (status, error) = match outcome {
                                FocusedCaptureOutcome::Ignored => ("ignored", None),
                                FocusedCaptureOutcome::Waiting => ("waiting", None),
                                FocusedCaptureOutcome::Complete => {
                                    browser.ready.notify_one();
                                    ("complete", None)
                                }
                                FocusedCaptureOutcome::Failed(error) => {
                                    browser.ready.notify_one();
                                    ("failed", Some(error))
                                }
                            };
                            browser.record_detail("parse", status, started.elapsed().as_millis() as u64, error, serde_json::json!({"generation":generation}));
                            return;
                        }
                        eprintln!(
                            "proxy capture: generation={generation}, compressed_bytes={}",
                            response.bytes.len()
                        );
                        if cfg!(debug_assertions)
                            && std::env::var_os("HRUNGNIR_NATIVE_PROBE").is_some()
                        {
                            let structure = response.url.parse::<tauri::Url>().ok().and_then(|url| {
                                if reddit_offline::browsing::search_path(url.path()) {
                                    Some((
                                        "search_structure",
                                        reddit_offline::reddit_html::search_response_structure(&response),
                                    ))
                                } else if url.path() == "/r/popular"
                                    || url.path().starts_with("/r/popular/")
                                {
                                    Some((
                                        "listing_structure",
                                        reddit_offline::reddit_html::popular_listing_response_structure(&response),
                                    ))
                                } else {
                                    None
                                }
                            });
                            if let Some((stage, result)) = structure {
                                match result {
                                Ok(shape) => browser.record_detail(
                                    stage,
                                    "observed",
                                    0,
                                    None,
                                    shape,
                                ),
                                Err(error) => browser.record_detail(
                                    stage,
                                    "failed",
                                    0,
                                    Some(error.to_string()),
                                    serde_json::json!({"generation":generation}),
                                ),
                                }
                            }
                        }
                        let partial = reddit_offline::browsing::is_listing_partial_url(&response.url);
                        let parsed = if partial {
                            let listing = {
                                let progress = browser.progress.lock().unwrap_or_else(|e| e.into_inner());
                                // The hidden page may fetch its own next chunk. Match
                                // the exact request before parsing loses the source URL.
                                if progress.generation != generation
                                    || !progress.awaits_listing_fragment(&response.url)
                                {
                                    return;
                                }
                                progress.url.clone()
                            };
                            // Parse one whole source fragment. Up to 25 posts are
                            // returned; a 26th sentinel detects an oversized
                            // fragment instead of advancing past discarded posts.
                            reddit_offline::reddit_html::parse_native_listing_partial(response, &listing, 26)
                        } else {
                            reddit_offline::reddit_html::parse_native(response)
                        };
                        if let Err(error) = &parsed {
                            let target = {
                                let mut progress = browser.progress.lock().unwrap_or_else(|e| e.into_inner());
                                if let Some(spelling) = error.downcast_ref::<reddit_offline::reddit_html::ListingCase>() {
                                    progress.corrected_listing_url(generation, spelling)
                                } else if let Some(title) = error.downcast_ref::<reddit_offline::reddit_html::PostTitlePath>() {
                                    progress.corrected_post_url(generation, title)
                                } else {
                                    None
                                }
                            };
                            if let Some(target) = target {
                                if let Some(worker) = browser.app.get_webview_window(WORKER) {
                                    if let Err(error) = worker.navigate(target) {
                                        browser.fail_generation(generation, &error.to_string());
                                    }
                                }
                                return;
                            }
                        }
                        let result = parsed
                            .map_err(|error| error.to_string())
                            .and_then(|capture| {
                                if let Some(more) = browser.capture_page(capture, partial)? {
                                    browser.request_more(generation, &more);
                                }
                                Ok(())
                            });
                        if let Err(error) = result {
                            eprintln!("proxy capture rejected: {error}");
                            if error != "Expired acquisition request"
                                && (partial || !reddit_offline::reddit_html::is_interim(&error))
                            {
                                browser.fail_generation(generation,&error);
                            }
                            browser.record_detail("parse", "failed", started.elapsed().as_millis() as u64, Some(error),serde_json::json!({"generation":generation}));
                        } else {
                            browser.record_detail("parse", "complete", started.elapsed().as_millis() as u64,None,serde_json::json!({"generation":generation}));
                        }
                    })
                    .await
                    .ok();
                }
            });
        }
        browser
    }

    /// Return the route to fetch only after committing the listing shell.
    fn capture_page(
        &self,
        capture: NativePage,
        partial: bool,
    ) -> Result<Option<String>, String> {
        let page = capture.page();
        let generation = capture.generation();
        let actual = page.url.parse::<tauri::Url>().map_err(|e| e.to_string())?;
        if !reddit_url(actual.as_str()) || page.url != actual.as_str()
            || actual.fragment().is_some()
            || (!reddit_offline::browsing::search_path(actual.path()) && actual.query().is_some())
        {
            return Err("Capture URL mismatch".into());
        }
        let mut progress = self.progress.lock().unwrap_or_else(|e| e.into_inner());
        let started = Instant::now();
        let current = actual
            .path()
            .split('/')
            .nth(4)
            .filter(|_| actual.path().contains("/comments/"))
            .map(|id| format!("t3_{id}"));
        let searching = reddit_offline::browsing::search_path(actual.path());
        let ready = searching || page.threads.iter().any(|thread| {
            current.as_ref().is_none_or(|id| {
                thread.id == *id && reddit_offline::browsing::comments_ready(thread)
            })
        });
        let ids: Vec<_> = page.threads.iter().map(|thread| thread.id.clone()).collect();
        let comments = page.threads.iter().map(|thread| thread.comments.len()).sum::<usize>();
        let layout = page.layout.clone();
        let layout_preference = page.layout_preference;
        let more_url = page.more_url.clone();
        progress.commit_native_page(&self.store, capture, partial)?;
        self.record_detail("cache_commit", "complete", started.elapsed().as_millis() as u64,None,serde_json::json!({"generation":generation,"posts":ids.len(),"comments":comments}));
        eprintln!(
            "source observation: layout={}, posts={}, classic_preference_present={}",
            layout.as_deref().unwrap_or("unspecified"),
            ids.len(),
            progress.preference_present
        );
        if partial {
            progress.ids = ids;
            progress.more_url = more_url;
            // One continuation request is one UI page. The next cursor is
            // returned immediately; chaining here could skip overflow posts.
            progress.more_until = None;
            self.ready.notify_one();
            return Ok(None);
        }
        if !searching {
            progress.more_url = more_url;
        }
        // Initial listings return their server-rendered first chunk and cursor.
        // The UI requests the bounded continuation only when its scroll sentinel
        // needs another page. Wait for exactly one requested fragment.
        progress.more_until = progress.requested_cursor.is_some()
            .then(|| Instant::now() + Duration::from_secs(6));
        progress.ids = if progress.requested_cursor.is_some() {
            Vec::new()
        } else {
            ids
        };
        progress.layout = layout;
        if let Some(present) = layout_preference {
            progress.preference_present = present;
        }
        progress.document_failure = None;
        progress.captured = ready;
        progress.revision += 1;
        self.ready.notify_one();
        Ok(progress.requested_cursor.clone())
    }

    fn close(&self) -> Result<tokio::sync::oneshot::Receiver<Result<(), String>>, String> {
        let (done, finished) = tokio::sync::oneshot::channel();
        if let Some(view) = self.app.get_webview_window(WORKER) {
            let destination = view.clone();
            view.with_webview(move |native| {
                #[cfg(target_os = "linux")]
                {
                    use webkit2gtk::WebViewExt;
                    native.inner().stop_loading();
                }
                #[cfg(target_os = "macos")]
                unsafe {
                    let view = native.inner() as *mut objc2::runtime::AnyObject;
                    let _: () = objc2::msg_send![view, stopLoading];
                }
                let _ = done.send(destination.destroy().map_err(|error| error.to_string()));
            })
            .map_err(|e| e.to_string())?;
        } else {
            let _ = done.send(Ok(()));
        }
        Ok(finished)
    }

    fn start(
        self: &Arc<Self>,
        url: String,
        requested_cursor: Option<String>,
        focused: Option<FocusedCommentRequest>,
        search_fragment: Option<SearchRequest>,
    ) -> Result<u64, String> {
        // If teardown failed, the old window must never share the new epoch.
        if self.app.get_webview_window(WORKER).is_some() {
            return Err("Previous background source is still open".into());
        }
        let generation = match &search_fragment {
            Some(request) => self.proxy.begin_search_acquisition(request.route()),
            None => self.proxy.begin_acquisition(),
        };
        *self.progress.lock().unwrap_or_else(|e| e.into_inner()) = Progress {
            generation,
            url: url.clone(),
            page_scope: url.clone(),
            requested_cursor,
            focused: focused.map(|request| FocusedCapture {
                request,
                comments: None,
            }),
            search_fragment: search_fragment.map(SearchCapture::new),
            ..Progress::default()
        };
        let navigation = self.clone();
        let builder = WebviewWindowBuilder::new(
            &self.app,
            WORKER,
            // Set the public layout preference before the first Reddit request.
            WebviewUrl::External("about:blank".parse().unwrap()),
        )
        .title("Background acquisition")
        .visible(false)
        .focused(false)
        .skip_taskbar(true)
        .inner_size(1000.0, 900.0)
        .proxy_url(
            format!("http://{}", self.proxy.address)
                .parse::<tauri::Url>()
                .map_err(|e| e.to_string())?,
        )
        .initialization_script(
            "HTMLMediaElement.prototype.play=function(){this.pause();return Promise.resolve()};",
        )
        .on_page_load(|_view, payload| {
            reddit_offline::diagnostics::event("source.page_load",serde_json::json!({"state":format!("{:?}",payload.event()),"host":payload.url().host_str().unwrap_or("blank")}));
            eprintln!(
                "source load: {:?}, host={}",
                payload.event(),
                payload.url().host_str().unwrap_or("blank")
            );
        })
        .on_navigation(move |url| {
            if url.as_str() == "about:blank" {
                return true;
            }
            let mut progress = navigation
                .progress
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if !progress.accepts_capture(generation) {
                return false;
            }
            if let Some(allowed) = progress.search_fragment_navigation(url) {
                if !allowed {
                    navigation.ready.notify_one();
                }
                return allowed;
            }
            if let Some(allowed) = progress.focused_navigation(url) {
                if !allowed {
                    navigation.ready.notify_one();
                }
                return allowed;
            }
            let allowed = reddit_url(url.as_str())
                && reddit_offline::browsing::public_content_path(url.path());
            if reddit_url(url.as_str()) && !allowed {
                progress.error = Some(format!(
                    "Reddit redirected to {} outside public community content",
                    url.path()
                ));
                progress.rejected_path = Some(url.path().to_owned());
                navigation.ready.notify_one();
            }
            if allowed {
                let mut actual = url.clone();
                if !reddit_offline::browsing::search_path(actual.path()) {
                    actual.set_query(None);
                } else if let Ok(clean) =
                    reddit_offline::browsing::without_challenge_params(actual.as_str())
                        .parse::<tauri::Url>()
                {
                    // Reddit's verification step resubmits the search with extra fields.
                    actual = clean;
                }
                actual.set_fragment(None);
                if progress.url != actual.as_str() {
                    progress.document_failure = None;
                }
                progress.url = actual.to_string();
            }
            allowed
        });
        #[cfg(target_os = "macos")]
        let builder = builder.data_store_identifier(self.webview_store_identifier);
        #[cfg(target_os = "linux")]
        let builder = builder.data_directory(
            self.app
                .path()
                .app_data_dir()
                .map_err(|e| e.to_string())?
                .join("reddit-webdata"),
        );
        let view = builder.build().map_err(|e| e.to_string())?;
        if let Some(ca) = self.proxy.ca() {
            #[cfg(target_os = "macos")]
            {
                let browser = self.clone();
                super::trust_mac::prepare(&ca, &view, move |error| {
                    browser.fail_generation(generation, &error)
                })?;
            }
            #[cfg(target_os = "linux")]
            {
                let pem = ca
                    .leaf_pem("www.reddit.com")
                    .ok_or("Could not prepare source certificate")?;
                view.with_webview(move |native| {
                    use webkit2gtk::{WebContextExt, WebViewExt};
                    if let (Some(context), Ok(certificate)) = (
                        native.inner().context(),
                        webkit2gtk::gio::TlsCertificate::from_pem(&pem),
                    ) {
                        #[allow(deprecated)]
                        context.allow_tls_certificate_for_host(&certificate, "www.reddit.com");
                    }
                })
                .map_err(|e| e.to_string())?;
            }
        }
        self.navigate_with_preference(view, url, generation)?;
        Ok(generation)
    }

    fn navigate_with_preference(
        self: &Arc<Self>,
        view: tauri::WebviewWindow,
        url: String,
        generation: u64,
    ) -> Result<(), String> {
        let browser = self.clone();
        // Use the platform completion callback: synchronous wrappers can run
        // nested main loops and race navigation or deadlock on GTK.
        view.with_webview(move |native| {
            eprintln!("classic preference: native store initialization");
            #[cfg(target_os = "linux")]
            {
                use webkit2gtk::{
                    CookieManagerExt, URIRequestExt, WebViewExt, WebsiteDataManagerExt,
                };
                let Some(manager) = native
                    .inner()
                    .website_data_manager()
                    .and_then(|data| data.cookie_manager())
                else {
                    browser.fail_generation(generation, "Native cookie store is unavailable");
                    return;
                };
                let mut preference =
                    soup::Cookie::new("redesign_optout", "true", ".reddit.com", "/", 63072000);
                preference.set_secure(true);
                preference.set_same_site_policy(soup::SameSitePolicy::Lax);
                let target = native.inner().clone();
                manager.add_cookie(
                    &mut preference,
                    None::<&webkit2gtk::gio::Cancellable>,
                    move |result| {
                        eprintln!(
                            "classic preference: store write completed, success={}",
                            result.is_ok()
                        );
                        if let Err(error) = result {
                            browser.fail_generation(
                                generation,
                                &format!("Could not save classic layout preference: {error}"),
                            );
                            return;
                        }
                        if !browser.preference_ready(generation) {
                            return;
                        }
                        let request = webkit2gtk::URIRequest::new(&url);
                        if let Some(headers) = request.http_headers() {
                            headers.replace("Cache-Control", "no-cache");
                            headers.replace("Pragma", "no-cache");
                        }
                        target.load_request(&request);
                    },
                );
            }
            #[cfg(target_os = "macos")]
            unsafe {
                use objc2::{msg_send, runtime::AnyObject};
                use objc2_foundation::{
                    NSDate, NSDictionary, NSHTTPCookie, NSHTTPCookieDomain, NSHTTPCookieExpires,
                    NSHTTPCookieName, NSHTTPCookiePath, NSHTTPCookieSecure, NSHTTPCookieValue,
                    NSString, NSURLRequest, NSURLRequestCachePolicy, NSURL,
                };
                let name = NSString::from_str("redesign_optout");
                let value = NSString::from_str("true");
                let domain = NSString::from_str(".reddit.com");
                let path = NSString::from_str("/");
                let secure = NSString::from_str("TRUE");
                let expires = NSDate::dateWithTimeIntervalSinceNow(63072000.0);
                let properties: objc2::rc::Retained<NSDictionary<NSString, AnyObject>> =
                    NSDictionary::from_slices(
                        &[
                            NSHTTPCookieName,
                            NSHTTPCookieValue,
                            NSHTTPCookieDomain,
                            NSHTTPCookiePath,
                            NSHTTPCookieSecure,
                            NSHTTPCookieExpires,
                        ],
                        &[&name, &value, &domain, &path, &secure, &expires],
                    );
                let Some(preference) = NSHTTPCookie::cookieWithProperties(&properties) else {
                    browser
                        .fail_generation(generation, "Could not create classic layout preference");
                    return;
                };
                let configuration: *mut AnyObject =
                    msg_send![native.inner() as *mut AnyObject, configuration];
                let data: *mut AnyObject = msg_send![configuration, websiteDataStore];
                let cookies: *mut AnyObject = msg_send![data, httpCookieStore];
                let target =
                    objc2::rc::Retained::<AnyObject>::retain(native.inner() as *mut AnyObject)
                        .expect("live native source view");
                let done = block2::RcBlock::new(move || {
                    if !browser.preference_ready(generation) {
                        return;
                    }
                    let source = NSURL::URLWithString(&NSString::from_str(&url))
                        .expect("validated source URL");
                    let request = NSURLRequest::requestWithURL_cachePolicy_timeoutInterval(
                        &source,
                        NSURLRequestCachePolicy::ReloadIgnoringLocalCacheData,
                        25.0,
                    );
                    let _: *mut AnyObject = msg_send![&*target, loadRequest: &*request];
                });
                let _: () = msg_send![cookies, setCookie: &*preference, completionHandler: &*done];
            }
        })
        .map_err(|e| e.to_string())
    }

    fn fail_generation(&self, generation: u64, error: &str) {
        let mut progress = self
            .progress
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if progress.generation == generation && !progress.url.is_empty() {
            progress.error = Some(error.to_owned());
            self.ready.notify_one();
        }
    }

    /// The page's own script requests a listing's remaining posts when it
    /// scrolls into view, which a hidden window may never do. Ask for them
    /// from inside the page so the request, cookies and capture are the same.
    fn request_more(&self, generation: u64, path_and_query: &str) {
        if !reddit_offline::browsing::listing_partial_path(
            path_and_query.split('?').next().unwrap_or_default(),
            path_and_query.split_once('?').map(|(_, query)| query),
        ) {
            return;
        }
        {
            let progress = self.progress.lock().unwrap_or_else(|e| e.into_inner());
            if progress.generation != generation || progress.url.is_empty() {
                return;
            }
        }
        let Ok(target) = serde_json::to_string(path_and_query) else {
            return;
        };
        if let Some(view) = self.app.get_webview_window(WORKER) {
            let script = format!(
                "fetch({target},{{credentials:'include'}}).then(r=>r.text()).catch(()=>{{}});"
            );
            if let Err(error) = view.eval(script.as_str()) {
                eprintln!("listing continuation request failed: {error}");
            }
        }
    }

    fn preference_ready(&self, generation: u64) -> bool {
        let mut progress = self
            .progress
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if progress.generation != generation || progress.url.is_empty() {
            return false;
        }
        progress.preference_present = true;
        reddit_offline::diagnostics::event(
            "source.preference_ready",
            serde_json::json!({"generation":generation}),
        );
        true
    }

    pub async fn acquire(self: &Arc<Self>, url: String, _post: bool) -> Result<(), String> {
        self.acquire_page(url, None, None).await.map(|_| ())
    }

    pub(crate) async fn fetch_comment_page(
        self: &Arc<Self>,
        post_id: String,
        comment_id: String,
    ) -> Result<CommentPageResponse, String> {
        let _guard = self.gate.lock().await;
        let store = self.store.clone();
        let request = tauri::async_runtime::spawn_blocking(move || {
            FocusedCommentRequest::from_cache(&store, post_id, comment_id)
        })
        .await
        .map_err(|error| error.to_string())??;
        let comments = self
            .acquire_page(request.url().to_owned(), None, Some(request.clone()))
            .await?
            .ok_or("No focused comment response was captured")?;
        // Unlike a regular page capture, this path has no cache side effects
        // until transport, parsing and worker teardown have all succeeded.
        let store = self.store.clone();
        tauri::async_runtime::spawn_blocking(move || request.commit(&store, comments))
            .await
            .map_err(|error| error.to_string())?
    }

    async fn acquire_page(
        self: &Arc<Self>,
        url: String,
        requested_cursor: Option<String>,
        focused: Option<FocusedCommentRequest>,
    ) -> Result<Option<Vec<Comment>>, String> {
        if !reddit_url(&url)
            || !reddit_offline::browsing::public_content_path(url.parse::<tauri::Url>().map_err(|e|e.to_string())?.path())
        {
            return Err("Only public Reddit listing, post or search content can be acquired".into());
        }
        // The layout preference cookie is still set on www, but Reddit now
        // serves its current layout there and old.reddit.com redirects away.
        let classic = classic_url(&url).map_err(|e| e.to_string())?;
        let browser = self.clone();
        let started = Instant::now();
        self.record("source", "running", 0, None);
        let setup = Instant::now();
        self.record("source_startup", "running", 0, None);
        let is_focused = focused.is_some();
        if let Err(error) = super::on_main(self.app.clone(), move || {
            browser.start(classic, requested_cursor, focused, None)
        })
        .await
        {
            let _ = self.stop().await;
            if is_focused {
                self.progress.lock().unwrap_or_else(|e| e.into_inner()).focused = None;
            }
            self.record(
                "source_startup",
                "failed",
                setup.elapsed().as_millis() as u64,
                Some(error.clone()),
            );
            self.record("source", "failed", 0, Some(error.clone()));
            return Err(error);
        }
        self.record(
            "source_startup",
            "complete",
            setup.elapsed().as_millis() as u64,
            None,
        );
        let result = loop {
            let mut deadline = started + Duration::from_secs(25);
            {
                let mut progress = self.progress.lock().unwrap_or_else(|e| e.into_inner());
                let now = Instant::now();
                if is_focused && now >= deadline {
                    break Err(progress.mark_acquisition_timeout());
                }
                // A response is published only after the complete body has
                // been parsed. There is no DOM settling interval to wait for.
                if let Some(result) = progress.complete_acquisition_if_ready(now) {
                    break result;
                }
                if now >= deadline {
                    break Err(progress.mark_acquisition_timeout());
                }
                // Only a pending listing continuation needs an extra wait.
                if let Some(until) = progress.more_until.filter(|_| progress.captured) {
                    deadline = deadline.min(until);
                }
            }
            // Both a notification and a deadline require rechecking the
            // capture under the commit lock before tearing down the worker.
            let _ = tokio::time::timeout_at(
                tokio::time::Instant::from_std(deadline),
                self.ready.notified(),
            )
            .await;
        };
        let cleanup = self.stop().await;
        let result = result.and(cleanup);
        let result = if is_focused {
            // stop() retires the generation before we can consume a result.
            // Honor errors reported while the worker was closing, too.
            self.progress
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .finish_focused_capture(result)
                .map(Some)
        } else {
            result.map(|()| None)
        };
        eprintln!(
            "acquisition: classic www source, elapsed_ms={}, success={}",
            started.elapsed().as_millis(),
            result.is_ok()
        );
        self.record(
            "source",
            if result.is_ok() { "complete" } else { "failed" },
            started.elapsed().as_millis() as u64,
            result.as_ref().err().cloned(),
        );
        result
    }

    async fn stop(self: &Arc<Self>) -> Result<(), String> {
        let started = Instant::now();
        self.record("source_teardown", "running", 0, None);
        let browser = self.clone();
        let result = match super::on_main(self.app.clone(), move || browser.close()).await {
            Ok(finished) => match tokio::time::timeout(Duration::from_secs(2), finished).await {
                Ok(Ok(result)) => result,
                _ => Err("Native source shutdown timed out".to_owned()),
            },
            Err(error) => Err(error),
        };
        // The native load has stopped before normal cancellation. Every failure
        // path still turns forwarding off and invalidates queued captures.
        self.proxy.set_online(false);
        self.progress
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .url
            .clear();
        if let Err(error) = result {
            self.record(
                "source_teardown",
                "failed",
                started.elapsed().as_millis() as u64,
                Some(error.clone()),
            );
            return Err(error);
        }
        for _ in 0..40 {
            if self.app.get_webview_window(WORKER).is_none() {
                self.record(
                    "source_teardown",
                    "complete",
                    started.elapsed().as_millis() as u64,
                    None,
                );
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        self.record(
            "source_teardown",
            "failed",
            started.elapsed().as_millis() as u64,
            Some("Background source did not close cleanly".into()),
        );
        Err("Background source did not close cleanly".into())
    }

    pub async fn subreddit(
        self: &Arc<Self>,
        subreddit: &str,
        sort: &str,
        period: &str,
    ) -> Result<Vec<String>, String> {
        self.listing_at_url(listing_url(subreddit, sort, period).map_err(|e| e.to_string())?)
            .await
    }

    pub async fn listing_at_url(self: &Arc<Self>, url: String) -> Result<Vec<String>, String> {
        self.acquire(url, false).await?;
        Ok(self
            .progress
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .ids
            .clone())
    }

    fn listing_continuation(&self, scope: &str) -> Result<Option<String>, String> {
        let (next, acquired_scope) = {
            let progress = self.progress.lock().unwrap_or_else(|e| e.into_inner());
            (progress.more_url.clone(), progress.page_scope.clone())
        };
        if !acquired_scope.is_empty() && normalize_listing_scope(&acquired_scope)? != scope {
            return Err("Listing cursor scope does not match the completed acquisition".into());
        }
        let Some(url) = next else { return Ok(None) };
        let url = format!("https://www.reddit.com{url}");
        if !cursor_matches_scope(scope, &url) {
            return Err("Source returned an unsupported listing continuation".into());
        }
        Ok(Some(url))
    }

    pub fn listing_page_state(
        &self,
        scope: &str,
        seen_ids: &[String],
    ) -> Result<reddit_offline::desktop::ListingPageState, String> {
        let scope = normalize_listing_scope(scope)?;
        let Some(url) = self.listing_continuation(&scope)? else {
            invalidate_listing_generation(
                &mut self.listing_cursors.lock().unwrap_or_else(|e| e.into_inner()),
                &scope,
            );
            return Ok(reddit_offline::desktop::ListingPageState { cursor: None, exhausted: true });
        };
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|error| format!("Could not create paging token: {error}"))?;
        let token: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        let mut cursors = self.listing_cursors.lock().unwrap_or_else(|e| e.into_inner());
        invalidate_listing_generation(&mut cursors, &scope);
        if cursors.len() >= 128 {
            cursors.pop_first();
        }
        cursors.insert(token.clone(), ListingCursor {
            scope,
            url,
            seen: seen_ids.iter().cloned().collect(),
            created_at: Instant::now(),
        });
        Ok(reddit_offline::desktop::ListingPageState { cursor: Some(token), exhausted: false })
    }

    async fn acquire_listing_continuation(
        self: &Arc<Self>,
        scope: &str,
        url: &str,
    ) -> Result<Vec<String>, String> {
        let cursor_url = tauri::Url::parse(url).map_err(|_| "Invalid stored listing cursor")?;
        let target = match cursor_url.query() {
            Some(query) => format!("{}?{query}", cursor_url.path()),
            None => cursor_url.path().to_owned(),
        };
        self.acquire_page(scope.to_owned(), Some(target), None).await?;
        Ok(self.progress.lock().unwrap_or_else(|e| e.into_inner()).ids.clone())
    }

    /// Keep scan continuations private. Registering them as reader cursors
    /// would expire the open feed's Load more button, even on a failed scan.
    pub(crate) async fn scan_feed(
        self: &Arc<Self>,
        scope: String,
        pages: usize,
    ) -> Result<(Vec<String>, Vec<usize>), String> {
        if !(1..=20).contains(&pages) {
            return Err("Feed search requires 1–20 pages".into());
        }
        let scope = normalize_listing_scope(&scope)?;
        let _guard = self.gate.lock().await;
        let mut ids = Vec::new();
        let mut seen = BTreeSet::new();
        let mut visited = BTreeSet::new();
        let mut counts = Vec::new();
        for page in 0..pages {
            let batch = if page == 0 {
                self.listing_at_url(scope.clone()).await?
            } else {
                let Some(url) = self.listing_continuation(&scope)? else { break };
                if !visited.insert(url.clone()) { break; }
                self.acquire_listing_continuation(&scope, &url).await?
            };
            let before = ids.len();
            ids.extend(batch.into_iter().filter(|id| seen.insert(id.clone())));
            counts.push(ids.len() - before);
        }
        Ok((ids, counts))
    }

    pub async fn fetch_listing_page(
        self: &Arc<Self>,
        scope: &str,
        token: &str,
    ) -> Result<reddit_offline::desktop::ListingPageResponse, String> {
        let scope = normalize_listing_scope(scope)?;
        let cursor = self.listing_cursors.lock().unwrap_or_else(|e| e.into_inner())
            .get(token).cloned().ok_or("Listing cursor expired; refresh the listing")?;
        if cursor.created_at.elapsed() > Duration::from_secs(15 * 60) {
            self.listing_cursors.lock().unwrap_or_else(|e| e.into_inner()).remove(token);
            return Err("Listing cursor expired; refresh the listing".into());
        }
        if !cursor_state_matches(&scope, &cursor.scope, &cursor.url) {
            return Err("Listing cursor does not match this scope".into());
        }
        let ids = self.acquire_listing_continuation(&scope, &cursor.url).await?;
        let seen = cursor.seen;
        let new_ids = unseen_page_ids(ids, &seen);
        let mut posts = self.store.listing_snapshot_for_ids(&new_ids).map_err(|e| e.to_string())?.threads;
        let media_hints = posts.iter()
            .filter_map(|thread| reddit_offline::media::hint(thread).map(|hint| (thread.id.clone(), hint)))
            .collect();
        let mut next_seen = seen;
        next_seen.extend(new_ids);
        {
            let mut progress = self.progress.lock().unwrap_or_else(|e| e.into_inner());
            if progress.more_url.as_deref().is_some_and(|url| format!("https://www.reddit.com{url}") == cursor.url) {
                progress.more_url = None;
            }
        }
        let state = self.listing_page_state(&scope, &next_seen.iter().cloned().collect::<Vec<_>>())?;
        self.listing_cursors.lock().unwrap_or_else(|e| e.into_inner()).remove(token);
        posts.truncate(25);
        Ok(reddit_offline::desktop::ListingPageResponse { posts, listing_page: state, media_hints })
    }

    pub fn record(&self, stage: &str, status: &str, elapsed_ms: u64, error: Option<String>) {
        self.record_detail(stage, status, elapsed_ms, error, serde_json::json!({}));
    }

    pub fn trust_ca(&self) -> Option<Arc<reddit_offline::ca::Ca>> {
        self.proxy.ca()
    }
    pub fn trust_recovery_status(&self) -> serde_json::Value {
        self.trust_recovery
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn set_trust_recovery(&self, state: &str, detail: Option<String>) {
        *self
            .trust_recovery
            .lock()
            .unwrap_or_else(|e| e.into_inner()) =
            serde_json::json!({"available":cfg!(target_os="macos"),"state":state,"detail":detail});
        reddit_offline::diagnostics::event(
            "macos.trust_recovery",
            serde_json::json!({"state":state,"detail":detail}),
        );
    }

    pub fn record_detail(
        &self,
        stage: &str,
        status: &str,
        elapsed_ms: u64,
        error: Option<String>,
        details: serde_json::Value,
    ) {
        let now = reddit_offline::diagnostics::now_ms();
        let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if status == "running" {
            let entry = active.entry(stage.to_owned()).or_insert((now, 0));
            entry.1 += 1;
        } else if let Some(entry) = active.get_mut(stage) {
            entry.1 = entry.1.saturating_sub(1);
            if entry.1 == 0 {
                active.remove(stage);
            }
        }
        drop(active);
        let event = serde_json::json!({"timestamp_ms":now,"stage":stage,"status":status,"elapsed_ms":elapsed_ms,"error":error,"details":details});
        reddit_offline::diagnostics::event("operation", event.clone());
        let mut events = self.operations.lock().unwrap_or_else(|e| e.into_inner());
        events.push_back(event);
        while events.len() > 100 {
            events.pop_front();
        }
    }

    pub fn diagnostics(&self) -> serde_json::Value {
        let progress = self.progress.lock().unwrap_or_else(|e| e.into_inner());
        let now = reddit_offline::diagnostics::now_ms();
        let active:Vec<_>=self.active.lock().unwrap_or_else(|e|e.into_inner()).iter().map(|(stage,(started,count))|serde_json::json!({"stage":stage,"started_at_ms":started,"elapsed_ms":now.saturating_sub(*started),"count":count})).collect();
        serde_json::json!({"source":{"host":"www.reddit.com","transport":"HTTPS response tee","parser":"Reddit HTML in Rust","trust":"app-scoped, exact www.reddit.com host","layout":"current","last_observed_layout":progress.layout,"preference_configured":progress.preference_present,"last_capture_posts":progress.ids.len(),"last_rejected_path":progress.rejected_path,"acquisition_busy":self.gate.try_lock().is_err(),"remote_ui":false,"comments":"downloaded HTML subset, maximum 300"},"proxy":self.proxy.status(),"operations":self.operations.lock().unwrap_or_else(|e| e.into_inner()).clone(),"active_operations":active,"logging":reddit_offline::diagnostics::health()})
    }
}

#[cfg(test)]
mod tests {
    use super::webview_store_identifier;
    use std::{fs, path::PathBuf};

    #[test]
    fn live_cli_webview_store_ids_are_stable_and_data_root_scoped() {
        let root: PathBuf = std::env::temp_dir().join(format!(
            "hrungnir-store-id-test-{}-{}",
            std::process::id(),
            reddit_offline::diagnostics::now_ms()
        ));
        let first = root.join("first");
        let second = root.join("second");
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(&second).unwrap();

        let first_id = webview_store_identifier(&first, true).unwrap();
        assert_eq!(first_id, webview_store_identifier(&first, true).unwrap());
        assert_ne!(first_id, webview_store_identifier(&second, true).unwrap());
        assert_eq!(first_id.len(), 16);

        let default_id = webview_store_identifier(&first, false).unwrap();
        assert_eq!(
            &default_id,
            if cfg!(debug_assertions) {
                b"OfflineRedditDev"
            } else {
                b"OfflineReddit001"
            }
        );
        fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod focused_comment_tests;

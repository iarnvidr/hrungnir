//! Search continuations are one parser-owned request per acquisition. The
//! caller holds Browser::gate across the worker lifetime and cursor update.
use super::{Browser, Progress, WORKER};
use reddit_offline::{
    browsing::{
        search_partial_matches, search_url, validate_search_url, PageCapture, MAX_SEARCH_TARGET_BYTES,
    },
    reddit_html,
    response_capture::CapturedResponse,
    Thread,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::{Manager, Url};

const ORIGIN: &str = "https://www.reddit.com";
const TOKEN_TTL: Duration = Duration::from_secs(15 * 60);
const MAX_SESSIONS: usize = 64;
const MAX_FRAGMENTS: usize = 20;
const TIMEOUT: &str = "Reddit did not return this search page in time; retry the same cursor";
const EXPIRED: &str = "Search cursor expired; start the search again";

// Identify a search by its decoded options, not query order, slash spelling,
// omitted defaults, or community casing. The actual captured parent URL is
// kept separately to validate the service route as advertised by Reddit.
pub(super) fn canonical_scope(url: &Url) -> Result<String, String> {
    validate_search_url(url).map_err(|error| error.to_string())?;
    if url.scheme() != "https"
        || url.host_str() != Some("www.reddit.com")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err("Expected a public Reddit search scope".into());
    }
    let fields: BTreeMap<_, _> = url.query_pairs().collect();
    let field = |key| fields.get(key).map(|value| value.as_ref());
    let query = field("q").unwrap_or_default();
    if query != query.trim() {
        return Err("Search query did not match the requested text".into());
    }
    let community = url
        .path()
        .strip_prefix("/r/")
        .and_then(|path| path.split('/').next())
        .map(str::to_ascii_lowercase);
    search_url(
        query,
        community.as_deref(),
        field("sort").unwrap_or("relevance"),
        field("t").unwrap_or("all"),
    )
    .map_err(|error| error.to_string())
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct SearchRequest {
    parent: Url,
    target: Url,
}

impl SearchRequest {
    pub(super) fn from_marker(parent: &Url, route: &str) -> Option<Self> {
        if !route.starts_with('/') || route.len() > MAX_SEARCH_TARGET_BYTES - ORIGIN.len() {
            return None;
        }
        let raw = format!("{ORIGIN}{route}");
        let target = Url::parse(&raw).ok()?;
        (target.as_str().len() <= MAX_SEARCH_TARGET_BYTES
            && target.as_str() == raw
            && target.origin() == parent.origin()
            && target.fragment().is_none()
            && search_partial_matches(parent, &target))
        .then(|| Self {
            parent: parent.clone(),
            target,
        })
    }

    pub(super) fn route(&self) -> &str {
        // from_marker requires exactly this public origin and serialization.
        &self.target.as_str()[ORIGIN.len()..]
    }

    fn cursor(&self) -> String {
        self.target
            .query_pairs()
            .find_map(|(key, value)| (key == "cursor").then(|| value.into_owned()))
            .expect("validated search continuation has a cursor")
    }

    fn matches_target(&self, raw: &str) -> bool {
        raw.len() <= MAX_SEARCH_TARGET_BYTES && raw == self.target.as_str()
    }
}

#[derive(Debug, serde::Serialize)]
pub(crate) struct SearchPageState {
    pub(crate) cursor: Option<String>,
    pub(crate) exhausted: bool,
}

#[derive(Debug, serde::Serialize)]
pub(crate) struct SearchPageResponse {
    pub(crate) posts: Vec<Thread>,
    pub(crate) search_page: SearchPageState,
}

pub(crate) struct FirstSearchPage {
    pub(crate) ids: Vec<String>,
    primary_ids: Vec<String>,
    next: Option<SearchRequest>,
}

impl FirstSearchPage {
    fn new(ids: Vec<String>, next: Option<SearchRequest>) -> Self {
        Self {
            primary_ids: ids.clone(),
            ids,
            next,
        }
    }

    pub(crate) fn append_discovery(&mut self, discovery: Self) {
        // Only the primary search owns pagination, even if it has no marker.
        for id in discovery.ids {
            if !self.ids.contains(&id) {
                self.ids.push(id);
            }
        }
    }
}

type SeenId = [u8; 32];

fn seen_id(id: &str) -> SeenId {
    Sha256::digest(id.as_bytes()).into()
}

struct SearchCursor {
    scope: String,
    request: SearchRequest,
    seen: BTreeSet<SeenId>,
    consumed: BTreeSet<String>,
    expires: Instant,
}

#[derive(Default)]
pub(super) struct SearchPages(BTreeMap<String, SearchCursor>);

impl SearchPages {
    fn invalidate(&mut self, scope: &str) {
        self.0.retain(|_, entry| entry.scope != scope);
    }

    fn issue<'a>(
        &mut self,
        scope: &str,
        first: FirstSearchPage,
        delivered: impl IntoIterator<Item = &'a str>,
        now: Instant,
    ) -> Result<Option<SearchPageState>, String> {
        let Some(request) = first.next else {
            return Ok(None);
        };
        // Discovery imports, retention, or cache pressure can remove primary
        // rows before snapshot assembly. The next fragment would skip them.
        let delivered: BTreeSet<_> = delivered.into_iter().collect();
        if !first
            .primary_ids
            .iter()
            .all(|id| delivered.contains(id.as_str()))
        {
            return Ok(None);
        }
        if canonical_scope(&request.parent)? != scope {
            return Err("First search page did not match the requested scope".into());
        }
        let token = self.new_token()?;
        self.0
            .retain(|_, entry| entry.expires > now && entry.scope != scope);
        if self.0.len() >= MAX_SESSIONS {
            if let Some(oldest) = self
                .0
                .iter()
                .min_by_key(|(_, entry)| entry.expires)
                .map(|(key, _)| key.clone())
            {
                self.0.remove(&oldest);
            }
        }
        self.0.insert(
            token.clone(),
            SearchCursor {
                scope: scope.to_owned(),
                request,
                seen: delivered.into_iter().map(seen_id).collect(),
                consumed: BTreeSet::new(),
                expires: now + TOKEN_TTL,
            },
        );
        Ok(Some(SearchPageState {
            cursor: Some(token),
            exhausted: false,
        }))
    }

    fn new_token(&self) -> Result<String, String> {
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).map_err(|_| "Could not create search paging token")?;
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        if self.0.contains_key(&token) {
            return Err("Could not create a unique search paging token".into());
        }
        Ok(token)
    }

    fn lookup(&self, scope: &str, token: &str, now: Instant) -> Result<&SearchCursor, String> {
        if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("Invalid search paging token".into());
        }
        let entry = self
            .0
            .get(token)
            .filter(|entry| entry.expires > now)
            .ok_or(EXPIRED)?;
        if entry.scope != scope {
            return Err("Search cursor does not match this query and options".into());
        }
        Ok(entry)
    }

    fn advance(
        &mut self,
        scope: &str,
        token: &str,
        request: &SearchRequest,
        page: Result<PageCapture, String>,
        commit: impl FnOnce(&PageCapture) -> Result<(), String>,
        now: Instant,
    ) -> Result<SearchPageResponse, String> {
        let mut page = page?;
        let entry = self.lookup(scope, token, now)?;
        if &entry.request != request || page.url != request.parent.as_str() {
            return Err("Search response did not match the awaited page".into());
        }
        let next = page
            .more_url
            .take()
            .map(|route| {
                SearchRequest::from_marker(&request.parent, &route)
                    .ok_or_else(|| "Invalid next search continuation".to_owned())
            })
            .transpose()?;
        let mut consumed = entry.consumed.clone();
        consumed.insert(request.cursor());
        if next
            .as_ref()
            .is_some_and(|next| consumed.contains(&next.cursor()))
        {
            return Err("Search continuation repeated an earlier cursor".into());
        }
        let mut seen = entry.seen.clone();
        page.threads.retain(|thread| seen.insert(seen_id(&thread.id)));
        let replacement = if consumed.len() < MAX_FRAGMENTS {
            next.map(|request| {
                let replacement = self.new_token()?;
                Ok::<_, String>((
                    replacement,
                    SearchCursor {
                        scope: scope.to_owned(),
                        request,
                        seen,
                        consumed,
                        expires: now + TOKEN_TTL,
                    },
                ))
            })
            .transpose()?
        } else {
            None
        };
        // Nothing above touches the live token or the cache. Nothing fallible
        // follows the commit, so a failed attempt can retry its exact target.
        if !page.threads.is_empty() {
            commit(&page)?;
        }
        self.0.remove(token);
        let cursor = replacement.map(|(token, entry)| {
            self.0.insert(token.clone(), entry);
            token
        });
        Ok(SearchPageResponse {
            posts: page.threads,
            search_page: SearchPageState {
                exhausted: cursor.is_none(),
                cursor,
            },
        })
    }
}

pub(super) struct SearchCapture {
    request: SearchRequest,
    page: Option<PageCapture>,
}

impl SearchCapture {
    pub(super) fn new(request: SearchRequest) -> Self {
        Self { request, page: None }
    }
}

impl Progress {
    pub(super) fn commit_page_in_scope(
        &mut self,
        actual: &Url,
        route: Option<&str>,
        commit: impl FnOnce() -> Result<usize, String>,
    ) -> Result<usize, String> {
        // Navigation updates `url` for transport matching; it must not
        // redefine the initial search. `actual` is the parsed capture URL,
        // with Reddit's challenge fields already removed by the parser.
        let requested: Url = self.page_scope.parse().map_err(|_| "Invalid acquisition scope")?;
        if requested.path().contains("/comments/")
            && requested.query().is_some_and(reddit_offline::browsing::comment_sort_request)
        {
            let identity = |url: &Url| {
                let mut url = url.clone();
                url.set_query(None);
                reddit_offline::app_links::parse(url.as_str())
                    .filter(|link| link.kind == "post" && link.anchor.is_none())
                    .map(|link| (link.subreddit.to_ascii_lowercase(), link.id))
            };
            if identity(&requested).is_none() || identity(&requested) != identity(actual) {
                return Err("Reddit returned a different discussion".into());
            }
        }
        if !reddit_offline::browsing::search_path(requested.path()) {
            return commit();
        }
        let scope = canonical_scope(&requested)?;
        if canonical_scope(actual).as_deref() != Ok(scope.as_str()) {
            return Err("First search page did not match the requested scope".into());
        }
        let count = commit()?;
        self.search_first = route.and_then(|route| SearchRequest::from_marker(actual, route));
        Ok(count)
    }

    pub(super) fn search_fragment_navigation(&mut self, url: &Url) -> Option<bool> {
        let allowed = self.search_fragment.as_ref()?.request.matches_target(url.as_str());
        if !allowed {
            self.error = Some("Reddit navigated outside the requested search fragment".into());
        }
        Some(allowed)
    }

    fn awaits_search_fragment(&self, generation: u64) -> Option<&SearchCapture> {
        if !self.accepts_capture(generation) || self.error.is_some() {
            return None;
        }
        self.search_fragment.as_ref().filter(|capture| capture.page.is_none())
    }

    fn search_fragment_status(&self, generation: u64, now: Instant, deadline: Instant) -> Result<bool, String> {
        if !self.accepts_capture(generation) || self.search_fragment.is_none() {
            return Err("Search continuation attempt was superseded".into());
        }
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        if now >= deadline {
            return Err(TIMEOUT.into());
        }
        Ok(self.search_fragment.as_ref().is_some_and(|capture| capture.page.is_some()))
    }

    fn finish_search_fragment(&mut self, generation: u64, result: Result<(), String>) -> Result<PageCapture, String> {
        if self.generation != generation || !self.url.is_empty() {
            return Err("Search continuation worker was not retired".into());
        }
        let page = self.search_fragment.take().and_then(|capture| capture.page);
        result?;
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        page.ok_or_else(|| "No search fragment was captured".into())
    }
}

// Parse outside the lock and validate the same in-flight request again before
// staging. In particular a late parse from a timed-out attempt cannot complete
// a new acquisition, even when it retries the very same URL and token.
fn stage_fragment(progress: &Mutex<Progress>, response: CapturedResponse) -> bool {
    let generation = response.generation;
    let request = {
        let progress = progress.lock().unwrap_or_else(|e| e.into_inner());
        let Some(capture) = progress.awaits_search_fragment(generation) else { return false };
        if !capture.request.matches_target(&response.url) {
            return false;
        }
        capture.request.clone()
    };
    let parsed = reddit_html::parse_search_partial(response, request.parent.as_str())
        .map_err(|error| error.to_string());
    let mut progress = progress.lock().unwrap_or_else(|e| e.into_inner());
    if !progress.awaits_search_fragment(generation).is_some_and(|capture| capture.request == request) {
        return false;
    }
    match parsed {
        Ok(page) => progress.search_fragment.as_mut().expect("awaited search capture").page = Some(page),
        Err(error) if reddit_html::is_interim(&error) => return false,
        Err(error) => progress.error = Some(error),
    }
    true
}

impl Browser {
    pub(crate) fn invalidate_search_pages(&self, url: &str) -> Result<(), String> {
        let scope = canonical_scope(&url.parse().map_err(|_| "Invalid search URL")?)?;
        self.search_pages.lock().unwrap_or_else(|e| e.into_inner()).invalidate(&scope);
        Ok(())
    }

    pub(crate) async fn search(self: &Arc<Self>, url: String) -> Result<FirstSearchPage, String> {
        self.acquire(url, false).await?;
        let mut progress = self.progress.lock().unwrap_or_else(|e| e.into_inner());
        let ids = progress.ids.clone();
        Ok(FirstSearchPage::new(ids, progress.search_first.take()))
    }

    pub(crate) fn first_search_page_state(
        &self,
        url: &str,
        first: FirstSearchPage,
        posts: &[Thread],
    ) -> Option<SearchPageState> {
        let state = (|| {
            let scope = canonical_scope(&url.parse().map_err(|_| "Invalid search URL")?)?;
            self.search_pages.lock().unwrap_or_else(|e| e.into_inner()).issue(
                &scope,
                first,
                posts.iter().map(|post| post.id.as_str()),
                Instant::now(),
            )
        })();
        match state {
            Ok(page) => page,
            Err(error) => {
                self.record("search_paging", "failed", 0, Some(error));
                None
            }
        }
    }

    pub(super) fn receive_search_fragment(&self, response: CapturedResponse) {
        if stage_fragment(&self.progress, response) {
            self.ready.notify_one();
        }
    }

    pub(crate) async fn fetch_search_page(self: &Arc<Self>, url: String, token: String) -> Result<SearchPageResponse, String> {
        let scope = canonical_scope(&url.parse().map_err(|_| "Invalid search URL")?)?;
        let browser = self.clone();
        // The task owns the gate and retires the worker even if the invoke
        // response is no longer being awaited by the caller.
        tauri::async_runtime::spawn(async move {
            browser.continue_search(scope, token).await
        })
        .await
        .map_err(|error| error.to_string())?
    }

    async fn continue_search(
        self: &Arc<Self>,
        scope: String,
        token: String,
    ) -> Result<SearchPageResponse, String> {
        let _guard = self.gate.lock().await;
        let request = self.search_pages.lock().unwrap_or_else(|e| e.into_inner())
            .lookup(&scope, &token, Instant::now())?.request.clone();
        let started = Instant::now();
        self.record("search_paging", "running", 0, None);
        let page = self.acquire_search_fragment(request.clone()).await;
        let browser = self.clone();
        let result = tauri::async_runtime::spawn_blocking(move || {
            browser.search_pages.lock().unwrap_or_else(|e| e.into_inner()).advance(
                &scope, &token, &request, page,
                |page| {
                    let json = serde_json::to_string(page).map_err(|e| e.to_string())?;
                    browser.store.capture_search_fragment(&json).map_err(|e| e.to_string())
                },
                Instant::now(),
            )
        }).await.map_err(|e| e.to_string())?;
        self.record(
            "search_paging",
            if result.is_ok() { "complete" } else { "failed" },
            started.elapsed().as_millis() as u64,
            result.as_ref().err().cloned(),
        );
        result
    }

    async fn acquire_search_fragment(self: &Arc<Self>, request: SearchRequest) -> Result<PageCapture, String> {
        // If a previous teardown failed, do not replace its progress or
        // reopen the proxy while that worker is still registered.
        if self.app.get_webview_window(WORKER).is_some() {
            self.stop().await?;
        }
        let deadline = Instant::now() + Duration::from_secs(25);
        let browser = self.clone();
        let generation = match crate::on_main(self.app.clone(), move || {
            if Instant::now() >= deadline {
                return Err(TIMEOUT.into());
            }
            browser.start(request.target.to_string(), None, None, Some(request))
        }).await {
            Ok(generation) => generation,
            Err(error) => {
                let _ = self.stop().await;
                self.progress.lock().unwrap_or_else(|e| e.into_inner()).search_fragment = None;
                return Err(error);
            }
        };
        let result = loop {
            let status = self.progress.lock().unwrap_or_else(|e| e.into_inner())
                .search_fragment_status(generation, Instant::now(), deadline);
            match status {
                Ok(true) => break Ok(()),
                Ok(false) => (),
                Err(error) => break Err(error),
            }
            if tokio::time::timeout_at(tokio::time::Instant::from_std(deadline), self.ready.notified()).await.is_err() {
                break Err(TIMEOUT.into());
            }
        };
        let cleanup = self.stop().await;
        self.progress.lock().unwrap_or_else(|e| e.into_inner())
            .finish_search_fragment(generation, result.and(cleanup))
    }
}

#[cfg(test)]
mod tests;

//! Shared desktop operations. Every call uses the same disk-backed cache as the CLI.
pub use crate::SearchHit;
use crate::{focused_branches, Cache, Result, Thread};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::Serialize;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

pub const IMPORT_LIMIT: usize = 4 * 1024 * 1024;
pub const PAYLOAD_BUDGET: u64 = 512 * 1024 * 1024;

#[derive(Serialize)]
pub struct ListingPageState {
    pub cursor: Option<String>,
    pub exhausted: bool,
}

#[derive(Serialize)]
pub struct ListingPageResponse {
    pub posts: Vec<Thread>,
    pub listing_page: ListingPageState,
    pub media_hints: BTreeMap<String, crate::media::MediaHint>,
}

#[derive(Serialize)]
pub struct Snapshot {
    pub threads: Vec<Thread>,
    pub media_hints: BTreeMap<String, crate::media::MediaHint>,
    pub link_previews: BTreeMap<String, crate::link_preview::LinkPreview>,
    pub position: Option<(String, String)>,
    pub diagnostics: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub listing_page: Option<ListingPageState>,
}

/// A native-only preflight ticket. No serde or caller-supplied revision.
#[derive(Clone)]
pub struct FocusedCommentTarget {
    url: String,
    permalink: String,
    id: String,
    owner: String,
    revision: i64,
}

impl FocusedCommentTarget {
    pub fn url(&self) -> &str { &self.url }
    pub fn post_id(&self) -> &str { &self.id }
    pub fn comment_id(&self) -> &str { &self.owner }
}

/// A path owned by the native application, never supplied by web content.
#[derive(Clone)]
pub struct DesktopStore {
    path: PathBuf,
}

fn remaining(deadline: Instant) -> io::Result<Duration> {
    let time = deadline.saturating_duration_since(Instant::now());
    if time.is_zero() {
        return Err(io::Error::new(io::ErrorKind::TimedOut, "local API deadline"));
    }
    Ok(time)
}

fn bound_lock_wait(db: &Connection, deadline: Instant) -> Result<()> {
    // SQLite's busy timeout is per lock wait, not per request, and interrupt
    // doesn't wake its busy sleep. Keep waits short and refresh before each step.
    db.busy_timeout(remaining(deadline)?.min(Duration::from_millis(100)))?;
    Ok(())
}

fn with_query_deadline<T>(
    db: &Connection,
    deadline: Instant,
    query: impl FnOnce() -> Result<T>,
) -> Result<T> {
    remaining(deadline)?;
    let interrupt = db.get_interrupt_handle();
    std::thread::scope(|scope| {
        let (done, wait) = mpsc::channel::<()>();
        std::thread::Builder::new().spawn_scoped(scope, move || {
            let mut delay = deadline.saturating_duration_since(Instant::now());
            while let Err(RecvTimeoutError::Timeout) = wait.recv_timeout(delay) {
                interrupt.interrupt();
                // Interrupt is a no-op between SQLite calls. Retry in case a
                // call started just as the first interrupt was delivered.
                delay = Duration::from_millis(5);
            }
        })?;
        let result = query();
        drop(done); // Also disconnected on unwind, before the scope joins.
        let value = result?;
        remaining(deadline)?;
        Ok(value)
    })
}

impl DesktopStore {
    fn with_retained_cache<T>(
        &self,
        deadline: Instant,
        query: impl FnOnce(&Connection, i64, u32) -> Result<T>,
    ) -> Result<T> {
        remaining(deadline)?;
        let db = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        with_query_deadline(&db, deadline, || {
            bound_lock_wait(&db, deadline)?;
            // Deferred, read-only snapshot of both the settings and the rows.
            let snapshot = db.unchecked_transaction()?;
            bound_lock_wait(&snapshot, deadline)?;
            let hours = crate::read_post_cache_hours(&snapshot)?;
            let now = (crate::diagnostics::now_ms() / 1000) as i64;
            query(&snapshot, now, hours)
        })
    }

    /// Read saved library summaries without opening the writable cache path.
    /// `array_budget` is the maximum serialized size of the data array alone.
    pub fn library_list(
        &self,
        limit: usize,
        array_budget: usize,
        deadline: Instant,
    ) -> Result<Vec<serde_json::Value>> {
        let mut bytes = b"[]".len();
        if array_budget < bytes {
            return Err("library array exceeds byte budget".into());
        }
        self.with_retained_cache(deadline, |db, now, hours| {
            let expiry = crate::post_cache_expiry_predicate();
            bound_lock_wait(db, deadline)?;
            let mut stmt = db.prepare(&format!(
                "SELECT json_extract(threads.payload,'$.id'),
                        substr(json_extract(threads.payload,'$.subreddit'),1,128),
                        substr(json_extract(threads.payload,'$.title'),1,256),
                        substr(json_extract(threads.payload,'$.body'),1,2000),
                        json_extract(threads.payload,'$.captured_at'),
                        json_array_length(threads.payload,'$.comments'),
                        s.id,s.kind,s.collection,s.keep_forever,s.saved_at,
                        substr(json_extract(threads.payload,'$.permalink'),1,2048),
                        substr(json_extract(threads.payload,'$.link_url'),1,2048),
                        substr(json_extract(threads.payload,'$.thumbnail_url'),1,2048),
                        substr(json_extract(threads.payload,'$.flair'),1,256),
                        substr(json_extract(threads.payload,'$.source'),1,128),
                        substr(json_extract(threads.payload,'$.comments_status'),1,128),
                        threads.payload -> '$.comment_count',
                        (SELECT json_group_array(url) FROM (
                            SELECT substr(value,1,512) AS url
                            FROM json_each(threads.payload,'$.media_urls') LIMIT 8
                        ))
                 FROM saved_items s JOIN threads ON threads.id=s.id
                 WHERE ({expiry}) IS NOT TRUE ORDER BY s.saved_at DESC,s.id LIMIT ?3"
            ))?;
            let mut rows = stmt.query(params![now, hours, limit.min(500) as i64])?;
            let mut items = Vec::new();
            loop {
                bound_lock_wait(db, deadline)?;
                let Some(row) = rows.next()? else { break };
                let thread = Thread {
                    id: row.get(0)?, subreddit: row.get(1)?, title: row.get(2)?,
                    body: row.get(3)?, captured_at: row.get(4)?, comments: Vec::new(),
                    missing: Vec::new(), permalink: row.get(11)?, link_url: row.get(12)?,
                    thumbnail_url: row.get(13)?, flair: row.get(14)?, source: row.get(15)?,
                    comments_status: row.get(16)?, comment_count: row.get::<_, Option<String>>(17)?.and_then(|value| serde_json::from_str(&value).ok()),
                    media_urls: row.get::<_, Option<String>>(18)?.and_then(|value| serde_json::from_str(&value).ok()).unwrap_or_default(),
                };
                let item = serde_json::json!({
                    "id": row.get::<_, String>(6)?, "kind": row.get::<_, String>(7)?,
                    "collection": row.get::<_, String>(8)?, "keep_forever": row.get::<_, bool>(9)?,
                    "saved_at": row.get::<_, i64>(10)?, "cached_comments": row.get::<_, usize>(5)?,
                    "thread": thread,
                });
                let size = serde_json::to_vec(&item)?.len() + usize::from(!items.is_empty());
                if bytes.saturating_add(size) > array_budget {
                    break;
                }
                bytes += size;
                items.push(item);
            }
            Ok(items)
        })
    }

    pub fn search_read_only(
        &self,
        query: &str,
        limit: usize,
        array_budget: usize,
        deadline: Instant,
    ) -> Result<Vec<SearchHit>> {
        remaining(deadline)?;
        if query.chars().take(257).count() > 256 {
            return Ok(Vec::new());
        }
        let words: Vec<_> = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .collect();
        if words.is_empty() || words.len() > 12 {
            return Ok(Vec::new());
        }
        let expression = crate::search_query::fts_expression(query, &words);
        self.with_retained_cache(deadline, |db, now, hours| {
            let expiry = crate::post_cache_expiry_predicate();
            bound_lock_wait(db, deadline)?;
            let mut stmt = db.prepare(&format!(
                "SELECT cached_search.rowid,threads.id,cached_search.comment_id
                 FROM cached_search JOIN threads ON threads.id=cached_search.thread_id
                 JOIN saved_items s ON s.id=threads.id
                 WHERE cached_search MATCH ?3 AND ({expiry}) IS NOT TRUE
                   AND (cached_search.comment_id IS NULL
                        OR length(CAST(cached_search.comment_id AS BLOB)) <= 256)
                 ORDER BY bm25(cached_search) LIMIT ?4"
            ))?;
            let hit_limit = limit.min(100);
            // Bound work before per-thread deduplication; one thread can crowd out matches from others.
            let row_limit = 10000i64;
            let mut rows = stmt.query(params![now, hours, expression, row_limit])?;
            let mut hits = Vec::new();
            // Bound serialized search results, including the surrounding JSON envelope.
            let mut bytes = 2usize;
            let array_budget = array_budget.min(64 * 1024);
            let mut seen = std::collections::HashSet::new();
            let mut chosen = Vec::new();
            loop {
                bound_lock_wait(db, deadline)?;
                let Some(row) = rows.next()? else { break };
                let id: String = row.get(1)?;
                if !seen.insert(id.clone()) {
                    continue;
                }
                if chosen.len() >= hit_limit { break; }
                chosen.push((row.get::<_, i64>(0)?, id, row.get::<_, Option<String>>(2)?));
            }
            for (rowid, id, comment_id) in chosen {
                bound_lock_wait(db, deadline)?;
                let hit = db.query_row(
                    "SELECT substr(json_extract(t.payload,'$.title'),1,256),
                            substr(json_extract(t.payload,'$.subreddit'),1,128),
                            substr(snippet(cached_search,-1,'','',' … ',24),1,512),t.captured_at
                     FROM cached_search JOIN threads t ON t.id=cached_search.thread_id
                     WHERE cached_search MATCH ?1 AND cached_search.rowid=?2",
                    params![expression, rowid],
                    |row| Ok(SearchHit { id: id.clone(), title: row.get(0)?, subreddit: row.get(1)?,
                        snippet: row.get(2)?, comment_id: comment_id.clone(), captured_at: row.get(3)? }),
                )?;
                let size = serde_json::to_vec(&hit)?.len() + usize::from(!hits.is_empty());
                if bytes.saturating_add(size) > array_budget { break; }
                bytes += size;
                hits.push(hit);
            }
            Ok(hits)
        })
    }

    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn snapshot(&self) -> Result<Snapshot> {
        self.snapshot_for_ids(None)
    }

    pub fn read(&self, id: &str) -> Result<Option<Thread>> {
        let cache = Cache::open(&self.path)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs() as i64;
        cache.expire_post_cache(now)?;
        cache.read(id)
    }

    /// Observe the matching retained post and its article lifetime in one read-only
    /// snapshot. The inner `None` means protected/indefinite article retention.
    pub fn retained_article_policy(
        &self,
        id: &str,
        expected_source: &str,
        deadline: Instant,
    ) -> Result<Option<(i64, Option<u32>)>> {
        self.with_retained_cache(deadline, |db, now, hours| {
            let expiry = crate::post_cache_expiry_predicate();
            let unprotected = crate::organization::UNPROTECTED;
            bound_lock_wait(db, deadline)?;
            let policy = db
                .query_row(
                    &format!("SELECT CASE
                        WHEN NOT ({unprotected}) THEN NULL
                        WHEN article_group.id IS NOT NULL THEN article_group.post_cache_hours
                        ELSE ?2 END
                     FROM threads
                     LEFT JOIN group_members article_member
                       ON article_member.subreddit=json_extract(threads.payload,'$.subreddit') COLLATE NOCASE
                     LEFT JOIN subreddit_groups article_group ON article_group.id=article_member.group_id
                     WHERE threads.id=?3 AND ({expiry}) IS NOT TRUE
                       AND json_extract(threads.payload,'$.id')=?3
                       AND json_extract(threads.payload,'$.link_url')=?4"),
                    params![now, hours, id, expected_source],
                    |row| row.get::<_, Option<u32>>(0),
                )
                .optional()?;
            Ok(policy.map(|hours| (now, hours)))
        })
    }

    /// Preflight without pruning rows or refreshing retention. The native
    /// request must present the very same observation when committing its delta.
    pub fn focused_comment_target(
        &self, id: &str, comment: &str, deadline: Instant,
    ) -> Result<Option<FocusedCommentTarget>> {
        if focused_branches::short_id(id, "t3_").is_none()
            || focused_branches::short_id(comment, "t1_").is_none()
            || !self.path.exists()
        {
            return Ok(None);
        }
        self.with_retained_cache(deadline, |db, now, hours| {
            bound_lock_wait(db, deadline)?;
            let Some(thread) = Cache::read_from(db, id)?.filter(|thread| thread.id == id) else {
                return Ok(None);
            };
            let Some((_, revision)) = focused_branches::retained_owners(db, &thread, now, hours)?
                .into_iter().find(|(owner, _)| owner == comment) else { return Ok(None) };
            Ok(Some(FocusedCommentTarget {
                url: focused_branches::target(&thread, comment).ok_or("Missing focused address")?,
                permalink: thread.permalink.ok_or("Missing post permalink")?,
                id: id.into(),
                owner: comment.into(),
                revision,
            }))
        })
    }

    pub fn search(
        &self,
        query: &str,
        subreddit: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SearchHit>> {
        let cache = Cache::open(&self.path)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs() as i64;
        cache.expire_post_cache(now)?;
        cache.search(query, subreddit, limit)
    }

    pub fn post_cache_hours(&self) -> Result<u32> {
        Cache::open(&self.path)?.post_cache_hours()
    }

    pub fn set_post_cache_hours(&self, hours: u32) -> Result<()> {
        Cache::open(&self.path)?.set_post_cache_hours(hours)
    }

    pub fn summary(&self) -> Result<serde_json::Value> {
        Cache::open(&self.path)?.summary()
    }

    pub fn snapshot_for_ids(&self, ids: Option<&[String]>) -> Result<Snapshot> {
        let summary_only = ids.is_none();
        let cache = Cache::open(&self.path)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs() as i64;
        cache.expire_post_cache(now)?;
        let mut threads = Vec::new();
        let ids = match ids {
            Some(ids) => ids.to_vec(),
            None => cache.list()?,
        };
        for id in ids {
            if let Some(mut thread) = cache.read(&id)? {
                if summary_only {
                    // Browsing/startup must not serialize every protected
                    // discussion. Selected-post commands still return it fully.
                    thread.body = thread.body.chars().take(2000).collect();
                    thread.comments.clear();
                    thread.missing.clear();
                }
                threads.push(thread);
            }
        }
        self.make_snapshot(&cache.0, threads)
    }

    /// Read the selected payload and its owner IDs in one SQLite snapshot.
    /// Ordinary snapshots (including preview, listings and bundles) stay unchanged.
    pub fn selected_thread_snapshot(&self, id: &str) -> Result<(Snapshot, Vec<String>)> {
        let cache = Cache::open(&self.path)?;
        let now = (crate::diagnostics::now_ms() / 1000) as i64;
        cache.expire_post_cache(now)?;
        let db = cache.0.unchecked_transaction()?;
        let thread = Cache::read_from(&db, id)?;
        let owners = match thread.as_ref().filter(|thread| thread.id == id) {
            Some(thread) => focused_branches::retained_owners(
                &db, thread, now, crate::read_post_cache_hours(&db)?,
            )?.into_iter().map(|(owner, _)| owner).collect(),
            None => Vec::new(),
        };
        let snapshot = self.make_snapshot(&db, thread.into_iter().collect())?;
        Ok((snapshot, owners))
    }

    fn make_snapshot(&self, db: &Connection, threads: Vec<Thread>) -> Result<Snapshot> {
        let media_hints = threads
            .iter()
            .filter_map(|thread| crate::media::hint(thread).map(|hint| (thread.id.clone(), hint)))
            .collect();
        Ok(Snapshot {
            link_previews: crate::link_preview::entries(
                self.path.parent().unwrap_or(Path::new(".")),
                "",
                &threads,
            ),
            threads,
            media_hints,
            position: Cache::position_from(db)?,
            diagnostics: Cache::summary_from(db)?,
            listing_page: None,
        })
    }

    /// Bounded listing rows for continuation responses. The durable cache keeps
    /// complete bodies/comments; only the returned transport snapshot is reduced.
    pub fn listing_snapshot_for_ids(&self, ids: &[String]) -> Result<Snapshot> {
        let mut snapshot = self.snapshot_for_ids(Some(ids))?;
        for thread in &mut snapshot.threads {
            thread.body = thread.body.chars().take(2000).collect();
            thread.comments.clear();
            thread.missing.clear();
            thread.comments_status = Some("not_loaded".into());
        }
        Ok(snapshot)
    }

    pub fn import_fixture(&self) -> Result<Snapshot> {
        self.import_json(include_str!("../fixtures/thread.json"))
    }

    pub fn import_json(&self, json: &str) -> Result<Snapshot> {
        if json.len() > IMPORT_LIMIT {
            return Err("fixture exceeds 4 MiB import limit".into());
        }
        let thread: Thread = serde_json::from_str(json)?;
        Cache::open(&self.path)?.import(&thread, PAYLOAD_BUDGET)?;
        self.snapshot()
    }

    pub fn save_position(&self, id: &str, anchor: &str) -> Result<()> {
        Cache::open(&self.path)?.save_position(id, anchor)
    }

    pub fn prune(&self, before: i64) -> Result<Snapshot> {
        Cache::open(&self.path)?.prune(before)?;
        self.snapshot()
    }

    pub fn capture_page(&self, json: &str) -> Result<usize> {
        self.capture_page_inner(json, || {})
    }

    fn capture_page_inner(&self, json: &str, before_write: impl FnOnce()) -> Result<usize> {
        let page = Self::decode_capture(json)?;
        Ok(self.commit_capture(page, None, false, before_write)?.list()?.len())
    }

    /// Called by the native worker only after the active URL/generation gates.
    pub fn capture_native_page(&self, capture: crate::reddit_html::NativePage) -> Result<usize> {
        if serde_json::to_vec(capture.page())?.len() > 512 * 1024 {
            return Err("Page capture exceeds 512 KiB".into());
        }
        Ok(self.commit_capture(capture.page, capture.observation.as_ref(), false, || {})?.list()?.len())
    }

    /// Cache a bounded search continuation without moving the saved browser position.
    pub fn capture_search_fragment(&self, json: &str) -> Result<()> {
        let page = Self::decode_capture(json)?;
        self.commit_capture(page, None, true, || {}).map(|_| ())
    }

    fn decode_capture(json: &str) -> Result<crate::browsing::PageCapture> {
        if json.len() > 512 * 1024 {
            return Err("Page capture exceeds 512 KiB".into());
        }
        Ok(serde_json::from_str(json)?)
    }

    fn commit_capture(
        &self,
        mut page: crate::browsing::PageCapture,
        observation: Option<&focused_branches::Observation>,
        search_fragment: bool,
        before_write: impl FnOnce(),
    ) -> Result<Cache> {
        page.validate()?;
        let url = url::Url::parse(&page.url)?;
        if search_fragment && !crate::browsing::search_path(url.path()) {
            return Err("Expected a public search capture".into());
        }
        // On a validated public path, only the segment after /r/<subreddit>
        // identifies a post detail; the subreddit itself can be named comments.
        let listing = url.path().trim_matches('/').split('/').nth(2) != Some("comments");
        let mut cache = Cache::open(&self.path)?;
        if !page.threads.is_empty() {
            // Observe the clock and the old discussion only after taking
            // the write lock; a witness can expire during the lock wait.
            cache.import_batch_immediate(PAYLOAD_BUDGET, search_fragment, |tx| {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_secs() as i64;
                let mut carried = std::collections::HashSet::new();
                let threads = Self::prepare_capture_threads(
                    std::mem::take(&mut page.threads), now, listing, &mut carried,
                    |id| Cache::read_from(tx, id),
                )?;
                before_write();
                let policy = if listing {
                    focused_branches::Write::Listing { carried, now }
                } else if let Some(observation) = observation {
                    focused_branches::Write::Native(observation)
                } else {
                    focused_branches::Write::Clear
                };
                Ok((threads, policy))
            })?;
        }
        if !search_fragment {
            cache.save_browser(&page.url, page.scroll_y)?;
        }
        Ok(cache)
    }

    fn has_partial_comments(thread: &Thread) -> bool {
        matches!(
            thread.comments_status.as_deref(),
            Some("partial_proxy" | "partial_browser")
        )
    }

    fn prepare_capture_threads(
        captured: Vec<Thread>,
        now: i64,
        listing: bool,
        carried: &mut std::collections::HashSet<String>,
        mut read: impl FnMut(&str) -> Result<Option<Thread>>,
    ) -> Result<Vec<Thread>> {
        let mut threads = Vec::with_capacity(captured.len());
        for mut thread in captured {
            thread.captured_at = now;
            if let Some(previous) = read(&thread.id)? {
                // Listings and search results describe a post, not a freshly
                // acquired discussion. Keep its complete cached content and
                // media identity until a real detail response replaces them.
                // In particular, zero replies is a completed result too.
                if listing {
                    if (thread.comments_status.as_deref() == Some("not_loaded")
                        || (thread.comments_status.is_none() && thread.comments.is_empty()))
                        && crate::browsing::comments_ready(&previous)
                    {
                        if thread.permalink == previous.permalink
                            && thread.subreddit == previous.subreddit
                            && thread.source == previous.source
                        {
                            carried.insert(thread.id.clone());
                        }
                        thread.body = previous.body;
                        thread.comments = previous.comments;
                        thread.missing = previous.missing;
                        thread.comments_status = previous.comments_status;
                        thread.comment_count = thread.comment_count.or(previous.comment_count);
                        thread.link_url = previous.link_url;
                        thread.media_urls = previous.media_urls;
                    } else if thread.media_urls.is_empty() {
                        thread.media_urls = previous.media_urls;
                    }
                    if thread.comment_count.is_none() {
                        thread.comment_count = previous.comment_count;
                    }
                } else {
                    if Self::has_partial_comments(&thread) {
                        // Detail captures are bounded partial views. Keep known
                        // comments that this response did not include, while fresh
                        // representations win for IDs that appear in both.
                        let mut merged_ids = std::collections::HashSet::new();
                        let mut merged = Vec::with_capacity(
                            previous
                                .comments
                                .len()
                                .saturating_add(thread.comments.len()),
                        );
                        // Keep the fresh source order and representation, then
                        // append older known comments absent from this capture.
                        for comment in std::mem::take(&mut thread.comments) {
                            merged_ids.insert(comment.id.clone());
                            merged.push(comment);
                        }
                        for comment in previous.comments {
                            if merged_ids.insert(comment.id.clone()) {
                                merged.push(comment);
                            }
                        }
                        if merged.len() > 10_000 {
                            return Err("merged discussion exceeds 10000 cached comments".into());
                        }
                        thread.comments = merged;
                        // The fresh detail alone may not carry a parent's body.
                        // Resolve only source-backed fallbacks against the union.
                        thread.resolve_parent_fallbacks()?;

                        // A refreshed comment can resolve an ID previously recorded
                        // as missing; preserve other known missing identities.
                        let cached_ids: std::collections::HashSet<_> = thread
                            .comments
                            .iter()
                            .map(|comment| comment.id.as_str())
                            .collect();
                        let mut missing = std::collections::BTreeSet::new();
                        for id in previous.missing.into_iter().chain(thread.missing.drain(..)) {
                            if !cached_ids.contains(id.as_str()) {
                                missing.insert(id);
                            }
                        }
                        thread.missing = missing.into_iter().collect();
                        thread.comment_count = thread.comment_count.or(previous.comment_count);
                        if serde_json::to_vec(&thread)?.len() > IMPORT_LIMIT {
                            return Err(
                                "merged discussion exceeds 4 MiB per-thread import limit".into()
                            );
                        }
                    } else if thread.comment_count.is_none() {
                        thread.comment_count =
                            if thread.comments_status.as_deref() == Some("empty_confirmed") {
                                Some(0)
                            } else {
                                previous.comment_count
                            };
                    }
                }
            }
            threads.push(thread);
        }
        // Repeated rows are not a single summary update. Preserve existing
        // capture behavior but do not carry the observation through them.
        if listing && !carried.is_empty() {
            let mut seen = std::collections::HashSet::new();
            for thread in &threads {
                if !seen.insert(thread.id.as_str()) {
                    carried.remove(&thread.id);
                }
            }
        }
        Ok(threads)
    }

    /// Append unseen comments and refresh retention in one cache transaction.
    pub fn merge_comment_page(
        &self,
        id: &str,
        permalink: &str,
        requested_parent: &str,
        page: Vec<crate::Comment>,
    ) -> Result<(Thread, usize)> {
        let mut cache = Cache::open(&self.path)?;
        let now = (crate::diagnostics::now_ms() / 1000) as i64;
        cache.merge_comment_page(id, permalink, requested_parent, page, now, PAYLOAD_BUDGET)
    }

    pub fn merge_native_comment_page(
        &self,
        target: FocusedCommentTarget,
        page: Vec<crate::Comment>,
    ) -> Result<(Thread, usize)> {
        let mut cache = Cache::open(&self.path)?;
        cache.merge_comment_page_checked(
            &target.id,
            &target.permalink,
            &target.owner,
            page,
            PAYLOAD_BUDGET,
            crate::CommentPageMerge::Native {
                revision: target.revision,
            },
        )
    }

    pub fn browser_position(&self) -> Result<Option<(String, f64)>> {
        Cache::open(&self.path)?.browser_position()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db() -> PathBuf {
        std::env::temp_dir().join(format!("hrungnir-desktop-{}.sqlite", std::process::id()))
    }

    struct ReadOnlyTestDir(PathBuf);

    impl ReadOnlyTestDir {
        fn new() -> Self {
            let mut nonce = [0; 8];
            getrandom::fill(&mut nonce).unwrap();
            let dir = std::env::temp_dir()
                .join(format!("hrungnir-read-only-{:016x}", u64::from_ne_bytes(nonce)));
            std::fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for ReadOnlyTestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn read_only_queries_observe_retention_without_pruning() {
        let dir = ReadOnlyTestDir::new();
        let store = DesktopStore::new(dir.0.join("cache.sqlite"));
        let mut cache = Cache::open(store.path()).unwrap();
        cache.set_post_cache_hours(2).unwrap();
        for (id, name, hours) in [("forever", "Forever", None), ("override", "Override", Some(100)), ("short", "Short", Some(1))] {
            cache.put_group(&crate::organization::SubredditGroup {
                id: id.into(), name: name.into(), subreddits: vec![name.into()],
                post_cache_hours: hours, watched_media_hours: None,
            }).unwrap();
        }
        let now = (crate::diagnostics::now_ms() / 1000) as i64;
        let cases = [
            ("old_post", "Default", Some("proxy"), 3 * 60, false, true),
            ("recent", "Default", Some("browser"), 0, false, true),
            ("expired_link", "Default", Some("linked"), 3 * 60, false, false),
            ("kept", "Default", Some("linked"), 72 * 60, true, true),
            ("forever", "Forever", Some("browser"), 72 * 60, false, true),
            ("override", "Override", Some("proxy"), 72 * 60, false, true),
            ("short", "Short", Some("linked_bookmark"), 90, false, false),
            ("fixture", "Default", None, 72 * 60, false, true),
        ];
        let mut expected = Vec::new();
        for (suffix, subreddit, source, age_minutes, keep, retained) in cases {
            let id = format!("t3_{suffix}");
            let thread: Thread = serde_json::from_value(serde_json::json!({
                "id": id, "subreddit": subreddit, "source": source,
                "title": "retentionneedle", "body": "", "captured_at": now - age_minutes * 60,
                "comments": [], "missing": [],
            })).unwrap();
            cache.import(&thread, PAYLOAD_BUDGET).unwrap();
            cache.save_item(&id, "post", "Test", keep).unwrap();
            if retained {
                expected.push(id);
            }
        }
        expected.sort_unstable();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut listed: Vec<_> = store.library_list(100, 64 * 1024, deadline).unwrap()
            .into_iter().map(|item| item["id"].as_str().unwrap().to_owned()).collect();
        let mut found: Vec<_> = store.search_read_only("retentionneedle", 100, 64 * 1024, deadline).unwrap()
            .into_iter().map(|hit| hit.id).collect();
        listed.sort_unstable();
        found.sort_unstable();
        assert_eq!(listed, expected);
        assert_eq!(found, expected);
        assert_eq!(cache.saved_items().unwrap().len(), cases.len());
        assert_eq!(cache.list().unwrap().len(), cases.len());
        assert_eq!(cache.expire_post_cache(now).unwrap(), 2);
        let mut actually_retained = cache.list().unwrap();
        actually_retained.sort_unstable();
        assert_eq!(actually_retained, expected);
    }

    #[test]
    fn library_list_projects_summary_without_deserializing_comments() {
        let dir = ReadOnlyTestDir::new();
        let store = DesktopStore::new(dir.0.join("cache.sqlite"));
        let mut cache = Cache::open(store.path()).unwrap();
        let thread: Thread = serde_json::from_value(serde_json::json!({
            "id": "t3_large_library", "subreddit": "test", "title": "summaryneedle",
            "body": "body", "captured_at": crate::diagnostics::now_ms() / 1000,
            "comments": [], "missing": [],
        })).unwrap();
        cache.import(&thread, PAYLOAD_BUDGET).unwrap();
        cache.save_item(&thread.id, "post", "Test", false).unwrap();
        let db = Connection::open(store.path()).unwrap();
        let mut oversized = serde_json::to_value(&thread).unwrap();
        oversized["body"] = serde_json::Value::String("x".repeat(100_000));
        db.execute(
            "UPDATE threads SET payload=?1 WHERE id=?2",
            params![serde_json::to_string(&oversized).unwrap(), thread.id],
        ).unwrap();
        let listed = store.library_list(10, 64 * 1024, Instant::now() + Duration::from_secs(5)).unwrap();
        assert_eq!(listed[0]["thread"]["title"], "summaryneedle");
        assert_eq!(listed[0]["cached_comments"], 0);
        oversized["comment_count"] = serde_json::json!(u64::MAX);
        oversized["media_urls"] = serde_json::json!(vec!["u".repeat(600); 9]);
        db.execute(
            "UPDATE threads SET payload=?1 WHERE id=?2",
            params![serde_json::to_string(&oversized).unwrap(), thread.id],
        ).unwrap();
        let listed = store.library_list(10, 64 * 1024, Instant::now() + Duration::from_secs(5)).unwrap();
        assert_eq!(listed[0]["thread"]["comment_count"], serde_json::json!(u64::MAX));
        let urls = listed[0]["thread"]["media_urls"].as_array().unwrap();
        assert_eq!(urls.len(), 8);
        assert!(urls.iter().all(|url| url.as_str().unwrap().len() <= 512));
    }

    #[test]
    fn search_snippet_contains_match_late_in_comment() {
        let dir = ReadOnlyTestDir::new();
        let store = DesktopStore::new(dir.0.join("cache.sqlite"));
        let mut cache = Cache::open(store.path()).unwrap();
        let thread: Thread = serde_json::from_value(serde_json::json!({
            "id": "t3_late_match", "subreddit": "test", "title": "",
            "body": "", "captured_at": crate::diagnostics::now_ms() / 1000,
            "comments": [], "missing": [],
        })).unwrap();
        cache.import(&thread, PAYLOAD_BUDGET).unwrap();
        cache.save_item(&thread.id, "post", "Test", false).unwrap();
        let db = Connection::open(store.path()).unwrap();
        db.execute(
            "INSERT INTO cached_search(thread_id,comment_id,title,subreddit,body) VALUES(?1,?2,?3,?4,?5)",
            params![thread.id, "comment", "", "", format!("{}needle", "ordinary text ".repeat(200))],
        ).unwrap();
        let hits = store.search_read_only(
            "needle", 10, 64 * 1024, Instant::now() + Duration::from_secs(5),
        ).unwrap();
        assert_eq!(hits.len(), 1);
        assert!(hits[0].snippet.contains("needle"), "{}", hits[0].snippet);
    }

    #[test]
    fn search_skips_oversized_comment_ids() {
        let dir = ReadOnlyTestDir::new();
        let store = DesktopStore::new(dir.0.join("cache.sqlite"));
        let mut cache = Cache::open(store.path()).unwrap();
        let thread: Thread = serde_json::from_value(serde_json::json!({
            "id": "t3_oversized_comment", "subreddit": "test", "title": "oversizedneedle",
            "body": "", "captured_at": crate::diagnostics::now_ms() / 1000,
            "comments": [], "missing": [],
        })).unwrap();
        cache.import(&thread, PAYLOAD_BUDGET).unwrap();
        cache.save_item(&thread.id, "post", "Test", false).unwrap();
        let db = Connection::open(store.path()).unwrap();
        db.execute(
            "INSERT INTO cached_search(thread_id,comment_id,title,subreddit,body) VALUES(?1,?2,?3,?4,?5)",
            params![thread.id, "c".repeat(257), "", "", "oversizedneedle"],
        ).unwrap();
        let hits = store.search_read_only(
            "oversizedneedle", 10, 64 * 1024, Instant::now() + Duration::from_secs(5),
        ).unwrap();
        assert!(hits.iter().all(|hit| {
            hit.comment_id.as_deref() != Some(&"c".repeat(257))
        }));
    }

    #[test]
    fn sqlite_lock_wait_respects_request_deadline() {
        let dir = ReadOnlyTestDir::new();
        let store = DesktopStore::new(dir.0.join("cache.sqlite"));
        drop(Cache::open(store.path()).unwrap());
        let writer = Connection::open(store.path()).unwrap();
        writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let start = Instant::now();
        let deadline = start + Duration::from_millis(75);
        assert!(store.library_list(100, 64 * 1024, deadline).is_err());
        assert!(start.elapsed() < Duration::from_secs(2));
        writer.execute_batch("ROLLBACK").unwrap();
        assert!(store.search_read_only("needle", 10, 64 * 1024, start).is_err());
        assert!(store.library_list(10, 64 * 1024, Instant::now() + Duration::from_secs(5)).unwrap().is_empty());
    }

    #[test]
    fn deadline_interrupts_running_sqlite_work() {
        let db = Connection::open_in_memory().unwrap();
        let start = Instant::now();
        let error = with_query_deadline(&db, start + Duration::from_millis(250), || {
            let sum: i64 = db.query_row(
                "WITH RECURSIVE n(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM n WHERE i<1000000000)
                 SELECT sum(i) FROM n",
                [], |row| row.get(0),
            )?;
            Ok(sum)
        }).unwrap_err();
        let sqlite = error.downcast_ref::<rusqlite::Error>().unwrap();
        assert_eq!(sqlite.sqlite_error_code(), Some(rusqlite::ErrorCode::OperationInterrupted));
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn search_fragment_refresh_keeps_the_cached_discussion_and_positions() {
        check_search_fragment_refresh(
            "rust",
            "https://www.reddit.com/search/?q=rust",
            "/svc/shreddit/search/",
        );
        check_search_fragment_refresh(
            "comments",
            "https://www.reddit.com/r/comments/search/?q=rust&restrict_sr=on",
            "/svc/shreddit/r/comments/search/",
        );
    }

    fn check_search_fragment_refresh(subreddit: &str, parent: &str, continuation_path: &str) {
        let dir = ReadOnlyTestDir::new();
        let store = DesktopStore::new(dir.0.join("cache.sqlite"));
        let mut cache = Cache::open(store.path()).unwrap();
        let permalink_path = format!("/r/{subreddit}/comments/first/story/");
        let permalink = format!("https://www.reddit.com{permalink_path}");
        let original: Thread = serde_json::from_value(serde_json::json!({
            "id": "t3_first", "subreddit": subreddit, "title": "Cached title",
            "body": "Original body", "captured_at": 0,
            "comments": [{"id": "t1_reply", "parent_id": "t3_first", "body": "Keep this reply"}],
            "missing": ["t1_gap"], "comment_count": 12, "source": "proxy",
            "permalink": permalink, "link_url": "https://example.com/article",
            "media_urls": ["https://v.redd.it/example/DASH_720.mp4"],
        }))
        .unwrap();
        cache.import(&original, PAYLOAD_BUDGET).unwrap();
        cache.save_position(&original.id, "t1_reply").unwrap();
        cache.save_browser(&permalink, 370.0).unwrap();

        let page = crate::reddit_html::parse_search_partial(
            crate::response_capture::CapturedResponse {
                generation: 1,
                url: format!(
                    "https://www.reddit.com{continuation_path}?q=rust&sort=relevance&t=all&cursor=next"
                ),
                encoding: "identity".into(),
                bytes: format!(
                    r#"<div data-testid="search-sdui-post"><a data-testid="post-title-text" href="{permalink_path}">Refreshed title</a></div>"#
                )
                .into_bytes(),
            },
            parent,
        )
        .unwrap();
        assert_eq!(page.threads[0].comments_status.as_deref(), Some("not_loaded"));
        store
            .capture_search_fragment(&serde_json::to_string(&page).unwrap())
            .unwrap();

        let refreshed = cache.read(&original.id).unwrap().unwrap();
        assert_eq!(refreshed.title, "Refreshed title");
        assert_eq!(refreshed.body, original.body);
        assert_eq!(refreshed.comments, original.comments);
        assert_eq!(refreshed.missing, original.missing);
        assert_eq!(refreshed.comments_status, original.comments_status);
        assert_eq!(refreshed.comment_count, original.comment_count);
        assert_eq!(refreshed.link_url, original.link_url);
        assert_eq!(refreshed.media_urls, original.media_urls);
        assert_eq!(
            cache.position().unwrap(),
            Some((original.id, "t1_reply".into()))
        );
        assert_eq!(
            cache.browser_position().unwrap(),
            Some((permalink, 370.0))
        );
    }

    #[test]
    fn continuation_budget_keeps_the_saved_anchor_and_rolls_back_if_it_cannot_fit() {
        let dir = ReadOnlyTestDir::new();
        let mut cache = Cache::open(dir.0.join("cache.sqlite")).unwrap();
        let thread = |id, captured_at, body: &str| -> Thread {
            serde_json::from_value(serde_json::json!({
                "id": id, "subreddit": "rust", "title": "Result", "body": body,
                "captured_at": captured_at, "comments": [], "missing": [],
            }))
            .unwrap()
        };
        let positioned = thread("t3_anchor", 1, "Keep this post");
        let older = thread("t3_older", 2, "Evict me");
        let new = thread("t3_newer", 3, "New search row");
        let bytes = |row: &Thread| serde_json::to_vec(row).unwrap().len() as u64;
        let budget = bytes(&positioned) + bytes(&new);
        cache.import_batch(&[positioned, older], budget).unwrap();
        cache.save_position("t3_anchor", "t3_anchor").unwrap();

        assert!(cache.read("t3_older").unwrap().is_some());
        cache
            .import_batch_immediate(budget, true, |_| Ok((vec![new], focused_branches::Write::Clear)))
            .unwrap();
        assert!(cache.read("t3_older").unwrap().is_none());
        let first = thread("t3_page1", 4, "First row");
        let second = thread("t3_page2", 4, "Second row");
        assert!(bytes(&first) + bytes(&second) <= budget);
        let error = cache
            .import_batch_immediate(budget, true, |_| Ok((vec![first, second], focused_branches::Write::Clear)))
            .unwrap_err();
        assert!(error
            .to_string()
            .contains("Insufficient unprotected content cache space"));
        assert_eq!(cache.list().unwrap(), ["t3_newer", "t3_anchor"]);
        assert_eq!(
            cache.position().unwrap(),
            Some(("t3_anchor".into(), "t3_anchor".into()))
        );
    }

    #[test]
    fn continuation_can_fit_after_a_later_row_shrinks() {
        let dir = ReadOnlyTestDir::new();
        let mut cache = Cache::open(dir.0.join("cache.sqlite")).unwrap();
        let thread = |id: &str, body: &str| -> Thread {
            serde_json::from_value(serde_json::json!({
                "id": id, "subreddit": "rust", "title": "Result", "body": body,
                "captured_at": 1, "comments": [], "missing": [],
            }))
            .unwrap()
        };
        let old = thread("t3_anchor", &"a".repeat(128));
        let refreshed = thread("t3_anchor", "Shorter body");
        let new = thread("t3_new", "New search row");
        let bytes = |row: &Thread| serde_json::to_vec(row).unwrap().len() as u64;
        let budget = bytes(&refreshed) + bytes(&new);
        assert!(bytes(&old) <= budget && bytes(&old) + bytes(&new) > budget);
        cache.import(&old, budget).unwrap();
        cache.save_position("t3_anchor", "t3_anchor").unwrap();

        // The intermediate batch does not fit, and neither row may be evicted.
        cache
            .import_batch_immediate(budget, true, |_| Ok((vec![new, refreshed], focused_branches::Write::Clear)))
            .unwrap();
        assert_eq!(cache.list().unwrap(), ["t3_anchor", "t3_new"]);
        assert_eq!(cache.read("t3_anchor").unwrap().unwrap().body, "Shorter body");
        assert_eq!(
            cache.position().unwrap(),
            Some(("t3_anchor".into(), "t3_anchor".into()))
        );
    }

    #[test]
    fn listing_capture_commits_after_evicting_a_carried_witness() {
        let dir = ReadOnlyTestDir::new();
        let path = dir.0.join("cache.sqlite");
        let mut cache = Cache::open(&path).unwrap();
        let parse = |url: &str, html: &str| {
            crate::reddit_html::parse_native(crate::response_capture::CapturedResponse {
                generation: 1,
                url: url.into(),
                encoding: "identity".into(),
                bytes: html.as_bytes().to_vec(),
            })
            .unwrap()
        };
        let post = |id: &str, title: &str| {
            format!(
                r#"<shreddit-post id="t3_{id}" post-title="{title}" permalink="/r/rust/comments/{id}/story/"></shreddit-post>"#
            )
        };
        let owner = r#"<shreddit-comment thingid="t1_owner" postid="t3_a" permalink="/r/rust/comments/a/comment/owner/"><p slot="comment">Kept reply</p></shreddit-comment>"#;
        let detail = parse(
            "https://www.reddit.com/r/rust/comments/a/story/",
            &format!("{}{owner}", post("a", "Original title")),
        );
        let observation = detail.observation.unwrap();
        let mut original = detail.page.threads.into_iter().next().unwrap();
        original.captured_at = 1;
        let bytes = |thread: &Thread| serde_json::to_vec(thread).unwrap().len() as u64;
        let old_bytes = bytes(&original);
        cache
            .import_batch_immediate(old_bytes, false, |_| {
                Ok((vec![original], focused_branches::Write::Native(&observation)))
            })
            .unwrap();
        let now = 2;
        let prior = cache.read("t3_a").unwrap().unwrap();
        let retained = focused_branches::retained_owners(
            &cache.0,
            &prior,
            now,
            cache.post_cache_hours().unwrap(),
        )
        .unwrap();
        assert_eq!(retained.len(), 1);
        assert_eq!(retained[0].0, "t1_owner");
        cache.save_position("t3_a", "t1_owner").unwrap();

        let listing = parse(
            "https://www.reddit.com/r/rust/hot/",
            &format!("{}{}", post("b", "New post"), post("a", "Updated")),
        );
        // Use the ordinary capture transaction with a small, real payload budget:
        // inserting b evicts old a, but b and the shorter prepared a both fit.
        let budget = old_bytes + bytes(&listing.page.threads[0]) - 1;
        cache
            .import_batch_immediate(budget, false, |tx| {
                let mut carried = std::collections::HashSet::new();
                let threads = DesktopStore::prepare_capture_threads(
                    listing.page.threads,
                    now,
                    true,
                    &mut carried,
                    |id| Cache::read_from(tx, id),
                )?;
                assert_eq!(threads[0].id, "t3_b");
                assert_eq!(threads[1].id, "t3_a");
                assert!(carried.contains("t3_a"));
                assert!(old_bytes + bytes(&threads[0]) > budget);
                assert!(bytes(&threads[0]) + bytes(&threads[1]) <= budget);
                Ok((threads, focused_branches::Write::Listing { carried, now }))
            })
            .unwrap();

        drop(cache);
        let cache = Cache::open(&path).unwrap();
        assert_eq!(cache.list().unwrap(), ["t3_a", "t3_b"]);
        let refreshed = cache.read("t3_a").unwrap().unwrap();
        assert_eq!(refreshed.title, "Updated");
        assert_eq!(refreshed.comments, prior.comments);
        // The carried comment remains, but eviction cascaded the saved position
        // and must not restore either the witness revision or its owner.
        assert_eq!(cache.position().unwrap(), None);
        let counts: (i64, i64) = cache
            .0
            .query_row(
                "SELECT (SELECT count(*) FROM native_focused_observations),
                        (SELECT count(*) FROM native_focused_owners)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(counts, (0, 0));
    }

    #[test]
    fn listing_refresh_blocks_comment_merge_between_read_and_write() {
        let dir = ReadOnlyTestDir::new();
        let store = DesktopStore::new(dir.0.join("cache.sqlite"));
        let mut merger = Cache::open(store.path()).unwrap();
        // In WAL mode a read-only transaction would not block the merge.
        let journal_mode: String = merger
            .0
            .query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))
            .unwrap();
        assert_eq!(journal_mode, "wal");
        merger.0.busy_timeout(Duration::ZERO).unwrap();

        let now = (crate::diagnostics::now_ms() / 1000) as i64;
        let permalink = "https://www.reddit.com/r/offline_lab/comments/fixture/title/";
        let mut original: Thread =
            serde_json::from_str(include_str!("../fixtures/thread.json")).unwrap();
        original.captured_at = now;
        original.permalink = Some(permalink.into());
        original.source = Some("proxy".into());
        original.comments_status = Some("partial_proxy".into());
        original.comments.truncate(1);
        merger.import(&original, PAYLOAD_BUDGET).unwrap();

        let mut listing = serde_json::to_value(&original).unwrap();
        listing["title"] = serde_json::json!("Refreshed title");
        listing["comments"] = serde_json::json!([]);
        listing["missing"] = serde_json::json!([]);
        listing["comments_status"] = serde_json::json!("not_loaded");
        let page = serde_json::json!({
            "url": "https://www.reddit.com/r/offline_lab/hot/",
            "scroll_y": 0.0,
            "threads": [listing],
        })
        .to_string();
        let mut merge = || {
            merger.merge_comment_page(
                &original.id,
                permalink,
                "t1_parent",
                vec![crate::Comment {
                    id: "t1_reply".into(),
                    parent_id: "t1_parent".into(),
                    body: "concurrentreplyneedle".into(),
                    ..Default::default()
                }],
                now,
                PAYLOAD_BUDGET,
            )
        };

        let mut attempted = false;
        store
            .capture_page_inner(&page, || {
                attempted = true;
                let error = merge().unwrap_err();
                let sqlite = error.downcast_ref::<rusqlite::Error>().unwrap();
                assert_eq!(
                    sqlite.sqlite_error_code(),
                    Some(rusqlite::ErrorCode::DatabaseBusy)
                );
            })
            .unwrap();
        assert!(attempted);

        // The merge can commit after the listing writes. The next listing must
        // then see that committed reply in its preservation read.
        let (merged, added) = merge().unwrap();
        assert_eq!(added, 1);
        assert_eq!(merged.title, "Refreshed title");
        store.capture_page(&page).unwrap();
        let cached = merger.read(&original.id).unwrap().unwrap();
        assert_eq!(cached.comments, merged.comments);
        let hits = merger.search("concurrentreplyneedle", None, 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, original.id);
        assert_eq!(hits[0].comment_id.as_deref(), Some("t1_reply"));
    }

    #[test]
    fn partial_detail_refresh_blocks_comment_merge_between_read_and_write() {
        let dir = ReadOnlyTestDir::new();
        let store = DesktopStore::new(dir.0.join("cache.sqlite"));
        let mut merger = Cache::open(store.path()).unwrap();
        // In WAL mode a read-only transaction would not block the merge.
        let journal_mode: String = merger
            .0
            .query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))
            .unwrap();
        assert_eq!(journal_mode, "wal");
        merger.0.busy_timeout(Duration::ZERO).unwrap();

        let now = (crate::diagnostics::now_ms() / 1000) as i64;
        let permalink = "https://www.reddit.com/r/offline_lab/comments/fixture/title/";
        let mut original: Thread =
            serde_json::from_str(include_str!("../fixtures/thread.json")).unwrap();
        original.captured_at = now;
        original.permalink = Some(permalink.into());
        original.source = Some("proxy".into());
        original.comments_status = Some("partial_proxy".into());
        original.comments.truncate(1);
        merger.import(&original, PAYLOAD_BUDGET).unwrap();

        let mut detail = serde_json::to_value(&original).unwrap();
        detail["comments"][0]["body"] = serde_json::json!("Refreshed parent");
        let mut page = serde_json::json!({
            "url": permalink,
            "scroll_y": 0.0,
            "threads": [detail],
        });
        let mut merge = || {
            merger.merge_comment_page(
                &original.id,
                permalink,
                "t1_parent",
                vec![crate::Comment {
                    id: "t1_reply".into(),
                    parent_id: "t1_parent".into(),
                    body: "concurrentreplyneedle".into(),
                    ..Default::default()
                }],
                now,
                PAYLOAD_BUDGET,
            )
        };

        let mut attempted = false;
        store
            .capture_page_inner(&page.to_string(), || {
                attempted = true;
                let error = merge().unwrap_err();
                let sqlite = error.downcast_ref::<rusqlite::Error>().unwrap();
                assert_eq!(
                    sqlite.sqlite_error_code(),
                    Some(rusqlite::ErrorCode::DatabaseBusy)
                );
            })
            .unwrap();
        assert!(attempted);

        let (merged, added) = merge().unwrap();
        assert_eq!(added, 1);
        assert_eq!(merged.comments[0].body, "Refreshed parent");

        // The next partial capture still omits the committed reply, but its
        // newer representation of the parent should win.
        page["threads"][0]["comments"][0]["body"] = serde_json::json!("Newest parent");
        store.capture_page(&page.to_string()).unwrap();
        let cached = merger.read(&original.id).unwrap().unwrap();
        assert_eq!(cached.comments.len(), 2);
        assert_eq!(cached.comments[0].body, "Newest parent");
        assert_eq!(cached.comments[1], merged.comments[1]);
        let hits = merger.search("concurrentreplyneedle", None, 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, original.id);
        assert_eq!(hits[0].comment_id.as_deref(), Some("t1_reply"));
    }

    #[test]
    fn listing_refresh_updates_total_without_replacing_cached_discussion() {
        let path = temp_db();
        let _ = std::fs::remove_file(&path);
        let store = DesktopStore::new(path.clone());
        let mut original: Thread =
            serde_json::from_str(include_str!("../fixtures/thread.json")).unwrap();
        original.comments_status = Some("partial_proxy".into());
        original.comment_count = Some(40);
        original.body = "cached full body ".repeat(500);
        original.media_urls = vec!["https://v.redd.it/clip123/HLSPlaylist.m3u8".into()];
        original.source = Some("proxy".into());
        original.permalink =
            Some("https://www.reddit.com/r/offline_lab/comments/fixture/fixture/".into());
        Cache::open(&path)
            .unwrap()
            .import(&original, PAYLOAD_BUDGET)
            .unwrap();

        let mut listing: Thread =
            serde_json::from_value(serde_json::to_value(&original).unwrap()).unwrap();
        listing.title = "Refreshed title".into();
        listing.body.clear();
        listing.comments.clear();
        listing.missing.clear();
        listing.comments_status = Some("not_loaded".into());
        listing.comment_count = Some(44);
        let page = crate::browsing::PageCapture {
            url: "https://www.reddit.com/r/offline_lab/hot/".into(),
            scroll_y: 0.0,
            threads: vec![listing],
            layout: None,
            layout_preference: None,
            more_url: None,
        };
        store
            .capture_page(&serde_json::to_string(&page).unwrap())
            .unwrap();
        let refreshed = store.read(&original.id).unwrap().unwrap();
        assert_eq!(refreshed.title, "Refreshed title");
        assert_eq!(refreshed.body, original.body);
        assert_eq!(refreshed.comments, original.comments);
        assert_eq!(refreshed.comment_count, Some(44));

        let mut listing: Thread =
            serde_json::from_value(serde_json::to_value(&original).unwrap()).unwrap();
        listing.comments.clear();
        listing.body.clear();
        listing.comments_status = Some("not_loaded".into());
        listing.comment_count = None;
        let page = crate::browsing::PageCapture {
            threads: vec![listing],
            ..page
        };
        store
            .capture_page(&serde_json::to_string(&page).unwrap())
            .unwrap();
        let stored = store.read(&original.id).unwrap().unwrap();
        assert_eq!(stored.comment_count, Some(44));
        assert_eq!(stored.body, original.body);
        assert_eq!(stored.comments, original.comments);
        let summary = store
            .listing_snapshot_for_ids(std::slice::from_ref(&original.id))
            .unwrap();
        let hint = summary.media_hints.get(&original.id).unwrap();
        assert_eq!(hint.kind, "video");
        assert_eq!(hint.count, 1);
        let row = summary.threads.into_iter().next().unwrap();
        assert!(row.body.chars().count() <= 2000);
        assert!(row.comments.is_empty());
        assert!(row.missing.is_empty());
        assert_eq!(row.comments_status.as_deref(), Some("not_loaded"));
        assert_eq!(row.comment_count, Some(44));
        drop(store);
        let _ = std::fs::remove_file(path);
    }
}

//! Local structured content, independent media downloads and acquisition proxy.
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    error::Error,
    path::Path,
};
pub type Result<T> = std::result::Result<T, Box<dyn Error>>;
pub mod app_links;
pub mod browsing;
pub mod search_query;
pub mod web_search;
pub mod ca;
pub mod comment_pages;
pub mod cli;
pub mod desktop;
pub mod diagnostics;
mod focused_branches;
pub mod library;
pub mod library_bundle;
pub mod linked_content;
pub mod link_preview;
pub mod media;
pub mod media_server;
pub mod media_watch;
pub mod organization;
pub mod proxy;
pub mod reddit_html;
pub mod reddit_modern;
pub mod response_capture;
pub mod trust_policy;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Comment {
    pub id: String,
    pub parent_id: String,
    /// Explicit source parent omitted from this snapshot. Only set while
    /// `parent_id` is the synthetic display edge to the post.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_parent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    /// Public Reddit video source captured from this comment's own player.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_url: Option<String>,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_flair: Option<String>,
}
impl Comment {
    pub(crate) fn source_parent(&self) -> &str {
        self.source_parent_id.as_deref().unwrap_or(&self.parent_id)
    }

    fn fallback_parent(&self, post: &str) -> Result<Option<&str>> {
        let parent = self.source_parent_id.as_deref();
        if parent.is_some_and(|parent| {
            self.parent_id != post
                || parent == self.id
                || focused_branches::short_id(parent, "t1_").is_none()
        }) {
            return Err("invalid comment display fallback".into());
        }
        Ok(parent)
    }

    pub(crate) fn display_at_root(&mut self, post: &str, unambiguous: bool) {
        let parent = std::mem::replace(&mut self.parent_id, post.to_owned());
        if unambiguous && focused_branches::short_id(&parent, "t1_").is_some() {
            self.source_parent_id = Some(parent);
        }
    }
}
#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Thread {
    pub id: String,
    pub subreddit: String,
    pub title: String,
    pub body: String,
    pub captured_at: i64,
    pub comments: Vec<Comment>,
    pub missing: Vec<String>,
    #[serde(default)]
    pub permalink: Option<String>,
    #[serde(default)]
    pub link_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flair: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub comments_status: Option<String>,
    /// Source-reported total replies; cached `comments` may be only a subset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment_count: Option<u64>,
    #[serde(default)]
    pub media_urls: Vec<String>,
}
impl Thread {
    // Call on a candidate containing both the retained and newly acquired
    // rows. The caller must validate the resulting graph before publishing it.
    pub(crate) fn resolve_parent_fallbacks(&mut self) -> Result<()> {
        if self.comments.iter().all(|c| c.source_parent_id.is_none()) {
            return Ok(());
        }
        let ids: HashSet<_> = self.comments.iter().map(|c| c.id.clone()).collect();
        for comment in &mut self.comments {
            if comment.fallback_parent(&self.id)?.is_some_and(|parent| ids.contains(parent)) {
                comment.parent_id = comment.source_parent_id.take().unwrap();
            }
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<()> {
        if self.comments.len() > 10_000 {
            return Err("snapshot exceeds 10000 cached comments".into());
        }
        // Keep imported timestamps representable by the reader (through year 9999).
        if !self.id.starts_with("t3_")
            || self.subreddit.is_empty()
            || !(0..=253_402_300_799).contains(&self.captured_at)
        {
            return Err("invalid thread identity or timestamp".into());
        }
        let mut parents = HashMap::new();
        for c in &self.comments {
            if !c.id.starts_with("t1_")
                || parents
                    .insert(c.id.as_str(), c.parent_id.as_str())
                    .is_some()
            {
                return Err("invalid or duplicate comment identity".into());
            }
        }
        for c in &self.comments {
            if c.fallback_parent(&self.id)?.is_some_and(|parent| parents.contains_key(parent)) {
                return Err("comment display fallback has a retained source parent".into());
            }
            let mut seen = HashSet::new();
            let mut cursor = c.id.as_str();
            while cursor != self.id {
                if !seen.insert(cursor) {
                    return Err("comment cycle".into());
                }
                if seen.len() > 128 {
                    return Err("comment nesting exceeds 128 levels".into());
                }
                cursor = parents.get(cursor).ok_or("orphan comment")?;
            }
        }
        let mut missing = HashSet::new();
        for id in &self.missing {
            if !id.starts_with("t1_") || parents.contains_key(id.as_str()) || !missing.insert(id) {
                return Err("invalid, duplicate or already cached missing identity".into());
            }
        }
        Ok(())
    }
}

pub struct Cache(Connection);

enum CommentPageMerge {
    Core { now: i64 },
    Native { revision: i64 },
}

#[derive(Debug, Serialize)]
pub struct SearchHit {
    pub id: String,
    pub title: String,
    pub subreddit: String,
    pub snippet: String,
    pub comment_id: Option<String>,
    pub captured_at: i64,
}

fn read_post_cache_hours(db: &Connection) -> Result<u32> {
    let value: Option<String> = db
        .query_row(
            "SELECT value FROM app_settings WHERE key='post_cache_hours'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let hours = value
        .map(|value| value.parse::<u32>())
        .transpose()?
        .unwrap_or(48);
    if !(1..=8760).contains(&hours) {
        return Err("Linked content lifetime must be 1..=8760 hours".into());
    }
    Ok(hours)
}
// The legacy hours setting now governs temporary linked items only.
// SQLite rowid records insertion order in this table (TEXT primary key).
// ON CONFLICT DO UPDATE preserves it across refreshes and comment merges.
const DISCUSSION: &str =
    "COALESCE(json_extract(payload,'$.source'),'') NOT IN ('linked','linked_bookmark')";
const CLOSED: &str =
    "NOT EXISTS (SELECT 1 FROM open_posts WHERE open_posts.id=threads.id)";

fn discussion_usage(db: &Connection) -> Result<i64> {
    Ok(db.query_row(
        &format!("SELECT COALESCE(SUM(bytes),0) FROM threads WHERE {DISCUSSION} AND {}",
            organization::UNPROTECTED),
        [], |row| row.get(0),
    )?)
}

fn post_cache_expiry_predicate() -> String {
    format!(
        "{} AND
        json_extract(threads.payload,'$.source') IN ('linked','linked_bookmark') AND
        threads.captured_at < ?1 - 3600 * COALESCE((SELECT g.post_cache_hours FROM group_members m
          JOIN subreddit_groups g ON g.id=m.group_id
          WHERE m.subreddit=json_extract(threads.payload,'$.subreddit') COLLATE NOCASE),?2)",
        organization::UNPROTECTED
    )
}

fn permalink_matches_thread(permalink: &str, thread: &Thread) -> bool {
    if !browsing::reddit_url(permalink) {
        return false;
    }
    let Ok(url) = url::Url::parse(permalink) else {
        return false;
    };
    let path = url.path();
    if !browsing::public_content_path(path) {
        return false;
    }
    let parts: Vec<_> = path.trim_end_matches('/').split('/').collect();
    matches!(parts.as_slice(), ["", "r", subreddit, "comments", post, ..]
        if subreddit.eq_ignore_ascii_case(&thread.subreddit)
            && thread.id.strip_prefix("t3_") == Some(*post))
}

impl Cache {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let mut db = Connection::open(path)?;
        db.busy_timeout(std::time::Duration::from_secs(3))?;
        db.execute_batch("PRAGMA foreign_keys=ON;
            CREATE TABLE IF NOT EXISTS threads (
              id TEXT PRIMARY KEY, captured_at INTEGER NOT NULL,
              bytes INTEGER NOT NULL, payload TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS browsing (
              slot TEXT PRIMARY KEY, thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
              anchor TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS browser_state (
              slot TEXT PRIMARY KEY, url TEXT NOT NULL, scroll_y REAL NOT NULL);
            CREATE TABLE IF NOT EXISTS app_settings (
            key TEXT PRIMARY KEY, value TEXT NOT NULL);
          CREATE TABLE IF NOT EXISTS open_posts (id TEXT PRIMARY KEY);
          CREATE INDEX IF NOT EXISTS linked_expiry ON threads(json_extract(payload,'$.source'));
          CREATE INDEX IF NOT EXISTS discussion_bytes ON threads(bytes,id)
            WHERE COALESCE(json_extract(payload,'$.source'),'') NOT IN ('linked','linked_bookmark');")?;
        db.execute_batch(focused_branches::SCHEMA)?;
        organization::initialize(&mut db)?;
        let indexed: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='cached_search')",
            [], |r| r.get(0),
        )?;
        if !indexed {
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            // Recheck after taking the write lock in case another opener migrated.
            let indexed: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='cached_search')",
                [], |r| r.get(0),
            )?;
            if !indexed {
                tx.execute_batch("CREATE VIRTUAL TABLE cached_search USING fts5(
                    thread_id UNINDEXED, comment_id UNINDEXED, title, subreddit, body);
                    CREATE TRIGGER cached_search_insert AFTER INSERT ON threads BEGIN
                      INSERT INTO cached_search(thread_id,comment_id,title,subreddit,body)
                      VALUES(new.id,NULL,json_extract(new.payload,'$.title'),json_extract(new.payload,'$.subreddit'),json_extract(new.payload,'$.body'));
                      INSERT INTO cached_search(thread_id,comment_id,title,subreddit,body)
                      SELECT new.id,json_extract(value,'$.id'),'','',json_extract(value,'$.body')
                      FROM json_each(new.payload,'$.comments');
                    END;
                    CREATE TRIGGER cached_search_delete AFTER DELETE ON threads BEGIN
                      DELETE FROM cached_search WHERE thread_id=old.id;
                    END;
                    CREATE TRIGGER cached_search_update AFTER UPDATE ON threads BEGIN
                      DELETE FROM cached_search WHERE thread_id=old.id;
                      INSERT INTO cached_search(thread_id,comment_id,title,subreddit,body)
                      VALUES(new.id,NULL,json_extract(new.payload,'$.title'),json_extract(new.payload,'$.subreddit'),json_extract(new.payload,'$.body'));
                      INSERT INTO cached_search(thread_id,comment_id,title,subreddit,body)
                      SELECT new.id,json_extract(value,'$.id'),'','',json_extract(value,'$.body')
                      FROM json_each(new.payload,'$.comments');
                    END;
                    INSERT INTO cached_search(thread_id,comment_id,title,subreddit,body)
                    SELECT id,NULL,json_extract(payload,'$.title'),json_extract(payload,'$.subreddit'),json_extract(payload,'$.body') FROM threads;
                    INSERT INTO cached_search(thread_id,comment_id,title,subreddit,body)
                    SELECT threads.id,json_extract(j.value,'$.id'),'','',json_extract(j.value,'$.body')
                    FROM threads,json_each(threads.payload,'$.comments') AS j;")?;
            }
            tx.commit()?;
        }
        Ok(Self(db))
    }

    pub fn post_cache_hours(&self) -> Result<u32> {
        read_post_cache_hours(&self.0)
    }

    pub fn set_post_cache_hours(&self, hours: u32) -> Result<()> {
        if !(1..=8760).contains(&hours) {
            return Err("Linked content lifetime must be 1..=8760 hours".into());
        }
        self.0.execute(
            "INSERT INTO app_settings(key,value) VALUES ('post_cache_hours',?1)
            ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [hours.to_string()],
        )?;
        Ok(())
    }

    /// Persist the complete tab set alongside the reader's restored tabs.
    /// This also protects background tabs against writes by a separate CLI.
    pub fn set_open_posts(&self, ids: &[String]) -> Result<()> {
        if ids.iter().any(|id| !id.starts_with("t3_") || id.len() > 128 ||
            !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')) {
            return Err("Invalid open post identity".into());
        }
        let tx = self.0.unchecked_transaction()?;
        tx.execute("DELETE FROM open_posts", [])?;
        tx.execute("INSERT OR IGNORE INTO open_posts SELECT value FROM json_each(?1)",
            [serde_json::to_string(ids)?])?;
        tx.commit()?;
        Ok(())
    }

    pub fn expire_post_cache(&self, now: i64) -> Result<usize> {
        Ok(self.0.execute(
            &format!("DELETE FROM threads WHERE {}", post_cache_expiry_predicate()),
            params![now, self.post_cache_hours()?],
        )?)
    }

    /// Atomically merge a bounded comment page into an existing cached thread.
    pub fn merge_comment_page(
        &mut self,
        id: &str,
        permalink: &str,
        requested_parent: &str,
        page: Vec<Comment>,
        now: i64,
        budget: u64,
    ) -> Result<(Thread, usize)> {
        self.merge_comment_page_checked(
            id,
            permalink,
            requested_parent,
            page,
            budget,
            CommentPageMerge::Core { now },
        )
    }

    fn merge_comment_page_checked(
        &mut self,
        id: &str,
        permalink: &str,
        requested_parent: &str,
        page: Vec<Comment>,
        budget: u64,
        merge: CommentPageMerge,
    ) -> Result<(Thread, usize)> {
        let tx = self.0.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Native eligibility must not use a time from before a lock wait.
        let now = match merge {
            CommentPageMerge::Core { now } => now,
            CommentPageMerge::Native { .. } => (crate::diagnostics::now_ms() / 1000) as i64,
        };
        let payload: Option<String> = tx.query_row(
            "SELECT payload FROM threads WHERE id=?1", [id],
            |r| r.get(0),
        ).optional()?;
        let payload = payload.ok_or("thread not cached")?;
        let mut thread: Thread = serde_json::from_str(&payload)?;
        if !matches!(thread.source.as_deref(), Some("browser" | "proxy"))
            || thread.permalink.as_deref() != Some(permalink)
            || !permalink_matches_thread(permalink, &thread)
        {
            return Err("comment page target does not match cached public post".into());
        }
        let expired: bool = tx.query_row(
            &format!("SELECT ({}) IS TRUE FROM threads WHERE id=?3", post_cache_expiry_predicate()),
            params![now, read_post_cache_hours(&tx)?, id], |r| r.get(0),
        )?;
        if expired { return Err("thread cache entry has expired".into()); }
        if focused_branches::frozen(&tx, id)? {
            return Err("cannot merge comments into keep-forever thread".into());
        }
        if let CommentPageMerge::Native { revision } = merge {
            if focused_branches::target(&thread, requested_parent).is_none()
                || !focused_branches::matches_revision(&tx, id, requested_parent, revision)?
            {
                return Err("Native focused branch observation changed or is no longer available".into());
            }
        }
        // A focused delta changes neither observations nor their revisions.
        thread.captured_at = now;
        let added = crate::comment_pages::merge_page(&mut thread, requested_parent, page)?;
        let payload = serde_json::to_string(&thread)?;
        let bytes = payload.len() as i64;
        if bytes as u64 > crate::desktop::IMPORT_LIMIT as u64 { return Err("thread exceeds 4 MiB per-thread import limit".into()); }
        tx.execute(
            "UPDATE threads SET payload=?1, bytes=?2, captured_at=?3 WHERE id=?4",
            params![payload, bytes, thread.captured_at, id],
        )?;
        loop {
            let used = discussion_usage(&tx)?;
            if used as u64 <= budget { break; }
            // Keep the post at the saved reader position even if it is not
            // the merge target. Its bytes still count toward this budget.
            let removed = tx.execute(
                &format!(
                    "DELETE FROM threads WHERE id=(SELECT id FROM threads WHERE id!=?1 AND {DISCUSSION} AND {CLOSED} AND {}
                     AND NOT EXISTS (SELECT 1 FROM browsing WHERE slot='main' AND thread_id=threads.id)
                     ORDER BY rowid LIMIT 1)",
                    organization::UNPROTECTED,
                ),
                [id],
            )?;
            if removed == 0 {
                // The transaction rolls back the merge and any prior evictions.
                return Err("Insufficient unprotected content cache space".into());
            }
        }
        tx.commit()?;
        Ok((thread, added))
    }

    /// Literal words joined with AND; only the last word is a prefix. Search
    /// rows retain comment identities so excerpts and anchors always agree.
    pub fn search(
        &self,
        query: &str,
        subreddit: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SearchHit>> {
        self.search_filtered(query, subreddit, limit, false)
    }

    /// Search full saved payloads, independent of shortened library summaries.
    pub fn search_library(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        self.search_filtered(query, None, limit, true)
    }

    fn search_filtered(
        &self,
        query: &str,
        subreddit: Option<&str>,
        limit: usize,
        saved_only: bool,
    ) -> Result<Vec<SearchHit>> {
        if query.chars().count() > 256 {
            return Err("Search is limited to 256 characters".into());
        }
        let words: Vec<_> = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .collect();
        if words.len() > 12 {
            return Err("Search is limited to 12 words".into());
        }
        if words.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let expression = search_query::fts_expression(query, &words);
        let mut statement = self.0.prepare(
            "WITH matches AS MATERIALIZED (
            SELECT thread_id,comment_id,snippet(cached_search,-1,'','',' … ',24) AS excerpt,
                   bm25(cached_search,0,0,10,2,1) AS score
            FROM cached_search WHERE cached_search MATCH ?1
        ), ranked AS (
            SELECT *,row_number() OVER (PARTITION BY thread_id ORDER BY score,comment_id) AS choice
            FROM matches
        ) SELECT t.id,json_extract(t.payload,'$.title'),json_extract(t.payload,'$.subreddit'),
                 ranked.excerpt,ranked.comment_id,t.captured_at
          FROM ranked JOIN threads t ON t.id=ranked.thread_id
          WHERE choice=1 AND (?2 IS NULL OR json_extract(t.payload,'$.subreddit')=?2 COLLATE NOCASE)
            AND (?4=0 OR EXISTS(SELECT 1 FROM saved_items s WHERE s.id=t.id))
          ORDER BY score,t.captured_at DESC,t.id LIMIT ?3",
        )?;
        let hits = statement
            .query_map(
                params![expression, subreddit, limit.min(100) as i64, saved_only],
                |r| {
                    Ok(SearchHit {
                        id: r.get(0)?,
                        title: r.get(1)?,
                        subreddit: r.get(2)?,
                        snippet: r.get(3)?,
                        comment_id: r.get(4)?,
                        captured_at: r.get(5)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<_>>()?;
        Ok(hits)
    }
    /// Atomic replacement and FIFO eviction under a logical payload budget.
    /// SQLite allocated file size is deliberately not represented as this budget.
    pub fn import(&mut self, thread: &Thread, budget: u64) -> Result<()> {
        self.import_batch(std::slice::from_ref(thread), budget)
    }

    /// Applies a listing in one disk transaction. Invalid entries roll back the
    /// whole batch, including evictions and saved-anchor updates.
    pub fn import_batch(&mut self, threads: &[Thread], budget: u64) -> Result<()> {
        if threads.is_empty() {
            return Ok(());
        }
        let tx = self.0.transaction()?;
        Self::write_batch(&tx, threads, budget, false, focused_branches::Write::Clear)?;
        tx.commit()?;
        Ok(())
    }

    /// Prepare a capture batch under the same write lock that will apply it.
    fn import_batch_immediate<'a>(
        &mut self,
        budget: u64,
        retain_page_and_position: bool,
        prepare: impl FnOnce(&Transaction<'_>) -> Result<(Vec<Thread>, focused_branches::Write<'a>)>,
    ) -> Result<()> {
        let tx = self.0.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (threads, observations) = prepare(&tx)?;
        Self::write_batch(&tx, &threads, budget, retain_page_and_position, observations)?;
        tx.commit()?;
        Ok(())
    }

    fn write_batch(
        tx: &Transaction<'_>,
        threads: &[Thread],
        budget: u64,
        retain_page_and_position: bool,
        observations: focused_branches::Write<'_>,
    ) -> Result<()> {
        let page_ids = if retain_page_and_position {
            Some(serde_json::to_string(
                &threads.iter().map(|thread| &thread.id).collect::<Vec<_>>(),
            )?)
        } else {
            None
        };
        for thread in threads {
            thread.validate()?;
            if matches!(thread.source.as_deref(), Some("browser" | "proxy")) {
                let saved: Option<String> = tx
                    .query_row(
                        "SELECT t.payload FROM threads t JOIN saved_items s ON s.id=t.id
                     WHERE t.id=?1 AND s.keep_forever=1",
                        [&thread.id],
                        |r| r.get(0),
                    )
                    .optional()?;
                // A saved listing must still accept its first complete capture.
                // Once complete, keep its body, comments, media and saved anchor
                // together rather than replacing them with a later redaction.
                if let Some(payload) = saved {
                    let existing: Thread = serde_json::from_str(&payload)?;
                    if browsing::comments_ready(&existing) {
                        continue;
                    }
                }
            }
            let payload = serde_json::to_string(thread)?;
            observations.before(tx, &thread.id)?;
            tx.execute("INSERT INTO threads VALUES (?1,?2,?3,?4)
                ON CONFLICT(id) DO UPDATE SET captured_at=excluded.captured_at,bytes=excluded.bytes,payload=excluded.payload",
                params![thread.id, thread.captured_at, payload.len() as i64, payload])?;
            observations.after(tx, thread)?;
            let unprotected: bool = tx.query_row(
                &format!(
                    "SELECT {DISCUSSION} AND {} FROM threads WHERE id=?1",
                    organization::UNPROTECTED
                ),
                [&thread.id],
                |r| r.get(0),
            )?;
            if unprotected && payload.len() as u64 > budget {
                return Err("thread exceeds payload budget".into());
            }
            // A refreshed snapshot may no longer contain the saved comment.
            let anchor: Option<String> = tx
                .query_row(
                    "SELECT anchor FROM browsing WHERE thread_id=?1",
                    [&thread.id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(anchor) = anchor {
                if anchor != thread.id && !thread.comments.iter().any(|c| c.id == anchor) {
                    tx.execute(
                        "UPDATE browsing SET anchor=?1 WHERE thread_id=?1",
                        [&thread.id],
                    )?;
                }
            }
            if page_ids.is_none() {
                // Existing imports keep each just-imported item at this step.
                Self::fit_batch(tx, budget, Some(&thread.id), None)?;
            }
        }
        if let Some(page_ids) = page_ids.as_deref() {
            // Enforce the budget after writing the entire continuation, so a
            // later update in this batch can free space before eviction.
            Self::fit_batch(tx, budget, None, Some(page_ids))?;
        }
        Ok(())
    }

    fn fit_batch(
        tx: &Transaction<'_>,
        budget: u64,
        just_imported: Option<&str>,
        page_ids: Option<&str>,
    ) -> Result<()> {
        loop {
            let used = discussion_usage(tx)?;
            if used as u64 <= budget {
                return Ok(());
            }
            // Search continuations retain the entire page and the reader's
            // positioned thread. If they cannot fit, roll back the batch.
            let removed = tx.execute(
                &format!(
                    "DELETE FROM threads WHERE id=(SELECT id FROM threads WHERE {DISCUSSION} AND {CLOSED} AND {}
                     AND (?1 IS NULL OR id!=?1)
                     AND (?2 IS NULL OR (
                         id NOT IN (SELECT value FROM json_each(?2))
                         AND NOT EXISTS (SELECT 1 FROM browsing WHERE slot='main' AND thread_id=threads.id)
                     )) ORDER BY rowid LIMIT 1)",
                    organization::UNPROTECTED,
                ),
                params![just_imported, page_ids],
            )?;
            if removed == 0 {
                return Err("Insufficient unprotected content cache space".into());
            }
        }
    }

    pub fn read(&self, id: &str) -> Result<Option<Thread>> {
        Self::read_from(&self.0, id)
    }
    fn read_from(db: &Connection, id: &str) -> Result<Option<Thread>> {
        let payload: Option<String> = db
            .query_row("SELECT payload FROM threads WHERE id=?1", [id], |r| {
                r.get(0)
            })
            .optional()?;
        payload.map(|s| Ok(serde_json::from_str(&s)?)).transpose()
    }
    pub fn list(&self) -> Result<Vec<String>> {
        Ok(self
            .0
            .prepare("SELECT id FROM threads ORDER BY captured_at DESC,id")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn save_position(&self, id: &str, anchor: &str) -> Result<()> {
        let thread = self.read(id)?.ok_or("thread not cached")?;
        if anchor != id && !thread.comments.iter().any(|c| c.id == anchor) {
            return Err("anchor not cached".into());
        }
        self.0.execute("INSERT INTO browsing VALUES ('main',?1,?2) ON CONFLICT(slot) DO UPDATE SET thread_id=excluded.thread_id,anchor=excluded.anchor", params![id,anchor])?;
        Ok(())
    }
    pub fn position(&self) -> Result<Option<(String, String)>> {
        Self::position_from(&self.0)
    }
    fn position_from(db: &Connection) -> Result<Option<(String, String)>> {
        Ok(db
            .query_row("SELECT thread_id,anchor FROM browsing WHERE slot='main'", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?)
    }
    pub fn prune(&self, before: i64) -> Result<usize> {
        Ok(self.0.execute(
            &format!(
                "DELETE FROM threads WHERE captured_at < ?1 AND {DISCUSSION} AND {}",
                organization::UNPROTECTED
            ),
            [before],
        )?)
    }
    pub fn diagnostics(&self) -> Result<serde_json::Value> {
        let mut report = self.summary()?;
        let integrity: String = self
            .0
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        report["integrity"] = serde_json::json!(integrity);
        Ok(report)
    }

    /// Cheap counters for reader refreshes; a full integrity scan is explicit only.
    pub fn summary(&self) -> Result<serde_json::Value> {
        Self::summary_from(&self.0)
    }
    fn summary_from(db: &Connection) -> Result<serde_json::Value> {
        let (count, bytes): (i64, i64) = db.query_row(
            "SELECT COUNT(*),COALESCE(SUM(bytes),0) FROM threads",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let evictable: i64 = db.query_row(
            &format!(
                "SELECT COALESCE(SUM(bytes),0) FROM threads WHERE {}",
                organization::UNPROTECTED
            ),
            [],
            |row| row.get(0),
        )?;
        let discussion_bytes = discussion_usage(db)?;
        let saved: i64 = db.query_row("SELECT COUNT(*) FROM saved_items", [], |row| row.get(0))?;
        let groups: i64 = db.query_row("SELECT COUNT(*) FROM subreddit_groups", [], |row| {
            row.get(0)
        })?;
        Ok(
            serde_json::json!({"mode":"local content cache","discussion_budget_bytes":desktop::PAYLOAD_BUDGET,"discussion_payload_bytes":discussion_bytes,"discussion_eviction":"fifo","threads":count,"payload_bytes":bytes,"evictable_payload_bytes":evictable,"protected_payload_bytes":bytes-evictable,"saved_items":saved,"subreddit_groups":groups,"integrity":"not run; explicit CLI doctor available","schema":2}),
        )
    }

    pub fn save_browser(&self, url: &str, scroll_y: f64) -> Result<()> {
        if !browsing::reddit_url(url)
            || !scroll_y.is_finite()
            || !(0.0..=100_000_000.0).contains(&scroll_y)
        {
            return Err("Invalid browsing position".into());
        }
        self.0.execute("INSERT INTO browser_state VALUES ('main',?1,?2) ON CONFLICT(slot) DO UPDATE SET url=excluded.url,scroll_y=excluded.scroll_y", params![url,scroll_y])?;
        Ok(())
    }

    pub fn browser_position(&self) -> Result<Option<(String, f64)>> {
        Ok(self
            .0
            .query_row(
                "SELECT url,scroll_y FROM browser_state WHERE slot='main'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    pub fn expire_browser_content(&self, before: i64) -> Result<usize> {
        Ok(self.0.execute(&format!("DELETE FROM threads WHERE captured_at < ?1 AND {} AND json_extract(payload,'$.source') IN ('linked','linked_bookmark')",organization::UNPROTECTED), [before])?)
    }
}

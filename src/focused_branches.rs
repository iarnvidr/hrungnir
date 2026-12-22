//! Local provenance for addressable branches, separate from exchanged threads.
use crate::{browsing, Result, Thread};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashSet;
use url::Url;

pub(crate) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS native_focused_observations (
    revision INTEGER PRIMARY KEY AUTOINCREMENT,
    thread_id TEXT NOT NULL UNIQUE REFERENCES threads(id) ON DELETE CASCADE);
    CREATE TABLE IF NOT EXISTS native_focused_owners (
    revision INTEGER NOT NULL REFERENCES native_focused_observations(revision) ON DELETE CASCADE,
    comment_id TEXT NOT NULL, PRIMARY KEY(revision,comment_id)) WITHOUT ROWID;";

pub(crate) fn short_id<'a>(fullname: &'a str, prefix: &str) -> Option<&'a str> {
    let id = fullname.strip_prefix(prefix)?;
    (!id.is_empty() && fullname.len() <= 32 && id.bytes().all(|b| b.is_ascii_alphanumeric()))
        .then_some(id)
}

/// Only an ordinary post address (with or without a slug), not a branch.
fn detail_address<'a>(url: &'a Url, thread: &Thread) -> Option<&'a str> {
    let path = url.path().strip_suffix('/').unwrap_or(url.path());
    let mut parts = path.split('/');
    if parts.next()? != "" || parts.next()? != "r" {
        return None;
    }
    let community = parts.next()?;
    if parts.next()? != "comments"
        || parts.next()? != short_id(&thread.id, "t3_")?
        || !community.eq_ignore_ascii_case(&thread.subreddit)
        || browsing::subreddit_url(community).is_err()
        || parts.next().is_some_and(|slug| slug.is_empty() || slug == "comment")
        || parts.next().is_some()
    {
        return None;
    }
    Some(community)
}

fn community(thread: &Thread) -> Option<String> {
    let permalink = thread.permalink.as_deref()?;
    if !browsing::reddit_url(permalink) {
        return None;
    }
    detail_address(&Url::parse(permalink).ok()?, thread).map(str::to_owned)
}

/// The exact #36 address, never taken from an import or from IPC parameters.
pub(crate) fn target(thread: &Thread, owner: &str) -> Option<String> {
    let community = community(thread)?;
    let post = short_id(&thread.id, "t3_")?;
    let comment = short_id(owner, "t1_")?;
    Some(format!("https://www.reddit.com/r/{community}/comments/{post}/comment/{comment}"))
}

// Neither this type nor its containing native capture is a wire format.
pub(crate) struct Observation {
    thread_id: String,
    owners: Vec<String>,
}

impl Observation {
    pub(crate) fn from_detail(document: &scraper::Html, response_url: &str, thread: &Thread) -> Option<Self> {
        let origin = "https://www.reddit.com";
        let raw_path = response_url.strip_prefix(origin)?.split(['?', '#']).next()?;
        let mut actual = Url::parse(response_url).ok()?;
        browsing::strip_challenge_params(&mut actual);
        if actual.host_str() != Some("www.reddit.com")
            || actual.path() != raw_path
            || actual.query().is_some_and(|query| !browsing::comment_sort_request(query))
            || detail_address(&actual, thread).is_none()
            || community(thread).is_none()
        {
            return None;
        }
        let targets = crate::reddit_modern::focused_comment_targets(document, &thread.id);
        let owners = thread.comments.iter().filter_map(|comment| {
            let found = targets.get(&comment.id)?;
            let expected = target(thread, &comment.id)?;
            (found.strip_suffix('/').unwrap_or(found) == expected.as_str())
                .then(|| comment.id.clone())
        }).collect();
        Some(Self { thread_id: thread.id.clone(), owners })
    }
}

pub(crate) enum Write<'a> {
    Clear,
    Native(&'a Observation),
    Listing { carried: HashSet<String>, now: i64 },
}

pub(crate) fn clear(db: &Connection, id: &str) -> Result<()> {
    db.execute("DELETE FROM native_focused_observations WHERE thread_id=?1", [id])?;
    Ok(())
}

pub(crate) fn frozen(db: &Connection, id: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM saved_items WHERE id=?1 AND keep_forever=1)", [id],
        |row| row.get(0),
    )?)
}

impl Write<'_> {
    /// Called only for an applied write and inside its transaction.
    pub(crate) fn before(&self, db: &Connection, id: &str) -> Result<()> {
        if let Self::Listing { carried, now } = self {
            if carried.contains(id) && !frozen(db, id)? {
                // A stale row can still supply cached content to a listing as
                // before, but a listing must not revive its expired witness.
                let expired = db
                    .query_row(
                        &format!(
                            "SELECT ({}) IS TRUE FROM threads WHERE id=?3",
                            crate::post_cache_expiry_predicate()
                        ),
                        params![now, crate::read_post_cache_hours(db)?, id],
                        |row| row.get::<_, bool>(0),
                    )
                    .optional()?;
                // An earlier write in this batch may have evicted the prior
                // row and its witness. Only a present, unexpired row can carry it.
                if expired == Some(false) {
                    return Ok(());
                }
            }
        }
        clear(db, id)
    }

    pub(crate) fn after(&self, db: &Connection, thread: &Thread) -> Result<()> {
        let Self::Native(observed) = self else { return Ok(()) };
        if observed.thread_id != thread.id || frozen(db, &thread.id)? {
            return Ok(());
        }
        // AUTOINCREMENT prevents an old preflight from matching after delete,
        // restore or a same-second refresh, even if the owner set is identical.
        db.execute("INSERT INTO native_focused_observations(thread_id) VALUES(?1)", [&thread.id])?;
        let revision = db.last_insert_rowid();
        let mut insert = db.prepare("INSERT INTO native_focused_owners VALUES(?1,?2)")?;
        for id in &observed.owners {
            insert.execute(params![revision, id])?;
        }
        Ok(())
    }
}

pub(crate) fn retained_owners(
    db: &Connection, thread: &Thread, now: i64, hours: u32,
) -> Result<Vec<(String, i64)>> {
    if !matches!(thread.source.as_deref(), Some("browser" | "proxy")) {
        return Ok(Vec::new());
    }
    // Native preflight is read-only. An unmigrated cache has no evidence.
    let has_schema: bool = db.query_row(
        "SELECT COUNT(*)=2 FROM sqlite_master WHERE type='table'
         AND name IN ('native_focused_observations','native_focused_owners')",
        [], |row| row.get(0),
    )?;
    if !has_schema {
        return Ok(Vec::new());
    }
    let mut stmt = db.prepare(&format!(
        "SELECT o.comment_id,n.revision FROM threads
         JOIN native_focused_observations n ON n.thread_id=threads.id
         JOIN native_focused_owners o ON o.revision=n.revision
         WHERE threads.id=?3 AND ({}) IS NOT TRUE
           AND NOT EXISTS(SELECT 1 FROM saved_items WHERE id=?3 AND keep_forever=1)
         ORDER BY o.comment_id", crate::post_cache_expiry_predicate(),
    ))?;
    let retained: HashSet<_> = thread.comments.iter().map(|comment| comment.id.as_str()).collect();
    let mut owners = Vec::new();
    for row in stmt.query_map(params![now, hours, thread.id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })? {
        let (id, revision) = row?;
        if retained.contains(id.as_str()) && target(thread, &id).is_some() {
            owners.push((id, revision));
        }
    }
    Ok(owners)
}

pub(crate) fn matches_revision(db: &Connection, post: &str, owner: &str, revision: i64) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM native_focused_observations n
         JOIN native_focused_owners o ON o.revision=n.revision
         WHERE n.thread_id=?1 AND o.comment_id=?2 AND n.revision=?3)",
        params![post, owner, revision], |row| row.get(0),
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{desktop::DesktopStore, reddit_html, response_capture::CapturedResponse, Cache};
    use std::{
        path::PathBuf,
        time::{Duration, Instant},
    };

    const DETAIL: &str = "https://www.reddit.com/r/rust/comments/a/story/";
    const POST: &str = r#"<shreddit-post id="t3_a" post-title="Post" permalink="/r/rust/comments/a/story/" comment-count="12"></shreddit-post>"#;
    const OWNER: &str = r#"<shreddit-comment thingid="t1_owner" postid="t3_a" permalink="/r/rust/comments/a/comment/owner/"><p slot="comment">Kept</p></shreddit-comment>"#;

    fn response(url: &str, html: &str) -> CapturedResponse {
        CapturedResponse {
            url: url.into(),
            generation: 1,
            encoding: "identity".into(),
            bytes: html.as_bytes().to_vec(),
        }
    }

    fn native(url: &str, markers: &str) -> reddit_html::NativePage {
        reddit_html::parse_native(response(url, &format!("{POST}{markers}"))).unwrap()
    }

    fn owners(page: reddit_html::NativePage) -> Vec<String> {
        page.observation.map(|o| o.owners).unwrap_or_default()
    }

    #[test]
    fn requires_unique_retained_owner_with_exact_address() {
        assert_eq!(owners(native(DETAIL, OWNER)), ["t1_owner"]);
        assert_eq!(owners(native(&format!("{DETAIL}?solution=1"), OWNER)), ["t1_owner"]);
        for marker in [
            OWNER.replace("<p slot=\"comment\">Kept</p>", ""),
            OWNER.replace("postid=\"t3_a\"", "postid=\"t3_b\""),
            OWNER.replace("postid=\"t3_a\"", ""),
            OWNER.replace("/rust/", "/tennis/"),
            OWNER.replace("/rust/", "/Rust/"),
            OWNER.replace("/comments/a/", "/comments/b/"),
            OWNER.replace("/comment/owner/", "/story/owner/"),
            OWNER.replace("/comment/owner/", "/comment/other/"),
            OWNER.replace("/comment/owner/", "/comment/../comment/owner/"),
            OWNER.replace("/comment/owner/", "/comment/owner/?"),
            OWNER.replace("/comment/owner/", "/comment/owner/?solution=1"),
            OWNER.replace("owner", "öwner"),
            OWNER.replace("owner", &"a".repeat(30)),
            format!("{OWNER}{OWNER}"),
            format!("{OWNER}<shreddit-comment thingid='t1_owner'></shreddit-comment>"),
        ] {
            assert!(owners(native(DETAIL, &marker)).is_empty(), "{marker}");
        }
        for url in [
            "https://www.reddit.com/r/rust/hot/",
            "https://www.reddit.com/r/rust/comments/a/comment/owner/",
            "https://www.reddit.com/r/rust/comments/a/story/owner/",
            "https://www.reddit.com/r/rust/comments/a/story/?context=9",
            "https://www.reddit.com/r/rust/comments/a/story/?",
            "https://www.reddit.com/r/rust/comments/a/branch/../story/",
            "https://old.reddit.com/r/rust/comments/a/story/",
        ] {
            assert!(native(url, OWNER).observation.is_none(), "{url}");
        }
    }

    #[test]
    fn bounds_discovery_before_owner_filtering_and_url_normalization() {
        let filler = "<shreddit-comment thingid='t1_skipped'></shreddit-comment>";
        let markers = |n| format!("{}{OWNER}", filler.repeat(n));
        assert_eq!(owners(native(DETAIL, &markers(299))), ["t1_owner"]);
        assert!(owners(native(DETAIL, &markers(300))).is_empty());
        let path = "/r/rust/comments/a/comment/owner/";
        let with_fragment = |n| OWNER.replace(path, &format!("{path}#{}", "x".repeat(n)));
        assert_eq!(owners(native(DETAIL, &with_fragment(2047 - path.len()))), ["t1_owner"]);
        assert!(owners(native(DETAIL, &with_fragment(2048 - path.len()))).is_empty());

        let mut html = String::new();
        let body = "a".repeat(3000);
        for i in 0..117 {
            html.push_str(&format!("<shreddit-comment thingid='t1_c{i}'><p slot='comment'>{body}</p></shreddit-comment>"));
        }
        html.push_str(OWNER);
        let capture = native(DETAIL, &html);
        assert_eq!(capture.page().threads[0].comments.len(), 116);
        assert!(owners(capture).is_empty());
    }

    #[test]
    fn classic_search_and_listing_fragment_have_no_observation() {
        let classic = r#"<div class="thing link" data-fullname="t3_a" data-permalink="/r/rust/comments/a/story/"><a class="title">Post</a></div>"#;
        let page = reddit_html::parse_native(response(DETAIL, &format!("{classic}{OWNER}"))).unwrap();
        assert_eq!(page.page().layout.as_deref(), Some("classic"));
        assert!(page.observation.is_none());

        let parent = "https://www.reddit.com/search/?q=rust";
        let search = r#"<div data-testid="search-sdui-post"><a data-testid="post-title-text" href="/r/rust/comments/a/story/">Post</a></div>"#;
        let search = format!("{search}{OWNER}");
        let page = reddit_html::parse_native(response(parent, &search)).unwrap();
        assert!(page.observation.is_none());
        let fragment = "https://www.reddit.com/svc/shreddit/search/?q=rust&sort=relevance&t=all&cursor=next";
        assert!(reddit_html::parse_search_partial(response(fragment, &search), parent).is_ok());

        let listing = "https://www.reddit.com/r/rust/hot/";
        let fragment = "https://www.reddit.com/svc/shreddit/community-more-posts/hot?name=rust";
        let page = reddit_html::parse_native_listing_partial(
            response(fragment, &format!("{POST}{OWNER}")), listing, 25,
        ).unwrap();
        assert!(page.observation.is_none());
        assert!(page.page().threads[0].comments.is_empty());
    }

    fn witness_db_path() -> PathBuf {
        let mut random = [0; 8];
        getrandom::fill(&mut random).unwrap();
        std::env::temp_dir().join(format!(
            "hrungnir-witness-{:x}.sqlite",
            u64::from_ne_bytes(random)
        ))
    }

    #[test]
    fn bodyless_detail_parent_is_repaired_by_focus_and_survives_partial_refresh() {
        let db_path = witness_db_path();
        let store = DesktopStore::new(db_path.clone());
        let bodyless = r#"<shreddit-comment thingid="t1_parent" postid="t3_a" parentid="t1_owner"></shreddit-comment>"#;
        let child = r#"<shreddit-comment thingid="t1_child" postid="t3_a" parentid="t1_parent" author="kept"><p slot="comment">Original child</p></shreddit-comment>"#;
        let detail = format!("{OWNER}{bodyless}{child}");
        let save_detail = |html: &str| store.capture_native_page(native(DETAIL, html)).unwrap();
        let preflight = |store: &DesktopStore| {
            store.focused_comment_target("t3_a", "t1_owner", Instant::now() + Duration::from_secs(3))
                .unwrap().unwrap()
        };
        let parent = bodyless.replace("</shreddit-comment>", "<p slot='comment'>parentneedle</p></shreddit-comment>");
        let branch = format!("{OWNER}{parent}{}", child.replace("Original child", "Do not overwrite"));
        let delta = |ticket: &crate::desktop::FocusedCommentTarget| {
            reddit_html::parse_focused_comment_page(response(ticket.url(), &branch), "t3_a", "t1_owner", ticket.url()).unwrap()
        };

        save_detail(&detail);
        let cache = Cache::open(&db_path).unwrap();
        cache.save_position("t3_a", "t1_child").unwrap();
        let stale = preflight(&store);
        let stale_delta = delta(&stale);
        assert_eq!(stale_delta.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["t1_parent", "t1_child"]);
        save_detail(&detail); // Same owner and fallback, but a new observation.
        let before = cache.read("t3_a").unwrap().unwrap();
        assert_eq!(before.comments.len(), 2);
        assert_eq!(before.comments[1].parent_id, "t3_a");
        assert_eq!(before.comments[1].source_parent_id.as_deref(), Some("t1_parent"));
        assert!(store.merge_native_comment_page(stale, stale_delta).unwrap_err().to_string().contains("observation changed"));
        assert_eq!(cache.read("t3_a").unwrap().unwrap(), before);
        assert!(cache.search("parentneedle", None, 10).unwrap().is_empty());
        assert_eq!(cache.position().unwrap(), Some(("t3_a".into(), "t1_child".into())));

        let ticket = preflight(&store);
        let page = delta(&ticket);
        let (merged, added) = store.merge_native_comment_page(ticket, page).unwrap();
        assert_eq!(added, 1);
        let mut repaired = before.comments[1].clone();
        repaired.parent_id = "t1_parent".into();
        repaired.source_parent_id = None;
        assert_eq!(merged.comments[1], repaired);
        assert_eq!(merged.comments[2].id, "t1_parent");
        assert_eq!(merged.comments[2].parent_id, "t1_owner");
        assert_eq!(cache.search("parentneedle", None, 10).unwrap()[0].comment_id.as_deref(), Some("t1_parent"));
        assert_eq!(cache.position().unwrap(), Some(("t3_a".into(), "t1_child".into())));

        save_detail(&detail.replace("Original child", "Refreshed child"));
        drop(cache);
        let reopened = DesktopStore::new(db_path.clone());
        let (snapshot, owners) = reopened.selected_thread_snapshot("t3_a").unwrap();
        assert_eq!(owners, ["t1_owner"]);
        let refreshed = &snapshot.threads[0];
        repaired.body = "Refreshed child".into();
        assert_eq!(refreshed.comments[1], repaired);
        assert_eq!(refreshed.comments[2], merged.comments[2]);
        let ticket = preflight(&reopened);
        let page = delta(&ticket);
        let (replay, added) = reopened.merge_native_comment_page(ticket, page).unwrap();
        assert_eq!(added, 0);
        assert_eq!(replay.comments, refreshed.comments);
        std::fs::remove_file(db_path).unwrap();
    }

    #[test]
    fn preflight_checks_source_and_permalink_without_expiring_old_discussions() {
        let db_path = witness_db_path();
        let store = DesktopStore::new(db_path.clone());
        let cache = Cache::open(&db_path).unwrap();
        cache.set_post_cache_hours(1).unwrap();
        store.capture_native_page(native(DETAIL, OWNER)).unwrap();
        let original = cache.read("t3_a").unwrap().unwrap();
        let preflight = || {
            store
                .focused_comment_target("t3_a", "t1_owner", Instant::now() + Duration::from_secs(3))
                .unwrap()
        };
        let revision: i64 = cache
            .0
            .query_row(
                "SELECT revision FROM native_focused_observations WHERE thread_id='t3_a'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let witness_exists = || matches_revision(&cache.0, "t3_a", "t1_owner", revision).unwrap();
        let replace_row = |thread: &Thread| {
            // Exercise the eligibility checks independently of import, which
            // deliberately clears observations even for an identical row.
            let payload = serde_json::to_string(thread).unwrap();
            let changed = cache
                .0
                .execute(
                    "UPDATE threads SET captured_at=?1, bytes=?2, payload=?3 WHERE id=?4",
                    params![thread.captured_at, payload.len() as i64, payload, thread.id],
                )
                .unwrap();
            assert_eq!(changed, 1);
        };

        for condition in ["source", "permalink", "old"] {
            assert!(preflight().is_some(), "before {condition}");
            let mut ineligible = cache.read("t3_a").unwrap().unwrap();
            match condition {
                "source" => ineligible.source = None,
                "permalink" => ineligible.permalink = Some(DETAIL.replace("/a/", "/b/")),
                "old" => ineligible.captured_at = 0,
                _ => unreachable!(),
            }
            replace_row(&ineligible);
            assert!(witness_exists(), "before preflight: {condition}");
            assert_eq!(preflight().is_some(), condition == "old", "{condition}");
            assert!(witness_exists(), "after preflight: {condition}");
            assert_eq!(cache.read("t3_a").unwrap().unwrap(), ineligible);
            replace_row(&original);
        }
        assert!(preflight().is_some());
        drop(cache);
        std::fs::remove_file(db_path).unwrap();
    }

    #[test]
    fn storage_replaces_observations_and_only_identical_listings_preserve() {
        let db_path = witness_db_path();
        let store = DesktopStore::new(db_path.clone());
        let save_detail = || store.capture_native_page(native(DETAIL, OWNER)).unwrap();
        let ids = || store.selected_thread_snapshot("t3_a").unwrap().1;
        let revision = || Cache::open(&db_path).unwrap().0.query_row(
            "SELECT revision FROM native_focused_observations WHERE thread_id='t3_a'", [],
            |r| r.get::<_, i64>(0),
        ).ok();
        let listing = |post: &str| store.capture_native_page(reddit_html::parse_native(response(
            "https://www.reddit.com/r/rust/hot/", post,
        )).unwrap()).unwrap();

        let cache = Cache::open(&db_path).unwrap();
        let preflight = || store.focused_comment_target(
            "t3_a", "t1_owner", Instant::now() + Duration::from_secs(3),
        ).unwrap();
        save_detail();
        let first = revision().unwrap();
        let initial = cache.read("t3_a").unwrap().unwrap();
        let stale = preflight().unwrap();
        save_detail();
        // Force identical payload and clock second so only the observation
        // revision can distinguish the replacement from its predecessor.
        cache.0.execute(
            "UPDATE threads SET captured_at=?1,payload=?2 WHERE id=?3",
            params![initial.captured_at, serde_json::to_string(&initial).unwrap(), initial.id],
        ).unwrap();
        assert!(revision().unwrap() > first);
        assert!(store.merge_native_comment_page(stale, vec![]).unwrap_err().to_string().contains("observation changed"));
        let first = revision().unwrap();
        listing(&POST.replace("title=\"Post\"", "title=\"Updated\""));
        assert_eq!(revision(), Some(first));
        assert_eq!(ids(), ["t1_owner"]);
        listing(&POST.replace("/story/", "/new_story/"));
        assert!(ids().is_empty());
        assert_eq!(revision(), None);

        save_detail();
        let before_empty = revision().unwrap();
        let markerless = OWNER.replace("/comment/owner/", "/story/owner/");
        store.capture_native_page(native(DETAIL, &markerless)).unwrap();
        assert!(ids().is_empty());
        assert!(revision().unwrap() > before_empty);
        assert!(preflight().is_none());

        save_detail();
        let plain = serde_json::to_value(native(DETAIL, OWNER).page()).unwrap();
        let mut forged = plain.clone();
        forged["focused_comment_ids"] = serde_json::json!(["t1_owner"]);
        assert!(store.capture_page(&forged.to_string()).is_err());
        assert_eq!(ids(), ["t1_owner"]);
        store.capture_page(&plain.to_string()).unwrap();
        assert!(ids().is_empty());
        assert_eq!(revision(), None);

        save_detail();
        let thread = cache.read("t3_a").unwrap().unwrap();
        let mut forged = serde_json::to_value(&thread).unwrap();
        forged["focused_comment_ids"] = serde_json::json!(["t1_owner"]);
        assert!(store.import_json(&forged.to_string()).is_err());
        assert_eq!(ids(), ["t1_owner"]);
        cache.import_library(&[thread], &[], &[]).unwrap();
        assert!(ids().is_empty());
        assert_eq!(revision(), None);

        save_detail();
        let thread = cache.read("t3_a").unwrap().unwrap();
        cache.save_item("t3_a", "post", "Saved", true).unwrap();
        assert!(ids().is_empty());
        assert!(preflight().is_none());
        assert_eq!(revision(), None);
        assert_eq!(cache.read("t3_a").unwrap().unwrap(), thread);
        cache.remove_saved_item("t3_a").unwrap();
        assert!(ids().is_empty());
        assert!(preflight().is_none());
        save_detail();
        cache.prune(i64::MAX).unwrap();
        assert_eq!(revision(), None);
        assert_eq!(cache.0.query_row("SELECT count(*) FROM native_focused_owners", [], |r| r.get::<_, i64>(0)).unwrap(), 0);

        // Preflight on an unmigrated cache is a read-only denial, not a
        // migration and not a SQL error on the absent tables.
        save_detail();
        cache.0.execute_batch("DROP TABLE native_focused_owners; DROP TABLE native_focused_observations;").unwrap();
        assert!(preflight().is_none());
        let tables: i64 = cache.0.query_row(
            "SELECT count(*) FROM sqlite_master WHERE name IN ('native_focused_owners','native_focused_observations')",
            [], |r| r.get(0),
        ).unwrap();
        assert_eq!(tables, 0);
        drop(cache);
        std::fs::remove_file(db_path).unwrap();
    }
}

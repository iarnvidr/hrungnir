//! Safe merge rules for bounded comment-page deltas.
use crate::{Comment, Result, Thread};
use std::collections::{HashMap, HashSet};

pub const MAX_PAGE_COMMENTS: usize = 300;

/// Merge a fetched page, preserving existing order and appending new IDs in page order.
pub fn merge_page(thread: &mut Thread, requested_parent: &str, page: Vec<Comment>) -> Result<usize> {
    if page.len() > MAX_PAGE_COMMENTS { return Err("comment page exceeds 300 comments".into()); }
    if requested_parent != thread.id && !thread.comments.iter().any(|c| c.id == requested_parent) {
        return Err("comment page parent is not in the cached discussion".into());
    }
    let cached_parents: HashMap<_, _> = thread
        .comments
        .iter()
        .map(|c| (c.id.as_str(), c.source_parent()))
        .collect();
    let mut page_ids = HashSet::new();
    for comment in &page {
        if comment.id == requested_parent || !valid_id(&comment.id)
            || (comment.parent_id != thread.id && !valid_id(&comment.parent_id))
            || comment.source_parent_id.is_some()
            || comment.body.chars().count() > 3000 {
            return Err("comment page contains an invalid comment identity".into());
        }
        if !page_ids.insert(comment.id.clone()) {
            return Err("comment page contains duplicate comment IDs".into());
        }
        if cached_parents.get(comment.id.as_str()).is_some_and(|&cached| cached != comment.parent_id.as_str()) {
            return Err("comment page changes a cached comment parent".into());
        }
    }
    // Build and validate a candidate first: errors never partially modify the cache.
    let mut candidate = Thread {
        id: thread.id.clone(), subreddit: thread.subreddit.clone(), title: thread.title.clone(),
        body: thread.body.clone(), captured_at: thread.captured_at,
        comments: thread.comments.clone(),
        missing: thread.missing.clone(), permalink: thread.permalink.clone(), link_url: thread.link_url.clone(),
        thumbnail_url: thread.thumbnail_url.clone(), flair: thread.flair.clone(), source: thread.source.clone(),
        comments_status: thread.comments_status.clone(), comment_count: thread.comment_count,
        media_urls: thread.media_urls.clone(),
    };
    candidate.comments.extend(
        page.into_iter()
            .filter(|comment| !cached_parents.contains_key(comment.id.as_str())),
    );
    let added = candidate.comments.len() - thread.comments.len();
    if candidate.comments.len() > 10_000 { return Err("merged discussion exceeds 10000 cached comments".into()); }
    candidate.resolve_parent_fallbacks()?;
    let parents: HashMap<_, _> = candidate.comments.iter()
        .map(|c| (c.id.as_str(), c.parent_id.as_str())).collect();
    for id in &page_ids {
        // A repeated source edge must actually be present in the candidate;
        // a still-unresolved display edge cannot stand in for it.
        let mut ancestor = parents[id.as_str()];
        if cached_parents.get(id.as_str()).is_some_and(|&source| source != ancestor) {
            return Err("comment page contains unresolved or cyclic ancestry".into());
        }
        let mut seen = HashSet::new();
        let mut branch = requested_parent == thread.id;
        while ancestor != thread.id {
            if !seen.insert(ancestor) {
                return Err("comment page contains unresolved or cyclic ancestry".into());
            }
            if seen.len() >= 128 {
                return Err("comment nesting exceeds 128 levels".into());
            }
            if ancestor == requested_parent { branch = true; }
            ancestor = parents.get(ancestor).ok_or("comment page contains unresolved or cyclic ancestry")?;
        }
        if !branch { return Err("comment page returned a comment outside requested branch".into()); }
    }
    candidate.missing.retain(|id| !parents.contains_key(id.as_str()));
    if added > 0
        && matches!(candidate.comments_status.as_deref(), None | Some("not_loaded") | Some("empty_confirmed"))
    {
        candidate.comments_status = Some("partial_proxy".into());
    }
    candidate.validate()?;
    *thread = candidate;
    Ok(added)
}

fn valid_id(id: &str) -> bool {
    id.starts_with("t1_") && id.len() <= 32 && id[3..].bytes().all(|b| b.is_ascii_alphanumeric())
}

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
    let mut fresh = HashMap::new();
    let mut order = Vec::new();
    for comment in page {
        if comment.id == requested_parent || !valid_id(&comment.id)
            || (comment.parent_id != thread.id && !valid_id(&comment.parent_id))
            || comment.body.chars().count() > 3000 {
            return Err("comment page contains an invalid comment identity".into());
        }
        if fresh.contains_key(&comment.id) {
            return Err("comment page contains duplicate comment IDs".into());
        }
        order.push(comment.id.clone());
        fresh.insert(comment.id.clone(), comment);
    }
    for comment in fresh.values() {
        if let Some(cached) = thread.comments.iter().find(|cached| cached.id == comment.id) {
            if cached.parent_id != comment.parent_id {
                return Err("comment page changes a cached comment parent".into());
            }
        }
    }
    let mut known: HashSet<String> = thread.comments.iter().map(|c| c.id.clone()).collect();
    known.extend(fresh.keys().cloned());
    for comment in fresh.values() {
        let mut ancestor = comment.parent_id.as_str();
        let mut seen = HashSet::new();
        let mut branch = ancestor == requested_parent;
        while ancestor != thread.id {
            if !seen.insert(ancestor) || !known.contains(ancestor) {
                return Err("comment page contains unresolved or cyclic ancestry".into());
            }
            if ancestor == requested_parent { branch = true; }
            ancestor = fresh.get(ancestor).map(|c| c.parent_id.as_str())
                .or_else(|| thread.comments.iter().find(|c| c.id == ancestor).map(|c| c.parent_id.as_str()))
                .ok_or("comment page contains an unresolved parent")?;
        }
        if ancestor == requested_parent { branch = true; }
        if !branch { return Err("comment page returned a comment outside requested branch".into()); }
    }
    // Build and validate a candidate first: errors never partially modify the cache.
    let mut candidate = Thread {
        id: thread.id.clone(), subreddit: thread.subreddit.clone(), title: thread.title.clone(),
        body: thread.body.clone(), captured_at: thread.captured_at,
        comments: thread.comments.iter().map(|c| fresh.remove(&c.id).unwrap_or_else(|| Comment {
            id: c.id.clone(), parent_id: c.parent_id.clone(), body: c.body.clone(),
            author: c.author.clone(), author_flair: c.author_flair.clone(),
        })).collect(),
        missing: thread.missing.clone(), permalink: thread.permalink.clone(), link_url: thread.link_url.clone(),
        thumbnail_url: thread.thumbnail_url.clone(), flair: thread.flair.clone(), source: thread.source.clone(),
        comments_status: thread.comments_status.clone(), comment_count: thread.comment_count,
        media_urls: thread.media_urls.clone(),
    };
    let mut added = 0;
    for id in order {
        if let Some(comment) = fresh.remove(&id) { candidate.comments.push(comment); added += 1; }
    }
    if candidate.comments.len() > 10_000 { return Err("merged discussion exceeds 10000 cached comments".into()); }
    let loaded: HashSet<&str> = candidate.comments.iter().map(|c| c.id.as_str()).collect();
    candidate.missing.retain(|id| !loaded.contains(id.as_str()));
    if !candidate.comments.is_empty() && candidate.comments_status.is_none() {
        candidate.comments_status = Some("partial_proxy".into());
    }
    candidate.validate()?;
    *thread = candidate;
    Ok(added)
}

fn valid_id(id: &str) -> bool {
    id.starts_with("t1_") && id.len() <= 32 && id[3..].bytes().all(|b| b.is_ascii_alphanumeric())
}

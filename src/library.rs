//! Shared library view used by the desktop commands and CLI.
use crate::{Cache, Result, SearchHit};
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Serialize)]
pub struct LibraryState {
    pub groups: Vec<crate::organization::SubredditGroup>,
    pub items: Vec<serde_json::Value>,
}

pub fn list(root: &Path) -> Result<LibraryState> {
    let cache = Cache::open(root.join("cache.sqlite"))?;
    cache.expire_post_cache((crate::diagnostics::now_ms() / 1000) as i64)?;
    let mut items = Vec::new();
    for item in cache.saved_items()? {
        let Some(mut thread) = cache.read(&item.id)? else { continue };
        let media = crate::linked_content::cached_assets(&root.join("media"), &thread)
            .or_else(|| crate::media::cached_assets_no_touch(&root.join("media"), &thread))
            .unwrap_or_default();
        let mut value = serde_json::to_value(item)?;
        value["cached_comments"] = serde_json::json!(thread.comments.len());
        thread.body = thread.body.chars().take(2000).collect();
        thread.comments.clear();
        thread.missing.clear();
        value["thread"] = serde_json::to_value(thread)?;
        value["media"] = serde_json::to_value(media)?;
        items.push(value);
    }
    Ok(LibraryState { groups: cache.groups()?, items })
}

pub fn search(root: &Path, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
    let cache = Cache::open(root.join("cache.sqlite"))?;
    cache.expire_post_cache((crate::diagnostics::now_ms() / 1000) as i64)?;
    cache.search_library(query, limit)
}

pub fn state(root: &Path) -> Result<serde_json::Value> {
    Ok(serde_json::to_value(list(root)?)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn list_and_search_share_saved_library_fixture() {
        let root = std::env::temp_dir().join(format!(
            "hrungnir-library-test-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos(),
        ));
        std::fs::create_dir(&root).unwrap();
        let cache = Cache::open(root.join("cache.sqlite")).unwrap();
        let thread = crate::Thread {
            id: "t3_fixture".into(), subreddit: "test".into(), title: "fixture title".into(),
            body: "fixture body".into(), captured_at: 1, comments: vec![crate::Comment {
                id: "t1_anchor".into(), parent_id: "t3_fixture".into(), body: "anchor phrase".into(),
                source_parent_id: None, author: None, author_flair: None,
                ..Default::default()
            }], missing: vec![], permalink: None, link_url: None, thumbnail_url: None,
            flair: None, source: None, comments_status: None, comment_count: None, media_urls: vec![],
        };
        let mut cache = cache;
        cache.import(&thread, 1_000_000).unwrap();
        cache.save_item("t3_fixture", "post", "Fixture collection", true).unwrap();
        let listed = list(&root).unwrap();
        let hit = search(&root, "anchor phrase", 100).unwrap();
        assert_eq!(listed.items[0]["id"], "t3_fixture");
        assert_eq!(listed.items[0]["collection"], "Fixture collection");
        assert_eq!(hit[0].id, "t3_fixture");
        assert_eq!(hit[0].comment_id.as_deref(), Some("t1_anchor"));
        std::fs::remove_dir_all(root).unwrap();
    }
}

//! Parser for Reddit's current web-component layout. Old Reddit now redirects,
//! and the classic preference on www is no longer honored, so listings, posts
//! and search are read from the server-rendered `shreddit-*` markup. Like the
//! classic parser it only reads inert markup; no script is executed.
use crate::{
    browsing::PageCapture,
    reddit_html::{body_text, decode, resolve, selector, text},
    Comment, Result, Thread,
};
use scraper::{ElementRef, Html};
use std::collections::{HashMap, HashSet, VecDeque};
use url::Url;

pub const MAX_THREADS: usize = 25;
const MAX_COMMENTS: usize = 300;
const MAX_COMMENT_BODY_BYTES: usize = 350_000;
const MAX_FOCUSED_PERMALINK_BYTES: usize = 2048;
const MAX_SEARCH_TARGET_BYTES: usize = 4096;
const MAX_SEARCH_CAPTURE_BYTES: usize = 500_000;

fn focused_comment_url(input: &str, post_id: &str, focus_id: &str) -> Option<Url> {
    let url = Url::parse(input).ok()?;
    // Url normalizes away empty userinfo as well as the default HTTPS port.
    let (_, after_scheme) = input.split_once(':')?;
    let authority = after_scheme
        .trim_start_matches(|c: char| c <= ' ' || c == '/' || c == '\\')
        .split(['/', '\\', '?', '#'])
        .next()?;
    if url.scheme() != "https"
        || url.host_str() != Some("www.reddit.com")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || authority.contains('@')
    {
        return None;
    }
    let mut url = url;
    url.set_fragment(None);
    let path = url.path().strip_suffix('/').unwrap_or(url.path());
    let parts: Vec<_> = path.split('/').take(8).collect();
    let &["", "r", subreddit, "comments", post, "comment", focus] = parts.as_slice() else {
        return None;
    };
    (crate::browsing::subreddit_url(subreddit).is_ok()
        && [post, focus]
            .into_iter()
            .all(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()))
        && post_id.strip_prefix("t3_") == Some(post)
        && focus_id.strip_prefix("t1_") == Some(focus))
    .then_some(url)
}

/// Source-rendered child permalink targets, keyed by their owning comment.
pub fn focused_comment_targets(document: &Html, post_id: &str) -> HashMap<String, String> {
    let mut targets = HashMap::new();
    for comment in document
        .select(&selector("shreddit-comment[thingid]"))
        .take(MAX_COMMENTS)
    {
        let value = comment.value();
        if value.attr("postid") != Some(post_id) {
            continue;
        }
        let (Some(id), Some(href)) = (value.attr("thingid"), value.attr("permalink")) else {
            continue;
        };
        if href.len() > MAX_FOCUSED_PERMALINK_BYTES {
            continue;
        }
        if let Some(url) = focused_comment_url(&format!("https://www.reddit.com{href}"), post_id, id)
        {
            targets.insert(id.to_owned(), url.to_string());
        }
    }
    targets
}

type RawCommentParents<'a> = HashMap<&'a str, Vec<Option<&'a str>>>;

fn raw_comment_parents<'a>(markers: &'a [ElementRef<'_>]) -> RawCommentParents<'a> {
    // Raw markers carry ancestry even without a body. Keep every parent link
    // so duplicate markers cannot hide a cycle or a conflicting parent.
    let mut parents: RawCommentParents<'a> = HashMap::new();
    for marker in markers {
        let marker = marker.value();
        if let Some(id) = marker.attr("thingid") {
            parents.entry(id).or_default().push(marker.attr("parentid"));
        }
    }
    parents
}

fn focused_ancestor_ids<'a>(
    parents: &RawCommentParents<'a>,
    post_id: &str,
    focus_id: &str,
) -> Result<HashSet<&'a str>> {
    fn has_cycle<'a>(
        id: &'a str,
        parents: &RawCommentParents<'a>,
        active: &mut HashSet<&'a str>,
        seen: &mut HashSet<&'a str>,
    ) -> bool {
        if active.contains(id) {
            return true;
        }
        if !seen.insert(id) {
            return false;
        }
        active.insert(id);
        if let Some(links) = parents.get(id) {
            for &parent in links.iter().flatten() {
                if has_cycle(parent, parents, active, seen) {
                    return true;
                }
            }
        }
        active.remove(id);
        false
    }

    // The marker limit bounds recursion.
    if has_cycle(focus_id, parents, &mut HashSet::new(), &mut HashSet::new()) {
        return Err("Focused comment response had cyclic ancestry".into());
    }

    // Only the focus's unambiguous parent chain can count as context. Do not
    // let conflicting duplicate links turn unrelated comments into ancestors.
    let mut ancestors = HashSet::new();
    let mut current = focus_id;
    while let Some((&parent, duplicates)) =
        parents.get(current).and_then(|links| links.split_first())
    {
        if duplicates.iter().any(|&link| link != parent) {
            return Err("Focused comment response had conflicting parent links".into());
        }
        if parent.is_some_and(|id| id.starts_with("t3_") && id != post_id) {
            return Err("Focused comment response had unusable ancestry".into());
        }
        let Some(parent) = parent.filter(|id| id.starts_with("t1_")) else {
            break;
        };
        ancestors.insert(parent);
        current = parent;
    }
    Ok(ancestors)
}

fn validate_focused_descendant_links(parents: &RawCommentParents<'_>, focus_id: &str) -> Result<()> {
    // Walk outward by every raw link, not by the first body-bearing marker.
    // An ID is in scope if any of its links connects it to the focus branch.
    let mut children: HashMap<_, Vec<_>> = HashMap::new();
    for (&id, links) in parents {
        if id == focus_id || !id.starts_with("t1_") {
            continue;
        }
        for &parent in links.iter().flatten().filter(|id| id.starts_with("t1_")) {
            children.entry(parent).or_default().push(id);
        }
    }

    let mut seen = HashSet::new();
    let mut pending = vec![focus_id];
    while let Some(parent) = pending.pop() {
        for &child in children.get(parent).into_iter().flatten() {
            if seen.insert(child) {
                if parents[child].iter().any(|&link| link != Some(parent)) {
                    return Err("Focused comment response had conflicting parent links".into());
                }
                pending.push(child);
            }
        }
    }
    Ok(())
}

/// Parse a bounded focused-comment response as a parent-first delta of the requested branch.
pub fn parse_focused_comment_page(
    response: crate::response_capture::CapturedResponse,
    post_id: &str,
    focus_id: &str,
    target: &str,
) -> Result<Vec<Comment>> {
    let mismatch = "Focused comment response did not match the requested branch";
    let requested = focused_comment_url(target, post_id, focus_id).ok_or(mismatch)?;
    let captured = focused_comment_url(&response.url, post_id, focus_id).ok_or(mismatch)?;
    if captured != requested || response.bytes.len() > 8 * 1024 * 1024 {
        return Err(mismatch.into());
    }
    let html = decode(&response)?;
    let document = Html::parse_document(&html);
    let comments: Vec<_> = document
        .select(&selector("shreddit-comment[thingid]"))
        .take(MAX_COMMENTS + 1)
        .collect();
    if comments.len() > MAX_COMMENTS {
        return Err("Focused comment response exceeded its comment limit".into());
    }
    if !comments.iter().any(|c| c.value().attr("thingid") == Some(focus_id))
        || comments
            .iter()
            .any(|c| c.value().attr("postid").is_some_and(|id| id != post_id))
    {
        return Err("Focused comment response had unusable ancestry".into());
    }
    let parents = raw_comment_parents(&comments);
    let ancestors = focused_ancestor_ids(&parents, post_id, focus_id)?;
    validate_focused_descendant_links(&parents, focus_id)?;
    let mut thread = Thread {
        id: post_id.to_owned(),
        subreddit: String::new(),
        title: String::new(),
        body: String::new(),
        captured_at: 0,
        comments: Vec::new(),
        missing: Vec::new(),
        permalink: None,
        link_url: None,
        thumbnail_url: None,
        flair: None,
        source: None,
        comments_status: None,
        comment_count: None,
        media_urls: Vec::new(),
    };
    collect_comments_inner(&document, &mut thread, false);
    let mut children: HashMap<String, Vec<Comment>> = HashMap::new();
    for comment in thread.comments {
        if comment.id != focus_id {
            children
                .entry(comment.parent_id.clone())
                .or_default()
                .push(comment);
        }
    }
    let Some(replies) = children.remove(focus_id) else {
        if children
            .values()
            .flatten()
            .any(|comment| !ancestors.contains(comment.id.as_str()))
        {
            return Err("Focused response had no usable descendants".into());
        }
        return Ok(Vec::new());
    };

    // Walk breadth-first in source order among siblings. Children only become
    // eligible once their parent's body fits in the budget.
    let mut pending = VecDeque::from(replies);
    let mut budget = 0;
    let mut descendants = Vec::new();
    while let Some(comment) = pending.pop_front() {
        budget += comment.body.len();
        if budget > MAX_COMMENT_BODY_BYTES {
            break;
        }
        if let Some(replies) = children.remove(comment.id.as_str()) {
            pending.extend(replies);
        }
        descendants.push(comment);
    }
    Ok(descendants)
}

pub fn is_modern(document: &Html) -> bool {
    document
        .select(&selector(
            "shreddit-post, shreddit-comment-tree, \
             [data-testid=\"search-sdui-post\"], \
             [data-testid=\"search-post-with-content-preview\"], \
             search-results-page-tabs",
        ))
        .next()
        .is_some()
}

/// A server-rendered listing holds only a few posts and names the read-only
/// request that returns the rest.
pub fn more_posts_url(document: &Html, listing: &Url) -> Option<String> {
    let listing_parts: Vec<_> = listing.path().trim_matches('/').split('/').collect();
    let popular_hot_listing =
        listing_parts.len() == 3 && listing_parts[..] == ["r", "popular", "hot"];
    document
        .select(&selector("faceplate-partial[slot=\"load-after\"][src]"))
        .filter_map(|partial| {
            let url = Url::parse("https://www.reddit.com")
                .ok()?
                .join(partial.value().attr("src")?)
                .ok()?;
            (crate::browsing::listing_partial_path(url.path(), url.query())
                && (!crate::browsing::popular_feed_partial_path(url.path(), url.query())
                    || popular_hot_listing))
                .then(|| format!("{}?{}", url.path(), url.query().unwrap_or_default()))
        })
        .next()
}

pub(crate) fn search_continuation_matches(search: &Url, url: &Url) -> bool {
    !search.path().starts_with("//")
        && url.as_str().len() <= MAX_SEARCH_TARGET_BYTES
        && url.origin() == search.origin()
        && url.fragment().is_none()
        && crate::browsing::search_partial_matches(search, url)
}

fn search_cursor(url: &Url) -> Option<std::borrow::Cow<'_, str>> {
    // Only called after validation has established a unique, nonempty cursor.
    url.query_pairs()
        .find_map(|(key, value)| (key == "cursor").then_some(value))
}

fn search_more_url(
    document: &Html,
    search: &Url,
    continuation: Option<&Url>,
) -> Result<Option<String>> {
    let current_cursor = continuation.and_then(search_cursor);
    let base = continuation.unwrap_or(search);
    let mut saw_current = false;
    let mut next: Option<(String, String)> = None;
    // The historical native search parser used faceplate-partial[src],
    // including fragments that echo their own cursor around another partial.
    // Do not infer a target from a button, link or last post ID.
    for partial in document.select(&selector("faceplate-partial[src]")) {
        let marker = partial.value();
        if marker
            .attr("method")
            .is_some_and(|method| !method.eq_ignore_ascii_case("get"))
        {
            continue;
        }
        let Some(url) = marker
            .attr("src")
            .filter(|src| src.len() <= MAX_SEARCH_TARGET_BYTES && !src.trim().is_empty())
            .and_then(|src| base.join(src).ok())
            .filter(|url| search_continuation_matches(search, url))
        else {
            continue;
        };
        let Some(cursor) = search_cursor(&url) else {
            continue;
        };
        let cursor_value: &str = &cursor;
        if current_cursor.as_deref() == Some(cursor_value) {
            saw_current = true;
            continue;
        }
        if next
            .as_ref()
            .is_some_and(|(previous, _)| previous.as_str() != cursor_value)
        {
            // Conflicting markers make a fragment unusable for merging, but
            // on the initial document only the continuation is unusable.
            return if continuation.is_some() {
                Err("Search response contained ambiguous next cursors".into())
            } else {
                Ok(None)
            };
        }
        // Repeated markers with the same decoded cursor are one target. Keep
        // the last marker as in the source parser, without rewriting its query.
        next = Some((
            cursor.into_owned(),
            url[url::Position::BeforePath..].to_owned(),
        ));
    }
    if saw_current && next.is_none() {
        return Err("Search continuation did not advance".into());
    }
    Ok(next.map(|(_, target)| target))
}

fn permalink_parts(permalink: &Url) -> Option<(String, String)> {
    let parts: Vec<_> = permalink.path().trim_matches('/').split('/').collect();
    if !(4..=6).contains(&parts.len())
        || parts[0] != "r"
        || parts[2] != "comments"
        || crate::browsing::subreddit_url(parts[1]).is_err()
        || parts[3].is_empty()
        || !parts[3].bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return None;
    }
    Some((parts[1].to_owned(), format!("t3_{}", parts[3])))
}

fn listing_subreddit(base: &Url) -> String {
    if base.path().starts_with("/r/") {
        base.path().split('/').nth(2).unwrap_or_default().to_owned()
    } else {
        String::new()
    }
}

fn accepts(subreddit: &str, actual: &str) -> bool {
    subreddit.is_empty() || crate::browsing::listing_scope_matches(subreddit, actual)
}

fn nearest<'a>(node: ElementRef<'a>, tag: &str) -> Option<ElementRef<'a>> {
    node.ancestors()
        .filter_map(ElementRef::wrap)
        .find(|ancestor| ancestor.value().name() == tag)
}

fn media_urls(post: ElementRef<'_>, base: &Url) -> Vec<String> {
    let usable = |url: &String| {
        url.len() <= 2048
            && Url::parse(url).is_ok_and(|url| {
                url.host_str().is_some_and(crate::media::media_candidate_host)
            })
    };
    let mut direct = Vec::new();
    let mut previews = Vec::new();
    let mut add = |value: Option<&str>| {
        let Some(url) = value.and_then(|value| resolve(base, value)).filter(usable) else {
            return;
        };
        let target = if url.starts_with("https://preview.redd.it/") {
            &mut previews
        } else {
            &mut direct
        };
        if !target.contains(&url) {
            target.push(url);
        }
    };
    // Videos and galleries expose their files inside the media container.
    for media in post.select(&selector(
        "[slot=\"post-media-container\"] img, [slot=\"post-media-container\"] source, \
         [slot=\"post-media-container\"] video, shreddit-player",
    )) {
        add(media.value().attr("src"));
    }
    // An image post's own address is the original and is kept as the link, so a
    // downscaled preview is only worth downloading when nothing better exists.
    let original_is_link = post
        .value()
        .attr("content-href")
        .and_then(|href| resolve(base, href))
        .filter(usable)
        .is_some();
    let mut urls = if !direct.is_empty() {
        direct
    } else if original_is_link {
        Vec::new()
    } else {
        previews
    };
    urls.truncate(4);
    urls
}

fn thread_from_post(
    post: ElementRef<'_>,
    base: &Url,
    subreddit: &str,
    on_post_page: bool,
) -> Option<Thread> {
    let value = post.value();
    let id = value.attr("id").filter(|id| id.starts_with("t3_"))?;
    // Promotions are separate elements, but never trust one that is labelled.
    if value
        .attrs()
        .any(|(name, _)| name.contains("promoted") || name == "ad-id")
    {
        return None;
    }
    let title: String = value
        .attr("post-title")
        .map(|title| title.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|title| !title.is_empty())?
        .chars()
        .take(1000)
        .collect();
    let mut permalink = Url::parse(&resolve(base, value.attr("permalink")?)?).ok()?;
    let (actual_subreddit, permalink_id) = permalink_parts(&permalink)?;
    if permalink_id != id || !accepts(subreddit, &actual_subreddit) {
        return None;
    }
    permalink.set_host(Some("www.reddit.com")).ok()?;
    permalink.set_query(None);
    permalink.set_fragment(None);
    let comment_count = value
        .attr("comment-count")
        .and_then(|count| count.parse::<u64>().ok());
    let body_node = post
        .select(&selector("[slot=\"text-body\"] .md, shreddit-post-text-body .md"))
        .next();
    Some(Thread {
        id: id.to_owned(),
        subreddit: actual_subreddit,
        title,
        body: body_node
            .map(|body| body_text(body, base, if on_post_page { 16000 } else { 2000 }))
            .unwrap_or_default(),
        captured_at: 0,
        comments: Vec::new(),
        missing: Vec::new(),
        permalink: Some(permalink.to_string()),
        link_url: value.attr("content-href").and_then(|href| resolve(base, href)),
        thumbnail_url: post
            .select(&selector("[slot=\"thumbnail\"] img[src]"))
            .next()
            .and_then(|image| image.value().attr("src"))
            .and_then(|src| resolve(base, src))
            .filter(|url| crate::link_preview::thumbnail_url(url).is_some()),
        flair: post
            .select(&selector("shreddit-post-flair"))
            .next()
            .map(|flair| text(flair, 120))
            .filter(|flair| !flair.is_empty()),
        source: Some("proxy".into()),
        comments_status: Some(
            if on_post_page && comment_count == Some(0) {
                "empty_confirmed"
            } else {
                "not_loaded"
            }
            .into(),
        ),
        comment_count,
        media_urls: media_urls(post, base),
    })
}

fn collect_comments(document: &Html, thread: &mut Thread) {
    collect_comments_inner(document, thread, true);
}

fn collect_comments_inner(document: &Html, thread: &mut Thread, detail_page: bool) {
    let post_id = thread.id.clone();
    let mut budget = 0;
    for comment in document
        .select(&selector("shreddit-comment[thingid]"))
        .take(MAX_COMMENTS)
    {
        let Some(comment_id) = comment
            .value()
            .attr("thingid")
            .filter(|id| id.starts_with("t1_"))
        else {
            continue;
        };
        if comment.value().attr("postid").is_some_and(|post| post != post_id) {
            continue;
        }
        // Replies are nested inside their parent: only the comment's own body
        // belongs to it.
        let body = comment
            .select(&selector("[slot=\"comment\"]"))
            .find(|body| {
                nearest(*body, "shreddit-comment")
                    .and_then(|owner| owner.value().attr("thingid"))
                    == Some(comment_id)
            })
            .map(|body| text(body, 3000))
            .unwrap_or_default();
        if body.is_empty() || thread.comments.iter().any(|existing| existing.id == comment_id) {
            continue;
        }
        // Focused parsing budgets the branch only after resolving its membership.
        if detail_page {
            budget += body.len();
            if budget > MAX_COMMENT_BODY_BYTES {
                break;
            }
        }
        thread.comments.push(Comment {
            id: comment_id.into(),
            parent_id: comment
                .value()
                .attr("parentid")
                .filter(|parent| parent.starts_with("t1_"))
                .unwrap_or(if detail_page { &post_id } else { "" })
                .to_owned(),
            body,
            author: comment
                .value()
                .attr("author")
                .map(|author| author.chars().take(100).collect::<String>())
                .filter(|author| !author.is_empty()),
            author_flair: None,
        });
    }
    if detail_page {
        let ids: HashSet<_> = thread.comments.iter().map(|comment| comment.id.clone()).collect();
        for comment in &mut thread.comments {
            if comment.parent_id != post_id && !ids.contains(&comment.parent_id) {
                comment.parent_id = post_id.clone();
            }
        }
    }
    if !thread.comments.is_empty() {
        thread.comments_status = Some("partial_proxy".into());
    }
}

fn search_threads(document: &Html, base: &Url, scope: &str) -> Vec<Thread> {
    let mut threads: Vec<Thread> = Vec::new();
    // Reddit currently renders one full SDUI result plus additional lightweight
    // preview cards on global search pages. Both carry the same post-title
    // links, so validate through the permalink and deduplicate by fullname.
    for result in document.select(&selector(
        "[data-testid=\"search-sdui-post\"], [data-testid=\"search-post-with-content-preview\"]",
    )) {
        // Keep a 26th unique row as an overflow sentinel, so the caller
        // cannot advance past otherwise valid results that were dropped.
        if threads.len() > MAX_THREADS {
            break;
        }
        let Some(link) = result
            .select(&selector(
                "a[data-testid=\"post-title-text\"][href], a[data-testid=\"post-title\"][href]",
            ))
            .next()
        else {
            continue;
        };
        let Some(mut permalink) = link
            .value()
            .attr("href")
            .and_then(|href| resolve(base, href))
            .filter(|url| crate::browsing::reddit_url(url))
            .and_then(|href| Url::parse(&href).ok())
        else {
            continue;
        };
        let Some((subreddit, id)) = permalink_parts(&permalink) else {
            continue;
        };
        if !scope.is_empty() && !scope.eq_ignore_ascii_case(&subreddit) {
            continue;
        }
        if result
            .value()
            .attr("data-thingid")
            .is_some_and(|declared| declared != id)
            || threads.iter().any(|thread| thread.id == id)
        {
            continue;
        }
        let title = {
            let visible = text(link, 1000);
            if visible.is_empty() {
                link.value().attr("aria-label").map(|label| label.chars().take(1000).collect()).unwrap_or_default()
            } else {
                visible
            }
        };
        if title.is_empty() {
            continue;
        }
        if permalink.set_host(Some("www.reddit.com")).is_err() {
            continue;
        }
        permalink.set_query(None);
        permalink.set_fragment(None);
        threads.push(Thread {
            id,
            subreddit,
            title,
            body: String::new(),
            captured_at: 0,
            comments: Vec::new(),
            missing: Vec::new(),
            link_url: Some(permalink.to_string()),
            permalink: Some(permalink.to_string()),
            thumbnail_url: None,
            flair: None,
            source: Some("proxy".into()),
            comments_status: Some("not_loaded".into()),
            comment_count: None,
            media_urls: Vec::new(),
        });
    }
    threads
}

/// Parse a search document or a fragment whose service URL was already
/// validated by reddit_html. All rows are attributed to the parent search.
pub(crate) fn parse_search(
    document: &Html,
    search: &Url,
    continuation: Option<&Url>,
) -> Result<PageCapture> {
    // A doubled leading slash can pass the existing path grammar while
    // bypassing the literal /r/ prefix used to detect a community restriction.
    if search.path().starts_with("//") {
        return Err("Invalid public search path".into());
    }
    crate::browsing::validate_search_url(search)?;
    let scope = listing_subreddit(search);
    // Initial aggregate searches historically accepted rows from any community.
    // The fragment parser still requires a literal community match and cannot
    // safely page through such results.
    let aggregate_initial =
        continuation.is_none() && crate::browsing::is_aggregate_subreddit(&scope);
    let row_scope = if aggregate_initial { "" } else { scope.as_str() };
    let threads = search_threads(document, search, row_scope);
    let row_overflow = threads.len() > MAX_THREADS;
    if row_overflow && continuation.is_some() {
        return Err("Search response exceeded the 25-post page limit".into());
    }
    // A recognized first page may have zero results. There is no evidence for
    // an empty terminal fragment, so require a result before ending pagination.
    if threads.is_empty()
        && (continuation.is_some()
            || document
                .select(&selector("search-results-page-tabs, search-sort-dropdown-menu"))
                .next()
                .is_none())
    {
        return Err("Response did not contain public search results".into());
    }
    let mut page = PageCapture {
        url: search.to_string(),
        scroll_y: 0.0,
        threads: Vec::new(),
        layout: Some("modern".into()),
        layout_preference: None,
        more_url: None,
    };
    let mut truncated = row_overflow;
    if continuation.is_some() {
        page.threads = threads;
    } else {
        // An initial document can still supply an ordered prefix, but must
        // not advance beyond rows we could not return.
        for thread in threads.into_iter().take(MAX_THREADS) {
            page.threads.push(thread);
            if serde_json::to_vec(&page)?.len() > MAX_SEARCH_CAPTURE_BYTES {
                page.threads.pop();
                if page.threads.is_empty() {
                    return Err("Search response is too large".into());
                }
                truncated = true;
                break;
            }
        }
    }
    if !truncated && !aggregate_initial {
        page.more_url = search_more_url(document, search, continuation)?;
    }
    if serde_json::to_vec(&page)?.len() > MAX_SEARCH_CAPTURE_BYTES {
        return Err("Search response is too large".into());
    }
    page.validate()?;
    Ok(page)
}

pub fn parse(
    document: &Html,
    base: &Url,
    searching: bool,
    post_id: Option<&str>,
) -> Result<PageCapture> {
    if searching {
        return parse_search(document, base, None);
    }
    let mut page = PageCapture {
        url: base.to_string(),
        scroll_y: 0.0,
        threads: Vec::new(),
        layout: Some("modern".into()),
        layout_preference: None,
        more_url: None,
    };
    let subreddit = listing_subreddit(base);
    for post in document.select(&selector("shreddit-post")) {
        if page.threads.len() >= MAX_THREADS {
            break;
        }
        // A post page also lists related posts; only the opened one counts.
        if post_id.is_some_and(|wanted| post.value().attr("id") != Some(wanted)) {
            continue;
        }
        let Some(mut thread) = thread_from_post(post, base, &subreddit, post_id.is_some()) else {
            continue;
        };
        if page.threads.iter().any(|existing| existing.id == thread.id) {
            continue;
        }
        if post_id == Some(thread.id.as_str()) {
            collect_comments(document, &mut thread);
        }
        page.threads.push(thread);
        if serde_json::to_vec(&page)?.len() > 500000 {
            page.threads.pop();
            break;
        }
    }
    if page.threads.is_empty() {
        return Err("Response did not contain public posts".into());
    }
    page.validate()?;
    Ok(page)
}

#[cfg(test)]
mod comment_count_tests {
    use super::*;

    #[test]
    fn reads_source_reported_total_without_treating_it_as_loaded_comments() {
        let document = Html::parse_document(
            r#"<shreddit-post id="t3_abc123" post-title="A post" permalink="/r/rust/comments/abc123/a_post/" comment-count="987"></shreddit-post>"#,
        );
        let base = Url::parse("https://www.reddit.com/r/rust/").unwrap();
        let post = document.select(&selector("shreddit-post")).next().unwrap();
        let thread = thread_from_post(post, &base, "rust", false).unwrap();
        assert_eq!(thread.comment_count, Some(987));
        assert!(thread.comments.is_empty());
        assert_eq!(thread.comments_status.as_deref(), Some("not_loaded"));
    }
}

/// Posts from the listing's follow-up fragment, attributed to the listing the
/// worker is acquiring. At most `limit` posts are returned.
pub fn parse_partial(document: &Html, listing: &Url, limit: usize) -> Result<PageCapture> {
    let subreddit = listing_subreddit(listing);
    let mut page = PageCapture {
        url: listing.to_string(),
        scroll_y: 0.0,
        threads: Vec::new(),
        layout: Some("modern".into()),
        layout_preference: None,
        more_url: None,
    };
    for post in document.select(&selector("shreddit-post")) {
        if page.threads.len() >= limit.min(MAX_THREADS + 1) {
            break;
        }
        let Some(thread) = thread_from_post(post, listing, &subreddit, false) else {
            continue;
        };
        if page.threads.iter().all(|existing| existing.id != thread.id) {
            page.threads.push(thread);
        }
    }
    page.more_url = more_posts_url(document, listing);
    if page.threads.len() > MAX_THREADS {
        return Err("Listing continuation exceeded the 25-post page limit".into());
    }
    if page.threads.is_empty() {
        return Err("Listing continuation had no posts".into());
    }
    if serde_json::to_vec(&page)?.len() > 500000 {
        return Err("Listing continuation is too large".into());
    }
    page.validate()?;
    Ok(page)
}

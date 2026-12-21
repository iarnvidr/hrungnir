//! Parser for Reddit's current web-component layout. Old Reddit now redirects,
//! and the classic preference on www is no longer honored, so listings, posts
//! and search are read from the server-rendered `shreddit-*` markup. Like the
//! classic parser it only reads inert markup; no script is executed.
use crate::{
    browsing::{
        search_marker_may_match, search_query_prefix, PageCapture, MAX_SEARCH_QUERY_BYTES,
        MAX_SEARCH_TARGET_BYTES,
    },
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
const MAX_SEARCH_CAPTURE_BYTES: usize = 500_000;
const MAX_SEARCH_TITLE_NODE_VISITS: usize = 16_384;
// Shared by all titles in one modern search response (not a per-row limit).
const MAX_SEARCH_TITLE_INPUT_CHARS: usize = 65_536;
const MAX_SEARCH_TITLE_CHARS: usize = 1000;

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

/// Bounded source-rendered permalinks, keyed by their unambiguous owner.
/// Callers must still check community, retained owner and query eligibility.
pub fn focused_comment_targets(document: &Html, post_id: &str) -> HashMap<String, String> {
    use crate::focused_branches::short_id;
    if short_id(post_id, "t3_").is_none() {
        return HashMap::new();
    }
    let mut seen = HashSet::new();
    let mut targets = HashMap::new();
    for comment in document
        .select(&selector("shreddit-comment[thingid]"))
        .take(MAX_COMMENTS)
    {
        let value = comment.value();
        let Some(id) = value.attr("thingid").filter(|id| short_id(id, "t1_").is_some()) else {
            continue;
        };
        // Even a bodyless, foreign-post or malformed duplicate is ambiguous.
        if !seen.insert(id) {
            targets.remove(id);
            continue;
        }
        let Some(href) = value.attr("permalink") else { continue };
        if value.attr("postid") != Some(post_id)
            || href.len() > MAX_FOCUSED_PERMALINK_BYTES
            || !href.starts_with("/r/")
            || href.bytes().any(|b| b.is_ascii_control() || matches!(b, b' ' | b'\\'))
        {
            continue;
        }
        // Do not turn a dot-segment or other URL normalization into a witness.
        let raw_path = href.split(['?', '#']).next().unwrap_or_default();
        if raw_path.split('/').any(|part| matches!(part, "." | "..")) {
            continue;
        }
        if let Some(url) = focused_comment_url(&format!("https://www.reddit.com{href}"), post_id, id)
        {
            if url.path() == raw_path {
                targets.insert(id.to_owned(), url.to_string());
            }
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
    // A branch document can carry comments without a shreddit-post. Only
    // consider the canonical updater a shell when there is no comment markup.
    let allow_canonical_shell = document.select(&selector("shreddit-comment")).next().is_none();
    if let Some(waiting) = crate::reddit_html::interim_page(&document, allow_canonical_shell) {
        return Err(format!("{}{waiting}", crate::reddit_html::INTERIM).into());
    }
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
    url.as_str().len() <= MAX_SEARCH_TARGET_BYTES
        && url.origin() == search.origin()
        && url.fragment().is_none()
        && crate::browsing::search_partial_matches(search, url)
}

fn search_cursor(url: &Url) -> Option<std::borrow::Cow<'_, str>> {
    // Only called after validation has established a unique, nonempty cursor.
    url.query_pairs()
        .find_map(|(key, value)| (key == "cursor").then_some(value))
}

// Keep the complete URL reference up to the query/fragment delimiter, and
// only complete query fields within budget. A truncated path is not a usable
// probe: normalization of the unseen suffix could change what it resolves to.
fn search_marker_probe(src: &str) -> Option<(&str, bool)> {
    let mut end = src.len().min(MAX_SEARCH_TARGET_BYTES);
    while !src.is_char_boundary(end) {
        end -= 1;
    }
    let prefix = &src[..end];
    let before_fragment = prefix.split('#').next().unwrap_or_default();
    let has_fragment = before_fragment.len() < prefix.len();
    if let Some((path, query)) = before_fragment.split_once('?') {
        if query.len() > MAX_SEARCH_QUERY_BYTES || (end < src.len() && !has_fragment) {
            let query = search_query_prefix(query);
            return Some((&prefix[..path.len() + 1 + query.len()], true));
        }
    }
    if end == src.len() {
        Some((src, false))
    } else if has_fragment {
        Some((&prefix[..before_fragment.len() + 1], false))
    } else {
        None
    }
}

fn search_more_url(
    document: &Html,
    search: &Url,
    continuation: Option<&Url>,
) -> Result<Option<String>> {
    const INVALID_NEXT: &str = "Search response contained an invalid next continuation";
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
        let Some(src) = marker.attr("src") else {
            continue;
        };
        let Some((probe, query_clipped)) = search_marker_probe(src) else {
            if continuation.is_some() {
                return Err(INVALID_NEXT.into());
            }
            continue;
        };
        let clipped = probe.len() != src.len();
        if (clipped && continuation.is_none()) || probe.trim().is_empty() {
            continue;
        }
        let Ok(url) = base.join(probe) else {
            // Any omitted bytes are after the complete URL reference's
            // query or fragment delimiter; they cannot fix a parse error.
            continue;
        };
        if clipped
            || probe.bytes().any(|byte| byte.is_ascii_control())
            || !search_continuation_matches(search, &url)
        {
            // A broken same-search loader (or a clipped target we cannot rule
            // out) is not evidence of exhaustion. Never follow the probe.
            if continuation.is_some()
                && url.origin() == search.origin()
                && search_marker_may_match(search, &url, query_clipped)
            {
                return Err(INVALID_NEXT.into());
            }
            continue;
        }
        let cursor = search_cursor(&url).expect("validated search continuation has a cursor");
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
        let (body, video_url) = comment
            .select(&selector("[slot=\"comment\"]"))
            .find(|body| {
                nearest(*body, "shreddit-comment")
                    .and_then(|owner| owner.value().attr("thingid"))
                    == Some(comment_id)
            })
            .map(crate::reddit_html::comment_text)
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
            source_parent_id: None,
            video_url,
            score: comment.value().attr("score").and_then(|n| n.parse().ok()),
            created: comment.value().attr("created").or_else(|| {
                comment.select(&selector("faceplate-timeago[ts], time[datetime]"))
                    .find(|time| nearest(*time, "shreddit-comment") == Some(comment))
                    .and_then(|time| time.attr("ts").or_else(|| time.attr("datetime")))
            }).filter(|s| !s.is_empty() && s.len() <= 40).map(str::to_owned),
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
        // Only record source evidence for an explicit, unambiguous parent
        // link. Bodyless and duplicate markers still count as evidence here.
        let markers: Vec<_> = document
            .select(&selector("shreddit-comment[thingid]"))
            .take(MAX_COMMENTS)
            .collect();
        let parents = raw_comment_parents(&markers);
        for comment in &mut thread.comments {
            if comment.parent_id != post_id && !ids.contains(&comment.parent_id) {
                let unambiguous = parents[comment.id.as_str()]
                    .iter()
                    .all(|&parent| parent == Some(comment.parent_id.as_str()));
                comment.display_at_root(&post_id, unambiguous);
            }
        }
    }
    if !thread.comments.is_empty() {
        thread.comments_status = Some("partial_proxy".into());
    }
}

struct SearchTitleBudget {
    remaining_visits: usize,
    remaining_input_chars: usize,
}

impl SearchTitleBudget {
    fn new(node_visits: usize, input_chars: usize) -> Self {
        Self {
            remaining_visits: node_visits,
            remaining_input_chars: input_chars,
        }
    }

    fn visit_node(&mut self) -> Option<()> {
        self.remaining_visits = self.remaining_visits.checked_sub(1)?;
        Some(())
    }

    /// `Some(None)` is end of input; `None` is a cutoff before a character read.
    fn read_char(&mut self, chars: &mut std::str::Chars<'_>) -> Option<Option<char>> {
        if chars.as_str().is_empty() {
            return Some(None);
        }
        self.remaining_input_chars = self.remaining_input_chars.checked_sub(1)?;
        Some(chars.next())
    }
}

/// None means the shared title budget ran out before the title was known.
fn search_title(link: ElementRef<'_>, budget: &mut SearchTitleBudget) -> Option<String> {
    let mut title = String::new();
    let mut remaining_output_chars = MAX_SEARCH_TITLE_CHARS;
    for node in link.descendants() {
        budget.visit_node()?;
        let Some(text) = node.value().as_text() else {
            continue;
        };
        // Match text(): join text nodes with spaces, collapse Unicode
        // whitespace, and then take the first MAX_SEARCH_TITLE_CHARS chars.
        let mut space_pending = !title.is_empty();
        let mut chars = text.chars();
        while let Some(ch) = budget.read_char(&mut chars)? {
            if ch.is_whitespace() {
                space_pending = !title.is_empty();
                continue;
            }
            if space_pending {
                title.push(' ');
                remaining_output_chars -= 1;
                if remaining_output_chars == 0 {
                    return Some(title);
                }
                space_pending = false;
            }
            title.push(ch);
            remaining_output_chars -= 1;
            if remaining_output_chars == 0 {
                return Some(title);
            }
        }
    }
    if title.is_empty() {
        if let Some(label) = link.value().attr("aria-label") {
            let mut chars = label.chars();
            while let Some(ch) = budget.read_char(&mut chars)? {
                title.push(ch);
                remaining_output_chars -= 1;
                if remaining_output_chars == 0 {
                    return Some(title);
                }
            }
        }
    }
    Some(title)
}

/// Returns the ordered rows and whether either shared title budget was exhausted.
fn search_threads(
    document: &Html,
    base: &Url,
    scope: &str,
    mut title_budget: SearchTitleBudget,
) -> (Vec<Thread>, bool) {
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
        // Charge every node visited (including the card root), not just
        // elements or matches. Share the budget across overlapping cards too.
        let mut link = None;
        for node in result.descendants() {
            if title_budget.visit_node().is_none() {
                return (threads, true);
            }
            // ElementRef::select only matched descendants, not the card itself.
            if node.id() == result.id() {
                continue;
            }
            if let Some(element) = ElementRef::wrap(node) {
                let value = element.value();
                if value.name() == "a"
                    && matches!(
                        value.attr("data-testid"),
                        Some("post-title-text" | "post-title")
                    )
                    && value.attr("href").is_some()
                {
                    link = Some(element);
                    break;
                }
            }
        }
        let Some(link) = link else {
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
        let Some(title) = search_title(link, &mut title_budget) else {
            return (threads, true);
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
    (threads, false)
}

/// Parse a search document or a fragment whose service URL was already
/// validated by reddit_html. All rows are attributed to the parent search.
pub(crate) fn parse_search(
    document: &Html,
    search: &Url,
    continuation: Option<&Url>,
) -> Result<PageCapture> {
    crate::browsing::validate_search_url(search)?;
    let scope = listing_subreddit(search);
    // Initial aggregate searches historically accepted rows from any community.
    // The fragment parser still requires a literal community match and cannot
    // safely page through such results.
    let aggregate_initial =
        continuation.is_none() && crate::browsing::is_aggregate_subreddit(&scope);
    let row_scope = if aggregate_initial { "" } else { scope.as_str() };
    let (threads, title_budget_exhausted) = search_threads(
        document,
        search,
        row_scope,
        SearchTitleBudget::new(MAX_SEARCH_TITLE_NODE_VISITS, MAX_SEARCH_TITLE_INPUT_CHARS),
    );
    let row_overflow = threads.len() > MAX_THREADS;
    // Only an initial page with a usable prefix may recover from a cutoff.
    if title_budget_exhausted && (continuation.is_some() || threads.is_empty()) {
        return Err("Search response exceeded its title scan limit".into());
    }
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
    let mut truncated = row_overflow || title_budget_exhausted;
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
mod search_title_tests {
    use super::*;

    #[test]
    fn title_discovery_and_text_share_one_node_budget() {
        let document = Html::parse_document(concat!(
            r#"<a data-testid="search-post-with-content-preview" href="/r/rust/comments/preview/story/">Preview</a>"#,
            r#"<div data-testid="search-sdui-post"><a data-testid="post-title" href="/r/rust/comments/first/story/">First</a></div>"#,
            r#"<div data-testid="search-sdui-post"><a data-testid="post-title" href="/r/rust/comments/second/story/">Second<span>story</span></a></div>"#,
        ));
        let search = Url::parse("https://www.reddit.com/search/?q=rust").unwrap();
        // Discovery costs two visits per card, even when the only link is
        // the card itself. Reading the two titles adds two and four visits.
        // A partially read title must not be included in the prefix.
        let (prefix, cutoff) =
            search_threads(&document, &search, "", SearchTitleBudget::new(11, 20));
        assert!(cutoff);
        assert_eq!(prefix.len(), 1);
        assert_eq!(prefix[0].title, "First");

        let (complete, cutoff) =
            search_threads(&document, &search, "", SearchTitleBudget::new(12, 20));
        assert!(!cutoff);
        assert_eq!(complete.len(), 2);
        assert_eq!(complete[0], prefix[0]);
        assert_eq!(complete[1].title, "Second story");
    }

    #[test]
    fn title_text_preserves_unicode_whitespace_and_character_truncation() {
        let prefix = format!("  Café\u{2003}{}", "é".repeat(MAX_SEARCH_TITLE_CHARS - 6));
        let document = Html::parse_fragment(&format!(
            r#"<a aria-label="Unused">{prefix}<span>story</span><!-- note --></a>"#,
        ));
        let link = document.select(&selector("a")).next().unwrap();
        // The first char of the span is inspected to decide whether to emit
        // the final separator, even though the char itself is not emitted.
        let mut budget = SearchTitleBudget::new(4, prefix.chars().count() + 1);
        let title = search_title(link, &mut budget).unwrap();
        assert_eq!(
            title,
            format!("Café {} ", "é".repeat(MAX_SEARCH_TITLE_CHARS - 6)),
        );
        assert_eq!(title, text(link, MAX_SEARCH_TITLE_CHARS));
        assert_eq!(budget.remaining_visits, 0);
        assert_eq!(budget.remaining_input_chars, 0); // No suffix was needed.
    }

    #[test]
    fn title_uses_the_aria_label_only_after_finishing_the_text_walk() {
        let document = Html::parse_fragment(r#"<a aria-label="  A story  "><!-- note --></a>"#);
        let link = document.select(&selector("a")).next().unwrap();
        let mut budget = SearchTitleBudget::new(1, 11);
        assert_eq!(search_title(link, &mut budget), None);
        let mut budget = SearchTitleBudget::new(2, 11);
        assert_eq!(search_title(link, &mut budget).as_deref(), Some("  A story  "));
    }

    #[test]
    fn title_input_budget_counts_trailing_unicode_whitespace() {
        let document = Html::parse_fragment("<a aria-label=\"Unused\">É \u{2003}</a>");
        let link = document.select(&selector("a")).next().unwrap();
        let mut budget = SearchTitleBudget::new(2, 2);
        assert_eq!(search_title(link, &mut budget), None);
        let mut budget = SearchTitleBudget::new(2, 3);
        assert_eq!(search_title(link, &mut budget).as_deref(), Some("É"));
        assert_eq!(budget.remaining_input_chars, 0);
    }

    #[test]
    fn title_input_budget_is_shared_across_visible_and_fallback_titles() {
        let document = Html::parse_document(concat!(
            r#"<div data-testid="search-sdui-post"><a data-testid="post-title" href="/r/rust/comments/first/story/">One</a></div>"#,
            "<div data-testid=\"search-sdui-post\"><a data-testid=\"post-title\" href=\"/r/rust/comments/second/story/\" aria-label=\" É \">\u{2003}</a></div>",
        ));
        let search = Url::parse("https://www.reddit.com/search/?q=rust").unwrap();
        // Three visible chars, one whitespace-only text char, and three
        // label chars. The unfinished label must not become a result.
        let (prefix, cutoff) =
            search_threads(&document, &search, "", SearchTitleBudget::new(12, 6));
        assert!(cutoff);
        assert_eq!(prefix.len(), 1);
        assert_eq!(prefix[0].title, "One");

        let (complete, cutoff) =
            search_threads(&document, &search, "", SearchTitleBudget::new(12, 7));
        assert!(!cutoff);
        assert_eq!(complete.len(), 2);
        assert_eq!(complete[0], prefix[0]);
        assert_eq!(complete[1].title, " É ");
    }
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

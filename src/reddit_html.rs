//! Reddit response parser for classic markup and, since Old Reddit stopped
//! being served, the current layout. No JavaScript execution or browser IPC.
use crate::{
    browsing::{classic_url, PageCapture},
    Comment, Result, Thread,
};
use scraper::{ElementRef, Html, Selector};
use std::io::Read;
use url::Url;

pub(crate) fn selector(value: &str) -> Selector {
    Selector::parse(value).expect("static selector")
}
pub(crate) fn text(node: ElementRef<'_>, limit: usize) -> String {
    node.text()
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(limit)
        .collect()
}

// A comment slot can contain a whole player, including its styles and error UI.
// Retain media-only parents so their replies still have a place in the tree.
pub(crate) fn comment_text(node: ElementRef<'_>) -> String {
    fn walk(node: ElementRef<'_>, out: &mut String, depth: usize) {
        if depth > 64 {
            return;
        }
        for child in node.children() {
            if out.len() >= 64_000 {
                return;
            }
            if let Some(el) = ElementRef::wrap(child) {
                match el.value().name() {
                    "script" | "style" | "template" | "noscript" | "shreddit-comment" => {}
                    "shreddit-player" | "shreddit-video" | "video" | "reddit-video" => {
                        // Keep a public Reddit video link when the HTML contains one.
                        // A bare player with no source still has replies and a permalink.
                        let source = el.attr("src").or_else(|| el.select(&selector("source[src]"))
                            .next().and_then(|source| source.attr("src")));
                        let clip = source.and_then(|s| s.strip_prefix("https://v.redd.it/"))
                            .and_then(|s| s.split(['/', '?', '#']).next())
                            .filter(|s| !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric()));
                        if let Some(id) = clip {
                            out.push_str(&format!(" https://v.redd.it/{id} "));
                        } else {
                            out.push_str(" [Video unavailable offline] ");
                        }
                    }
                    _ => walk(el, out, depth + 1),
                }
            } else if let scraper::Node::Text(value) = child.value() {
                out.push(' ');
                out.extend(value.chars().take(3000));
            }
        }
    }
    let mut raw = String::new();
    walk(node, &mut raw, 0);
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(3000)
        .collect()
}

#[test]
fn comment_player_chrome_is_not_authored_text() {
    let player = Html::parse_fragment(r#"<div>Replay <video><source src="https://v.redd.it/abc123/DASH_720.mp4"></video></div>"#);
    assert_eq!(comment_text(player.select(&selector("div")).next().unwrap()), "Replay https://v.redd.it/abc123");
    let html = Html::parse_fragment(
        r#"<div><code>.demo { color: red; }</code><style>hidden</style>
        <shreddit-player><style>.buffering-track-fill{}</style>
        Sorry, something went wrong when loading this video. View in app</shreddit-player>
        <p>Caption</p><script>hidden</script></div><div><video>error</video></div>"#,
    );
    let div = selector("div");
    let mut comments = html.select(&div);
    assert_eq!(
        comment_text(comments.next().unwrap()),
        ".demo { color: red; } [Video unavailable offline] Caption"
    );
    assert_eq!(comment_text(comments.next().unwrap()), "[Video unavailable offline]");
}

fn classic_comment_count(link: ElementRef<'_>) -> Option<u64> {
    let label = text(link, 100).trim().to_ascii_lowercase();
    if link.value().classes().any(|class| class == "empty") && label.is_empty() {
        return Some(0);
    }
    let number = label
        .strip_suffix(" comments")
        .or_else(|| label.strip_suffix(" comment"))?;
    let groups: Vec<_> = number.split(',').collect();
    if groups.is_empty()
        || groups[0].is_empty()
        || groups[0].len() > 3
        || !groups[0].bytes().all(|byte| byte.is_ascii_digit())
        || groups
            .iter()
            .skip(1)
            .any(|group| group.len() != 3 || !group.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return None;
    }
    number.replace(',', "").parse().ok()
}
pub(crate) fn resolve(base: &Url, input: &str) -> Option<String> {
    let mut url = base.join(input).ok()?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    url.set_fragment(None);
    Some(url.to_string())
}

// Keep paragraph boundaries and link destinations when converting Reddit's
// self-post HTML to inert text. The reader never executes source markup.
pub(crate) fn body_text(node: ElementRef<'_>, base: &Url, limit: usize) -> String {
    fn walk(node: ElementRef<'_>, base: &Url, out: &mut String, depth: usize) {
        if depth > 40 || out.len() > 64_000 {
            return;
        }
        for child in node.children() {
            if let Some(element) = ElementRef::wrap(child) {
                let tag = element.value().name();
                if matches!(tag, "script" | "style" | "nav") {
                    continue;
                }
                if matches!(tag, "p" | "li" | "blockquote" | "h1" | "h2" | "h3" | "br") {
                    out.push('\n');
                }
                walk(element, base, out, depth + 1);
                if tag == "a" {
                    if let Some(url) = element.value().attr("href").and_then(|href| resolve(base, href)) {
                        if text(element, 2048) != url {
                            out.push_str(&format!(" ({url})"));
                        }
                    }
                }
                if matches!(tag, "p" | "li" | "blockquote" | "h1" | "h2" | "h3") {
                    out.push('\n');
                }
            } else if let scraper::Node::Text(value) = child.value() {
                out.push_str(value);
            }
        }
    }
    let mut raw = String::new();
    walk(node, base, &mut raw, 0);
    raw.lines().map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty()).collect::<Vec<_>>().join("\n\n")
        .chars().take(limit).collect()
}

/// Responses that carry no content yet but are a normal step towards it: the
/// browser solves Reddit's verification page, or its script moves a post opened
/// without its title slug to the canonical address. Callers wait instead of
/// failing the acquisition.
pub const INTERIM: &str = "Waiting for Reddit to continue: ";

pub fn is_interim(error: &str) -> bool {
    error.starts_with(INTERIM)
}

pub(crate) fn decode(response: &crate::response_capture::CapturedResponse) -> Result<String> {
    let mut decoded = Vec::new();
    match response.encoding.as_str() {
        "" | "identity" => decoded = response.bytes.clone(),
        "gzip" => {
            flate2::read::GzDecoder::new(response.bytes.as_slice())
                .take(8 * 1024 * 1024 + 1)
                .read_to_end(&mut decoded)?;
        }
        _ => return Err("Unsupported source content encoding".into()),
    }
    if decoded.len() > 8 * 1024 * 1024 {
        return Err("Decompressed source exceeds 8 MiB".into());
    }
    Ok(String::from_utf8(decoded).map_err(|error| error.utf8_error())?)
}

pub(crate) fn interim_page(document: &Html, post: bool) -> Option<&'static str> {
    if document
        .select(&selector("form input[name=\"js_challenge\"]"))
        .next()
        .is_some()
    {
        return Some("verification page");
    }
    (post
        && document.select(&selector("shreddit-post")).next().is_none()
        && document.select(&selector("#canonical-url-updater")).next().is_some())
    .then_some("post address redirect")
}

/// Parse a captured focused-comment document without changing detail parsing.
pub fn parse_focused_comment_page(
    response: crate::response_capture::CapturedResponse,
    post_id: &str,
    focus_id: &str,
    target: &str,
) -> Result<Vec<crate::Comment>> {
    crate::reddit_modern::parse_focused_comment_page(response, post_id, focus_id, target)
}

/// Posts from the follow-up fragment a modern listing requests for itself.
pub fn parse_listing_partial(
    response: crate::response_capture::CapturedResponse,
    listing_url: &str,
    limit: usize,
) -> Result<PageCapture> {
    let mut listing = Url::parse(&classic_url(listing_url)?)?;
    listing.set_query(None);
    if !crate::browsing::is_listing_partial_url(&response.url) {
        return Err("Response was not a public listing continuation".into());
    }
    let continuation = Url::parse(&response.url)?;
    if crate::browsing::popular_feed_partial_path(continuation.path(), continuation.query()) {
        let parts: Vec<_> = listing.path().trim_matches('/').split('/').collect();
        if parts.len() != 3
            || parts[0] != "r"
            || !parts[1].eq_ignore_ascii_case("popular")
            || parts[2] != "hot"
        {
            return Err("Popular feed continuation did not match the active listing".into());
        }
    }
    let html = decode(&response)?;
    crate::reddit_modern::parse_partial(&Html::parse_document(&html), &listing, limit)
}

/// Parse a captured modern search fragment under its parent search URL.
/// The service URL must match the canonical search scope; it is not a page URL.
/// A valid fragment with no relevant marker has no `more_url`. An invalid
/// same-search target or an echoed cursor alone is an error. Callers must
/// separately match the captured cursor to the particular request they are awaiting.
pub fn parse_search_partial(
    response: crate::response_capture::CapturedResponse,
    search_url: &str,
) -> Result<PageCapture> {
    if response.url.len() > crate::browsing::MAX_SEARCH_TARGET_BYTES {
        return Err("Search continuation response URL exceeds its byte limit".into());
    }
    let search = Url::parse(&classic_url(search_url)?)?;
    let continuation =
        Url::parse(&response.url).map_err(|_| "Invalid search continuation response URL")?;
    if continuation.as_str().len() > crate::browsing::MAX_SEARCH_TARGET_BYTES {
        return Err("Search continuation response URL exceeds its byte limit".into());
    }
    if !crate::reddit_modern::search_continuation_matches(&search, &continuation) {
        return Err("Response was not a continuation of the active public search".into());
    }
    let html = decode(&response)?;
    let document = Html::parse_document(&html);
    if let Some(waiting) = interim_page(&document, false) {
        return Err(format!("{INTERIM}{waiting}").into());
    }
    crate::reddit_modern::parse_search(&document, &search, Some(&continuation))
}

#[cfg(test)]
mod search_fragment_tests {
    use super::*;

    const PARENT: &str = "https://www.reddit.com/search/?q=rust";
    const TARGET: &str = "https://www.reddit.com/svc/shreddit/search/?q=rust&sort=relevance&t=all&cursor=next";

    fn response(url: String) -> crate::response_capture::CapturedResponse {
        crate::response_capture::CapturedResponse {
            generation: 1,
            url,
            encoding: "identity".into(),
            bytes: br#"<div data-testid="search-sdui-post"><a data-testid="post-title-text" href="/r/rust/comments/a/story/">Result</a></div>"#.to_vec(),
        }
    }

    #[test]
    fn bounds_the_raw_response_url_before_normalizing_it() {
        let limit = crate::browsing::MAX_SEARCH_TARGET_BYTES;
        let at_limit = format!("{}{TARGET}", " ".repeat(limit - TARGET.len()));
        // URL parsing discards leading spaces, so checking only the parsed
        // length would make both responses equivalent to the valid target.
        assert_eq!(Url::parse(&at_limit).unwrap().as_str(), TARGET);
        assert!(parse_search_partial(response(at_limit.clone()), PARENT).is_ok());
        let too_long = format!(" {at_limit}");
        assert_eq!(Url::parse(&too_long).unwrap().as_str(), TARGET);
        assert_eq!(
            parse_search_partial(response(too_long), PARENT).err().unwrap().to_string(),
            "Search continuation response URL exceeds its byte limit"
        );
    }

    #[test]
    fn bounds_the_parsed_response_url_after_percent_encoding() {
        let (path, query) = TARGET.split_once('?').unwrap();
        let limit = crate::browsing::MAX_SEARCH_TARGET_BYTES;
        let padded = |suffix: &str| {
            format!("{path}{}?{query}{suffix}", "/".repeat(limit - TARGET.len() - 6))
        };
        let at_limit = padded("é");
        assert!(at_limit.len() < limit);
        assert_eq!(Url::parse(&at_limit).unwrap().as_str().len(), limit);
        assert!(parse_search_partial(response(at_limit), PARENT).is_ok());
        let too_long = padded("éa");
        assert!(too_long.len() < limit);
        assert_eq!(Url::parse(&too_long).unwrap().as_str().len(), limit + 1);
        assert_eq!(
            parse_search_partial(response(too_long), PARENT).err().unwrap().to_string(),
            "Search continuation response URL exceeds its byte limit"
        );
    }
}

#[cfg(test)]
mod classic_comment_count_tests {
    use super::*;

    #[test]
    fn accepts_exact_classic_counts_and_rejects_compact_labels() {
        let document = Html::parse_fragment(
            "<a>1,234 comments</a><a>1.2k comments</a><a>0 comments</a><a class=\"empty\"></a>",
        );
        let links: Vec<_> = document.select(&selector("a")).collect();
        assert_eq!(classic_comment_count(links[0]), Some(1234));
        assert_eq!(classic_comment_count(links[1]), None);
        assert_eq!(classic_comment_count(links[2]), Some(0));
        assert_eq!(classic_comment_count(links[3]), Some(0));
    }
}

/// Bounded structural evidence for a native search response; it stores no HTML,
/// result text, request query, cookies, or signed URLs.
pub fn search_response_structure(
    response: &crate::response_capture::CapturedResponse,
) -> Result<serde_json::Value> {
    let html = decode(response)?;
    let document = Html::parse_document(&html);
    let count = |css: &str| document.select(&selector(css)).take(5000).count();
    let mut testids = std::collections::BTreeMap::<String, usize>::new();
    let cards: Vec<_> = document
        .select(&selector("[data-testid=\"search-sdui-post\"]"))
        .take(100)
        .collect();
    let preview_cards: Vec<_> = document
        .select(&selector(
            "[data-testid=\"search-post-with-content-preview\"]",
        ))
        .take(100)
        .collect();
    let title_selector = selector(
        "a[data-testid=\"post-title-text\"][href], a[data-testid=\"post-title\"][href]",
    );
    let mut card_testids = std::collections::BTreeMap::<String, usize>::new();
    for card in &cards {
        for node in card.select(&selector("[data-testid]")).take(500) {
            if let Some(testid) = node.value().attr("data-testid") {
                *card_testids.entry(testid.chars().take(80).collect()).or_default() += 1;
            }
        }
    }
    let response_base = Url::parse(&response.url)?;
    let preview_card_paths: Vec<Vec<String>> = preview_cards
        .iter()
        .map(|card| {
            card.select(&title_selector)
                .filter_map(|link| {
                    link.value()
                        .attr("href")
                        .and_then(|href| response_base.join(href).ok())
                        .map(|url| url.path().to_owned())
                })
                .take(4)
                .collect()
        })
        .collect();
    for node in document.select(&selector("[data-testid]")).take(5000) {
        if let Some(testid) = node.value().attr("data-testid") {
            if testid.contains("search") || testid.contains("pagination") || testid.contains("post-title") {
                *testids.entry(testid.chars().take(80).collect()).or_default() += 1;
            }
        }
    }
    Ok(serde_json::json!({
        "html_bytes":html.len(),
        "search_result_cards":count("[data-testid=\"search-sdui-post\"]"),
        "search_result_title_links":count("a[data-testid=\"post-title-text\"][href], a[data-testid=\"post-title\"][href]"),
        "search_card_title_links":cards.iter().map(|card| card.select(&title_selector).count()).sum::<usize>(),
        "search_card_testids":card_testids,
        "search_preview_cards":preview_cards.len(),
        "search_preview_card_title_links":preview_cards.iter().map(|card| card.select(&title_selector).count()).sum::<usize>(),
        "search_preview_card_paths":preview_card_paths,
        "shreddit_posts":count("shreddit-post"),
        "results_page_tabs":count("search-results-page-tabs"),
        "sort_dropdowns":count("search-sort-dropdown-menu"),
        "next_links_or_buttons":count("a[rel=\"next\"], button[aria-label*=\"Next\"], button[aria-label*=\"next\"]"),
        "listing_continuations":count("faceplate-partial[slot=\"load-after\"][src]"),
        "search_testids":testids,
    }))
}

/// Bounded path-only evidence for the aggregate popular listing in a native
/// debug probe. Query values and page content are deliberately omitted.
pub fn popular_listing_response_structure(
    response: &crate::response_capture::CapturedResponse,
) -> Result<serde_json::Value> {
    let html = decode(response)?;
    let document = Html::parse_document(&html);
    let base = Url::parse(&response.url)?;
    let mut continuations = Vec::new();
    for partial in document
        .select(&selector("faceplate-partial[slot=\"load-after\"][src]"))
        .take(20)
    {
        let Some(url) = partial
            .value()
            .attr("src")
            .and_then(|src| base.join(src).ok())
        else {
            continue;
        };
        let mut query_keys: Vec<_> = url
            .query_pairs()
            .map(|(key, _)| key.into_owned())
            .collect();
        query_keys.sort();
        query_keys.dedup();
        let mut fields = std::collections::BTreeMap::<String, Vec<String>>::new();
        for (key, value) in url.query_pairs() {
            fields
                .entry(key.into_owned())
                .or_default()
                .push(value.into_owned());
        }
        let first = |key: &str| fields.get(key).and_then(|values| values.first());
        let numeric_fields = ["adDistance", "ad_posts_served", "distance"]
            .iter()
            .all(|key| {
                fields.get(*key).is_none_or(|values| {
                    values.len() == 1
                        && values[0]
                            .bytes()
                            .all(|byte| byte.is_ascii_digit())
                })
            });
        continuations.push(serde_json::json!({
            "path":url.path(),
            "query_keys":query_keys,
            "query_bytes":url.query().map(str::len).unwrap_or(0),
            "query_value_lengths":fields.iter().map(|(key, values)| (key, values.iter().map(String::len).collect::<Vec<_>>())).collect::<std::collections::BTreeMap<_, _>>(),
            "sort_value":first("sort"),
            "sort_is_hot":first("sort").is_some_and(|value| value.eq_ignore_ascii_case("hot")),
            "cursor_nonempty":first("cursor").is_some_and(|value| !value.is_empty()),
            "session_nonempty":first("navigationSessionId").is_some_and(|value| !value.is_empty()),
            "numeric_fields":numeric_fields,
            "accepted_by_current_gate":crate::browsing::listing_partial_path(url.path(), url.query()),
        }));
    }
    Ok(serde_json::json!({
        "listing_path":base.path(),
        "html_bytes":html.len(),
        "server_rendered_posts":document.select(&selector("shreddit-post")).take(500).count(),
        "continuation_count":continuations.len(),
        "continuations":continuations,
    }))
}

/// The intact native parser result, paired with the transport generation.
/// No JSON/IPC type can construct or attach an observation to a page.
pub struct NativePage {
    pub(crate) page: PageCapture,
    pub(crate) observation: Option<crate::focused_branches::Observation>,
    generation: u64,
}

impl NativePage {
    pub fn page(&self) -> &PageCapture { &self.page }
    pub fn generation(&self) -> u64 { self.generation }
}

pub fn parse(response: crate::response_capture::CapturedResponse) -> Result<PageCapture> {
    Ok(parse_page(response, false)?.page)
}

pub fn parse_native(response: crate::response_capture::CapturedResponse) -> Result<NativePage> {
    parse_page(response, true)
}

/// A Reddit shell for an abbreviated discussion URL may specify a title slug.
/// Only accept an ordinary thread on the same origin, community and post ID.
#[derive(Debug)]
pub struct PostTitlePath {
    pub from: String,
    pub path: String,
}

impl std::fmt::Display for PostTitlePath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{INTERIM}post address redirect")
    }
}

impl std::error::Error for PostTitlePath {}

fn post_title_path(document: &Html, base: &Url) -> Option<PostTitlePath> {
    let source = crate::app_links::parse(base.as_str())?;
    if source.kind != "post" || source.anchor.is_some() { return None; }
    let marker = document.select(&selector("#canonical-url-updater[value]")).next()?;
    let target = base.join(marker.value().attr("value")?).ok()?;
    let post = crate::app_links::parse(target.as_str())?;
    if target.origin() != base.origin() || post.id != source.id
        || post.subreddit != source.subreddit || post.anchor.is_some()
        || target.path() == base.path() || target.path().trim_matches('/').split('/').count() != 5
    {
        return None;
    }
    Some(PostTitlePath { from: base.path().into(), path: target.path().into() })
}

#[test]
fn post_title_updates_are_bound_to_the_initial_discussion() {
    let base = Url::parse("https://www.reddit.com/r/rust/comments/abc123/").unwrap();
    let update = |s: &str| post_title_path(&Html::parse_document(&format!(
        r#"<div id="canonical-url-updater" value="{s}"></div>"#
    )), &base);
    assert_eq!(update("/r/Rust/comments/abc123/learn/?utm_source=test").unwrap().path,
        "/r/Rust/comments/abc123/learn/");
    for bad in ["https://evil.example/r/rust/comments/abc123/learn/",
        "/r/rust/comments/different/learn/", "/r/other/comments/abc123/learn/",
        "/r/rust/comments/abc123/learn/comment/"] {
        assert!(update(bad).is_none());
    }
}

/// A listing shell can advertise the community's canonical capitalization
/// without serving any rows. Only the name, never a remote URL, is reused.
#[derive(Debug)]
pub struct ListingCase {
    pub path: String,
    pub name: String,
}

impl std::fmt::Display for ListingCase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Reddit returned the canonical community spelling")
    }
}

impl std::error::Error for ListingCase {}

fn listing_case(document: &Html, base: &Url) -> Option<ListingCase> {
    let segments: Vec<_> = base.path().trim_matches('/').split('/').collect();
    if !matches!(segments.as_slice(), ["r", _, "hot" | "new" | "top" | "rising"])
        || document.select(&selector("shreddit-post, .thing.link")).next().is_some()
    {
        return None;
    }
    let marker = document.select(&selector("#canonical-url-updater[value]")).next()?;
    let target = base.join(marker.value().attr("value")?).ok()?;
    if target.origin() != base.origin() || !crate::browsing::reddit_url(target.as_str())
        || !target.path().eq_ignore_ascii_case(base.path())
    {
        return None;
    }
    let name = target.path().split('/').nth(2)?;
    (name != segments[1]).then(|| ListingCase {
        path: base.path().to_owned(),
        name: name.to_owned(),
    })
}

pub fn parse_native_listing_partial(
    response: crate::response_capture::CapturedResponse,
    listing_url: &str,
    limit: usize,
) -> Result<NativePage> {
    let generation = response.generation;
    let page = parse_listing_partial(response, listing_url, limit)?;
    Ok(NativePage { page, observation: None, generation })
}

fn parse_page(response: crate::response_capture::CapturedResponse, native: bool) -> Result<NativePage> {
    let mut base = Url::parse(&classic_url(&response.url)?)?;
    let generation = response.generation;
    if !crate::browsing::public_content_path(base.path()) {
        return Err("Only public listing and post response paths are captured".into());
    }
    let searching = crate::browsing::search_path(base.path());
    if !searching {
        base.set_query(None);
    }
    let subreddit = if base.path().starts_with("/r/") {
        base.path().split('/').nth(2).unwrap_or_default().to_owned()
    } else {
        String::new()
    };
    let post_id = base
        .path()
        .contains("/comments/")
        .then(|| base.path().split('/').nth(4).map(|id| format!("t3_{id}")))
        .flatten();
    let html = decode(&response)?;
    let document = Html::parse_document(&html);
    if let Some(waiting) = interim_page(&document, post_id.is_some()) {
        if native && waiting == "post address redirect" {
            if let Some(title) = post_title_path(&document, &base) {
                return Err(Box::new(title));
            }
        }
        return Err(format!("{INTERIM}{waiting}").into());
    }
    if native && !searching && post_id.is_none() {
        if let Some(spelling) = listing_case(&document, &base) {
            return Err(Box::new(spelling));
        }
    }
    if crate::reddit_modern::is_modern(&document) {
        let mut page =
            crate::reddit_modern::parse(&document, &base, searching, post_id.as_deref())?;
        if !searching && post_id.is_none() {
            page.more_url = crate::reddit_modern::more_posts_url(&document, &base);
            if base.path().starts_with("/r/popular/")
                && page.more_url.is_none()
                && document
                    .select(&selector("faceplate-partial[slot=\"load-after\"][src]"))
                    .next()
                    .is_some()
            {
                return Err(
                    "Popular listing exposed an unsupported continuation route or query".into(),
                );
            }
        }
        let observation = if native && !searching && post_id.is_some() {
            page.threads.first().and_then(|thread| {
                crate::focused_branches::Observation::from_detail(&document, &response.url, thread)
            })
        } else {
            None
        };
        return Ok(NativePage { page, observation, generation });
    }
    let mut page = PageCapture {
        url: base.to_string(),
        scroll_y: 0.0,
        threads: Vec::new(),
        layout: Some("classic".into()),
        layout_preference: None,
        more_url: None,
    };
    let row_selector = selector(".thing.link[data-fullname], .search-result-link");
    let mut rows = document.select(&row_selector);
    for node in rows.by_ref().take(100) {
        if page.threads.len() >= 25 {
            break;
        }
        if node
            .value()
            .classes()
            .any(|class| matches!(class, "promoted" | "promotedlink"))
            || node.value().attr("data-promoted") == Some("true")
        {
            continue;
        }
        let Some(title) = node.select(&selector("a.title, a.search-title")).next() else {
            continue;
        };
        let title_text = text(title, 1000);
        if title_text.is_empty() {
            continue;
        }
        let comments_link = node
            .select(&selector("a.comments, a.search-comments"))
            .next();
        let candidate_permalink = comments_link
            .and_then(|link| link.value().attr("href"))
            .and_then(|href| resolve(&base, href))
            .or_else(|| {
                node.value()
                    .attr("data-permalink")
                    .and_then(|href| resolve(&base, href))
            })
            .or_else(|| {
                if searching {
                    title
                        .value()
                        .attr("href")
                        .and_then(|href| resolve(&base, href))
                } else {
                    node.value()
                        .attr("data-fullname")
                        .filter(|id| id.starts_with("t3_"))
                        .and_then(|id| {
                            resolve(&base, &format!("/r/{subreddit}/comments/{}/", &id[3..]))
                        })
                }
            });
        let Some(permalink) = candidate_permalink.filter(|url| crate::browsing::reddit_url(url))
        else {
            continue;
        };
        let mut permalink = Url::parse(&permalink)?;
        let parts: Vec<_> = permalink.path().trim_matches('/').split('/').collect();
        if !(4..=6).contains(&parts.len())
            || parts[0] != "r"
            || parts[2] != "comments"
            || crate::browsing::subreddit_url(parts[1]).is_err()
            || parts[3].is_empty()
            || !parts[3].bytes().all(|b| b.is_ascii_alphanumeric())
        {
            continue;
        }
        let actual_subreddit = parts[1].to_owned();
        let id = format!("t3_{}", parts[3]);
        if (!subreddit.is_empty() && !matches!(subreddit.as_str(), "popular" | "all") && !actual_subreddit.eq_ignore_ascii_case(&subreddit))
            || node
                .value()
                .attr("data-fullname")
                .is_some_and(|declared| declared != id)
            || page.threads.iter().any(|thread| thread.id == id)
        {
            continue;
        }
        permalink.set_host(Some("www.reddit.com"))?;
        permalink.set_query(None);
        let link_url = node
            .select(&selector("a.search-link[href]"))
            .next()
            .unwrap_or(title)
            .value()
            .attr("href")
            .and_then(|href| resolve(&base, href));
        let thumbnail_url = node
            .select(&selector(
                "a.thumbnail img, .search-result-thumbnail img",
            ))
            .next()
            .and_then(|image| image.value().attr("data-src").or_else(|| image.value().attr("src")))
            .and_then(|src| resolve(&base, src))
            .filter(|url| crate::link_preview::thumbnail_url(url).is_some());
        let empty = comments_link.is_some_and(|link| {
            link.value().classes().any(|class| class == "empty")
                || text(link, 100).trim_start().starts_with("0 comment")
        });
        let comment_count = comments_link.and_then(classic_comment_count);
        let mut media_urls = Vec::new();
        let mut collect_media = |media: ElementRef<'_>| {
            if let Some(url) = media
                .value()
                .attr("src")
                .and_then(|src| resolve(&base, src))
                .filter(|url| {
                    url.len() <= 2048
                        && Url::parse(url).is_ok_and(|url| {
                            url.host_str()
                                .is_some_and(crate::media::media_candidate_host)
                        })
                })
            {
                if media_urls.len() < 4 && !media_urls.contains(&url) {
                    media_urls.push(url);
                }
            }
        };
        // Listing thumbnails and flair are decorations, not downloaded content.
        for media in node.select(&selector(".expando video[src], .expando source[src], .expando img[src], .usertext-body .md img[src]")) {
            collect_media(media);
        }
        for expando in node.select(&selector(".expando[data-cachedhtml], .expando[data-cached-html], .expando [data-cachedhtml], .expando [data-cached-html]")) {
            if let Some(markup) = expando
                .value()
                .attr("data-cachedhtml")
                .or_else(|| expando.value().attr("data-cached-html"))
            {
                let fragment = Html::parse_fragment(markup);
                for media in fragment.select(&selector("video[src],source[src],img[src]")) {
                    collect_media(media);
                }
            }
        }
        let mut thread = Thread {
            id: id.clone(),
            subreddit: actual_subreddit,
            title: title_text,
            body: node.select(&selector(".usertext-body .md, .search-result-body")).next()
                .map(|body| body_text(body, &base, if post_id.is_some() { 16000 } else { 2000 }))
                .filter(|body| !body.is_empty())
                .or_else(|| node.select(&selector("[data-cachedhtml], [data-cached-html]")).find_map(|expando| {
                    let markup = expando.value().attr("data-cachedhtml").or_else(|| expando.value().attr("data-cached-html"))?;
                    let fragment = Html::parse_fragment(markup);
                    fragment.select(&selector(".md")).next()
                        .map(|body| body_text(body, &base, 16000)).filter(|body| !body.is_empty())
                }))
                .unwrap_or_default(),
            captured_at: 0,
            comments: Vec::new(),
            missing: Vec::new(),
            permalink: Some(permalink.to_string()),
            link_url,
            thumbnail_url,
            flair: node.select(&selector(".linkflairlabel, .link-flair-text")).next()
                .map(|flair| text(flair, 120)).filter(|flair| !flair.is_empty()),
            source: Some("proxy".into()),
            comments_status: Some(
                if empty && post_id.is_some() {
                    "empty_confirmed"
                } else {
                    "not_loaded"
                }
                .into(),
            ),
            comment_count,
            media_urls,
        };
        if post_id.as_deref() == Some(id.as_str()) {
            let mut budget = 0;
            let markers: Vec<_> = document
                .select(&selector(".thing.comment[data-fullname]"))
                .take(300)
                .collect();
            let mut seen = std::collections::HashSet::new();
            let mut duplicates = std::collections::HashSet::new();
            for marker in &markers {
                if let Some(fullname) = marker.value().attr("data-fullname") {
                    if !seen.insert(fullname) {
                        duplicates.insert(fullname);
                    }
                }
            }
            for comment in markers.iter().copied() {
                let Some(comment_id) = comment
                    .value()
                    .attr("data-fullname")
                    .filter(|id| id.starts_with("t1_"))
                else {
                    continue;
                };
                let body = comment
                    .select(&selector(".usertext-body .md"))
                    .find(|body| {
                        body.ancestors()
                            .filter_map(ElementRef::wrap)
                            .find(|ancestor| {
                                ancestor.value().classes().any(|class| class == "comment")
                            })
                            .and_then(|ancestor| ancestor.value().attr("data-fullname"))
                            == Some(comment_id)
                    })
                    .map(comment_text)
                    .unwrap_or_default();
                if body.is_empty() {
                    continue;
                }
                budget += body.len();
                if budget > 350000 {
                    break;
                }
                let parent_id = comment
                    .ancestors()
                    .skip(1)
                    .filter_map(ElementRef::wrap)
                    .find(|parent| parent.value().classes().any(|class| class == "comment"))
                    .and_then(|parent| parent.value().attr("data-fullname"))
                    .unwrap_or(&id)
                    .to_owned();
                if !thread
                    .comments
                    .iter()
                    .any(|existing| existing.id == comment_id)
                {
                    thread.comments.push(Comment {
                        id: comment_id.into(),
                        parent_id,
                        source_parent_id: None,
                        score: comment.attr("data-score").and_then(|n| n.parse().ok()),
                        created: comment.select(&selector("time[datetime]")).find(|time| {
                            time.ancestors().filter_map(ElementRef::wrap)
                                .find(|ancestor| ancestor.value().classes().any(|class| class == "comment")) == Some(comment)
                        }).and_then(|time| time.attr("datetime"))
                            .filter(|s| !s.is_empty() && s.len() <= 40).map(str::to_owned),
                        body,
                        author: comment.select(&selector(".author")).find(|node| {
                            node.ancestors().filter_map(ElementRef::wrap)
                                .find(|ancestor| ancestor.value().classes().any(|class| class == "comment"))
                                .and_then(|ancestor| ancestor.value().attr("data-fullname")) == Some(comment_id)
                        }).map(|node| text(node, 100)).filter(|value| !value.is_empty()),
                        author_flair: comment.select(&selector(".flair")).find(|node| {
                            node.ancestors().filter_map(ElementRef::wrap)
                                .find(|ancestor| ancestor.value().classes().any(|class| class == "comment"))
                                .and_then(|ancestor| ancestor.value().attr("data-fullname")) == Some(comment_id)
                        }).map(|node| {
                            node.value().attr("title").map(str::to_owned).filter(|value| !value.is_empty())
                                .unwrap_or_else(|| text(node, 120)).chars().take(120).collect()
                        }).filter(|value: &String| !value.is_empty()),
                    });
                }
            }
            let ids: std::collections::HashSet<_> = thread
                .comments
                .iter()
                .map(|comment| comment.id.clone())
                .collect();
            for comment in &mut thread.comments {
                if comment.parent_id != id && !ids.contains(&comment.parent_id) {
                    comment.display_at_root(&id, !duplicates.contains(comment.id.as_str()));
                }
            }
            if !thread.comments.is_empty() {
                thread.comments_status = Some("partial_proxy".into());
            } else if document.select(&selector(".commentarea .noresults, .commentarea .no-comments")).next().is_some() {
                thread.comments_status = Some("empty_confirmed".into());
            }
        }
        page.threads.push(thread);
        if serde_json::to_vec(&page)?.len() > 500000 {
            page.threads.pop();
            // No layout marker can turn a dropped first search row into an empty result.
            if searching && page.threads.is_empty() {
                return Err("Classic search response is too large".into());
            }
            break;
        }
    }
    // Reaching the scan limit is only a cutoff if a candidate was left unread.
    if searching && page.threads.is_empty() && rows.next().is_some() {
        return Err("Classic search response exceeded its row scan limit".into());
    }
    if page.threads.is_empty()
        && !(searching
            && document
                .select(&selector(
                    ".search-result-listing, .searchpane, .search-result-group",
                ))
                .next()
                .is_some())
    {
        // A sort dropdown identifies a modern search shell only as a fallback
        // when there are neither classic rows nor a recognized classic container.
        if searching
            && document
                .select(&selector("search-sort-dropdown-menu"))
                .next()
                .is_some()
        {
            let page = crate::reddit_modern::parse_search(&document, &base, None)?;
            return Ok(NativePage { page, observation: None, generation });
        }
        return Err("Response did not contain classic public posts".into());
    }
    page.validate()?;
    Ok(NativePage { page, observation: None, generation })
}

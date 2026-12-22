use crate::{Result, Thread};
use serde::{Deserialize, Serialize};
use url::Url;

/// Only these server-side rankings are generated for a discussion download.
/// Keep URLs used for cache identity and comment permalinks query-free.
pub fn comment_sort_query(sort: &str) -> Option<&'static str> {
    match sort {
        "top" => Some("sort=top&limit=500"),
        "new" => Some("sort=new&limit=500"),
        "old" => Some("sort=old&limit=500"),
        "controversial" => Some("sort=controversial&limit=500"),
        "best" => Some("sort=confidence&limit=500"),
        _ => None,
    }
}

pub fn comment_sort_request(query: &str) -> bool {
    ["top", "new", "old", "controversial", "best"]
        .iter().any(|sort| comment_sort_query(sort) == Some(query))
}

pub fn sorted_discussion(input: &str, id: &str, sort: &str) -> Result<String> {
    let link = crate::app_links::parse(input)
        .filter(|link| link.kind == "post" && link.id.as_deref() == Some(id) && link.anchor.is_none())
        .ok_or("Expected the original Reddit discussion URL")?;
    let query = comment_sort_query(sort).ok_or("Unknown Reddit comment sort")?;
    Ok(format!("{}?{query}", link.url))
}

#[test]
fn discussion_download_is_bound_to_the_post_and_a_fixed_query() {
    let link = "https://www.reddit.com/r/rust/comments/abc123/story/";
    assert_eq!(sorted_discussion(&format!("{link}?utm_source=test"), "t3_abc123", "new").unwrap(),
        format!("{link}?sort=new&limit=500"));
    assert!(sorted_discussion(link, "t3_other", "top").is_err());
    assert!(sorted_discussion(link, "t3_abc123", "top&x=y").is_err());
    assert!(sorted_discussion(&format!("{link}commentid/"), "t3_abc123", "new").is_err());
    assert!(!comment_sort_request("sort=old&limit=500&extra=1"));
}

pub fn comments_ready(thread: &Thread) -> bool {
    thread.comments_status.as_deref() != Some("not_loaded")
        && (!thread.comments.is_empty()
            || thread.comments_status.as_deref() == Some("empty_confirmed"))
}

pub fn subreddit_url(input: &str) -> Result<String> {
    let trimmed = input.trim().trim_matches('/');
    let name = trimmed.strip_prefix("r/").unwrap_or(trimmed);
    if !(2..=21).contains(&name.len())
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err("Enter a subreddit name such as soccer or /r/soccer".into());
    }
    Ok(format!("https://www.reddit.com/r/{name}/"))
}

pub(crate) fn is_aggregate_subreddit(name: &str) -> bool {
    name.eq_ignore_ascii_case("all") || name.eq_ignore_ascii_case("popular")
}

/// Whether a captured thread belongs to the requested listing scope.
/// Reddit's `all` and `popular` listings contain posts from many communities.
pub fn listing_scope_matches(requested: &str, actual: &str) -> bool {
    let requested = requested.trim().trim_matches('/');
    let requested = requested.strip_prefix("r/").unwrap_or(requested);
    is_aggregate_subreddit(requested) || actual.eq_ignore_ascii_case(requested)
}

/// Select and order a listing response by the IDs returned for that request.
pub fn select_listing_threads(
    threads: Vec<Thread>,
    requested: &str,
    ids: &[String],
) -> Vec<Thread> {
    let ranks: std::collections::HashMap<_, _> = ids
        .iter()
        .enumerate()
        .map(|(rank, id)| (id.as_str(), rank))
        .collect();
    let mut threads: Vec<_> = threads
        .into_iter()
        .filter(|thread| {
            ranks.contains_key(thread.id.as_str())
                && listing_scope_matches(requested, &thread.subreddit)
        })
        .collect();
    threads.sort_by_key(|thread| ranks.get(thread.id.as_str()).copied());
    threads
}

pub fn listing_url(input: &str, sort: &str, period: &str) -> Result<String> {
    if !matches!(sort, "hot" | "new" | "top" | "rising")
        || !matches!(period, "hour" | "day" | "week" | "month" | "year" | "all")
    {
        return Err("Unknown subreddit sort or time period".into());
    }
    let mut url = Url::parse(&subreddit_url(input)?)?;
    url.set_path(&format!("{}{sort}/", url.path()));
    if sort == "top" {
        url.query_pairs_mut().append_pair("t", period);
    }
    Ok(url.to_string())
}

pub fn search_url(
    query: &str,
    subreddit: Option<&str>,
    sort: &str,
    period: &str,
) -> Result<String> {
    let query = query.trim();
    if query.is_empty()
        || query.chars().count() > 256
        || query.chars().any(char::is_control)
        || !matches!(sort, "relevance" | "new" | "top" | "comments")
        || !matches!(period, "hour" | "day" | "week" | "month" | "year" | "all")
    {
        return Err("Enter a search of 1–256 characters and a supported sort/time period".into());
    }
    let mut url = Url::parse(&match subreddit {
        Some(name) => format!("{}search/", subreddit_url(name)?),
        None => "https://www.reddit.com/search/".into(),
    })?;
    url.query_pairs_mut().append_pair("q", query);
    if subreddit.is_some() {
        url.query_pairs_mut().append_pair("restrict_sr", "on");
    }
    url.query_pairs_mut()
        .append_pair("sort", sort)
        .append_pair("t", period);
    Ok(url.to_string())
}

pub fn search_path(path: &str) -> bool {
    let Some(path) = path.strip_prefix('/') else {
        return false;
    };
    let parts: Vec<_> = path.trim_end_matches('/').split('/').take(4).collect();
    parts == ["search"]
        || (parts.len() == 3
            && parts[0] == "r"
            && parts[2] == "search"
            && subreddit_url(parts[1]).is_ok())
}

/// Form decoding alone accepts malformed escapes and replaces invalid UTF-8.
/// Validate the original bytes before using it for search identity comparisons.
fn strict_search_query(query: &str) -> bool {
    fn hex(byte: u8) -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    }

    if !query.as_bytes().contains(&b'%') {
        return true;
    }
    let mut decoded = Vec::with_capacity(query.len());
    let mut bytes = query.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let (Some(high), Some(low)) = (bytes.next().and_then(hex), bytes.next().and_then(hex))
            else {
                return false;
            };
            decoded.push(high << 4 | low);
        } else {
            decoded.push(byte);
        }
    }
    // '+' and the raw field delimiters are ASCII; they cannot join UTF-8
    // sequences across form components. Leave the actual form parsing alone.
    std::str::from_utf8(&decoded).is_ok()
}

/// Search captures keep their query: it identifies the active acquisition.
pub fn validate_search_url(url: &Url) -> Result<()> {
    if !search_path(url.path()) {
        return Err("Not a public Reddit search URL".into());
    }
    if !url.query().is_some_and(strict_search_query) {
        return Err("Invalid Reddit search query encoding".into());
    }
    let mut fields = std::collections::HashMap::new();
    for (key, value) in url.query_pairs() {
        if !matches!(key.as_ref(), "q" | "sort" | "t" | "restrict_sr")
            || fields
                .insert(key.into_owned(), value.into_owned())
                .is_some()
        {
            return Err("Unsupported or repeated Reddit search option".into());
        }
    }
    let scoped = url.path().starts_with("/r/");
    if (scoped && fields.get("restrict_sr").map(String::as_str) != Some("on"))
        || (!scoped && fields.contains_key("restrict_sr"))
    {
        return Err("Search scope does not match the community path".into());
    }
    search_url(
        fields.get("q").map(String::as_str).unwrap_or(""),
        if scoped {
            url.path().split('/').nth(2)
        } else {
            None
        },
        fields
            .get("sort")
            .map(String::as_str)
            .unwrap_or("relevance"),
        fields.get("t").map(String::as_str).unwrap_or("all"),
    )?;
    Ok(())
}

/// Bound the raw and parsed absolute URL of a search continuation.
pub const MAX_SEARCH_TARGET_BYTES: usize = 4096;
pub(crate) const MAX_SEARCH_QUERY_BYTES: usize = 2048;

/// The inspected part of an incomplete query, ending at a field delimiter.
pub(crate) fn search_query_prefix(query: &str) -> &str {
    let end = query.as_bytes()[..query.len().min(MAX_SEARCH_QUERY_BYTES)]
        .iter()
        .rposition(|&byte| byte == b'&')
        .map_or(0, |index| index + 1);
    &query[..end]
}

/// Validate Reddit's bounded search continuation query grammar.
pub fn search_partial_path(path: &str, query: Option<&str>) -> bool {
    let Some(path) = path.strip_prefix('/') else {
        return false;
    };
    let parts: Vec<_> = path.trim_end_matches('/').split('/').take(6).collect();
    let route_ok = parts == ["svc", "shreddit", "search"]
        || (parts.len() == 5
            && parts[0] == "svc"
            && parts[1] == "shreddit"
            && parts[2] == "r"
            && subreddit_url(parts[3]).is_ok()
            && parts[4] == "search");
    let Some(query) = query.filter(|query| !query.is_empty() && query.len() <= MAX_SEARCH_QUERY_BYTES)
    else {
        return false;
    };
    if !route_ok || !strict_search_query(query) {
        return false;
    }
    let mut fields = std::collections::HashMap::new();
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        if !matches!(key.as_ref(), "cursor" | "q" | "sort" | "t")
            || value.is_empty()
            || value.len() > 1024
            || value.chars().any(char::is_control)
            || fields.insert(key.into_owned(), value.into_owned()).is_some()
        {
            return false;
        }
    }
    fields.len() == 4
        && fields.get("cursor").is_some_and(|value| !value.is_empty())
        && fields.get("q").is_some_and(|value| !value.trim().is_empty() && value.chars().count() <= 256)
        && fields.get("sort").is_some_and(|value| matches!(value.as_str(), "relevance" | "new" | "top" | "comments"))
        && fields.get("t").is_some_and(|value| matches!(value.as_str(), "hour" | "day" | "week" | "month" | "year" | "all"))
}

/// Recognize an unusable loader under a validated search scope. Unlike
/// request validation, recognition looks past ASCII case in the community.
pub(crate) fn search_marker_may_match(scope: &Url, marker: &Url, query_clipped: bool) -> bool {
    fn community(path: &str) -> Option<&str> {
        path.strip_prefix("/r/")?.strip_suffix("/search")
    }

    let parent_path = scope.path().trim_end_matches('/');
    let Some(marker_path) = marker.path().trim_end_matches('/').strip_prefix("/svc/shreddit") else {
        return false;
    };
    if !public_reddit_origin(marker)
        || (parent_path != marker_path
            && !community(parent_path)
                .zip(community(marker_path))
                .is_some_and(|(parent, marker)| parent.eq_ignore_ascii_case(marker)))
    {
        return false;
    }
    let query = marker.query().unwrap_or_default();
    if query.len() > MAX_SEARCH_QUERY_BYTES {
        search_identity_matches(scope, search_query_prefix(query), true)
    } else {
        search_identity_matches(scope, query, query_clipped)
    }
}

/// The caller supplies only complete fields, within the query budget. For a
/// clipped query a missing field is inconclusive; a conflicting one is not.
fn search_identity_matches(scope: &Url, query: &str, query_clipped: bool) -> bool {
    let requested: std::collections::HashMap<_, _> = scope.query_pairs().collect();
    let expected = [
        requested.get("q").map_or("", |value| value.as_ref()),
        requested.get("sort").map_or("relevance", |value| value.as_ref()),
        requested.get("t").map_or("all", |value| value.as_ref()),
    ];
    let mut matched = [false; 3];
    for field in query.split('&') {
        let Some((key, value)) = url::form_urlencoded::parse(field.as_bytes()).next() else {
            continue;
        };
        let index = match key.as_ref() {
            "q" => 0,
            "sort" => 1,
            "t" => 2,
            _ => continue,
        };
        // Identical repeats still identify the loader (but not a valid
        // request). Ignore malformed non-identity fields, not malformed or
        // conflicting occurrences of identity fields.
        if !strict_search_query(field) || value.as_ref() != expected[index] {
            return false;
        }
        matched[index] = true;
    }
    query_clipped || matched.into_iter().all(|field| field)
}

/// Check that a valid continuation is for the same search and community scope.
pub fn search_partial_matches(scope: &Url, continuation: &Url) -> bool {
    search_partial_path(continuation.path(), continuation.query())
        && continuation
            .path()
            .strip_prefix("/svc/shreddit")
            .is_some_and(|path| path.trim_end_matches('/') == scope.path().trim_end_matches('/'))
        && public_reddit_origin(continuation)
        && validate_search_url(scope).is_ok()
        && search_identity_matches(scope, continuation.query().unwrap_or_default(), false)
}

pub fn public_content_path(path: &str) -> bool {
    if search_path(path) {
        return true;
    }
    let parts: Vec<_> = path.trim_matches('/').split('/').collect();
    if parts.len() < 2 || parts[0] != "r" || subreddit_url(parts[1]).is_err() {
        return false;
    }
    match parts.get(2).copied() {
        None => true,
        Some("hot" | "new" | "top" | "rising") => parts.len() == 3,
        Some("comments") => {
            (4..=6).contains(&parts.len())
                && parts[3].bytes().all(|byte| byte.is_ascii_alphanumeric())
                && !parts[3].is_empty()
        }
        _ => false,
    }
}

/// Reddit answers a first request with a small proof-of-work page whose script
/// resubmits the same URL with these fields. They never identify content.
const CHALLENGE_PARAMS: [&str; 4] = ["solution", "js_challenge", "jsc_token", "jsc_orig_r"];

pub fn strip_challenge_params(url: &mut Url) {
    let Some(query) = url.query() else {
        return;
    };
    let mut removed = false;
    let kept: Vec<_> = query
        .split('&')
        .filter(|field| {
            let name = field.split_once('=').map_or(*field, |(name, _)| name);
            let challenge = url::form_urlencoded::parse(name.as_bytes())
                .next()
                .is_some_and(|(key, _)| CHALLENGE_PARAMS.contains(&key.as_ref()));
            removed |= challenge;
            !challenge
        })
        .collect();
    if removed {
        // Do not decode/re-encode retained fields: they may still need strict
        // validation, and valid search addresses keep their original spelling.
        let query = kept
            .iter()
            .any(|field| !field.is_empty())
            .then(|| kept.join("&"));
        url.set_query(query.as_deref());
    }
}

/// String form for callers that do not share this crate's `Url` type.
pub fn without_challenge_params(input: &str) -> String {
    match Url::parse(input) {
        Ok(mut url) => {
            strip_challenge_params(&mut url);
            url.to_string()
        }
        Err(_) => input.to_owned(),
    }
}

/// The classic-less listing is server-rendered with only a few posts; the
/// page's own script requests the rest from this read-only fragment endpoint.
pub fn listing_partial_path(path: &str, query: Option<&str>) -> bool {
    let parts: Vec<_> = path.trim_matches('/').split('/').collect();
    let community_partial = parts.len() == 4
        && parts[..3] == ["svc", "shreddit", "community-more-posts"]
        && matches!(parts[3], "hot" | "best" | "new" | "top" | "rising")
        && query
            .and_then(|query| {
                url::form_urlencoded::parse(query.as_bytes())
                    .find(|(key, _)| key == "name")
                    .map(|(_, name)| subreddit_url(&name).is_ok())
            })
            .unwrap_or(false);
    community_partial || popular_feed_partial_path(path, query)
}

/// Reddit's rendered /r/popular page currently names this read-only feed
/// continuation. Keep the endpoint and its query grammar exact and bounded.
pub fn popular_feed_partial_path(path: &str, query: Option<&str>) -> bool {
    if path != "/svc/shreddit/feeds/popular-feed"
        || query.is_none_or(|query| query.len() > 2048)
    {
        return false;
    }
    let mut fields = std::collections::HashMap::new();
    for (key, value) in url::form_urlencoded::parse(query.unwrap().as_bytes()) {
        if !matches!(
            key.as_ref(),
            "adDistance"
                | "ad_posts_served"
                | "after"
                | "cursor"
                | "distance"
                | "navigationSessionId"
                | "referer"
                | "sort"
        ) || (key == "referer" && !value.is_empty())
            || value.len() > 1024
            || value.chars().any(char::is_control)
            || fields.insert(key.into_owned(), value.into_owned()).is_some()
        {
            return false;
        }
    }
    fields
        .get("sort")
        .is_some_and(|sort| sort.eq_ignore_ascii_case("hot"))
        && fields.get("cursor").is_some_and(|value| !value.is_empty())
        && fields
            .get("navigationSessionId")
            .is_some_and(|value| !value.is_empty() && value.len() <= 128)
        && ["adDistance", "ad_posts_served", "distance"]
            .iter()
            .all(|key| {
                fields
                    .get(*key)
                    .is_none_or(|value| value.bytes().all(|byte| byte.is_ascii_digit()))
            })
}

pub fn is_listing_partial_url(input: &str) -> bool {
    Url::parse(input).is_ok_and(|url| {
        reddit_url(url.as_str()) && listing_partial_path(url.path(), url.query())
    })
}

pub fn reddit_url(input: &str) -> bool {
    Url::parse(input).is_ok_and(|url| public_reddit_origin(&url))
}

fn public_reddit_origin(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none_or(|port| port == 443)
        && url.host_str().is_some_and(|h| {
            matches!(
                h,
                "www.reddit.com" | "old.reddit.com" | "sh.reddit.com" | "reddit.com"
            )
        })
}

/// Every public page is acquired from www.reddit.com: the old hostname now
/// redirects away, and verification fields added by Reddit are not content.
pub fn classic_url(input: &str) -> Result<String> {
    if !reddit_url(input) {
        return Err("Only public Reddit URLs can be acquired".into());
    }
    let mut url = Url::parse(input)?;
    strip_challenge_params(&mut url);
    if !public_content_path(url.path()) {
        return Err("Only public Reddit community, post and search URLs can be acquired".into());
    }
    if search_path(url.path()) {
        validate_search_url(&url)?;
    }
    url.set_host(Some("www.reddit.com"))?;
    url.set_fragment(None);
    Ok(url.to_string())
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PageCapture {
    pub url: String,
    pub scroll_y: f64,
    pub threads: Vec<Thread>,
    #[serde(default)]
    pub layout: Option<String>,
    #[serde(default)]
    pub layout_preference: Option<bool>,
    /// Set by the parser for a listing or search with a follow-up response:
    /// the path and query of that read-only request. Never part of the stored
    /// or exchanged capture.
    #[serde(skip)]
    pub more_url: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::search_partial_matches;
    use url::Url;

    #[test]
    fn search_partial_matches_cow_query_values() {
        let scope = Url::parse("https://www.reddit.com/search/?q=rust").unwrap();
        let matching = Url::parse("https://www.reddit.com/svc/shreddit/search?cursor=next&q=rust&sort=relevance&t=all").unwrap();
        let mismatching = Url::parse("https://www.reddit.com/svc/shreddit/search?cursor=next&q=other&sort=relevance&t=all").unwrap();

        assert!(search_partial_matches(&scope, &matching));
        assert!(!search_partial_matches(&scope, &mismatching));
    }
}

impl PageCapture {
    pub fn validate(&self) -> Result<()> {
        let parsed = Url::parse(&self.url)?;
        if !reddit_url(&self.url)
            || !public_content_path(parsed.path())
            || !self.scroll_y.is_finite()
            || !(0.0..=100_000_000.0).contains(&self.scroll_y)
            || self.threads.len() > 25
            || self
                .layout
                .as_deref()
                .is_some_and(|layout| !matches!(layout, "classic" | "modern" | "unknown"))
        {
            return Err("Invalid public browsing capture".into());
        }
        let search = search_path(parsed.path());
        if search {
            validate_search_url(&parsed)?;
        }
        let subreddit = parsed
            .path()
            .starts_with("/r/")
            .then(|| parsed.path().split('/').nth(2))
            .flatten();
        for thread in &self.threads {
            thread.validate()?;
            let permalink_valid = thread
                .permalink
                .as_deref()
                .filter(|url| reddit_url(url))
                .and_then(|url| Url::parse(url).ok())
                .is_some_and(|url| {
                    let parts: Vec<_> = url.path().trim_matches('/').split('/').collect();
                    (4..=6).contains(&parts.len())
                        && parts[0] == "r"
                        && parts[1].eq_ignore_ascii_case(&thread.subreddit)
                        && parts[2] == "comments"
                        && thread.id == format!("t3_{}", parts[3])
                });
            if subreddit.is_some_and(|name| {
                !is_aggregate_subreddit(name) && !thread.subreddit.eq_ignore_ascii_case(name)
            }) || !matches!(thread.source.as_deref(), Some("browser" | "proxy"))
                || !permalink_valid
            {
                return Err("Capture does not match the public subreddit page".into());
            }
        }
        Ok(())
    }
}
